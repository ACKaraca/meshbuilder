//! Modifiers that make a body of a surface: a wall, bars along the edges and a sweep around an
//! axis.

use std::collections::BTreeMap;

use arc_base::math::{Matrix3, Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{Build, corner_uv};
use super::copies::{is_full, outward};
use super::deform::MAX_ANGLE;
use super::{Modify, Other, check_corners, corner_count, within};
use crate::attributes::FaceAttributes;
use crate::edit::{Links, face_normals, middle};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Angle, Axis, Length};
use crate::scene::MAX_SIZE;
use crate::tools::inset::outline;
use crate::transform::Matrix;

/// The farthest a vertex moves for a wall of the thickness one, at very sharp edges.
const MAX_REACH: f64 = 4.0;

/// For each vertex the way that moves every face around it by one along its normal, as well as
/// one way can.
fn offsets(mesh: &PolyMesh) -> Vec<Vector3> {
    let mut sums = vec![(Matrix3::zeros(), Vector3::zeros()); mesh.vertices().len()];
    for ((_, corners), normal) in mesh.faces().iter().zip(face_normals(mesh)) {
        for v in corners {
            if let Some((square, sum)) = sums.get_mut(*v as usize) {
                *square += normal * normal.transpose();
                *sum += normal;
            }
        }
    }
    let solve = |(square, sum): (Matrix3, Vector3)| {
        if sum.norm_squared() == 0.0 {
            return Vector3::zeros();
        }
        // Along a direction in which the faces hardly differ they say nothing: the way stays
        // the shortest there.
        let parts = square.symmetric_eigen();
        let least = parts.eigenvalues.max() * 0.01;
        let columns = parts.eigenvectors.column_iter().zip(&parts.eigenvalues);
        let way: Vector3 = columns
            .filter(|(_, value)| **value > least)
            .map(|(axis, value)| axis * (axis.dot(&sum) / value))
            .sum();
        way * (MAX_REACH / way.norm()).min(1.0)
    };
    sums.into_iter().map(solve).collect()
}

/// Gives a surface a thickness; an open one gets a rim along its border.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Solidify {
    /// The thickness.
    pub thickness: Length,
    /// Where the wall lies: -1 behind the surface, 0 half on each side, 1 in front of it.
    #[schemars(range(min = -1, max = 1))]
    pub offset: f64,
}

impl Default for Solidify {
    fn default() -> Self {
        Self {
            thickness: Length(0.1),
            offset: -1.0,
        }
    }
}

impl Modify for Solidify {
    fn check(&self) -> Result<()> {
        let least = Tolerance::DEFAULT.linear;
        within("thickness", self.thickness.0, least, MAX_SIZE)?;
        within("offset", self.offset, -1.0, 1.0)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        check_corners(corner_count(mesh).saturating_mul(6))?;
        let mut build = Build::new(mesh, operation);
        let inner = walls(mesh, &mut build, self.thickness.0, self.offset)?;
        for (id, corners) in mesh.faces() {
            let attributes = mesh.attributes().face(*id);
            let mut uv = corner_uv(&attributes);
            build.add(*id, corners.clone(), &attributes, uv.clone());
            uv.reverse();
            let ring = corners.iter().rev().map(|v| at(&inner, *v)).collect();
            let id = build.derive(Inputs::Ordered(&[*id]), 0)?;
            build.add(id, ring, &attributes, uv);
        }
        rim(mesh, &mut build, &inner)?;
        build.finish(limits)
    }
}

fn at(list: &[u32], v: u32) -> u32 {
    list.get(v as usize).copied().unwrap_or(v)
}

/// Moves the vertices to the front of a wall and adds those behind it, which it returns.
fn walls(mesh: &PolyMesh, build: &mut Build<'_>, thickness: f64, side: f64) -> Result<Vec<u32>> {
    let ways = (0..).zip(mesh.vertices()).zip(offsets(mesh));
    ways.map(|((v, (id, p)), way)| {
        build.set_position(v, p + way * (thickness * (side + 1.0) / 2.0));
        let back = p + way * (thickness * (side - 1.0) / 2.0);
        build.vertex(Inputs::Ordered(&[*id]), 1, back)
    })
    .collect()
}

/// Closes the gap between the two sides of a wall along the border of `mesh`.
fn rim(mesh: &PolyMesh, build: &mut Build<'_>, inner: &[u32]) -> Result<()> {
    for ([a, b], attributes) in borders(mesh) {
        let ids = [build.id(a), build.id(b)];
        let id = build.derive(Inputs::Ordered(&ids), 0)?;
        let ring = vec![b, a, at(inner, a), at(inner, b)];
        build.add(id, ring, &attributes, Vec::new());
    }
    Ok(())
}

/// The edges of exactly one face as that face runs along them, with its attributes.
fn borders(mesh: &PolyMesh) -> Vec<([u32; 2], FaceAttributes)> {
    let links = Links::of(mesh);
    let faces = mesh.faces().iter();
    let edges = faces.flat_map(|(id, corners)| sides(corners).map(|side| (side, *id)));
    edges
        .filter(|(side, _)| links.at_edge(*side).len() == 1)
        .map(|(side, id)| (side, mesh.attributes().face(id)))
        .collect()
}

/// Leaves bars along the edges and opens the faces between them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Wireframe {
    /// The thickness of the bars across the surface.
    pub thickness: Length,
    /// How far the bars reach into each face; a small face keeps a small opening.
    pub width: Length,
}

impl Default for Wireframe {
    fn default() -> Self {
        Self {
            thickness: Length(0.05),
            width: Length(0.05),
        }
    }
}

impl Modify for Wireframe {
    fn check(&self) -> Result<()> {
        let least = Tolerance::DEFAULT.linear;
        within("thickness", self.thickness.0, least, MAX_SIZE)?;
        within("width", self.width.0, least, MAX_SIZE)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        check_corners(corner_count(mesh).saturating_mul(16))?;
        let mut build = Build::new(mesh, operation);
        let inner = walls(mesh, &mut build, self.thickness.0, 0.0)?;
        for (id, corners) in mesh.faces() {
            let attributes = mesh.attributes().face(*id);
            let positions = mesh.corner_positions(corners);
            let normal = newell(&positions).unwrap_or_default();
            let hole = opening(&positions, normal, *id, self.width.0);
            let mut rings = [Vec::new(), Vec::new()];
            for (ring, height) in rings.iter_mut().zip([0.5, -0.5]) {
                for (v, p) in corners.iter().zip(&hole) {
                    let from = [*id, build.id(*v)];
                    let p = p + normal * (self.thickness.0 * height);
                    ring.push(build.vertex(Inputs::Ordered(&from), 0, p)?);
                }
            }
            let [front, back] = &rings;
            let both = sides(front).zip(sides(back));
            for ([a, b], ([fa, fb], [ba, bb])) in sides(corners).zip(both) {
                let from = [*id, build.id(a)];
                let behind = [at(&inner, a), at(&inner, b)];
                for (n, ring) in [
                    vec![a, b, fb, fa],
                    vec![behind[1], behind[0], ba, bb],
                    vec![fa, fb, bb, ba],
                ]
                .into_iter()
                .enumerate()
                {
                    let ordinal = u32::try_from(n).unwrap_or_default() + 1;
                    let id = build.derive(Inputs::Ordered(&from), ordinal)?;
                    build.add(id, ring, &attributes, Vec::new());
                }
            }
        }
        rim(mesh, &mut build, &inner)?;
        build.finish(limits)
    }
}

/// The outline of a face with its sides moved in by `width`, or by the largest half, quarter and
/// so on of it that leaves something.
fn opening(positions: &[Point3], normal: Vector3, face: ComponentId, width: f64) -> Vec<Point3> {
    let halves = (0..12).map(|n| width / f64::from(1 << n));
    let mut fitting = halves.filter_map(|w| outline(positions, normal, face, w).ok());
    fitting.next().unwrap_or_else(|| {
        let center = middle(positions);
        positions.iter().map(|p| p + (center - p) * 0.5).collect()
    })
}

/// Sweeps an open surface around an axis: its border becomes the wall of a body. A full turn
/// closes the body; an arc or a rise leaves the surface at both ends, as in a spring.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Lathe {
    /// The angle of the sweep; more than a turn with a height makes a spring.
    pub angle: Angle,
    /// The axis.
    pub axis: Axis,
    /// The number of steps of the sweep.
    #[schemars(range(min = 1, max = 10000))]
    pub steps: u32,
    /// How far the surface moves away from the axis first.
    pub radius: Length,
    /// How far the sweep rises along the axis.
    pub height: Length,
}

impl Default for Lathe {
    fn default() -> Self {
        Self {
            angle: Angle(std::f64::consts::TAU),
            axis: Axis::Y,
            steps: 32,
            radius: Length(1.0),
            height: Length(0.0),
        }
    }
}

impl Modify for Lathe {
    fn check(&self) -> Result<()> {
        within("angle", self.angle.0, -MAX_ANGLE, MAX_ANGLE)?;
        within("steps", self.steps.into(), 1.0, 10_000.0)?;
        within("radius", self.radius.0, -MAX_SIZE, MAX_SIZE)?;
        within("height", self.height.0, -MAX_SIZE, MAX_SIZE)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let near = Tolerance::DEFAULT.linear;
        let flat = self.height.0.abs() < near;
        let closed = is_full(self.angle.0) && flat;
        if closed && self.steps < 3 {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "steps"));
        }
        let borders = borders(mesh);
        if borders.is_empty() {
            return Err(Error::new(codes::PROFILE_CLOSED));
        }
        let sides = (borders.len() as u64).saturating_mul(self.steps.into());
        check_corners(
            sides
                .saturating_mul(4)
                .saturating_add(corner_count(mesh).saturating_mul(2)),
        )?;
        let (axis, out) = (self.axis.unit(), outward(self.axis) * self.radius.0);
        let mesh = mesh.moved(|_, p| p + out)?;
        let place = |step: u32| {
            let part = f64::from(step) / f64::from(self.steps);
            let turn = Matrix::rotation(Point3::origin(), axis, self.angle.0 * part);
            Matrix::translation(axis * (self.height.0 * part)).after(&turn)
        };
        // Which way the surface looks compared to the way it goes.
        let speed = |p: Point3| axis.cross(&p.coords) * self.angle.0 + axis * self.height.0;
        let (mut ahead, mut size) = (0.0, 0.0);
        for (_, corners) in mesh.faces() {
            let points = mesh.corner_positions(corners);
            let (speed, normal) = (speed(middle(&points)), newell(&points).unwrap_or_default());
            ahead += speed.dot(&normal);
            size += speed.norm();
        }
        if ahead.abs() <= size * 1.0e-6 {
            return Err(Error::new(codes::PROFILE_FLAT));
        }
        self.sweep(
            &mesh,
            &borders,
            ahead > 0.0,
            closed,
            place,
            operation,
            limits,
        )
    }
}

impl Lathe {
    /// The body between the images of `mesh` at each step. `turned` says that the surface looks
    /// the way it goes, so that everything is made the other way around.
    #[allow(clippy::too_many_arguments, reason = "one step of the modifier")]
    fn sweep(
        &self,
        mesh: &PolyMesh,
        borders: &[([u32; 2], FaceAttributes)],
        turned: bool,
        closed: bool,
        place: impl Fn(u32) -> Matrix,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let mut build = Build::new(mesh, operation);
        // A vertex on the axis stays where it is.
        let axis = self.axis.unit();
        let resting = |p: &Point3| {
            self.height.0.abs() < Tolerance::DEFAULT.linear
                && (p.coords - axis * p.coords.dot(&axis)).norm() < Tolerance::DEFAULT.linear
        };
        let on_border: std::collections::BTreeSet<u32> =
            borders.iter().flat_map(|(side, _)| *side).collect();
        // The images of a vertex by step; the start is the vertex itself.
        let mut images: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for step in 1..=self.steps {
            let last = step == self.steps;
            let matrix = place(step);
            for (v, (id, p)) in (0..).zip(mesh.vertices()) {
                if !(on_border.contains(&v) || last && !closed) {
                    continue;
                }
                let image = if resting(p) || last && closed {
                    v
                } else {
                    build.vertex(Inputs::Ordered(&[*id]), step, matrix.point(p))?
                };
                images.insert((step, v), image);
            }
        }
        let image = |step: u32, v: u32| images.get(&(step, v)).copied().unwrap_or(v);
        let facing = |mut ring: Vec<u32>, back: bool| {
            if back {
                ring.reverse();
            }
            ring
        };
        for (side, attributes) in borders {
            let ids = side.map(|v| build.id(v));
            for step in 0..self.steps {
                let [a, b] = side.map(|v| image(step, v));
                let [next_a, next_b] = side.map(|v| image(step + 1, v));
                let mut ring = facing(vec![b, a, next_a, next_b], turned);
                ring.dedup();
                if ring.first() == ring.last() {
                    ring.pop();
                }
                if ring.len() > 2 {
                    let id = build.derive(Inputs::Ordered(&ids), step)?;
                    build.add(id, ring, attributes, Vec::new());
                }
            }
        }
        if !closed {
            for (id, corners) in mesh.faces() {
                let attributes = mesh.attributes().face(*id);
                for (step, back) in [(0, turned), (self.steps, !turned)] {
                    let mut uv = corner_uv(&attributes);
                    if back {
                        uv.reverse();
                    }
                    let ring = corners.iter().map(|v| image(step, *v)).collect();
                    let id = match step {
                        0 => *id,
                        _ => build.derive(Inputs::Ordered(&[*id]), 1)?,
                    };
                    build.add(id, facing(ring, back), &attributes, uv);
                }
            }
        }
        build.finish(limits)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::f64::consts::PI;

    use super::super::testing::{refused, run};
    use super::*;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, volume};

    fn plane(size: f64) -> PolyMesh {
        let plane = Primitive::Plane {
            width: size,
            depth: size,
        };
        plane.mesh(1, &LIMITS).unwrap()
    }

    fn sphere() -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius: 0.5,
            segments: 32,
            rings: 16,
        };
        sphere.mesh(1, &LIMITS).unwrap()
    }

    #[test]
    fn a_wall_has_its_thickness_everywhere() {
        for offset in [-1.0, 0.0, 1.0] {
            let wall = Solidify {
                offset,
                ..Solidify::default()
            };
            let out = run(&wall, &plane(1.0));
            assert_eq!(counts(&out), (8, 6, 0));
            assert_near(volume(&out), 0.1);
        }
        // The hollow box has walls of 0.1 on every side, also at the corners.
        let hollow = run(&Solidify::default(), &cube());
        assert_eq!(counts(&hollow), (16, 12, 0));
        assert_near(volume(&hollow), 8.0 - 1.8_f64.powi(3));
        let outside = Solidify {
            offset: 1.0,
            ..Solidify::default()
        };
        assert_near(volume(&run(&outside, &cube())), 2.2_f64.powi(3) - 8.0);
        let shell = run(&Solidify::default(), &sphere());
        let wanted = 4.0 / 3.0 * PI * (0.125 - 0.064);
        assert!((volume(&shell) - wanted).abs() < 0.01, "{}", volume(&shell));
        // An open box: the rim closes it.
        let lid = cube();
        let mut open = crate::edit::Edit::new(&lid, 5);
        open.remove(1);
        let open = open.finish(&LIMITS).unwrap();
        let cup = run(&Solidify::default(), &open);
        assert_near(volume(&cup), 8.0 - 1.8 * 1.8 * 1.9);
        let none = Solidify {
            thickness: Length(0.0),
            ..Solidify::default()
        };
        assert_eq!(refused(&none, &cube()), "mb.model.setting_range");
    }

    #[test]
    fn bars_are_closed_bodies() {
        let frame = run(&Wireframe::default(), &cube());
        assert_eq!(counts(&frame).2, 0);
        assert_eq!(frame.faces().len(), 6 * 4 * 3);
        // The wall less six openings.
        let wall = 2.05_f64.powi(3) - 1.95_f64.powi(3);
        assert_near(volume(&frame), wall - 6.0 * 1.9 * 1.9 * 0.05);
        let flat = run(&Wireframe::default(), &plane(1.0));
        assert_near(volume(&flat), (1.0 - 0.81) * 0.05);
        // The faces at the poles of a sphere are smaller than the bars.
        assert!(volume(&run(&Wireframe::default(), &sphere())) > 0.0);
    }

    #[test]
    fn a_plane_becomes_a_ring_an_arc_and_a_spring() {
        let ring = run(&Lathe::default(), &plane(1.0));
        assert_eq!(counts(&ring), (4 * 32, 4 * 32, 0));
        let area = 16.0 * (PI / 16.0).sin() * (1.5 * 1.5 - 0.5 * 0.5);
        assert_near(volume(&ring), area);
        // Backwards and with the other side of the surface it still faces out.
        for (angle, radius, axis) in [
            (-1.0, 1.0, Axis::Y),
            (1.0, -2.0, Axis::Y),
            (2.0, 1.0, Axis::X),
        ] {
            let arc = Lathe {
                angle: Angle(angle),
                axis,
                radius: Length(radius),
                ..Lathe::default()
            };
            let out = run(&arc, &plane(1.0));
            assert_eq!(counts(&out), (4 * 33, 4 * 32 + 2, 0));
            let wanted = angle.abs() * radius.abs();
            assert!((volume(&out) - wanted).abs() < 0.01, "{}", volume(&out));
        }
        let spring = Lathe {
            angle: Angle(5.0 * 2.0 * PI),
            steps: 160,
            height: Length(3.0),
            ..Lathe::default()
        };
        let small = plane(0.2);
        let out = run(&spring, &small);
        assert_eq!(counts(&out), (4 * 161, 4 * 160 + 2, 0));
        assert!((volume(&out) - 0.04 * 10.0 * PI).abs() < 0.02);
    }

    #[test]
    fn a_surface_that_touches_the_axis_makes_a_cylinder() {
        let half = Lathe {
            radius: Length(0.5),
            steps: 64,
            ..Lathe::default()
        };
        let out = run(&half, &plane(1.0));
        assert_eq!(counts(&out).2, 0);
        assert_near(volume(&out), 32.0 * (PI / 32.0).sin());
        assert_eq!(refused(&half, &cube()), "mb.model.profile_closed");
        let across = Lathe {
            axis: Axis::Z,
            ..half
        };
        assert_eq!(refused(&across, &plane(1.0)), "mb.model.profile_flat");
    }
}
