//! Modifiers that move the vertices and leave the faces as they are.

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::copies::bounds;
use super::{Modify, Other, within};
use crate::edit::{Links, face_normals, middle};
use crate::error::codes;
use crate::mesh::PolyMesh;
use crate::operation::{Angle, Axis, Length};
use crate::scene::MAX_SIZE;
use crate::transform::Matrix;

/// The largest angle of a bend or a twist: a hundred turns.
pub(super) const MAX_ANGLE: f64 = 100.0 * std::f64::consts::TAU;

/// Evens out bumps: every vertex moves towards the middle of its neighbors. The border of an open
/// surface stays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Smooth {
    /// The part of the way each round goes.
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    /// The number of rounds.
    #[schemars(range(min = 1, max = 100))]
    pub iterations: u32,
}

impl Default for Smooth {
    fn default() -> Self {
        Self {
            strength: 0.5,
            iterations: 5,
        }
    }
}

impl Modify for Smooth {
    fn check(&self) -> Result<()> {
        within("strength", self.strength, 0.0, 1.0)?;
        within("iterations", self.iterations.into(), 1.0, 100.0)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let links = Links::of(mesh);
        let mut neighbors: Vec<Vec<u32>> = vec![Vec::new(); mesh.vertices().len()];
        let mut fixed = vec![false; mesh.vertices().len()];
        for ([a, b], faces) in &links.edges {
            for (v, end) in [(*a, *b), (*b, *a)] {
                if let Some(list) = neighbors.get_mut(v as usize) {
                    list.push(end);
                }
                if let (Some(fixed), 1) = (fixed.get_mut(v as usize), faces.len()) {
                    *fixed = true;
                }
            }
        }
        let mut points: Vec<Point3> = mesh.vertices().iter().map(|(_, p)| *p).collect();
        for _ in 0..self.iterations {
            let next = points.iter().zip(&neighbors).zip(&fixed);
            let next = next.map(|((p, around), fixed)| {
                if *fixed || around.is_empty() {
                    return *p;
                }
                let around: Vec<Point3> = around
                    .iter()
                    .filter_map(|v| points.get(*v as usize).copied())
                    .collect();
                p + (middle(&around) - p) * self.strength
            });
            points = next.collect();
        }
        mesh.moved(|v, p| points.get(v as usize).copied().unwrap_or(p))
    }
}

/// Moves the surface in and out by noise. The same settings always give the same surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Displace {
    /// How far the surface moves at most.
    pub height: Length,
    /// The size of the bumps.
    pub size: Length,
    /// Another number gives other bumps.
    pub seed: u32,
}

impl Default for Displace {
    fn default() -> Self {
        Self {
            height: Length(0.1),
            size: Length(0.3),
            seed: 0,
        }
    }
}

impl Modify for Displace {
    fn check(&self) -> Result<()> {
        within("height", self.height.0, -MAX_SIZE, MAX_SIZE)?;
        within("size", self.size.0, Tolerance::DEFAULT.linear, MAX_SIZE)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let normals = vertex_normals(mesh);
        mesh.moved(|v, p| {
            // Off the lattice, where the noise is zero: corners of plain sizes would never move.
            let at = p.coords / self.size.0 + Vector3::new(0.31, 0.47, 0.73);
            let normal = normals.get(v as usize).copied().unwrap_or_default();
            p + normal * (self.height.0 * noise(at, self.seed))
        })
    }
}

/// The unit normals at the vertices: the faces around, weighted by their angle there; zero where
/// they cancel out.
fn vertex_normals(mesh: &PolyMesh) -> Vec<Vector3> {
    let mut sums = vec![Vector3::zeros(); mesh.vertices().len()];
    for ((_, corners), normal) in mesh.faces().iter().zip(face_normals(mesh)) {
        let points = mesh.corner_positions(corners);
        let before = points.iter().cycle().skip(points.len().saturating_sub(1));
        let after = points.iter().cycle().skip(1);
        for ((v, p), (a, b)) in corners.iter().zip(&points).zip(before.zip(after)) {
            if let Some(sum) = sums.get_mut(*v as usize) {
                *sum += normal * (a - p).angle(&(b - p));
            }
        }
    }
    let unit = |v: &Vector3| v.try_normalize(1.0e-9).unwrap_or_default();
    sums.iter().map(unit).collect()
}

/// Gradient noise from about -1 to 1: a random slope at every whole number place, blended
/// between them.
fn noise(at: Vector3, seed: u32) -> f64 {
    let cell = at.map(f64::floor);
    let part = at - cell;
    let fade = part.map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
    let mut sum = 0.0;
    for corner in 0..8_u8 {
        let step = Vector3::new(
            f64::from(corner & 1),
            f64::from(corner >> 1 & 1),
            f64::from(corner >> 2),
        );
        let weight = step.zip_map(&fade, |s, f| if s > 0.0 { f } else { 1.0 - f });
        sum += slope(cell + step, seed).dot(&(part - step)) * weight.product();
    }
    // The noise of unit slopes in space stays within the half of the square root of three.
    (sum * 1.15).clamp(-1.0, 1.0)
}

/// The unit vector at a whole number place.
fn slope(cell: Vector3, seed: u32) -> Vector3 {
    let mut state = u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    // Zero is added so that the negative zero is the same place.
    for c in cell.iter() {
        state = mix(state ^ (c + 0.0).to_bits());
    }
    // A point inside the unit ball, found by trying; eight tries all fail once in 250 times.
    for _ in 0..8 {
        let v = Vector3::from_fn(|_, _| {
            state = mix(state);
            f64::from(u32::try_from(state >> 32).unwrap_or(0)) / f64::from(u32::MAX) * 2.0 - 1.0
        });
        let length = v.norm();
        if (0.1..=1.0).contains(&length) {
            return v / length;
        }
    }
    Vector3::z()
}

/// Spreads the bits of a number.
fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Moves the surface up and down along Z in waves that run along an axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Wave {
    /// How far a crest lies above the middle.
    pub height: Length,
    /// The length of a wave.
    pub length: Length,
    /// Where the waves start, as a part of a wave.
    pub phase: f64,
    /// The axis the waves run along; along Z they move the surface along X.
    pub axis: Axis,
}

impl Default for Wave {
    fn default() -> Self {
        Self {
            height: Length(0.1),
            length: Length(1.0),
            phase: 0.0,
            axis: Axis::X,
        }
    }
}

impl Modify for Wave {
    fn check(&self) -> Result<()> {
        within("height", self.height.0, -MAX_SIZE, MAX_SIZE)?;
        within("length", self.length.0, Tolerance::DEFAULT.linear, MAX_SIZE)?;
        within("phase", self.phase, -MAX_SIZE, MAX_SIZE)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let across = match self.axis {
            Axis::Z => Vector3::x(),
            Axis::X | Axis::Y => Vector3::z(),
        };
        mesh.moved(|_, p| {
            let turns = p.coords.dot(&self.axis.unit()) / self.length.0 + self.phase;
            p + across * (self.height.0 * (turns * std::f64::consts::TAU).sin())
        })
    }
}

/// The part of the mesh along an axis that a modifier changes.
struct Span {
    unit: Vector3,
    /// The coordinates where the change starts and ends.
    start: f64,
    end: f64,
}

impl Span {
    /// The parts `from` to `to` of the size of `mesh` along `axis`.
    fn of(mesh: &PolyMesh, axis: Axis, from: f64, to: f64) -> Result<Self> {
        let unit = axis.unit();
        let (low, high) = bounds(mesh);
        let (low, high) = (low.coords.dot(&unit), high.coords.dot(&unit));
        let at = |part: f64| low + (high - low) * part;
        let (start, end) = (at(from.min(to)), at(from.max(to)));
        if end - start < Tolerance::DEFAULT.linear {
            return Err(Error::new(codes::MODIFIER_FLAT));
        }
        Ok(Self { unit, start, end })
    }

    /// The coordinate of `p` along the axis and how far it is through the span, 0 to 1.
    fn at(&self, p: &Point3) -> (f64, f64) {
        let along = p.coords.dot(&self.unit);
        let part = (along - self.start) / (self.end - self.start);
        (along, part.clamp(0.0, 1.0))
    }
}

fn check_span(from: f64, to: f64) -> Result<()> {
    within("from", from, 0.0, 1.0)?;
    within("to", to, 0.0, 1.0)
}

/// Bends the mesh along an arc.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Bend {
    /// The angle between the two ends.
    pub angle: Angle,
    /// The axis along the mesh. Z bends towards X, X towards Y and Y towards Z.
    pub axis: Axis,
    /// Where the bend starts, as a part of the size along the axis.
    #[schemars(range(min = 0, max = 1))]
    pub from: f64,
    /// Where the bend ends.
    #[schemars(range(min = 0, max = 1))]
    pub to: f64,
}

impl Default for Bend {
    fn default() -> Self {
        Self {
            angle: Angle(std::f64::consts::FRAC_PI_2),
            axis: Axis::Z,
            from: 0.0,
            to: 1.0,
        }
    }
}

impl Modify for Bend {
    fn check(&self) -> Result<()> {
        within("angle", self.angle.0, -MAX_ANGLE, MAX_ANGLE)?;
        check_span(self.from, self.to)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let span = Span::of(mesh, self.axis, self.from, self.to)?;
        if self.angle.0.abs() < 1.0e-9 {
            return Ok(mesh.clone());
        }
        let toward = match self.axis {
            Axis::Z => Vector3::x(),
            Axis::X => Vector3::y(),
            Axis::Y => Vector3::z(),
        };
        let radius = (span.end - span.start) / self.angle.0;
        mesh.moved(|_, p| {
            let (along, part) = span.at(&p);
            let side = p.coords.dot(&toward);
            // Past the ends of the bend the mesh goes on straight.
            let beyond = along - (span.start + (span.end - span.start) * part);
            let (sin, cos) = (self.angle.0 * part).sin_cos();
            let new_along = span.start + (radius - side) * sin + beyond * cos;
            let new_side = radius - (radius - side) * cos + beyond * sin;
            p + span.unit * (new_along - along) + toward * (new_side - side)
        })
    }
}

/// Turns the two ends against each other.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Twist {
    /// The angle between the two ends.
    pub angle: Angle,
    /// The axis the mesh turns about.
    pub axis: Axis,
    /// Where the twist starts, as a part of the size along the axis.
    #[schemars(range(min = 0, max = 1))]
    pub from: f64,
    /// Where the twist ends.
    #[schemars(range(min = 0, max = 1))]
    pub to: f64,
}

impl Default for Twist {
    fn default() -> Self {
        Self {
            angle: Angle(std::f64::consts::FRAC_PI_2),
            axis: Axis::Z,
            from: 0.0,
            to: 1.0,
        }
    }
}

impl Modify for Twist {
    fn check(&self) -> Result<()> {
        within("angle", self.angle.0, -MAX_ANGLE, MAX_ANGLE)?;
        check_span(self.from, self.to)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let span = Span::of(mesh, self.axis, self.from, self.to)?;
        mesh.moved(|_, p| {
            let angle = self.angle.0 * span.at(&p).1;
            Matrix::rotation(Point3::origin(), span.unit, angle).point(&p)
        })
    }
}

/// Makes one end smaller or larger.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Taper {
    /// The size of the end as a part of the size it had.
    #[schemars(range(min = 0, max = 1000))]
    pub ratio: f64,
    /// The axis towards that end.
    pub axis: Axis,
    /// Where the change starts, as a part of the size along the axis.
    #[schemars(range(min = 0, max = 1))]
    pub from: f64,
    /// Where the change ends.
    #[schemars(range(min = 0, max = 1))]
    pub to: f64,
}

impl Default for Taper {
    fn default() -> Self {
        Self {
            ratio: 0.5,
            axis: Axis::Z,
            from: 0.0,
            to: 1.0,
        }
    }
}

impl Modify for Taper {
    fn check(&self) -> Result<()> {
        within("ratio", self.ratio, 0.0, 1000.0)?;
        check_span(self.from, self.to)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let span = Span::of(mesh, self.axis, self.from, self.to)?;
        mesh.moved(|_, p| {
            let (along, part) = span.at(&p);
            let on_axis = Point3::from(span.unit * along);
            on_axis + (p - on_axis) * (1.0 + (self.ratio - 1.0) * part)
        })
    }
}

/// Stretches the mesh along an axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Stretch {
    /// The new length as a part of the old one.
    #[schemars(range(min = 0.001, max = 1000))]
    pub ratio: f64,
    /// The axis.
    pub axis: Axis,
    /// Whether the mesh gets thinner as it gets longer.
    pub keep_volume: bool,
    /// Where the stretched part starts, as a part of the size along the axis.
    #[schemars(range(min = 0, max = 1))]
    pub from: f64,
    /// Where the stretched part ends.
    #[schemars(range(min = 0, max = 1))]
    pub to: f64,
}

impl Default for Stretch {
    fn default() -> Self {
        Self {
            ratio: 1.5,
            axis: Axis::Z,
            keep_volume: true,
            from: 0.0,
            to: 1.0,
        }
    }
}

impl Modify for Stretch {
    fn check(&self) -> Result<()> {
        within("ratio", self.ratio, 0.001, 1000.0)?;
        check_span(self.from, self.to)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let span = Span::of(mesh, self.axis, self.from, self.to)?;
        let thin = if self.keep_volume {
            self.ratio.sqrt().recip()
        } else {
            1.0
        };
        let more = (span.end - span.start) * (self.ratio - 1.0);
        mesh.moved(|_, p| {
            let (along, part) = span.at(&p);
            let on_axis = Point3::from(span.unit * along);
            // The middle of the stretched part stays.
            on_axis + span.unit * (more * (part - 0.5)) + (p - on_axis) * thin
        })
    }
}

/// Moves the surface towards a sphere around its middle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Spherify {
    /// The part of the way to the sphere; 1 gives the sphere.
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
}

impl Default for Spherify {
    fn default() -> Self {
        Self { strength: 1.0 }
    }
}

impl Modify for Spherify {
    fn check(&self) -> Result<()> {
        within("strength", self.strength, 0.0, 1.0)
    }

    fn run(&self, mesh: &PolyMesh, _: Option<&Other>, _: u128, _: &Limits) -> Result<PolyMesh> {
        let (low, high) = bounds(mesh);
        let center = low + (high - low) / 2.0;
        let count = mesh.vertices().len().max(1) as f64;
        let ways = mesh.vertices().iter().map(|(_, p)| (p - center).norm());
        let radius = ways.map(|way| way / count).sum::<f64>();
        mesh.moved(|_, p| {
            let way = (p - center).try_normalize(Tolerance::DEFAULT.linear);
            let on = way.map_or(p, |way| center + way * radius);
            p + (on - p) * self.strength
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::f64::consts::PI;

    use super::super::subdivision::CatmullClark;
    use super::super::testing::{refused, run};
    use super::*;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, cube, volume};

    /// A box of 1 x 1 x 4 m, split into small faces.
    fn bar() -> PolyMesh {
        let bar = Primitive::Box {
            width: 1.0,
            depth: 1.0,
            height: 4.0,
        };
        let split = CatmullClark {
            levels: 5,
            simple: true,
        };
        run(&split, &bar.mesh(1, &LIMITS).unwrap())
    }

    #[test]
    fn a_bend_keeps_the_length_of_the_middle_and_the_volume() {
        let bend = Bend {
            angle: Angle(PI),
            ..Bend::default()
        };
        let out = run(&bend, &bar());
        // By Pappus a body bent about an axis outside it keeps its volume.
        assert!((volume(&out) - 4.0).abs() < 0.01, "{}", volume(&out));
        let (low, high) = bounds(&out);
        // Two legs that end at the start height, 2 r apart.
        let radius = 4.0 / PI;
        assert_near(low.z, -2.0);
        assert!((high.z - (-2.0 + radius + 0.5)).abs() < 1e-3);
        assert_near(high.x, 2.0 * radius + 0.5);
        // Only the upper half: the lower one stays, the upper end points along X.
        let half = Bend {
            from: 0.5,
            to: 0.75,
            ..Bend::default()
        };
        let (low, high) = bounds(&run(&half, &bar()));
        assert_near(low.z, -2.0);
        assert_near(high.x, 2.0 / PI + 1.0);
    }

    #[test]
    fn twist_taper_and_stretch_change_what_they_should() {
        let twisted = run(&Twist::default(), &bar());
        assert!((volume(&twisted) - 4.0).abs() < 0.01);
        let top = twisted.vertices().iter().find(|(_, p)| p.z == 2.0);
        assert!(top.unwrap().1.x.abs() <= 0.5 + 1e-9);
        // A frustum: h / 3 (1 + 1/2 + 1/4).
        assert_near(volume(&run(&Taper::default(), &bar())), 4.0 / 3.0 * 1.75);
        let stretched = run(&Stretch::default(), &bar());
        assert_near(volume(&stretched), 4.0);
        assert_near(bounds(&stretched).1.z, 3.0);
        let part = Stretch {
            keep_volume: false,
            from: 0.5,
            ratio: 2.0,
            ..Stretch::default()
        };
        assert_near(volume(&run(&part, &bar())), 6.0);
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let plane = plane.mesh(1, &LIMITS).unwrap();
        assert_eq!(refused(&Twist::default(), &plane), "mb.model.modifier_flat");
        let past = Twist {
            to: 2.0,
            ..Twist::default()
        };
        assert_eq!(refused(&past, &cube()), "mb.model.setting_range");
    }

    #[test]
    fn noise_moves_within_its_height_and_follows_its_seed() {
        // Also a plain cube: its corners do not sit where the noise is zero.
        for mesh in [cube(), bar()] {
            let out = run(&Displace::default(), &mesh);
            let ways = mesh.vertices().iter().zip(out.vertices());
            let ways: Vec<f64> = ways.map(|(a, b)| (a.1 - b.1).norm()).collect();
            let most = ways.iter().fold(0.0_f64, |m, w| m.max(*w));
            assert!((0.02..=0.1 + 1e-12).contains(&most), "{most}");
            assert!(volume(&out) > 0.0);
            let other = Displace {
                seed: 1,
                ..Displace::default()
            };
            assert_ne!(run(&other, &mesh), out);
        }
    }

    #[test]
    fn smoothing_shrinks_a_body_and_keeps_a_border() {
        let out = run(&Smooth::default(), &cube());
        assert!(volume(&out) < 1.0 && volume(&out) > 0.0);
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let plane = plane.mesh(1, &LIMITS).unwrap();
        let grid = run(
            &CatmullClark {
                levels: 2,
                simple: true,
            },
            &plane,
        );
        let bumpy = grid
            .moved(|v, p| p + Vector3::z() * f64::from(v % 3))
            .unwrap();
        let out = run(
            &Smooth {
                strength: 0.5,
                iterations: 50,
            },
            &bumpy,
        );
        let rough = |mesh: &PolyMesh| {
            let inside = mesh.vertices().iter();
            let inside = inside.filter(|(_, p)| p.x.abs() < 0.4 && p.y.abs() < 0.4);
            let heights: Vec<f64> = inside.map(|(_, p)| p.z).collect();
            let most = heights.iter().copied().fold(f64::MIN, f64::max);
            most - heights.iter().copied().fold(f64::MAX, f64::min)
        };
        assert!(rough(&out) < rough(&bumpy) / 2.0);
        assert_eq!(out.vertices()[0], bumpy.vertices()[0]);
    }

    #[test]
    fn a_split_box_becomes_a_sphere_and_waves_run() {
        let split = CatmullClark {
            levels: 3,
            simple: true,
        };
        let out = run(&Spherify::default(), &run(&split, &cube()));
        let radius = out.vertices()[0].1.coords.norm();
        for (_, p) in out.vertices() {
            assert_near(p.coords.norm(), radius);
        }
        let out = run(&Wave::default(), &bar());
        assert!((volume(&out) - 4.0).abs() < 1e-3);
        assert!((bounds(&out).1.z - 2.1).abs() < 1e-3);
    }
}
