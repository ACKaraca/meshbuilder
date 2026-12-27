//! Changing where vertices lie without changing how they are connected.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::{Matrix3, Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{out_of_range, vertex_normals};
use crate::edit::{Links, key, middle};
use crate::error::codes;
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Axis, Changed, Drag, Length, Operation, Selection, Takes};

/// The vertices of the pick; every one when nothing is picked.
fn chosen(mesh: &PolyMesh, picked: &Selection) -> BTreeSet<u32> {
    if picked.is_empty() {
        (0..).take(mesh.vertices().len()).collect()
    } else {
        picked.vertex_indices(mesh)
    }
}

fn points(mesh: &PolyMesh, vertices: &BTreeSet<u32>) -> Vec<Point3> {
    let found = vertices
        .iter()
        .filter_map(|v| mesh.vertices().get(*v as usize));
    found.map(|(_, p)| *p).collect()
}

/// `mesh` with each vertex of `vertices` where `to` says.
fn place(
    mesh: &PolyMesh,
    picked: &Selection,
    vertices: &BTreeSet<u32>,
    to: impl Fn(u32, Point3) -> Point3,
) -> Result<Changed> {
    let mesh = mesh.moved(|v, p| if vertices.contains(&v) { to(v, p) } else { p })?;
    Ok(Changed::new(mesh, picked.clone()))
}

fn part(value: f64, field: &'static str) -> Result<f64> {
    if (0.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err(out_of_range(field))
    }
}

/// Smooths a shape: each vertex moves toward the middle of its neighbors.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Relax {
    /// How far toward that middle each step goes.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub strength: f64,
    /// The number of steps.
    #[schemars(range(min = 1, max = 100))]
    pub iterations: u32,
    /// Vertices on an open border stay.
    pub keep_border: bool,
}

impl Default for Relax {
    fn default() -> Self {
        Self {
            strength: 0.5,
            iterations: 1,
            keep_border: true,
        }
    }
}

impl Operation for Relax {
    const NAME: &'static str = "relax";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Part("strength"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let strength = part(self.strength, "strength")?;
        if !(1..=100).contains(&self.iterations) {
            return Err(out_of_range("iterations"));
        }
        let vertices = chosen(mesh, picked);
        let links = Links::of(mesh);
        // A vertex on a border follows the border only.
        let mut border: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for ([a, b], faces) in &links.edges {
            if faces.len() == 1 {
                border.entry(*a).or_default().push(*b);
                border.entry(*b).or_default().push(*a);
            }
        }
        let neighbors: Vec<(u32, Vec<u32>)> = vertices
            .iter()
            .filter_map(|v| match border.get(v) {
                Some(_) if self.keep_border => None,
                Some(along) => Some((*v, along.clone())),
                None => Some((*v, links.neighbors(mesh, *v))),
            })
            .filter(|(_, around)| !around.is_empty())
            .collect();
        let mut at: Vec<Point3> = mesh.vertices().iter().map(|(_, p)| *p).collect();
        for _ in 0..self.iterations {
            let moved: Vec<(u32, Point3)> = neighbors
                .iter()
                .filter_map(|(v, around)| {
                    let p = at.get(*v as usize)?;
                    let around: Vec<Point3> = around
                        .iter()
                        .filter_map(|n| at.get(*n as usize).copied())
                        .collect();
                    Some((*v, p + (middle(&around) - p) * strength))
                })
                .collect();
            for (v, p) in moved {
                if let Some(slot) = at.get_mut(v as usize) {
                    *slot = p;
                }
            }
        }
        place(mesh, picked, &vertices, |v, p| {
            at.get(v as usize).copied().unwrap_or(p)
        })
    }
}

/// The plane that flattened vertices end up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Plane {
    /// The one closest to the vertices.
    #[default]
    Fit,
    /// Across the X axis.
    X,
    /// Across the Y axis.
    Y,
    /// Across the Z axis.
    Z,
}

/// Moves vertices into one plane through their middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Flatten {
    /// The plane.
    pub plane: Plane,
}

/// The normal of the plane that lies closest to `points`.
fn fit(points: &[Point3], center: Point3) -> Vector3 {
    let spread = points.iter().fold(Matrix3::zeros(), |sum, p| {
        let way = p - center;
        sum + way * way.transpose()
    });
    let eigen = spread.symmetric_eigen();
    let least = (0..3)
        .min_by(|a, b| eigen.eigenvalues[*a].total_cmp(&eigen.eigenvalues[*b]))
        .unwrap_or(2);
    eigen.eigenvectors.column(least).into_owned()
}

impl Operation for Flatten {
    const NAME: &'static str = "flatten";
    const TAKES: Takes = Takes::Vertices;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let vertices = picked.vertex_indices(mesh);
        let found = points(mesh, &vertices);
        let center = middle(&found);
        let normal = match self.plane {
            Plane::X => Vector3::x(),
            Plane::Y => Vector3::y(),
            Plane::Z => Vector3::z(),
            Plane::Fit => {
                // Picked faces say which way the plane looks; loose points only where it lies.
                let faces = picked.face_indices(mesh);
                let sum: Vector3 = faces
                    .iter()
                    .filter_map(|f| mesh.faces().get(*f))
                    .filter_map(|(_, c)| newell(&mesh.corner_positions(c)))
                    .sum();
                sum.try_normalize(Tolerance::DEFAULT.linear)
                    .unwrap_or_else(|| fit(&found, center))
            }
        };
        place(mesh, picked, &vertices, |_, p| {
            p - normal * (p - center).dot(&normal)
        })
    }
}

/// Moves vertices toward a sphere around their middle with their average distance from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ToSphere {
    /// How far toward the sphere the vertices go.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub amount: f64,
}

impl Default for ToSphere {
    fn default() -> Self {
        Self { amount: 1.0 }
    }
}

impl Operation for ToSphere {
    const NAME: &'static str = "to_sphere";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Part("amount"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let amount = part(self.amount, "amount")?;
        let vertices = chosen(mesh, picked);
        let found = points(mesh, &vertices);
        let center = middle(&found);
        #[allow(clippy::cast_precision_loss, reason = "a count of vertices")]
        let count = found.len().max(1) as f64;
        let radius: f64 = found.iter().map(|p| (p - center).norm() / count).sum();
        let round = |p: &Point3| ((p - center).norm() - radius).abs() <= Tolerance::DEFAULT.linear;
        if found.iter().all(round) {
            return Err(Error::new(codes::ALREADY_ROUND));
        }
        place(mesh, picked, &vertices, |_, p| {
            match (p - center).try_normalize(Tolerance::DEFAULT.linear) {
                Some(way) => p + (center + way * radius - p) * amount,
                None => p,
            }
        })
    }
}

/// Moves vertices along their normals: a positive distance fattens, a negative one shrinks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ShrinkFatten {
    /// How far the vertices move.
    pub distance: Length,
}

impl Default for ShrinkFatten {
    fn default() -> Self {
        Self {
            distance: Length(0.1),
        }
    }
}

impl Operation for ShrinkFatten {
    const NAME: &'static str = "shrink_fatten";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Along("distance"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let distance = self.distance.0;
        let normals = vertex_normals(mesh);
        place(mesh, picked, &chosen(mesh, picked), |v, p| {
            p + normals.get(v as usize).copied().unwrap_or_default() * distance
        })
    }
}

/// Slides picked edges over the faces beside them, along the edges that lead away.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Slide {
    /// The part of the way to the next edge; the sign chooses the side.
    #[schemars(range(min = -1.0, max = 1.0))]
    pub factor: f64,
}

impl Default for Slide {
    fn default() -> Self {
        Self { factor: 0.25 }
    }
}

/// The picked edges, each turned so that lines and loops of them run one way.
fn directed(edges: &BTreeSet<[u32; 2]>) -> Option<Vec<[u32; 2]>> {
    let mut around: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for [a, b] in edges {
        around.entry(*a).or_default().push(*b);
        around.entry(*b).or_default().push(*a);
    }
    if around.values().any(|n| n.len() > 2) {
        return None;
    }
    let mut left = edges.clone();
    let mut out = Vec::new();
    // Lines from their ends first, then what remains: loops.
    let ends = around.iter().filter(|(_, n)| n.len() == 1);
    for start in ends.map(|(v, _)| *v).chain(around.keys().copied()) {
        let mut at = start;
        while let Some(next) = around
            .get(&at)
            .and_then(|n| n.iter().find(|to| left.contains(&key([at, **to]))))
        {
            left.remove(&key([at, *next]));
            out.push([at, *next]);
            at = *next;
        }
    }
    Some(out)
}

impl Operation for Slide {
    const NAME: &'static str = "slide";
    const TAKES: Takes = Takes::Edges;
    const DRAG: Option<Drag> = Some(Drag::Part("factor"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        if !(-1.0..=1.0).contains(&self.factor) {
            return Err(out_of_range("factor"));
        }
        let unavailable = || Error::new(codes::SLIDE_UNAVAILABLE);
        let edges = picked.edge_indices(mesh);
        let order = directed(&edges).ok_or_else(unavailable)?;
        let links = Links::of(mesh);
        // Per vertex: where it can go on the chosen side.
        let mut rails: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for [u, w] in order {
            for face in links.at_edge([u, w]) {
                let Some((_, corners)) = mesh.faces().get(*face) else {
                    continue;
                };
                let forward = sides(corners).any(|s| s == [u, w]);
                if forward != (self.factor >= 0.0) {
                    continue;
                }
                for [a, b] in sides(corners) {
                    for (v, to) in [(a, b), (b, a)] {
                        if (v == u || v == w) && !edges.contains(&key([v, to])) {
                            rails.entry(v).or_default().insert(to);
                        }
                    }
                }
            }
        }
        if rails.is_empty() {
            return Err(unavailable());
        }
        let vertices: BTreeSet<u32> = rails.keys().copied().collect();
        place(mesh, picked, &vertices, |v, p| {
            let to: Vec<Point3> = rails.get(&v).map(|to| points(mesh, to)).unwrap_or_default();
            p + (middle(&to) - p) * self.factor.abs()
        })
    }
}

/// Moves every vertex a little in a direction of its own; the same seed gives the same shape.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Randomize {
    /// The farthest a vertex moves along each axis.
    pub amount: Length,
    /// Another number gives another shape.
    pub seed: u32,
}

impl Default for Randomize {
    fn default() -> Self {
        Self {
            amount: Length(0.05),
            seed: 0,
        }
    }
}

/// A number from -1 to 1 that `value` alone decides (the `SplitMix64` mixer).
fn noise(value: u64) -> f64 {
    let mut x = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    #[allow(clippy::cast_precision_loss, reason = "53 bits")]
    let part = (x >> 11) as f64 / (1_u64 << 53) as f64;
    part * 2.0 - 1.0
}

impl Operation for Randomize {
    const NAME: &'static str = "randomize";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Width("amount"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let amount = self.amount.0;
        place(mesh, picked, &chosen(mesh, picked), |v, p| {
            let id = mesh.vertices().get(v as usize).map_or(0, |(id, _)| id.0);
            let base = id ^ (u64::from(self.seed) << 32);
            let way = Vector3::new(noise(base), noise(!base), noise(base.rotate_left(17)));
            p + way * amount
        })
    }
}

/// Where aligned vertices go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum AlignTo {
    /// The smallest of their coordinates.
    Min,
    /// Halfway between the smallest and the greatest.
    #[default]
    Middle,
    /// The greatest of their coordinates.
    Max,
}

/// Puts the picked vertices at one coordinate of an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Align {
    /// The axis.
    pub axis: Axis,
    /// Which coordinate of the vertices all of them take.
    pub align_to: AlignTo,
}

impl Operation for Align {
    const NAME: &'static str = "align";
    const TAKES: Takes = Takes::Vertices;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let vertices = picked.vertex_indices(mesh);
        let axis = self.axis.index();
        let found = points(mesh, &vertices);
        let low = found.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
        let high = found
            .iter()
            .map(|p| p[axis])
            .fold(f64::NEG_INFINITY, f64::max);
        let value = match self.align_to {
            AlignTo::Min => low,
            AlignTo::Middle => low / 2.0 + high / 2.0,
            AlignTo::Max => high,
        };
        place(mesh, picked, &vertices, |_, mut p| {
            p[axis] = value;
            p
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::loop_cut::InsertLoop;
    use super::super::subdivide::Subdivide;
    use super::super::testing::{assert_near, cube, edges, facing, refused, run, volume};
    use super::*;
    use crate::primitive::Primitive;

    fn all() -> Selection {
        Selection::default()
    }

    fn fine() -> PolyMesh {
        run(&Subdivide { levels: 2 }, &cube(), &all()).mesh
    }

    #[test]
    fn relaxing_shrinks_a_closed_shape_and_leaves_a_flat_border() {
        let smooth = run(&Relax::default(), &fine(), &all()).mesh;
        assert!(volume(&smooth) < 8.0 && volume(&smooth) > 4.0);
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let plane = plane.mesh(1, &Limits::DEFAULT).unwrap();
        let grid = run(&Subdivide { levels: 2 }, &plane, &all()).mesh;
        assert_eq!(run(&Relax::default(), &grid, &all()).mesh, grid);
        let loose = Relax {
            keep_border: false,
            ..Relax::default()
        };
        assert_ne!(run(&loose, &grid, &all()).mesh, grid);
        let wild = Relax {
            strength: 2.0,
            ..Relax::default()
        };
        assert_eq!(refused(&wild, &grid, &all()), "mb.model.setting_range");
    }

    #[test]
    fn spheres_planes_and_lines() {
        let ball = run(&ToSphere::default(), &fine(), &all()).mesh;
        let radius = ball.vertices()[0].1.coords.norm();
        for (_, p) in ball.vertices() {
            assert_near(p.coords.norm(), radius);
        }
        let code = refused(&ToSphere::default(), &cube(), &all());
        assert_eq!(code, "mb.model.already_round");
        let bumpy = run(&Randomize::default(), &fine(), &all()).mesh;
        assert_eq!(run(&Randomize::default(), &fine(), &all()).mesh, bumpy);
        let other = Randomize {
            seed: 1,
            ..Randomize::default()
        };
        assert_ne!(run(&other, &fine(), &all()).mesh, bumpy);
        let top = facing(&cube(), [0.0, 0.0, 1.0]);
        let side = Selection::of_faces([top]);
        let rough = run(&Randomize::default(), &cube(), &side).mesh;
        let flat = run(&Flatten::default(), &rough, &side).mesh;
        let (_, corners) = flat.faces().iter().find(|f| f.0 == top).unwrap();
        let p = flat.corner_positions(corners);
        let normal = newell(&p).unwrap();
        for q in &p {
            assert_near((q - p[0]).dot(&normal), 0.0);
        }
        let level = Align {
            axis: Axis::Z,
            align_to: AlignTo::Max,
        };
        for (_, p) in run(&level, &rough, &side).mesh.vertices() {
            assert!(
                p.z < 0.0
                    || (p.z - flat.vertices().iter().map(|v| v.1.z).fold(0.0, f64::max)).abs()
                        < 0.1
            );
        }
    }

    #[test]
    fn fattening_and_sliding() {
        let grown = run(&ShrinkFatten::default(), &cube(), &all()).mesh;
        let side = 2.0 + 0.2 / 3.0_f64.sqrt();
        assert_near(volume(&grown), side.powi(3));
        let cut = run(
            &InsertLoop::default(),
            &cube(),
            &Selection::of_edges([edges(&cube())[0]]),
        );
        for factor in [0.5, -0.5] {
            let slid = run(&Slide { factor }, &cut.mesh, &cut.picked).mesh;
            assert_near(volume(&slid), 8.0);
            // The four vertices of the loop went halfway to one side, all the same way.
            let moved: Vec<Vector3> = slid
                .vertices()
                .iter()
                .zip(cut.mesh.vertices())
                .filter(|(a, b)| a.1 != b.1)
                .map(|(a, b)| a.1 - b.1)
                .collect();
            assert_eq!(moved.len(), 4);
            for way in &moved {
                assert_near((way - moved[0]).norm(), 0.0);
                assert_near(way.norm(), 0.5);
            }
        }
        let star = Selection::of_edges(edges(&cube()));
        assert_eq!(
            refused(&Slide::default(), &cube(), &star),
            "mb.model.slide_unavailable"
        );
    }
}
