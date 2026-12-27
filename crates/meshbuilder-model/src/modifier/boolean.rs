//! Union, difference and intersection with another body.
//!
//! `arc-mesh` cuts the two bodies into triangles. Here each triangle finds the face it is a piece
//! of, the pieces of a face become polygons again, and vertices that only split a straight edge
//! go, so a box cut by a box has flat faces with their real corners.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result, Tolerance};
use arc_mesh::boolean::{BooleanOp, boolean};
use arc_mesh::{MeshBvh, TriMesh};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::Build;
use super::{Modify, ObjectRef, Other, Refers, check_corners, corner_count};
use crate::combine::{find, placed};
use crate::edit::{carry_uv, key};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};

/// The most corners of a face put together from pieces.
const MAX_RING: usize = 1024;

/// How two bodies are combined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Combination {
    /// The volume of both.
    Union,
    /// The volume of the object without that of the other one.
    #[default]
    Difference,
    /// The volume the two share.
    Intersection,
}

/// Joins, cuts or intersects the object with another one. Both have to be closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Boolean {
    /// What is left.
    pub operation: Combination,
    /// The other object.
    pub object: Option<ObjectRef>,
}

impl Modify for Boolean {
    fn check(&self) -> Result<()> {
        Ok(())
    }

    fn refers(&self) -> Refers {
        self.object
            .map_or(Refers::Nowhere, |object| Refers::Shape(object.0))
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
        let other = other.ok_or_else(|| Error::new(codes::MODIFIER_TARGET))?;
        combine(mesh, other, self.operation, operation, limits)
    }
}

/// One of the two bodies with the face of each of its triangles.
struct Body<'a> {
    mesh: &'a PolyMesh,
    triangles: TriMesh,
    faces: Vec<usize>,
}

impl<'a> Body<'a> {
    fn new(mesh: &'a PolyMesh, limits: &Limits) -> Result<Self> {
        let (mut triangles, mut faces) = (Vec::new(), Vec::new());
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            let parts = mesh.triangulate_face(corners);
            faces.resize(faces.len() + parts.len(), index);
            triangles.extend(parts);
        }
        let points = mesh.vertices().iter().map(|(_, p)| *p).collect();
        Ok(Self {
            mesh,
            triangles: TriMesh::new(points, triangles, limits)?,
            faces,
        })
    }

    fn corners(&self, face: usize) -> Option<&(ComponentId, Vec<u32>)> {
        self.mesh.faces().get(face)
    }
}

/// `mesh` combined with `other`. Faces that stay whole or are only cut keep the identifier they
/// have in `mesh`; those of `other` derive theirs from `operation` and take the material of its
/// object unless they have their own.
///
/// # Errors
/// `mb.model.boolean_open` when a mesh is not closed, `mb.model.boolean_failed` when the bodies
/// touch in a way that cannot be computed, `mb.model.mesh_empty` when nothing is left.
// shortcut: an edge that is cut loses its marks, carry them along when creased bodies are cut
// often.
pub fn combine(
    mesh: &PolyMesh,
    other: &Other,
    combination: Combination,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    check_corners(corner_count(mesh).saturating_add(corner_count(&other.mesh)))?;
    let second = placed(&other.mesh, &other.matrix, limits)?;
    let bodies = [Body::new(mesh, limits)?, Body::new(&second, limits)?];
    let [a, b] = &bodies;
    let how = match combination {
        Combination::Union => BooleanOp::Union,
        Combination::Difference => BooleanOp::Difference,
        Combination::Intersection => BooleanOp::Intersection,
    };
    let result = boolean(&a.triangles, &b.triangles, how, &Tolerance::DEFAULT, limits);
    let result = result.map_err(|error| {
        let code = match error.code() {
            "mesh.boolean.invalid_input" => codes::BOOLEAN_OPEN,
            _ => codes::BOOLEAN_FAILED,
        };
        Error::new(code).with_source(error)
    })?;
    if result.triangle_count() == 0 {
        return Err(Error::new(codes::MESH_EMPTY));
    }
    let reversed = combination == Combination::Difference;
    let mut polygons = Vec::new();
    for ((side, face), pieces) in pieces(&bodies, &result, reversed, limits)? {
        polygons.extend(joined(&result, &pieces).into_iter().map(|ring| Polygon {
            side,
            face,
            ring,
        }));
    }
    assemble(&bodies, other, &result, polygons, operation, limits)
}

/// A face of the result: a piece of the face `face` of the body `side`.
struct Polygon {
    side: usize,
    face: usize,
    ring: Vec<u32>,
}

/// Triangles by the body and the face they are pieces of.
type Pieces = BTreeMap<(usize, usize), Vec<[u32; 3]>>;

/// The pieces of each face of the bodies: the triangles of `result` that lie on it.
fn pieces(
    bodies: &[Body<'_>; 2],
    result: &TriMesh,
    reversed: bool,
    limits: &Limits,
) -> Result<Pieces> {
    let trees = [
        MeshBvh::build(&bodies[0].triangles, limits)?,
        MeshBvh::build(&bodies[1].triangles, limits)?,
    ];
    let point = |points: &[Point3], v: u32| points.get(v as usize).copied().unwrap_or_default();
    let normal = |mesh: &TriMesh, [a, b, c]: [u32; 3]| {
        let [a, b, c] = [a, b, c].map(|v| point(mesh.positions(), v));
        let across = (b - a).cross(&(c - a));
        (
            across.try_normalize(0.0),
            Point3::from((a.coords + b.coords + c.coords) / 3.0),
        )
    };
    let mut out = Pieces::new();
    for triangle in result.triangles() {
        let (own, center) = normal(result, *triangle);
        let mut best: Option<(bool, f64, (usize, usize))> = None;
        for (side, (body, tree)) in bodies.iter().zip(&trees).enumerate() {
            let found = tree.closest_point(&center)?;
            let near = body.triangles.triangles().get(found.triangle as usize);
            let (Some(near), Some(face)) = (near, body.faces.get(found.triangle as usize)) else {
                continue;
            };
            // The faces of the body that was taken away look the other way.
            let sign = if side == 1 && reversed { -1.0 } else { 1.0 };
            let turned = match (own, normal(&body.triangles, *near).0) {
                (Some(own), Some(near)) => own.dot(&near) * sign < 0.9,
                _ => false,
            };
            let this = (turned, found.distance, (side, *face));
            if best.is_none_or(|b| (this.0, this.1) < (b.0, b.1)) {
                best = Some(this);
            }
        }
        if let Some((_, _, face)) = best {
            out.entry(face).or_default().push(*triangle);
        }
    }
    Ok(out)
}

/// The polygons that `triangles`, the pieces of one flat face, make together: one for every
/// connected piece without a hole, two or a few more for one with holes.
fn joined(result: &TriMesh, triangles: &[[u32; 3]]) -> Vec<Vec<u32>> {
    let mut edges: BTreeMap<[u32; 2], Vec<u32>> = BTreeMap::new();
    for (n, triangle) in (0..).zip(triangles) {
        for side in sides(triangle) {
            edges.entry(key(side)).or_default().push(n);
        }
    }
    let shared: Vec<([u32; 2], [u32; 2])> = edges
        .iter()
        .filter_map(|(edge, on)| Some((*edge, on.as_slice().try_into().ok()?)))
        .collect();
    // Where the outline goes straight on through a vertex, the vertex will go: first the pieces
    // around such a one are joined, so that no two faces meet there.
    let mut ends: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for ([a, b], _) in edges.iter().filter(|(_, on)| on.len() == 1) {
        ends.entry(*a).or_default().push(*b);
        ends.entry(*b).or_default().push(*a);
    }
    let passed = |(v, ends): (u32, Vec<u32>)| match ends.as_slice() {
        [a, b] => is_straight(result, v, [*a, *b]).then_some(v),
        _ => None,
    };
    let passed: BTreeSet<u32> = ends.into_iter().filter_map(passed).collect();
    let mut first = true;
    let mut rings: Vec<Vec<u32>> = triangles.iter().map(|t| t.to_vec()).collect();
    let mut region: Vec<u32> = (0..).take(rings.len()).collect();
    // A region grows once in a round, so all grow alike and a hole ends up between two halves.
    loop {
        let mut grown = BTreeSet::new();
        for (edge, [a, b]) in &shared {
            let (a, b) = (find(&mut region, *a), find(&mut region, *b));
            let (low, high) = (a.min(b), a.max(b));
            let wait = if first {
                !edge.iter().any(|v| passed.contains(v))
            } else {
                grown.contains(&low) || grown.contains(&high)
            };
            if a == b || wait {
                continue;
            }
            let (Some(one), Some(two)) = (rings.get(a as usize), rings.get(b as usize)) else {
                continue;
            };
            let Some(ring) = united(one, two) else {
                continue;
            };
            if let Some(slot) = region.get_mut(high as usize) {
                *slot = low;
            }
            for (n, ring) in [(low, ring), (high, Vec::new())] {
                if let Some(slot) = rings.get_mut(n as usize) {
                    *slot = ring;
                }
            }
            grown.insert(low);
        }
        if grown.is_empty() && !first {
            break;
        }
        first = false;
    }
    rings.retain(|ring| !ring.is_empty());
    rings
}

/// The ring around two faces that share one run of edges and touch nowhere else.
fn united(first: &[u32], second: &[u32]) -> Option<Vec<u32>> {
    if first.len() + second.len() > MAX_RING {
        return None;
    }
    let common = first.iter().filter(|v| second.contains(v)).count();
    let (n, m) = (first.len(), second.len());
    let a = |i: usize| first.get(i % n).copied();
    let b = |i: usize| second.get(i % m).copied();
    // The start of the shared run in the first ring; the second one runs against it.
    let in_second = |i: usize| a(i).is_some_and(|v| second.contains(&v));
    let start = (0..n).find(|i| in_second(*i) && !in_second(i + n - 1))?;
    let end = (0..m).find(|j| b(*j) == a(start))?;
    let run = (1..common).all(|k| a(start + k) == b(end + m - k));
    if common < 2 || !run {
        return None;
    }
    // Everything of the first from the end of the run on, then of the second.
    let rest = (0..=n - common + 1).filter_map(|k| a(start + common - 1 + k));
    let other = (1..=m - common).filter_map(|k| b(end + k));
    let ring: Vec<u32> = rest.chain(other).collect();
    (ring.len() > 2).then_some(ring)
}

/// Whether `v` lies on the straight way between two other vertices.
fn is_straight(result: &TriMesh, v: u32, [a, b]: [u32; 2]) -> bool {
    let at = |v: u32| result.positions().get(v as usize).copied();
    let (Some(p), Some(a), Some(b)) = (at(v), at(a), at(b)) else {
        return false;
    };
    let (way, part) = (b - a, p - a);
    let along = way.norm();
    way.cross(&part).norm() <= 2.0 * Tolerance::DEFAULT.linear * along
        && (0.0..=along * along).contains(&way.dot(&part))
}

/// Takes the vertices in `made` that only split a straight edge out of every polygon.
fn straightened(result: &TriMesh, polygons: &mut [Polygon], made: &BTreeSet<u32>) {
    let mut neighbors: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, polygon) in polygons.iter().enumerate() {
        for [a, b] in sides(&polygon.ring) {
            neighbors.entry(a).or_default().insert(b);
            neighbors.entry(b).or_default().insert(a);
            around.entry(a).or_default().push(index);
        }
    }
    for v in made {
        let ends: Vec<u32> = neighbors.get(v).into_iter().flatten().copied().collect();
        let &[a, b] = ends.as_slice() else {
            continue;
        };
        let faces = around.get(v).map_or(&[][..], Vec::as_slice);
        let room = faces
            .iter()
            .all(|f| polygons.get(*f).is_some_and(|p| p.ring.len() > 3));
        let joined = neighbors.get(&a).is_some_and(|n| n.contains(&b));
        if !room || joined || !is_straight(result, *v, [a, b]) {
            continue;
        }
        for face in faces {
            if let Some(polygon) = polygons.get_mut(*face) {
                polygon.ring.retain(|corner| corner != v);
            }
        }
        for (end, new) in [(a, b), (b, a)] {
            if let Some(set) = neighbors.get_mut(&end) {
                set.remove(v);
                set.insert(new);
            }
        }
    }
}

/// The mesh of `polygons`, whose rings are vertices of `result`.
fn assemble(
    bodies: &[Body<'_>; 2],
    other: &Other,
    result: &TriMesh,
    mut polygons: Vec<Polygon>,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let [a, b] = bodies;
    let place = |p: &Point3| [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits());
    let known = |body: &Body<'_>| -> HashMap<[u64; 3], u32> {
        let points = body.mesh.vertices().iter().zip(0..);
        points.map(|((_, p), v)| (place(p), v)).collect()
    };
    let (of_a, of_b) = (known(a), known(b));
    let made: BTreeSet<u32> = (0..)
        .zip(result.positions())
        .filter(|(_, p)| !of_a.contains_key(&place(p)) && !of_b.contains_key(&place(p)))
        .map(|(v, _)| v)
        .collect();
    straightened(result, &mut polygons, &made);

    let mut around: HashMap<u32, Vec<ComponentId>> = HashMap::new();
    for polygon in &polygons {
        let face = bodies
            .get(polygon.side)
            .and_then(|b| b.corners(polygon.face));
        for v in &polygon.ring {
            if let (true, Some((id, _))) = (made.contains(v), face) {
                around.entry(*v).or_default().push(*id);
            }
        }
    }
    let mut build = Build::new(a.mesh, operation);
    // For each vertex of the result its index and, for one of the second body, its identifier.
    let mut vertices = Vec::with_capacity(result.vertex_count());
    let mut second: HashMap<ComponentId, u32> = HashMap::new();
    for (v, p) in (0..).zip(result.positions()) {
        let from_b = of_b.get(&place(p));
        let from_b = from_b.and_then(|v| b.mesh.vertices().get(*v as usize));
        let index = match (of_a.get(&place(p)), from_b) {
            (Some(own), _) => *own,
            (None, Some((id, _))) => build.vertex(Inputs::Ordered(&[*id]), 0, *p)?,
            // One that a straight edge lost has no face and goes with the unused ones.
            (None, None) => {
                let faces = around.get(&v).map_or(&[][..], Vec::as_slice);
                build.vertex(Inputs::Set(faces), 1, *p)?
            }
        };
        if let Some((id, _)) = from_b {
            second.insert(*id, index);
        }
        vertices.push((index, from_b.map(|(id, _)| *id)));
    }
    let mut used: HashMap<(usize, usize), u32> = HashMap::new();
    for Polygon { side, face, ring } in polygons {
        let Some(body) = bodies.get(side) else {
            continue;
        };
        let Some((id, corners)) = body.corners(face) else {
            continue;
        };
        let mut attributes = body.mesh.attributes().face(*id);
        let ring: Vec<_> = ring
            .iter()
            .filter_map(|v| vertices.get(*v as usize).copied())
            .collect();
        let mut uv = Vec::new();
        if !attributes.uv.is_empty() {
            let points: Vec<_> = ring
                .iter()
                .map(|(v, own)| {
                    let id = if side == 0 { Some(build.id(*v)) } else { *own };
                    (id.unwrap_or_else(|| build.id(*v)), build.position(*v))
                })
                .collect();
            let carried = carry_uv(body.mesh, corners, &attributes, &points);
            uv = carried.into_iter().map(|(_, uv)| uv).collect();
        }
        let ordinal = used.entry((side, face)).or_default();
        let new = match (side, *ordinal) {
            (0, 0) => *id,
            _ => build.derive(Inputs::Ordered(&[*id]), *ordinal + 2)?,
        };
        *ordinal += 1;
        if side == 1 {
            attributes.material = attributes.material.or(other.material);
        }
        let ring = ring.into_iter().map(|(v, _)| v).collect();
        build.add(new, ring, &attributes, uv);
    }
    for ([p, q], marks) in &b.mesh.attributes().edges {
        if let (Some(p), Some(q)) = (second.get(p), second.get(q)) {
            build.mark([*p, *q], *marks);
        }
    }
    build.finish(limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::f64::consts::PI;
    use std::sync::Arc;

    use arc_base::ObjectId;
    use arc_base::id::Identifier;
    use arc_base::math::Vector3;

    use super::super::testing::{refused, run_with};
    use super::*;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, volume};
    use crate::transform::{Matrix, Placement};

    fn at(mesh: PolyMesh, x: f64, y: f64, z: f64) -> Other {
        Other {
            mesh: Arc::new(mesh),
            matrix: Matrix::translation(Vector3::new(x, y, z)),
            material: Some(ObjectId::from_u128(7)),
        }
    }

    fn with(operation: Combination) -> Boolean {
        Boolean {
            operation,
            object: None,
        }
    }

    fn cylinder(radius: f64, height: f64, segments: u32) -> PolyMesh {
        let cylinder = Primitive::Cylinder {
            radius,
            height,
            segments,
        };
        cylinder.mesh(3, &LIMITS).unwrap()
    }

    fn sphere(radius: f64) -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius,
            segments: 16,
            rings: 8,
        };
        sphere.mesh(4, &LIMITS).unwrap()
    }

    #[test]
    fn boxes_combine_into_polygons_with_their_real_corners() {
        // Corner over corner: the overlap is a box of 1 m.
        let other = at(cube(), 1.0, 1.0, 1.0);
        for (operation, wanted, size) in [
            (Combination::Union, 15.0, (20, 12, 0)),
            (Combination::Difference, 7.0, (14, 9, 0)),
            (Combination::Intersection, 1.0, (8, 6, 0)),
        ] {
            let out = run_with(&with(operation), &cube(), Some(&other));
            assert_near(volume(&out), wanted);
            assert_eq!(counts(&out), size, "{operation:?}");
        }
        let out = run_with(&with(Combination::Difference), &cube(), Some(&other));
        // The faces of the box keep their identifiers, the cut has the other material.
        let kept = cube();
        let kept = kept.faces().iter().filter(|(id, _)| {
            let faces = out.faces().iter();
            faces.filter(|(other, _)| other == id).count() == 1
        });
        assert_eq!(kept.count(), 6);
        assert_eq!(out.attributes().faces.len(), 3);
    }

    #[test]
    fn bodies_that_share_a_plane_are_one_after_a_union() {
        let beside = at(cube(), 2.0, 0.0, 0.0);
        let out = run_with(&with(Combination::Union), &cube(), Some(&beside));
        assert_near(volume(&out), 16.0);
        assert_eq!(counts(&out).0, 12);
        // A smaller box on top, with one side flush.
        let small = Primitive::Box {
            width: 1.0,
            depth: 1.0,
            height: 1.0,
        };
        let on_top = at(small.mesh(9, &LIMITS).unwrap(), 0.5, 0.0, 1.5);
        let out = run_with(&with(Combination::Union), &cube(), Some(&on_top));
        assert_near(volume(&out), 9.0);
        // A groove through the whole box, open at both ends and on top.
        let bar = Primitive::Box {
            width: 1.0,
            depth: 2.0,
            height: 1.0,
        };
        let bar = at(bar.mesh(9, &LIMITS).unwrap(), 0.0, 0.0, 0.5);
        let out = run_with(&with(Combination::Difference), &cube(), Some(&bar));
        assert_near(volume(&out), 6.0);
        assert_eq!(counts(&out), (16, 10, 0));
    }

    #[test]
    fn a_drilled_box_has_a_hole_and_a_round_wall() {
        let drill = at(cylinder(0.5, 4.0, 32), 0.1, 0.2, 0.0);
        let out = run_with(&with(Combination::Difference), &cube(), Some(&drill));
        let hole = 16.0 * (PI / 16.0).sin() * 0.25 * 2.0;
        assert_near(volume(&out), 8.0 - hole);
        // The corners of the box and both circles, and nothing else.
        assert_eq!(counts(&out).0, 8 + 64);
        let walls = out
            .faces()
            .iter()
            .filter(|(id, _)| out.attributes().face(*id).material.is_some());
        assert_eq!(walls.count(), 32);
        // Two faces around the hole at each end.
        assert_eq!(out.faces().len(), 32 + 4 + 4);
    }

    #[test]
    fn round_bodies_in_any_place_stay_closed() {
        let whole = volume(&sphere(1.0));
        for (x, y, z) in [
            (0.7, 0.0, 0.0),
            (0.31, 0.47, 0.9),
            (0.0, 0.0, 1.0),
            (1.0, 1.0, 1.0),
            (0.5, 0.0, 0.0),
        ] {
            let ball = at(sphere(1.0), x, y, z);
            let part =
                |operation, mesh: PolyMesh| volume(&run_with(&with(operation), &mesh, Some(&ball)));
            for (mesh, size) in [
                (cube(), 8.0),
                (sphere(1.0), whole),
                (cylinder(1.0, 2.0, 32), volume(&cylinder(1.0, 2.0, 32))),
            ] {
                let both = part(Combination::Intersection, mesh.clone());
                let sum = part(Combination::Union, mesh.clone());
                let rest = part(Combination::Difference, mesh);
                assert!((sum - (size + whole - both)).abs() < 1e-6, "{x} {y} {z}");
                assert!((rest - (size - both)).abs() < 1e-6, "{x} {y} {z}");
            }
        }
    }

    #[test]
    fn a_placed_and_mirrored_body_cuts_where_it_is() {
        let place = Placement {
            translation: Point3::new(1.0, 0.0, 0.0),
            rotation: Vector3::new(0.0, 0.0, PI / 4.0),
            scale: Vector3::new(-0.5, 0.5, 2.0),
        };
        let other = Other {
            matrix: place.matrix(),
            ..at(cube(), 0.0, 0.0, 0.0)
        };
        let out = run_with(&with(Combination::Difference), &cube(), Some(&other));
        // Half of a square of 1 m that stands on its corner.
        assert_near(volume(&out), 7.0);
        assert_eq!(counts(&out).2, 0);
    }

    #[test]
    fn what_cannot_be_combined_is_refused() {
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let plane = at(plane.mesh(9, &LIMITS).unwrap(), 0.0, 0.0, 0.0);
        let code = |operation, other: &Other| {
            let result = combine(&cube(), other, operation, 1, &LIMITS);
            result.unwrap_err().code()
        };
        let cut = Combination::Difference;
        assert_eq!(code(cut, &plane), "mb.model.boolean_open");
        let around = at(sphere(5.0), 0.0, 0.0, 0.0);
        assert_eq!(code(cut, &around), "mb.model.mesh_empty");
        assert_eq!(refused(&with(cut), &cube()), "mb.model.modifier_target");
    }
}
