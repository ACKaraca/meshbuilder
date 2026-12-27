//! Modifiers that repeat the mesh: the mirror image, a row and a ring.

use std::collections::HashMap;

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{Build, between, corner_uv};
use super::{Modify, ObjectRef, Other, Refers, check_corners, corner_count, within};
use crate::edit::key;
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Angle, Axis, Length};
use crate::scene::MAX_SIZE;
use crate::transform::Matrix;

/// Adds the mirror image about planes through the origin of the object, or of another one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Mirror {
    /// Mirrors along the X axis.
    pub x: bool,
    /// Mirrors along the Y axis.
    pub y: bool,
    /// Mirrors along the Z axis.
    pub z: bool,
    /// Whether what lies behind the plane is cut off first, so that both halves are always the
    /// same.
    pub cut: bool,
    /// How near the plane vertices join the two halves.
    pub merge_distance: Length,
    /// The object whose origin and axes give the planes; the object itself when none.
    pub object: Option<ObjectRef>,
}

impl Default for Mirror {
    fn default() -> Self {
        Self {
            x: true,
            y: false,
            z: false,
            cut: true,
            merge_distance: Length(0.001),
            object: None,
        }
    }
}

impl Modify for Mirror {
    fn check(&self) -> Result<()> {
        within("merge_distance", self.merge_distance.0, 0.0, MAX_SIZE)
    }

    fn refers(&self) -> Refers {
        self.object
            .map_or(Refers::Nowhere, |object| Refers::Place(object.0))
    }

    fn reference(&mut self) -> Option<&mut ObjectRef> {
        self.object.as_mut()
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        other: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let frame = other.map_or_else(Matrix::identity, |o| o.matrix);
        let origin = frame.point(&Point3::origin());
        let [x, y, z] = [Axis::X, Axis::Y, Axis::Z].map(|a| frame.vector(&a.unit()));
        let mut out = mesh.clone();
        let planes = [(self.x, x, y, z), (self.y, y, z, x), (self.z, z, x, y)];
        for (step, (wanted, way, u, v)) in (0_u128..).step_by(2).zip(planes) {
            if !wanted {
                continue;
            }
            let plane = Plane::new(origin, way, u, v)?;
            let near = self.merge_distance.0.max(Tolerance::DEFAULT.linear);
            if self.cut {
                out = cut(&out, &plane, near, operation + step, limits)?;
            }
            out = reflect(&out, &plane, near, operation + step + 1, limits)?;
        }
        Ok(out)
    }
}

/// A plane and the way across it.
struct Plane {
    origin: Point3,
    /// Unit normal, on the side of `way`.
    normal: Vector3,
    way: Vector3,
    /// The part of the unit of `way` along the normal.
    rise: f64,
}

impl Plane {
    /// The plane through `origin` along `u` and `v`.
    fn new(origin: Point3, way: Vector3, u: Vector3, v: Vector3) -> Result<Self> {
        let flat = || Error::new(codes::TRANSFORM_OUT_OF_RANGE);
        let normal = u.cross(&v).try_normalize(0.0).ok_or_else(flat)?;
        let rise = normal.dot(&way);
        let normal = if rise < 0.0 { -normal } else { normal };
        let rise = rise.abs();
        if !rise.is_normal() {
            return Err(flat());
        }
        Ok(Self {
            origin,
            normal,
            way,
            rise,
        })
    }

    fn distance(&self, p: &Point3) -> f64 {
        (p - self.origin).dot(&self.normal)
    }

    /// `p` moved along the way by `times` its distance to the plane, back to the plane for 1.
    fn back(&self, p: &Point3, times: f64) -> Point3 {
        p - self.way * (self.distance(p) / self.rise * times)
    }
}

/// `mesh` without what is behind `plane`; all of it when nothing is in front.
// shortcut: a face that crosses the plane several times stays one face with parts that touch
// along the plane, split it when that shows.
fn cut(
    mesh: &PolyMesh,
    plane: &Plane,
    near: f64,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let distances: Vec<f64> = mesh
        .vertices()
        .iter()
        .map(|(_, p)| plane.distance(p))
        .collect();
    let at = |v: u32| distances.get(v as usize).copied().unwrap_or_default();
    if !(distances.iter().any(|d| *d > near) && distances.iter().any(|d| *d < -near)) {
        return Ok(mesh.clone());
    }
    let mut build = Build::new(mesh, operation);
    let mut on: HashMap<[u32; 2], u32> = HashMap::new();
    for (id, corners) in mesh.faces() {
        let attributes = mesh.attributes().face(*id);
        let uv = corner_uv(&attributes);
        let mut ring = Vec::with_capacity(corners.len() + 1);
        let mut ring_uv = Vec::new();
        let next = |i: usize| uv.get((i + 1) % corners.len()).copied();
        for (i, [a, b]) in sides(corners).enumerate() {
            let (da, db) = (at(a), at(b));
            if da >= -near {
                ring.push(a);
                ring_uv.extend(uv.get(i));
            }
            if (da > near && db < -near) || (da < -near && db > near) {
                let edge = key([a, b]);
                let [low, high] = edge;
                let new = match on.get(&edge) {
                    Some(new) => *new,
                    None => {
                        let (p, q) = (build.position(low), build.position(high));
                        let t = at(low) / (at(low) - at(high));
                        let ends = [build.id(low), build.id(high)];
                        let new = build.vertex(Inputs::Set(&ends), 0, p + (q - p) * t)?;
                        let marks = mesh.attributes().edge(ends);
                        build.mark([low, new], marks);
                        build.mark([new, high], marks);
                        on.insert(edge, new);
                        new
                    }
                };
                ring.push(new);
                if let (Some(a), Some(b)) = (uv.get(i), next(i)) {
                    ring_uv.push(between(*a, b, da / (da - db)));
                }
            }
        }
        if ring.len() > 2 {
            build.add(*id, ring, &attributes, ring_uv);
        }
    }
    build.finish(limits)
}

/// `mesh` with its image behind `plane`. Vertices within `near` of the plane move onto it and
/// belong to both; faces that lie on it go, so that a body that touches it stays one body.
fn reflect(
    mesh: &PolyMesh,
    plane: &Plane,
    near: f64,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    check_corners(corner_count(mesh).saturating_mul(2))?;
    let mut build = Build::new(mesh, operation);
    let mut image = Vec::with_capacity(mesh.vertices().len());
    let mut images: HashMap<ComponentId, u32> = HashMap::new();
    for (v, (id, p)) in (0..).zip(mesh.vertices()) {
        let copy = if plane.distance(p).abs() <= near {
            build.set_position(v, plane.back(p, 1.0));
            v
        } else {
            build.vertex(Inputs::Ordered(&[*id]), 0, plane.back(p, 2.0))?
        };
        image.push(copy);
        images.insert(*id, copy);
    }
    let copy = |v: u32| image.get(v as usize).copied().unwrap_or(v);
    for (id, corners) in mesh.faces() {
        if corners.iter().all(|v| copy(*v) == *v) {
            continue;
        }
        let attributes = mesh.attributes().face(*id);
        let mut uv = corner_uv(&attributes);
        build.add(*id, corners.clone(), &attributes, uv.clone());
        uv.reverse();
        let ring = corners.iter().rev().map(|v| copy(*v)).collect();
        let id = build.derive(Inputs::Ordered(&[*id]), 1)?;
        build.add(id, ring, &attributes, uv);
    }
    for ([a, b], marks) in &mesh.attributes().edges {
        if let (Some(a), Some(b)) = (images.get(a), images.get(b)) {
            build.mark([*a, *b], *marks);
        }
    }
    build.finish(limits)
}

/// Repeats the mesh in a row.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Array {
    /// The number of pieces with the original.
    #[schemars(range(min = 1, max = 10000))]
    pub count: u32,
    /// The way from one to the next as parts of the size of the mesh along X, Y and Z.
    pub relative: [f64; 3],
    /// A way that is added to it.
    pub offset: [Length; 3],
    /// Whether vertices where two pieces touch become one.
    pub merge: bool,
    /// How close such vertices are.
    pub merge_distance: Length,
}

impl Default for Array {
    fn default() -> Self {
        Self {
            count: 3,
            relative: [1.0, 0.0, 0.0],
            offset: [Length(0.0); 3],
            merge: false,
            merge_distance: Length(0.001),
        }
    }
}

impl Modify for Array {
    fn check(&self) -> Result<()> {
        within("count", self.count.into(), 1.0, 10_000.0)?;
        within("merge_distance", self.merge_distance.0, 0.0, MAX_SIZE)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let (low, high) = bounds(mesh);
        let own = Vector3::from(self.offset.map(|l| l.0));
        let step = (high - low).component_mul(&Vector3::from(self.relative)) + own;
        if step.norm() < Tolerance::DEFAULT.linear {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let place = |n: u32| Matrix::translation(step * f64::from(n));
        let weld = self.merge.then_some(self.merge_distance.0);
        repeat(mesh, self.count, place, weld, operation, limits)
    }
}

/// Repeats the mesh around an axis of the object.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RadialArray {
    /// The number of pieces with the original.
    #[schemars(range(min = 1, max = 10000))]
    pub count: u32,
    /// The angle all pieces share; a full turn spaces them evenly.
    pub angle: Angle,
    /// The axis they stand around.
    pub axis: Axis,
    /// How far the pieces move away from the axis first.
    pub radius: Length,
    /// Whether vertices where two pieces touch become one.
    pub merge: bool,
    /// How close such vertices are.
    pub merge_distance: Length,
}

impl Default for RadialArray {
    fn default() -> Self {
        Self {
            count: 6,
            angle: Angle(std::f64::consts::TAU),
            axis: Axis::Z,
            radius: Length(1.5),
            merge: false,
            merge_distance: Length(0.001),
        }
    }
}

impl Modify for RadialArray {
    fn check(&self) -> Result<()> {
        let turn = std::f64::consts::TAU;
        within("count", self.count.into(), 1.0, 10_000.0)?;
        within("angle", self.angle.0, -turn, turn)?;
        within("radius", self.radius.0, -MAX_SIZE, MAX_SIZE)?;
        within("merge_distance", self.merge_distance.0, 0.0, MAX_SIZE)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let out = outward(self.axis) * self.radius.0;
        let mesh = mesh.moved(|_, p| p + out)?;
        let step = self.angle.0 / f64::from(spaces(self.angle.0, self.count));
        let place = |n: u32| {
            let angle = step * f64::from(n);
            Matrix::rotation(Point3::origin(), self.axis.unit(), angle)
        };
        let weld = self.merge.then_some(self.merge_distance.0);
        repeat(&mesh, self.count, place, weld, operation, limits)
    }
}

/// Whether `angle` leads back to the start.
pub(super) fn is_full(angle: f64) -> bool {
    (angle.abs() - std::f64::consts::TAU).abs() < 1.0e-9
}

/// The spaces between `count` pieces in `angle`.
fn spaces(angle: f64, count: u32) -> u32 {
    let open = u32::from(!is_full(angle));
    count.saturating_sub(open).max(1)
}

/// The direction away from `axis` in which a radius moves the mesh; for X and Y it lies in the
/// ground plane.
pub(super) fn outward(axis: Axis) -> Vector3 {
    match axis {
        Axis::X => Vector3::y(),
        Axis::Y | Axis::Z => Vector3::x(),
    }
}

/// The smallest and the largest coordinates of the vertices.
pub(super) fn bounds(mesh: &PolyMesh) -> (Point3, Point3) {
    let mut points = mesh.vertices().iter().map(|(_, p)| *p);
    let first = points.next().unwrap_or_default();
    points.fold((first, first), |(low, high), p| (low.inf(&p), high.sup(&p)))
}

/// `mesh` and its images at `place(1)` to `place(count - 1)`; vertices of different pieces within
/// `weld` of each other become one.
fn repeat(
    mesh: &PolyMesh,
    count: u32,
    place: impl Fn(u32) -> Matrix,
    weld: Option<f64>,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    check_corners(corner_count(mesh).saturating_mul(count.into()))?;
    let size = u32::try_from(mesh.vertices().len()).unwrap_or(u32::MAX);
    check_corners(u64::from(size) * u64::from(count))?;
    let mut build = Build::new(mesh, operation);
    build.keep_all();
    let index: HashMap<ComponentId, u32> =
        mesh.vertices().iter().map(|(id, _)| *id).zip(0..).collect();
    for n in 1..count {
        let matrix = place(n);
        for (id, p) in mesh.vertices() {
            build.vertex(Inputs::Ordered(&[*id]), n, matrix.point(p))?;
        }
        let first = n * size;
        for (id, corners) in mesh.faces() {
            let attributes = mesh.attributes().face(*id);
            let id = build.derive(Inputs::Ordered(&[*id]), n)?;
            let ring = corners.iter().map(|v| first + v).collect();
            build.add(id, ring, &attributes, corner_uv(&attributes));
        }
        for ([a, b], marks) in &mesh.attributes().edges {
            if let (Some(a), Some(b)) = (index.get(a), index.get(b)) {
                build.mark([first + a, first + b], *marks);
            }
        }
    }
    if let Some(distance) = weld {
        let size = size.max(1);
        build.weld(distance, |a, b| a / size != b / size)?;
    }
    build.finish(limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::f64::consts::PI;
    use std::sync::Arc;

    use super::super::testing::{refused, run, run_with};
    use super::*;
    use crate::attributes::{EdgeAttributes, FaceAttributes};
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, edges, facing, volume};

    fn along_x(x: f64) -> PolyMesh {
        cube().moved(|_, p| p + Vector3::new(x, 0.0, 0.0)).unwrap()
    }

    #[test]
    fn a_mirrored_box_is_one_closed_body() {
        // Cut at the plane: the two halves are the box again.
        let out = run(&Mirror::default(), &cube());
        assert_eq!(counts(&out), (12, 10, 0));
        assert_near(volume(&out), 8.0);
        // Beside the plane: two bodies. On it: one, without the faces between.
        assert_near(volume(&run(&Mirror::default(), &along_x(3.0))), 16.0);
        let touching = run(&Mirror::default(), &along_x(1.0));
        assert_eq!(counts(&touching), (12, 10, 0));
        assert_near(volume(&touching), 16.0);
        // Half over the plane: the part behind it goes.
        assert_near(volume(&run(&Mirror::default(), &along_x(0.5))), 12.0);
        let all = Mirror {
            y: true,
            z: true,
            ..Mirror::default()
        };
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 15,
            rings: 7,
        };
        let sphere = sphere.mesh(1, &LIMITS).unwrap();
        let out = run(&all, &sphere);
        let volume = volume(&out);
        assert!((3.0..4.2).contains(&volume), "{volume}");
        for (_, p) in out.vertices() {
            let image = Point3::new(-p.x, -p.y, -p.z);
            assert!(
                out.vertices()
                    .iter()
                    .any(|(_, q)| (q - image).norm() < 1e-9)
            );
        }
    }

    #[test]
    fn the_image_has_the_attributes_and_another_object_gives_the_plane() {
        let mesh = along_x(3.0);
        let mut attributes = crate::attributes::Attributes::default();
        let side = facing(&mesh, [1.0, 0.0, 0.0]);
        let corners = &mesh.faces().iter().find(|(id, _)| *id == side).unwrap().1;
        let places = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let ids = corners.iter().map(|v| mesh.vertices()[*v as usize].0);
        let face = FaceAttributes {
            uv: ids.zip(places).collect(),
            ..FaceAttributes::default()
        };
        attributes.set_face(side, face);
        let seam = EdgeAttributes {
            seam: true,
            ..EdgeAttributes::default()
        };
        attributes.set_edge(edges(&mesh)[0], seam);
        let mesh = mesh.with_attributes(attributes);
        let other = Other {
            mesh: Arc::new(PolyMesh::default()),
            matrix: Matrix::translation(Vector3::new(5.0, 0.0, 0.0)),
            material: None,
        };
        let out = run_with(&Mirror::default(), &mesh, Some(&other));
        let (low, high) = bounds(&out);
        assert_near(low.x, 2.0);
        assert_near(high.x, 8.0);
        assert_eq!(out.attributes().edges.len(), 2);
        assert_eq!(out.attributes().faces.len(), 2);
        let image = out.attributes().face(facing(&out, [-1.0, 0.0, 0.0]));
        assert!(image.uv.is_empty() || image.uv.len() == 4);
    }

    #[test]
    fn a_row_touches_and_joins() {
        let row = Array {
            count: 4,
            ..Array::default()
        };
        let apart = run(&row, &cube());
        assert_eq!(counts(&apart), (32, 24, 0));
        assert_near(bounds(&apart).1.x, 7.0);
        let joined = run(&Array { merge: true, ..row }, &cube());
        assert_eq!(counts(&joined), (20, 18, 0));
        assert_near(volume(&joined), 32.0);
        let still = Array {
            relative: [0.0; 3],
            ..row
        };
        assert_eq!(refused(&still, &cube()), "mb.model.distance_invalid");
        let many = Array {
            count: 10_000,
            ..row
        };
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 64,
            rings: 32,
        };
        let sphere = sphere.mesh(1, &LIMITS).unwrap();
        assert_eq!(refused(&many, &sphere), "mb.model.limit_exceeded");
    }

    #[test]
    fn a_ring_is_even_and_an_arc_reaches_its_end() {
        let ring = RadialArray {
            count: 4,
            radius: Length(5.0),
            ..RadialArray::default()
        };
        let out = run(&ring, &cube());
        assert_near(volume(&out), 32.0);
        let (low, high) = bounds(&out);
        assert_near(high.x, 6.0);
        assert_near(low.y, -6.0);
        let half = RadialArray {
            angle: Angle(PI),
            count: 2,
            ..ring
        };
        let (low, high) = bounds(&run(&half, &cube()));
        assert_near(low.x, -6.0);
        assert_near(high.y, 1.0);
        // Quarter wedges that touch make one closed body around the axis.
        let wedge = Primitive::Box {
            width: 1.0,
            depth: 1.0,
            height: 1.0,
        };
        let wedge = wedge.mesh(1, &LIMITS).unwrap();
        let wedge = wedge.moved(|_, p| p + Vector3::new(0.5, 0.5, 0.0)).unwrap();
        let joined = RadialArray {
            radius: Length(0.0),
            merge: true,
            ..ring
        };
        let out = run(&joined, &wedge);
        assert_eq!(counts(&out), (18, 16, 0));
        assert_near(volume(&out), 4.0);
    }
}
