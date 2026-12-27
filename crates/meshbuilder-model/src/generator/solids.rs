//! The closed shapes and the grid, about the origin with Z up.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_4, PI, TAU};

use arc_base::math::{Point3, Vector3};
use arc_base::{Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{hull_triangles, index, outward, prism, revolve, split_triangles};
use super::{Built, Shape, budget, count, require, size};
use crate::operation::Length;
use crate::primitive::{MAX_RINGS, MAX_SEGMENTS, MIN_SEGMENTS, circle};

macro_rules! settings {
    ($(#[$doc:meta])* $name:ident { $($(#[$field:meta])* $f:ident: $t:ty = $d:expr),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(default, deny_unknown_fields)]
        pub struct $name {
            $($(#[$field])* pub $f: $t,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($f: $d,)* }
            }
        }
    };
}
pub(crate) use settings;

settings!(
    /// The settings of a cone.
    Cone {
        /// The radius at the bottom.
        radius: Length = Length(0.5),
        /// The radius at the top; zero ends in a point.
        top_radius: Length = Length(0.0),
        /// The size along Z.
        height: Length = Length(1.0),
        /// The faces around the axis.
        #[schemars(range(min = 3, max = 1024))]
        segments: u32 = 32,
    }
);

impl Shape for Cone {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("top_radius", self.top_radius.0, true)?;
        size("height", self.height.0, false)?;
        count("segments", self.segments, MIN_SEGMENTS, MAX_SEGMENTS)
    }

    fn build(&self) -> Built {
        let (n, z) = (self.segments, self.height.0 / 2.0);
        let mut points: Vec<Point3> = circle(self.radius.0, -z, n).collect();
        let mut faces: Vec<Vec<u32>> = vec![(0..n).rev().collect()];
        let sides = |i: u32| (i, (i + 1) % n);
        if self.top_radius.0 == 0.0 {
            points.push(Point3::new(0.0, 0.0, z));
            faces.extend((0..n).map(sides).map(|(i, next)| vec![i, next, n]));
        } else {
            points.extend(circle(self.top_radius.0, z, n));
            faces.push((n..2 * n).collect());
            faces.extend(
                (0..n)
                    .map(sides)
                    .map(|(i, next)| vec![i, next, n + next, n + i]),
            );
        }
        (points, faces)
    }
}

/// The points `(radius, z)` of an arc about `(x, z)` in `steps`, both ends included.
fn arc(
    x: f64,
    z: f64,
    radius: f64,
    from: f64,
    to: f64,
    steps: u32,
) -> impl Iterator<Item = [f64; 2]> {
    (0..=steps).map(move |i| {
        let t = from + (to - from) * f64::from(i) / f64::from(steps);
        let (sin, cos) = t.sin_cos();
        [x + radius * cos, z + radius * sin]
    })
}

settings!(
    /// The settings of a torus.
    Torus {
        /// The radius of the ring, to the middle of the tube.
        major_radius: Length = Length(0.375),
        /// The radius of the tube; less than the ring.
        minor_radius: Length = Length(0.125),
        /// The faces around the axis.
        #[schemars(range(min = 3, max = 1024))]
        segments: u32 = 48,
        /// The faces around the tube.
        #[schemars(range(min = 3, max = 512))]
        sides: u32 = 16,
    }
);

impl Shape for Torus {
    fn check(&self) -> Result<()> {
        size("major_radius", self.major_radius.0, false)?;
        size("minor_radius", self.minor_radius.0, false)?;
        require(self.minor_radius.0 < self.major_radius.0, "minor_radius")?;
        count("segments", self.segments, MIN_SEGMENTS, MAX_SEGMENTS)?;
        count("sides", self.sides, MIN_SEGMENTS, MAX_RINGS)
    }

    fn build(&self) -> Built {
        let mut profile: Vec<_> = arc(
            self.major_radius.0,
            0.0,
            self.minor_radius.0,
            0.0,
            TAU,
            self.sides,
        )
        .collect();
        profile.pop();
        outward(revolve(&profile, true, TAU, self.segments, false))
    }
}

settings!(
    /// The settings of a tube.
    Tube {
        /// The outer radius.
        radius: Length = Length(0.5),
        /// The radius of the hole; less than the outer one.
        inner_radius: Length = Length(0.35),
        /// The size along Z.
        height: Length = Length(1.0),
        /// The faces around the axis.
        #[schemars(range(min = 3, max = 1024))]
        segments: u32 = 32,
    }
);

impl Shape for Tube {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("inner_radius", self.inner_radius.0, false)?;
        require(self.inner_radius.0 < self.radius.0, "inner_radius")?;
        size("height", self.height.0, false)?;
        count("segments", self.segments, MIN_SEGMENTS, MAX_SEGMENTS)
    }

    fn build(&self) -> Built {
        let (inner, outer, z) = (self.inner_radius.0, self.radius.0, self.height.0 / 2.0);
        let profile = [[inner, -z], [outer, -z], [outer, z], [inner, z]];
        outward(revolve(&profile, true, TAU, self.segments, false))
    }
}

settings!(
    /// The settings of a capsule.
    Capsule {
        /// The radius.
        radius: Length = Length(0.25),
        /// The size along Z with both ends; at least twice the radius.
        height: Length = Length(1.0),
        /// The faces around the axis.
        #[schemars(range(min = 3, max = 1024))]
        segments: u32 = 32,
        /// The bands of each rounded end.
        #[schemars(range(min = 1, max = 256))]
        rings: u32 = 8,
    }
);

impl Shape for Capsule {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("height", self.height.0, false)?;
        require(self.height.0 >= 2.0 * self.radius.0, "height")?;
        count("segments", self.segments, MIN_SEGMENTS, MAX_SEGMENTS)?;
        count("rings", self.rings, 1, MAX_RINGS / 2)
    }

    fn build(&self) -> Built {
        let r = self.radius.0;
        let z = self.height.0 / 2.0 - r;
        let mut profile: Vec<_> = arc(0.0, -z, r, -PI / 2.0, 0.0, self.rings)
            .chain(arc(0.0, z, r, 0.0, PI / 2.0, self.rings))
            .collect();
        // Without a straight part the two ends share their circle.
        profile.dedup_by(|a, b| (a[1] - b[1]).abs() < Tolerance::DEFAULT.linear && a[0] > r / 2.0);
        // The cosine of a right angle is not quite zero.
        if let [first, .., last] = profile.as_mut_slice() {
            first[0] = 0.0;
            last[0] = 0.0;
        }
        outward(revolve(&profile, false, TAU, self.segments, false))
    }
}

settings!(
    /// The settings of a pyramid.
    Pyramid {
        /// The size along X.
        width: Length = Length(1.0),
        /// The size along Y.
        depth: Length = Length(1.0),
        /// The size along Z.
        height: Length = Length(1.0),
    }
);

impl Shape for Pyramid {
    fn check(&self) -> Result<()> {
        size("width", self.width.0, false)?;
        size("depth", self.depth.0, false)?;
        size("height", self.height.0, false)
    }

    fn build(&self) -> Built {
        let (x, y, z) = (self.width.0 / 2.0, self.depth.0 / 2.0, self.height.0 / 2.0);
        let points = vec![
            Point3::new(-x, -y, -z),
            Point3::new(x, -y, -z),
            Point3::new(x, y, -z),
            Point3::new(-x, y, -z),
            Point3::new(0.0, 0.0, z),
        ];
        let faces = vec![
            vec![3, 2, 1, 0],
            vec![0, 1, 4],
            vec![1, 2, 4],
            vec![2, 3, 4],
            vec![3, 0, 4],
        ];
        (points, faces)
    }
}

settings!(
    /// The settings of a wedge, which rises towards negative X.
    Wedge {
        /// The size along X.
        width: Length = Length(1.0),
        /// The size along Y.
        depth: Length = Length(1.0),
        /// The size along Z.
        height: Length = Length(1.0),
    }
);

impl Shape for Wedge {
    fn check(&self) -> Result<()> {
        size("width", self.width.0, false)?;
        size("depth", self.depth.0, false)?;
        size("height", self.height.0, false)
    }

    fn build(&self) -> Built {
        let (x, z) = (self.width.0 / 2.0, self.height.0 / 2.0);
        let outline = [[-x, -z], [x, -z], [-x, z]];
        prism(&outline, self.depth.0, |x, z, y| Point3::new(x, y, z))
    }
}

/// The twelve corners of an icosahedron about the origin.
fn icosahedron() -> Vec<Point3> {
    let phi = (1.0 + 5.0_f64.sqrt()) / 2.0;
    let mut points = Vec::with_capacity(12);
    for a in [-1.0, 1.0] {
        for b in [-phi, phi] {
            points.push(Point3::new(0.0, a, b));
            points.push(Point3::new(a, b, 0.0));
            points.push(Point3::new(b, 0.0, a));
        }
    }
    points
}

/// The points moved onto the sphere of `radius`.
fn on_sphere(points: Vec<Point3>, radius: f64) -> Vec<Point3> {
    let project = |p: Point3| Point3::from(p.coords.normalize() * radius);
    points.into_iter().map(project).collect()
}

settings!(
    /// The settings of a sphere of triangles.
    Icosphere {
        /// The radius.
        radius: Length = Length(0.5),
        /// How often each triangle is split into four.
        #[schemars(range(min = 0, max = 6))]
        levels: u32 = 2,
    }
);

impl Shape for Icosphere {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        count("levels", self.levels, 0, 6)
    }

    fn build(&self) -> Built {
        let radius = self.radius.0;
        let points = on_sphere(icosahedron(), radius);
        let faces = hull_triangles(&points);
        split_triangles(points, faces, self.levels, |v| {
            Point3::from(v.normalize() * radius)
        })
    }
}

/// The regular solids beside the cube.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum PolyhedronKind {
    /// Four triangles.
    Tetrahedron,
    /// Eight triangles.
    Octahedron,
    /// Twelve pentagons.
    #[default]
    Dodecahedron,
    /// Twenty triangles.
    Icosahedron,
}

settings!(
    /// The settings of a regular solid.
    Polyhedron {
        /// Which solid.
        kind: PolyhedronKind = PolyhedronKind::default(),
        /// The radius of the sphere through the corners.
        radius: Length = Length(0.5),
    }
);

/// The dodecahedron: a corner above each triangle of the icosahedron, a face about each of its
/// corners.
fn dodecahedron(radius: f64) -> Built {
    let ico = icosahedron();
    let triangles = hull_triangles(&ico);
    let at = |v: u32| {
        ico.get(v as usize)
            .map_or_else(Vector3::zeros, |p| p.coords)
    };
    let points: Vec<Point3> = triangles
        .iter()
        .map(|t| Point3::from(t.iter().map(|v| at(*v)).sum::<Vector3>()))
        .collect();
    let points = on_sphere(points, radius);
    let faces = (0..index(ico.len()))
        .map(|corner| {
            let axis = at(corner).normalize();
            let mut ring: Vec<(f64, u32)> = Vec::with_capacity(5);
            let mut reference: Option<Vector3> = None;
            for (i, triangle) in (0..).zip(&triangles) {
                if !triangle.contains(&corner) {
                    continue;
                }
                let p = points
                    .get(i as usize)
                    .map_or_else(Vector3::zeros, |p| p.coords);
                let flat = p - axis * p.dot(&axis);
                let first = *reference.get_or_insert(flat);
                let angle = first.cross(&flat).dot(&axis).atan2(first.dot(&flat));
                ring.push((angle, i));
            }
            ring.sort_by(|a, b| a.0.total_cmp(&b.0));
            ring.into_iter().map(|(_, i)| i).collect()
        })
        .collect();
    (points, faces)
}

impl Shape for Polyhedron {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)
    }

    fn build(&self) -> Built {
        let radius = self.radius.0;
        let points: Vec<[f64; 3]> = match self.kind {
            PolyhedronKind::Tetrahedron => {
                vec![[1., 1., 1.], [1., -1., -1.], [-1., 1., -1.], [-1., -1., 1.]]
            }
            PolyhedronKind::Octahedron => vec![
                [1., 0., 0.],
                [-1., 0., 0.],
                [0., 1., 0.],
                [0., -1., 0.],
                [0., 0., 1.],
                [0., 0., -1.],
            ],
            PolyhedronKind::Dodecahedron => return dodecahedron(radius),
            PolyhedronKind::Icosahedron => {
                let points = on_sphere(icosahedron(), radius);
                let faces = hull_triangles(&points);
                return (points, faces);
            }
        };
        let points = on_sphere(points.into_iter().map(Point3::from).collect(), radius);
        let faces = hull_triangles(&points);
        (points, faces)
    }
}

settings!(
    /// The settings of a grid.
    Grid {
        /// The size along X.
        width: Length = Length(1.0),
        /// The size along Y.
        depth: Length = Length(1.0),
        /// The faces along X.
        #[schemars(range(min = 1, max = 2048))]
        columns: u32 = 8,
        /// The faces along Y.
        #[schemars(range(min = 1, max = 2048))]
        rows: u32 = 8,
    }
);

impl Shape for Grid {
    fn check(&self) -> Result<()> {
        size("width", self.width.0, false)?;
        size("depth", self.depth.0, false)?;
        count("columns", self.columns, 1, 2048)?;
        count("rows", self.rows, 1, 2048)?;
        budget(u64::from(self.columns + 1) * u64::from(self.rows + 1))
    }

    fn build(&self) -> Built {
        let (columns, rows) = (self.columns, self.rows);
        let at = |i: u32, n: u32, size: f64| size * (f64::from(i) / f64::from(n) - 0.5);
        let points = (0..=rows)
            .flat_map(|j| (0..=columns).map(move |i| (i, j)))
            .map(|(i, j)| Point3::new(at(i, columns, self.width.0), at(j, rows, self.depth.0), 0.0))
            .collect();
        let line = columns + 1;
        let faces = (0..rows)
            .flat_map(|j| (0..columns).map(move |i| j * line + i))
            .map(|v| vec![v, v + 1, v + line + 1, v + line])
            .collect();
        (points, faces)
    }
}

settings!(
    /// The settings of a box with divided sides.
    RoundedBox {
        /// The size along X.
        width: Length = Length(1.0),
        /// The size along Y.
        depth: Length = Length(1.0),
        /// The size along Z.
        height: Length = Length(1.0),
        /// The radius of the edges, at most half the smallest size; zero keeps them sharp.
        radius: Length = Length(0.1),
        /// The bands of each half of a rounded edge.
        #[schemars(range(min = 1, max = 32))]
        rounding: u32 = 3,
        /// The faces of the flat part along X.
        #[schemars(range(min = 1, max = 256))]
        x_segments: u32 = 1,
        /// The faces of the flat part along Y.
        #[schemars(range(min = 1, max = 256))]
        y_segments: u32 = 1,
        /// The faces of the flat part along Z.
        #[schemars(range(min = 1, max = 256))]
        z_segments: u32 = 1,
    }
);

impl RoundedBox {
    /// The places of the lines of the faces along one axis, low to high.
    fn lines(&self, size: f64, segments: u32) -> Vec<f64> {
        let radius = self.radius.0;
        let inner = size / 2.0 - radius;
        let flat = if inner < Tolerance::DEFAULT.linear {
            0
        } else {
            segments
        };
        let rounded = if radius > 0.0 { self.rounding } else { 0 };
        let edge = |k: u32| {
            inner.max(0.0) + radius * (FRAC_PI_4 * f64::from(k) / f64::from(rounded)).tan()
        };
        let mut out: Vec<f64> = (1..=rounded).rev().map(|k| -edge(k)).collect();
        if flat == 0 {
            out.push(0.0);
        } else {
            out.extend((0..=flat).map(|j| inner * (2.0 * f64::from(j) / f64::from(flat) - 1.0)));
        }
        out.extend((1..=rounded).map(edge));
        out
    }
}

impl Shape for RoundedBox {
    fn check(&self) -> Result<()> {
        size("width", self.width.0, false)?;
        size("depth", self.depth.0, false)?;
        size("height", self.height.0, false)?;
        size("radius", self.radius.0, true)?;
        let least = self.width.0.min(self.depth.0).min(self.height.0);
        require(self.radius.0 <= least / 2.0, "radius")?;
        count("rounding", self.rounding, 1, 32)?;
        count("x_segments", self.x_segments, 1, 256)?;
        count("y_segments", self.y_segments, 1, 256)?;
        count("z_segments", self.z_segments, 1, 256)
    }

    fn build(&self) -> Built {
        let lines = [
            self.lines(self.width.0, self.x_segments),
            self.lines(self.depth.0, self.y_segments),
            self.lines(self.height.0, self.z_segments),
        ];
        let half = [self.width.0, self.depth.0, self.height.0].map(|s| s / 2.0);
        let radius = self.radius.0;
        let last = lines.each_ref().map(|l| l.len() - 1);
        let mut points = Vec::new();
        let mut known: HashMap<[usize; 3], u32> = HashMap::new();
        let mut vertex = |at: [usize; 3]| {
            *known.entry(at).or_insert_with(|| {
                let p = Vector3::from_fn(|axis, _| {
                    let line = lines.get(axis).zip(at.get(axis));
                    line.and_then(|(l, i)| l.get(*i))
                        .copied()
                        .unwrap_or_default()
                });
                let p = if radius > 0.0 {
                    let inner = Vector3::from_fn(|axis, _| {
                        let inner = half.get(axis).copied().unwrap_or_default() - radius;
                        p[axis].clamp(-inner.max(0.0), inner.max(0.0))
                    });
                    inner + (p - inner).normalize() * radius
                } else {
                    p
                };
                points.push(Point3::from(p));
                index(points.len() - 1)
            })
        };
        let mut faces = Vec::new();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let lengths = [u, v].map(|a| last.get(a).copied().unwrap_or_default());
            for high in [false, true] {
                let end = last.get(axis).copied().filter(|_| high).unwrap_or(0);
                for i in 0..lengths[0] {
                    for j in 0..lengths[1] {
                        let mut face: Vec<u32> = [(0, 0), (1, 0), (1, 1), (0, 1)]
                            .into_iter()
                            .map(|(du, dv)| {
                                let mut at = [0; 3];
                                for (a, value) in [(axis, end), (u, i + du), (v, j + dv)] {
                                    if let Some(slot) = at.get_mut(a) {
                                        *slot = value;
                                    }
                                }
                                vertex(at)
                            })
                            .collect();
                        if !high {
                            face.reverse();
                        }
                        faces.push(face);
                    }
                }
            }
        }
        (points, faces)
    }
}

settings!(
    /// The settings of a flight of stairs, which rises towards positive X.
    Stairs {
        /// The length of the flight along X.
        width: Length = Length(1.0),
        /// The size along Y.
        depth: Length = Length(1.0),
        /// The height of the flight.
        height: Length = Length(1.0),
        /// The number of steps.
        #[schemars(range(min = 1, max = 1024))]
        steps: u32 = 5,
    }
);

impl Shape for Stairs {
    fn check(&self) -> Result<()> {
        size("width", self.width.0, false)?;
        size("depth", self.depth.0, false)?;
        size("height", self.height.0, false)?;
        count("steps", self.steps, 1, 1024)
    }

    fn build(&self) -> Built {
        let (w, h, n) = (self.width.0, self.height.0, self.steps);
        let x = |i: u32| w * (f64::from(i) / f64::from(n) - 0.5);
        let z = |i: u32| h * (f64::from(i) / f64::from(n) - 0.5);
        let mut outline = vec![[x(0), z(0)], [x(n), z(0)]];
        for step in (1..=n).rev() {
            outline.push([x(step), z(step)]);
            outline.push([x(step - 1), z(step)]);
        }
        prism(&outline, self.depth.0, |x, z, y| Point3::new(x, y, z))
    }
}

/// The points at `radius(i)` about the origin, `count` to a full turn.
fn around(count: u32, radius: impl Fn(u32) -> f64) -> Vec<[f64; 2]> {
    (0..count)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(count)).sin_cos();
            [radius(i) * cos, radius(i) * sin]
        })
        .collect()
}

/// An outline in the XY plane pushed along Z.
fn upright(outline: &[[f64; 2]], height: f64) -> Built {
    prism(outline, height, Point3::new)
}

settings!(
    /// The settings of a toothed wheel.
    Gear {
        /// The radius to the tips of the teeth.
        radius: Length = Length(0.5),
        /// The height of a tooth; less than the radius.
        tooth_depth: Length = Length(0.1),
        /// The number of teeth.
        #[schemars(range(min = 3, max = 1024))]
        teeth: u32 = 12,
        /// The thickness along Z.
        height: Length = Length(0.2),
    }
);

impl Shape for Gear {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("tooth_depth", self.tooth_depth.0, false)?;
        require(self.tooth_depth.0 < self.radius.0, "tooth_depth")?;
        count("teeth", self.teeth, 3, 1024)?;
        size("height", self.height.0, false)
    }

    fn build(&self) -> Built {
        let (tip, root) = (self.radius.0, self.radius.0 - self.tooth_depth.0);
        // A quarter of a tooth each: rising flank, tip, falling flank, gap.
        let outline = around(4 * self.teeth, |i| match i % 4 {
            1 | 2 => tip,
            _ => root,
        });
        upright(&outline, self.height.0)
    }
}

settings!(
    /// The settings of a star.
    Star {
        /// The radius to the points.
        radius: Length = Length(0.5),
        /// The radius to the inner corners; less than the outer one.
        inner_radius: Length = Length(0.2),
        /// The number of points.
        #[schemars(range(min = 3, max = 1024))]
        points: u32 = 5,
        /// The thickness along Z.
        height: Length = Length(0.2),
    }
);

impl Shape for Star {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("inner_radius", self.inner_radius.0, false)?;
        require(self.inner_radius.0 < self.radius.0, "inner_radius")?;
        count("points", self.points, 3, 1024)?;
        size("height", self.height.0, false)
    }

    fn build(&self) -> Built {
        let outline = around(2 * self.points, |i| {
            if i % 2 == 0 {
                self.radius.0
            } else {
                self.inner_radius.0
            }
        });
        upright(&outline, self.height.0)
    }
}

settings!(
    /// The settings of a regular prism.
    Prism {
        /// The radius to the corners.
        radius: Length = Length(0.5),
        /// The number of sides.
        #[schemars(range(min = 3, max = 1024))]
        sides: u32 = 6,
        /// The size along Z.
        height: Length = Length(1.0),
    }
);

impl Shape for Prism {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        count("sides", self.sides, MIN_SEGMENTS, MAX_SEGMENTS)?;
        size("height", self.height.0, false)
    }

    fn build(&self) -> Built {
        upright(&around(self.sides, |_| self.radius.0), self.height.0)
    }
}
