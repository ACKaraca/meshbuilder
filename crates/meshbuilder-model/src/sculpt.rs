//! Sculpting: a brush that is led over a mesh and moves the vertices under it.
//!
//! A [`Stroke`] takes one [`Sample`] after the other and touches only the vertices in reach. The
//! window shows its mesh while the pointer moves; the command `meshbuilder.mesh.sculpt` replays
//! the same samples, so both get the same numbers. Faces, identifiers and attributes stay.

use std::sync::Arc;

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::mesh::{PolyMesh, sides};
use crate::near::{Blocks, Bounds, Lists};
use crate::operation::{Falloff, Length};

/// The most samples of one stroke.
pub const MAX_SAMPLES: usize = 10_000;
/// The most vertices all samples of a stroke move together, which bounds the time of a replay.
const MAX_MOVES: usize = 200_000_000;
/// How often a sample of the smooth brush averages: one time hardly shows on a dense mesh.
const SMOOTH_PASSES: u32 = 3;
/// The smallest space between samples as a part of the radius.
pub const LEAST_SPACING: f64 = 0.02;

/// What a brush does with the vertices under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum BrushKind {
    /// Raises the surface along its average normal.
    #[default]
    Draw,
    /// Evens out bumps.
    Smooth,
    /// Drags the part under the start of the stroke along with the pointer.
    Grab,
    /// Moves each vertex along its own normal.
    Inflate,
    /// Pulls the surface to its average plane.
    Flatten,
    /// Pulls the surface together to the middle of the brush.
    Pinch,
    /// Cuts a narrow groove.
    Crease,
    /// Lays on flat layers that fill hollows first.
    Clay,
    /// Takes off what stands above the average plane.
    Scrape,
}

/// The settings of a brush.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Brush {
    /// What the brush does.
    pub brush: BrushKind,
    /// The radius in the coordinates of the object.
    pub radius: Length,
    /// How strong the brush is; grab always follows the pointer entirely.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub strength: f64,
    /// How the strength gets weaker toward the rim.
    pub falloff: Falloff,
    /// The way between two samples as a part of the radius. The strength of a sample follows it,
    /// so the height of a stroke does not depend on it.
    #[schemars(range(min = 0.02, max = 1.0))]
    pub spacing: f64,
    /// Lowers instead of raises; smooth and grab have no inverse.
    pub invert: bool,
    /// Works on both sides of the plane across the X axis through the origin of the object.
    pub symmetry_x: bool,
    /// Works on both sides of the plane across the Y axis through the origin of the object.
    pub symmetry_y: bool,
    /// Works on both sides of the plane across the Z axis through the origin of the object.
    pub symmetry_z: bool,
    /// Leaves alone what faces away from the viewer.
    pub front_faces: bool,
    /// How much every sample evens out the surface after it.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub auto_smooth: f64,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            brush: BrushKind::Draw,
            radius: Length(0.15),
            strength: 0.5,
            falloff: Falloff::Smooth,
            spacing: 0.2,
            invert: false,
            symmetry_x: false,
            symmetry_y: false,
            symmetry_z: false,
            front_faces: false,
            auto_smooth: 0.0,
        }
    }
}

fn invalid(setting: &'static str) -> Error {
    Error::new(codes::BRUSH_INVALID).with_arg("setting", setting)
}

impl Brush {
    /// Checks the ranges of the settings.
    ///
    /// # Errors
    /// `mb.model.brush_invalid` with the name of the setting.
    pub fn check(&self) -> Result<()> {
        let radius = self.radius.0;
        if !(radius.is_finite() && radius >= Tolerance::DEFAULT.linear) {
            return Err(invalid("radius"));
        }
        for (name, value, least) in [
            ("strength", self.strength, 0.0),
            ("spacing", self.spacing, LEAST_SPACING),
            ("auto_smooth", self.auto_smooth, 0.0),
        ] {
            if !(least..=1.0).contains(&value) {
                return Err(invalid(name));
            }
        }
        Ok(())
    }
}

const fn full() -> f64 {
    1.0
}

/// One touch of the brush.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sample {
    /// The point on the surface, in the coordinates of the object. Grab uses the one of the first
    /// sample only.
    pub at: [f64; 3],
    /// The direction from the point to the viewer, or the normal; the normal of the nearest
    /// vertex by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<[f64; 3]>,
    /// The pressure of a pen, 0 to 1, a factor of the strength.
    #[serde(default = "full")]
    #[schemars(range(min = 0.0, max = 1.0))]
    pub pressure: f64,
    /// The way of the pointer since the last sample; only grab uses it.
    #[serde(default)]
    pub way: [f64; 3],
}

impl Sample {
    /// A touch at `at` with full pressure.
    #[must_use]
    pub fn new(at: Point3) -> Self {
        Self {
            at: at.into(),
            view: None,
            pressure: 1.0,
            way: [0.0; 3],
        }
    }

    fn check(&self) -> Result<()> {
        let finite = |list: &[f64; 3]| list.iter().all(|c| c.is_finite());
        if !(finite(&self.at) && finite(&self.way) && self.view.as_ref().is_none_or(finite)) {
            return Err(invalid("samples"));
        }
        if !(0.0..=1.0).contains(&self.pressure) {
            return Err(invalid("pressure"));
        }
        Ok(())
    }

    fn mirrored(mut self, axis: usize) -> Self {
        for list in [Some(&mut self.at), self.view.as_mut(), Some(&mut self.way)] {
            if let Some(c) = list.and_then(|l| l.get_mut(axis)) {
                *c = -*c;
            }
        }
        self
    }
}

/// Where a ray meets the mesh of a stroke.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// The point.
    pub at: Point3,
    /// The unit normal of the triangle there.
    pub normal: Vector3,
}

/// A vertex in reach of a touch.
#[derive(Debug, Clone, Copy)]
struct Near {
    vertex: u32,
    /// Which of the mirrored touches.
    touch: usize,
    /// The falloff times the pressure.
    weight: f64,
}

/// What a touch finds under it: the average of the surface in reach.
#[derive(Debug, Clone, Copy)]
struct Patch {
    center: Point3,
    normal: Vector3,
    way: Vector3,
}

/// A mesh being sculpted.
#[derive(Debug, Clone)]
pub struct Stroke {
    base: Arc<PolyMesh>,
    brush: Brush,
    points: Vec<Point3>,
    /// The faces at each vertex.
    faces: Lists,
    /// The vertices each vertex is evened out with: its neighbors, or on the rim of an open mesh
    /// those on the rim, which so does not creep inward.
    neighbors: Lists,
    /// The vertices, for what is in reach.
    vertex_blocks: Blocks,
    /// The faces, for what is under the pointer; made by the first call of [`Stroke::hit`].
    face_blocks: Option<Blocks>,
    /// What the first sample of a grab took hold of.
    held: Option<Vec<Near>>,
    samples: usize,
    moves: usize,
}

/// The neighbors a vertex is evened out with.
fn neighbors(mesh: &PolyMesh) -> Lists {
    let count = mesh.vertices().len();
    let every = mesh.faces().iter().flat_map(|(_, corners)| sides(corners));
    let both = every.flat_map(|[a, b]| [[a, b], [b, a]]);
    let twice = Lists::new(count, both);
    let mut pairs = Vec::new();
    let mut list = Vec::new();
    for (v, _) in (0..).zip(mesh.vertices()) {
        list.clear();
        list.extend_from_slice(twice.of(v));
        list.sort_unstable();
        // An inner edge is a side of two faces, one on the rim of a single face.
        let runs = || list.chunk_by(|a, b| a == b);
        let rim = runs().any(|run| run.len() == 1);
        let kept = runs().filter(|run| !rim || run.len() == 1);
        pairs.extend(kept.filter_map(|run| Some([v, *run.first()?])));
    }
    Lists::new(count, pairs.into_iter())
}

fn point(points: &[Point3], v: u32) -> Point3 {
    points.get(v as usize).copied().unwrap_or_default()
}

/// The normal of the polygon `corners`, as long as twice its area.
fn area(points: &[Point3], corners: &[u32]) -> Vector3 {
    let Some(first) = corners.first() else {
        return Vector3::zeros();
    };
    let origin = point(points, *first);
    let ways = corners.windows(2).filter_map(|pair| {
        let [a, b] = pair else { return None };
        Some((point(points, *a) - origin).cross(&(point(points, *b) - origin)))
    });
    ways.sum()
}

impl Stroke {
    /// A stroke with `brush` over `base`, before its first sample.
    ///
    /// # Errors
    /// The errors of [`Brush::check`].
    pub fn new(base: Arc<PolyMesh>, brush: Brush) -> Result<Self> {
        brush.check()?;
        let points: Vec<Point3> = base.vertices().iter().map(|(_, p)| *p).collect();
        let faces = (0..).zip(base.faces());
        let corners = faces.flat_map(|(f, (_, corners))| corners.iter().map(move |v| [*v, f]));
        Ok(Self {
            brush,
            faces: Lists::new(points.len(), corners),
            neighbors: neighbors(&base),
            vertex_blocks: Blocks::new(&points, |v| Bounds::of([point(&points, v)])),
            face_blocks: None,
            held: None,
            samples: 0,
            moves: 0,
            base,
            points,
        })
    }

    /// Begins a new stroke on `base`. When `base` has the faces of the mesh so far, such as after
    /// the commit of a stroke or its undo, what was prepared for the last stroke is kept.
    ///
    /// # Errors
    /// The errors of [`Brush::check`].
    pub fn restart(&mut self, base: Arc<PolyMesh>, brush: Brush) -> Result<()> {
        let same = base.vertices().len() == self.points.len() && base.faces() == self.base.faces();
        if !same {
            *self = Self::new(base, brush)?;
            return Ok(());
        }
        brush.check()?;
        let mut moved = Vec::new();
        for ((v, p), (_, new)) in (0..).zip(&mut self.points).zip(base.vertices()) {
            if p != new {
                *p = *new;
                moved.push(v);
            }
        }
        self.refit(&moved);
        (self.base, self.brush) = (base, brush);
        (self.held, self.samples, self.moves) = (None, 0, 0);
        Ok(())
    }

    /// The settings of the brush.
    #[must_use]
    pub fn brush(&self) -> &Brush {
        &self.brush
    }

    /// The number of samples so far.
    #[must_use]
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// The unit normal of the surface as it is now at `vertex`; zero where the faces around it
    /// cancel out.
    fn normal(&self, vertex: u32) -> Vector3 {
        let faces = self.faces.of(vertex).iter();
        let corners = faces.filter_map(|f| self.base.faces().get(*f as usize));
        let sum: Vector3 = corners.map(|(_, c)| area(&self.points, c)).sum();
        sum.try_normalize(0.0).unwrap_or_default()
    }

    /// Adds one touch of the brush.
    ///
    /// # Errors
    /// `mb.model.brush_invalid` for a sample out of range and `mb.model.limit_exceeded` for a
    /// stroke that is too long; the mesh stays as it is then.
    pub fn add(&mut self, sample: &Sample) -> Result<()> {
        sample.check()?;
        if self.samples >= MAX_SAMPLES || self.moves >= MAX_MOVES {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "samples"));
        }
        let mut touches = vec![*sample];
        let Brush {
            symmetry_x,
            symmetry_y,
            symmetry_z,
            ..
        } = self.brush;
        for (axis, on) in [symmetry_x, symmetry_y, symmetry_z].into_iter().enumerate() {
            if on {
                touches.extend(touches.clone().into_iter().map(|t| t.mirrored(axis)));
            }
        }
        let (near, patches) = self.under(&touches);
        self.samples += 1;
        self.moves += near.len();
        let brush = self.brush;
        if brush.brush == BrushKind::Smooth {
            for _ in 0..SMOOTH_PASSES {
                self.even_out(&near, brush.strength);
            }
        } else {
            self.shift(&near, |stroke, near, normal| {
                let patch = patches.get(near.touch);
                patch.map_or_else(Vector3::zeros, |p| stroke.way(near, p, normal))
            });
        }
        if brush.auto_smooth > 0.0 {
            self.even_out(&near, brush.auto_smooth);
        }
        if brush.brush == BrushKind::Grab {
            self.held = Some(near);
        }
        Ok(())
    }

    /// The vertices in reach of the `touches`, in the order of their indices, and what lies under
    /// each touch.
    fn under(&mut self, touches: &[Sample]) -> (Vec<Near>, Vec<Patch>) {
        let still = |touch: &Sample| Patch {
            center: touch.at.into(),
            normal: Vector3::zeros(),
            way: touch.way.into(),
        };
        if let Some(held) = self.held.take() {
            return (held, touches.iter().map(still).collect());
        }
        let radius = self.brush.radius.0;
        let own = [BrushKind::Smooth, BrushKind::Grab, BrushKind::Inflate];
        let needs_patch = self.brush.front_faces || !own.contains(&self.brush.brush);
        let mut all = Vec::new();
        let mut patches = Vec::new();
        for (index, touch) in touches.iter().enumerate() {
            let center = Point3::from(touch.at);
            let start = all.len();
            let mut nearest = (f64::INFINITY, 0);
            for vertex in self.vertex_blocks.around(center, radius) {
                let distance = (point(&self.points, vertex) - center).norm();
                if distance < radius {
                    if distance < nearest.0 {
                        nearest = (distance, vertex);
                    }
                    let weight = self.brush.falloff.at(distance / radius) * touch.pressure;
                    all.push(Near {
                        vertex,
                        touch: index,
                        weight,
                    });
                }
            }
            if !needs_patch {
                patches.push(still(touch));
                continue;
            }
            let toward = touch.view.map(Vector3::from);
            let toward = toward.filter(|v| v.norm_squared() > 0.0);
            let toward = toward.unwrap_or_else(|| self.normal(nearest.1));
            // The back of a thin part is moved with its front, but it does not count for the
            // average, where it would cancel out the front.
            let mut patch = still(touch);
            let (mut sum, mut middle) = (0.0, Vector3::zeros());
            let mut kept = start;
            for at in start..all.len() {
                let Some(near) = all.get(at).copied() else {
                    break;
                };
                let normal = self.normal(near.vertex);
                let front = normal.dot(&toward) > 0.0;
                if front {
                    patch.normal += normal * near.weight;
                    middle += (point(&self.points, near.vertex) - center) * near.weight;
                    sum += near.weight;
                }
                if front || !self.brush.front_faces {
                    all.swap(kept, at);
                    kept += 1;
                }
            }
            all.truncate(kept);
            patch.normal = patch.normal.try_normalize(0.0).unwrap_or_default();
            if sum > 0.0 {
                patch.center = center + middle / sum;
            }
            patches.push(patch);
        }
        all.sort_unstable_by_key(|near| (near.vertex, near.touch));
        (all, patches)
    }

    /// The way of a vertex in the middle of the brush, before the falloff.
    fn way(&self, near: &Near, patch: &Patch, own_normal: impl Fn() -> Vector3) -> Vector3 {
        let Brush {
            brush,
            radius,
            strength,
            spacing,
            invert,
            ..
        } = self.brush;
        let sign = if invert { -1.0 } else { 1.0 };
        // Samples lie `spacing` radii apart, so the parts of a stroke add up to the same height
        // for every spacing.
        let step = strength * radius.0 * spacing;
        let up = patch.normal * sign;
        let from_center = point(&self.points, near.vertex) - patch.center;
        let above = from_center.dot(&up);
        let inward = |rate: f64| {
            let across = from_center - patch.normal * from_center.dot(&patch.normal);
            across * -(rate * strength * spacing).min(0.5)
        };
        match brush {
            BrushKind::Smooth => Vector3::zeros(),
            BrushKind::Grab => patch.way,
            BrushKind::Draw => up * (step * 0.5),
            BrushKind::Inflate => own_normal() * (sign * step * 0.5),
            BrushKind::Flatten if invert => up * (above * strength * spacing),
            BrushKind::Flatten => up * -(above * strength),
            BrushKind::Scrape => up * -(above.max(0.0) * strength),
            BrushKind::Clay => up * (step - above).clamp(0.0, step * 2.0),
            BrushKind::Pinch => inward(2.0 * sign),
            BrushKind::Crease => (inward(1.0) - up * (step * 0.5)) * near.weight,
        }
    }

    /// Pulls each vertex by `strength` toward the average of its neighbors.
    fn even_out(&mut self, near: &[Near], strength: f64) {
        self.shift(near, |stroke, near, _| {
            let list = stroke.neighbors.of(near.vertex);
            let own = point(&stroke.points, near.vertex);
            let sum: Vector3 = list.iter().map(|v| point(&stroke.points, *v) - own).sum();
            #[allow(clippy::cast_precision_loss, reason = "a count of neighbors")]
            let count = list.len().max(1) as f64;
            sum * (strength / count)
        });
    }

    /// Moves the vertices by the `ways` times their weights, all from the same state of the mesh.
    /// Where mirrored touches overlap, the ways are averaged by weight and not added, so the
    /// plane between them gets as much as the rest.
    fn shift(
        &mut self,
        near: &[Near],
        way: impl Fn(&Self, &Near, &dyn Fn() -> Vector3) -> Vector3,
    ) {
        let mut moved: Vec<(u32, Point3)> = Vec::with_capacity(near.len());
        for same in near.chunk_by(|a, b| a.vertex == b.vertex) {
            let Some(vertex) = same.first().map(|n| n.vertex) else {
                continue;
            };
            let normal = || self.normal(vertex);
            let (mut sum, mut most, mut ways) = (0.0, 0.0_f64, Vector3::zeros());
            for near in same {
                ways += way(self, near, &normal) * near.weight;
                sum += near.weight;
                most = most.max(near.weight);
            }
            if sum > 0.0 {
                moved.push((vertex, point(&self.points, vertex) + ways * (most / sum)));
            }
        }
        for (v, p) in &moved {
            if let Some(slot) = self.points.get_mut(*v as usize) {
                *slot = *p;
            }
        }
        let moved: Vec<u32> = moved.into_iter().map(|(v, _)| v).collect();
        self.refit(&moved);
    }

    /// Follows the move of the vertices `moved` in the search structures.
    fn refit(&mut self, moved: &[u32]) {
        let points = &self.points;
        self.vertex_blocks
            .refit(moved.iter().copied(), |v| Bounds::of([point(points, v)]));
        if let Some(blocks) = &mut self.face_blocks {
            let faces = moved.iter().flat_map(|v| self.faces.of(*v).iter().copied());
            blocks.refit(faces, |f| face_bounds(&self.base, points, f));
        }
    }

    /// The first place where the ray from `start` along `way` meets the mesh as it is now.
    pub fn hit(&mut self, start: Point3, way: Vector3) -> Option<Contact> {
        let way = way.try_normalize(0.0)?;
        let (base, points) = (&self.base, &self.points);
        let blocks = self.face_blocks.get_or_insert_with(|| {
            let faces = base.faces().iter();
            let middles = faces.map(|(_, corners)| {
                let corners: Vec<Point3> = corners.iter().map(|v| point(points, *v)).collect();
                crate::edit::middle(&corners)
            });
            Blocks::new(&middles.collect::<Vec<_>>(), |f| {
                face_bounds(base, points, f)
            })
        });
        let mut best: Option<(f64, Contact)> = None;
        for face in blocks.along(start, way) {
            if !face_bounds(base, points, face).on_ray(&start, &way) {
                continue;
            }
            let Some((_, corners)) = base.faces().get(face as usize) else {
                continue;
            };
            for triangle in base.triangulate_face(corners) {
                let [a, b, c] = triangle.map(|v| point(points, v));
                if let Some((distance, normal)) = meet(start, way, [a, b, c])
                    && best.is_none_or(|(least, _)| distance < least)
                {
                    let at = start + way * distance;
                    best = Some((distance, Contact { at, normal }));
                }
            }
        }
        best.map(|(_, contact)| contact)
    }

    /// The mesh as it is now.
    ///
    /// # Errors
    /// `mb.model.mesh_invalid` when a vertex left the range of numbers.
    pub fn mesh(&self) -> Result<PolyMesh> {
        self.base.moved(|v, _| point(&self.points, v))
    }

    /// The positions of the vertices as they are now, in the order of the mesh.
    #[must_use]
    pub fn finish(self) -> Vec<Point3> {
        self.points
    }
}

fn face_bounds(mesh: &PolyMesh, points: &[Point3], face: u32) -> Bounds {
    let corners = mesh.faces().get(face as usize).map(|(_, c)| c.as_slice());
    Bounds::of(corners.unwrap_or(&[]).iter().map(|v| point(points, *v)))
}

/// Where the ray from `start` along the unit vector `way` meets a triangle, seen from either
/// side: the distance and the unit normal.
fn meet(start: Point3, way: Vector3, [a, b, c]: [Point3; 3]) -> Option<(f64, Vector3)> {
    // The part of a side by which a ray may miss, so that none slips between two triangles.
    const SLACK: f64 = 1.0e-9;
    let (ab, ac, from) = (b - a, c - a, start - a);
    let normal = ab.cross(&ac);
    let slope = -way.dot(&normal);
    let turned = from.cross(&way);
    let (u, v) = (ac.dot(&turned) / slope, -ab.dot(&turned) / slope);
    let distance = from.dot(&normal) / slope;
    let inside = u >= -SLACK && v >= -SLACK && u + v <= 1.0 + SLACK && distance >= 0.0;
    let normal = normal.try_normalize(0.0)?;
    (inside && distance.is_finite()).then_some((distance, normal))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, volume};

    fn ball() -> Arc<PolyMesh> {
        let ball = Primitive::Sphere {
            radius: 1.0,
            segments: 48,
            rings: 24,
        };
        Arc::new(ball.mesh(1, &LIMITS).unwrap())
    }

    /// A flat grid of 4 m with 0.1 m cells, open at its rim, as `height` bends it.
    fn field(height: impl Fn(f64, f64) -> f64) -> Arc<PolyMesh> {
        let at = |i: u32| f64::from(i) * 0.1 - 2.0;
        let vertices = (0..41 * 41).map(|i| {
            let (x, y) = (at(i % 41), at(i / 41));
            (
                crate::ComponentId(i.into()),
                Point3::new(x, y, height(x, y)),
            )
        });
        let faces = (0..40 * 40).map(|i| {
            let v = i / 40 * 41 + i % 40;
            let id = crate::ComponentId(u64::from(i) + 10_000);
            (id, vec![v, v + 1, v + 42, v + 41])
        });
        let mesh = PolyMesh::new(vertices.collect(), faces.collect(), &LIMITS);
        Arc::new(mesh.unwrap())
    }

    fn brush(brush: BrushKind) -> Brush {
        Brush {
            brush,
            radius: Length(0.5),
            ..Brush::default()
        }
    }

    /// The mesh after `count` touches at `at`.
    fn touched(mesh: &Arc<PolyMesh>, brush: Brush, at: [f64; 3], count: usize) -> PolyMesh {
        let mut stroke = Stroke::new(mesh.clone(), brush).unwrap();
        for _ in 0..count {
            stroke.add(&Sample::new(at.into())).unwrap();
        }
        stroke.mesh().unwrap()
    }

    /// The height of the vertex at `x`, `y` of a field.
    fn height(mesh: &PolyMesh, x: f64, y: f64) -> f64 {
        let near = |p: &Point3| (p.x - x).abs() < 0.04 && (p.y - y).abs() < 0.04;
        mesh.vertices().iter().find(|(_, p)| near(p)).unwrap().1.z
    }

    /// The largest step between neighbors, less that of the shape without bumps.
    fn roughness(mesh: &PolyMesh) -> f64 {
        let z = |v: u32| mesh.vertices()[v as usize].1.z;
        let steps = mesh
            .edges()
            .all
            .into_iter()
            .map(|[a, b]| (z(a) - z(b)).abs());
        steps.fold(0.0, f64::max)
    }

    #[test]
    fn draw_and_inflate_add_volume_where_the_brush_is_and_nowhere_else() {
        let ball = ball();
        for kind in [BrushKind::Draw, BrushKind::Inflate, BrushKind::Clay] {
            let up = touched(&ball, brush(kind), [0.0, 0.0, 1.0], 3);
            let mut down = brush(kind);
            down.invert = true;
            let down = touched(&ball, down, [0.0, 0.0, 1.0], 3);
            let (plain, more, less) = (volume(&ball), volume(&up), volume(&down));
            assert!(more > plain + 1e-3 && less < plain - 1e-3, "{kind:?}");
            for ((_, a), (_, b)) in ball.vertices().iter().zip(up.vertices()) {
                assert!(a == b || (a - Point3::new(0.0, 0.0, 1.0)).norm() < 0.6);
            }
        }
        // Three samples of the full strength in the middle, along the normal.
        let field = field(|_, _| 0.0);
        let drawn = touched(&field, brush(BrushKind::Draw), [0.0; 3], 3);
        let wanted = 3.0 * 0.5 * 0.5 * 0.2 * 0.5;
        assert!((height(&drawn, 0.0, 0.0) - wanted).abs() < 5e-3);
        assert!(height(&drawn, 0.6, 0.0).abs() < 1e-12);
    }

    #[test]
    fn the_height_of_a_stroke_does_not_depend_on_the_spacing() {
        let field = field(|_, _| 0.0);
        let heights = [0.05, 0.1, 0.25].map(|spacing| {
            let settings = Brush {
                spacing,
                ..brush(BrushKind::Draw)
            };
            let mut stroke = Stroke::new(field.clone(), settings).unwrap();
            let step = 0.5 * spacing;
            let mut x = -1.0;
            while x < 1.0 {
                stroke.add(&Sample::new(Point3::new(x, 0.0, 0.0))).unwrap();
                x += step;
            }
            height(&stroke.mesh().unwrap(), 0.0, 0.0)
        });
        for height in heights {
            assert!((height / heights[0] - 1.0).abs() < 0.05, "{heights:?}");
        }
    }

    #[test]
    fn smooth_flatten_and_scrape_even_out_and_keep_the_rim_of_an_open_mesh() {
        let bumps = |x: f64, y: f64| 0.05 * ((x * 31.0).cos() + (y * 37.0).cos());
        let rough = field(bumps);
        let mut wide = brush(BrushKind::Smooth);
        wide.radius = Length(9.0);
        wide.falloff = Falloff::Constant;
        for kind in [BrushKind::Smooth, BrushKind::Flatten] {
            wide.brush = kind;
            let out = touched(&rough, wide, [0.0; 3], 4);
            assert!(roughness(&out) < roughness(&rough) * 0.6, "{kind:?}");
        }
        // Scrape halves what stands out and leaves the hollows; its inverse fills them.
        for (invert, sign) in [(false, 1.0), (true, -1.0)] {
            wide.brush = BrushKind::Scrape;
            wide.invert = invert;
            let out = touched(&rough, wide, [0.0; 3], 1);
            let middle = rough.vertices().iter().map(|(_, p)| p.z).sum::<f64>() / 1681.0;
            for ((_, a), (_, b)) in rough.vertices().iter().zip(out.vertices()) {
                let out_of = (a.z - middle) * sign;
                let wanted = if out_of > 0.0 {
                    a.z - sign * out_of / 2.0
                } else {
                    a.z
                };
                assert!((b.z - wanted).abs() < 2e-3, "{invert} {} {}", b.z, wanted);
            }
        }
        // On a flat field the rim stays in its plane and only the corners get round.
        let flat = field(|_, _| 0.0);
        wide.brush = BrushKind::Smooth;
        let out = touched(&flat, wide, [0.0; 3], 1);
        for ((_, a), (_, b)) in flat.vertices().iter().zip(out.vertices()) {
            let corner = a.x.abs() > 1.6 && a.y.abs() > 1.6;
            assert!(corner || (a - b).norm() < 1e-3, "{a} {b}");
        }
        let soft = Brush {
            auto_smooth: 1.0,
            ..brush(BrushKind::Draw)
        };
        let drawn = touched(&rough, soft, [0.0; 3], 5);
        let plain = touched(&rough, brush(BrushKind::Draw), [0.0; 3], 5);
        let step = |m: &PolyMesh| (height(m, 0.0, 0.0) - height(m, 0.1, 0.0)).abs();
        assert!(step(&drawn) < step(&plain) * 0.8);
    }

    #[test]
    fn pinch_and_crease_pull_together_and_a_crease_is_a_groove() {
        let flat = field(|_, _| 0.0);
        let near = |m: &PolyMesh| {
            let points = m.vertices().iter();
            points.filter(|(_, p)| p.x.hypot(p.y) < 0.21).count()
        };
        let pinched = touched(&flat, brush(BrushKind::Pinch), [0.0; 3], 6);
        assert!(near(&pinched) > near(&flat));
        assert!(pinched.vertices().iter().all(|(_, p)| p.z.abs() < 1e-12));
        let creased = touched(&flat, brush(BrushKind::Crease), [0.0; 3], 6);
        assert!(near(&creased) > near(&flat));
        assert!(height(&creased, 0.0, 0.0) < -0.1);
    }

    #[test]
    fn grab_carries_what_it_held_first_the_whole_way() {
        let flat = field(|_, _| 0.0);
        let mut stroke = Stroke::new(flat, brush(BrushKind::Grab)).unwrap();
        for _ in 0..10 {
            stroke
                .add(&Sample {
                    way: [0.0, 0.0, 0.2],
                    ..Sample::new(Point3::origin())
                })
                .unwrap();
        }
        let out = stroke.mesh().unwrap();
        assert!((height(&out, 0.0, 0.0) - 2.0).abs() < 1e-9);
        assert!((height(&out, 0.3, 0.0) - 2.0 * Falloff::Smooth.at(0.6)).abs() < 1e-9);
        assert!(height(&out, 0.6, 0.0).abs() < 1e-12);
    }

    #[test]
    fn symmetry_gives_a_symmetric_mesh_also_where_the_brushes_overlap() {
        let ball = ball();
        for kind in [
            BrushKind::Draw,
            BrushKind::Grab,
            BrushKind::Smooth,
            BrushKind::Crease,
        ] {
            let settings = Brush {
                symmetry_x: true,
                symmetry_y: true,
                ..brush(kind)
            };
            let mut stroke = Stroke::new(ball.clone(), settings).unwrap();
            for i in 0..5 {
                let sample = Sample {
                    way: [0.05, 0.02, 0.1],
                    ..Sample::new(Point3::new(0.1 + f64::from(i) * 0.05, 0.3, 0.95))
                };
                stroke.add(&sample).unwrap();
            }
            let points = stroke.finish();
            let moved = |p: &Point3| (p.coords.norm() - 1.0).abs() > 1e-6;
            assert!(points.iter().any(moved), "{kind:?}");
            for p in points.iter().filter(|p| moved(p)) {
                for mirrored in [[-p.x, p.y, p.z], [p.x, -p.y, p.z]] {
                    let other = Point3::from(mirrored);
                    let near = |q: &Point3| (q - other).norm() < 1e-9;
                    assert!(points.iter().any(near), "{kind:?} {p}");
                }
            }
        }
    }

    #[test]
    fn the_back_of_a_thin_part_stays_when_only_front_faces_are_wanted() {
        let plate = Primitive::Box {
            width: 2.0,
            depth: 2.0,
            height: 0.1,
        };
        let plate = plate.mesh(1, &LIMITS).unwrap();
        let fine = crate::tools::subdivide::Subdivide { levels: 4 };
        let fine =
            crate::tools::testing::run(&fine, &plate, &crate::operation::Selection::default());
        let fine = Arc::new(fine.mesh);
        let low = |m: &PolyMesh| {
            let points = m.vertices().iter().map(|(_, p)| p.z);
            points.fold(f64::INFINITY, f64::min)
        };
        let top = fine
            .vertices()
            .iter()
            .map(|(_, p)| p.z)
            .fold(f64::MIN, f64::max);
        let mut settings = brush(BrushKind::Draw);
        settings.invert = true;
        let through = touched(&fine, settings, [0.0, 0.0, top], 2);
        assert!(low(&through) < low(&fine) - 0.01);
        settings.front_faces = true;
        let front = touched(&fine, settings, [0.0, 0.0, top], 2);
        assert!((low(&front) - low(&fine)).abs() < 1e-12);
        assert_ne!(front, *fine);
    }

    #[test]
    fn a_ray_meets_the_mesh_as_it_is_now_and_a_new_stroke_goes_on_from_there() {
        let ball = ball();
        let settings = brush(BrushKind::Draw);
        let mut stroke = Stroke::new(ball.clone(), settings).unwrap();
        let eye = Point3::new(0.01, 0.02, 5.0);
        let down = -Vector3::z();
        let before = stroke.hit(eye, down).unwrap();
        assert!((before.at.z - 1.0).abs() < 5e-3 && before.normal.z > 0.99);
        // From every side, so also through edges and vertices, and past the mesh.
        for (_, p) in ball.vertices() {
            let hit = stroke.hit(p + p.coords * 3.0, -p.coords).unwrap();
            assert!((hit.at - p).norm() < 1e-6);
        }
        assert_eq!(stroke.hit(Point3::new(2.0, 0.0, 5.0), down), None);
        for _ in 0..10 {
            stroke
                .add(&Sample::new(Point3::new(0.0, 0.0, 1.0)))
                .unwrap();
        }
        let after = stroke.hit(eye, down).unwrap();
        assert!(after.at.z > before.at.z + 0.1);
        let shape = Arc::new(stroke.mesh().unwrap());
        stroke.restart(shape.clone(), settings).unwrap();
        assert_eq!((stroke.samples(), stroke.hit(eye, down)), (0, Some(after)));
        // Undo, and then another mesh.
        stroke.restart(ball, settings).unwrap();
        assert_eq!(stroke.hit(eye, down), Some(before));
        stroke.restart(field(|_, _| 0.0), settings).unwrap();
        assert!(stroke.hit(eye, down).unwrap().at.z.abs() < 1e-12);
    }

    #[test]
    fn settings_and_samples_out_of_range_are_refused() {
        let ball = ball();
        type Change = fn(&mut Brush);
        let changes: [Change; 6] = [
            |b| b.radius = Length(0.0),
            |b| b.radius = Length(f64::INFINITY),
            |b| b.strength = 1.5,
            |b| b.strength = f64::NAN,
            |b| b.spacing = 0.0,
            |b| b.auto_smooth = -0.1,
        ];
        for change in changes {
            let mut settings = Brush::default();
            change(&mut settings);
            let error = Stroke::new(ball.clone(), settings).unwrap_err();
            assert_eq!(error.code(), "mb.model.brush_invalid");
        }
        let mut stroke = Stroke::new(ball.clone(), Brush::default()).unwrap();
        let mut sample = Sample::new(Point3::new(0.0, f64::NAN, 0.0));
        assert!(stroke.add(&sample).is_err());
        sample = Sample::new(Point3::origin());
        sample.pressure = 2.0;
        assert!(stroke.add(&sample).is_err());
        assert_eq!(stroke.mesh().unwrap(), *ball);
    }
}
