//! Operations that delete, split and merge components. Like those of [`crate::ops`] each takes
//! a mesh and returns a new one, and what it leaves in place keeps its identifiers. A split
//! puts its new vertices into the neighboring faces as well, so no gap opens beside it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result};

use crate::error::codes;
use crate::identity::{ComponentId, IdSpace, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::ops::select;

type Vertices = Vec<(ComponentId, Point3)>;
type Faces = Vec<(ComponentId, Vec<u32>)>;

/// An edge as a key: the lower index first.
fn key([a, b]: [u32; 2]) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

/// The indices of `ids` in the vertices of `mesh`.
fn vertex_indices(mesh: &PolyMesh, ids: &[ComponentId]) -> Result<Vec<u32>> {
    let index: HashMap<ComponentId, u32> =
        mesh.vertices().iter().map(|(id, _)| *id).zip(0..).collect();
    ids.iter()
        .map(|id| {
            index.get(id).copied().ok_or_else(|| {
                Error::new(codes::VERTEX_NOT_FOUND).with_arg("vertex", id.to_string())
            })
        })
        .collect()
}

/// The keys of `edges`, each given by its two vertices.
fn edge_keys(mesh: &PolyMesh, edges: &[[ComponentId; 2]]) -> Result<HashSet<[u32; 2]>> {
    let known: HashSet<[u32; 2]> = mesh.edges().all.into_iter().collect();
    edges
        .chunks(1)
        .zip(vertex_indices(mesh, edges.as_flattened())?.chunks_exact(2))
        .map(|(edge, ends)| match *ends {
            [a, b] if known.contains(&key([a, b])) => Ok(key([a, b])),
            _ => {
                let names: Vec<String> = edge.iter().flatten().map(ToString::to_string).collect();
                Err(Error::new(codes::EDGE_NOT_FOUND).with_arg("edge", names.join(" ")))
            }
        })
        .collect()
}

/// The mesh of `vertices` and `faces` without the vertices that lost their last face since
/// `before`.
fn without_loose(
    before: &PolyMesh,
    vertices: Vertices,
    faces: Faces,
    limits: &Limits,
) -> Result<PolyMesh> {
    if faces.is_empty() {
        return Err(Error::new(codes::MESH_EMPTY));
    }
    let used = |faces: &[(ComponentId, Vec<u32>)]| -> HashSet<u32> {
        faces.iter().flat_map(|(_, c)| c).copied().collect()
    };
    let (had, has) = (used(before.faces()), used(&faces));
    let mut after: HashMap<u32, u32> = HashMap::new();
    let mut kept = Vec::with_capacity(vertices.len());
    for (index, vertex) in (0..).zip(vertices) {
        if has.contains(&index) || !had.contains(&index) {
            after.insert(index, u32::try_from(kept.len()).unwrap_or(u32::MAX));
            kept.push(vertex);
        }
    }
    let faces = faces
        .into_iter()
        .map(|(id, corners)| {
            let corners = corners.iter().filter_map(|v| after.get(v).copied());
            (id, corners.collect())
        })
        .collect();
    PolyMesh::new(kept, faces, limits)
}

/// Deletes `faces`, the faces at `edges` and those at `vertices`, and the vertices no face uses
/// any more.
///
/// # Errors
/// `mb.model.vertex_not_found`, `mb.model.edge_not_found`, `mb.model.face_not_found`, and
/// `mb.model.mesh_empty` when no face would stay.
pub fn delete_components(
    mesh: &PolyMesh,
    vertices: &[ComponentId],
    edges: &[[ComponentId; 2]],
    faces: &[ComponentId],
    limits: &Limits,
) -> Result<PolyMesh> {
    let vertices: HashSet<u32> = vertex_indices(mesh, vertices)?.into_iter().collect();
    let edges = edge_keys(mesh, edges)?;
    let faces = if faces.is_empty() {
        BTreeSet::new()
    } else {
        select(mesh, faces)?
    };
    let kept = (0..)
        .zip(mesh.faces())
        .filter(|(index, (_, corners))| {
            !faces.contains(index)
                && !corners.iter().any(|v| vertices.contains(v))
                && !sides(corners).any(|side| edges.contains(&key(side)))
        })
        .map(|(_, face)| face.clone())
        .collect();
    without_loose(mesh, mesh.vertices().to_vec(), kept, limits)
}

/// Merges `vertices` into one in their middle, which keeps the identifier of the first one in
/// the mesh. Faces left with fewer than three corners disappear.
///
/// # Errors
/// `mb.model.vertex_not_found`, `mb.model.merge_too_few` for fewer than two vertices,
/// `mb.model.face_degenerate` for a face that would touch itself, and `mb.model.mesh_empty`
/// when no face would stay.
pub fn merge_vertices(
    mesh: &PolyMesh,
    vertices: &[ComponentId],
    limits: &Limits,
) -> Result<PolyMesh> {
    let merged: BTreeSet<u32> = vertex_indices(mesh, vertices)?.into_iter().collect();
    let Some(target) = merged.first().copied().filter(|_| merged.len() > 1) else {
        return Err(Error::new(codes::MERGE_TOO_FEW));
    };
    let mut moved = mesh.vertices().to_vec();
    let corners: Vec<u32> = merged.iter().copied().collect();
    if let Some(vertex) = moved.get_mut(target as usize) {
        vertex.1 = middle(&mesh.corner_positions(&corners));
    }
    let mut faces = Vec::with_capacity(mesh.faces().len());
    for (id, corners) in mesh.faces() {
        let mut ring: Vec<u32> = corners
            .iter()
            .map(|v| if merged.contains(v) { target } else { *v })
            .collect();
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            continue;
        }
        if ring.iter().filter(|v| **v == target).count() > 1 {
            return Err(Error::new(codes::FACE_DEGENERATE).with_arg("face", id.to_string()));
        }
        faces.push((*id, ring));
    }
    without_loose(mesh, moved, faces, limits)
}

/// The average of `points`.
fn middle(points: &[Point3]) -> Point3 {
    #[allow(clippy::cast_precision_loss, reason = "a count of corners")]
    let count = points.len().max(1) as f64;
    // Every point is divided first: the sum of large ones could leave the range of numbers.
    Point3::from(points.iter().map(|p| p.coords / count).sum::<Vector3>())
}

/// New vertices on edges.
struct Cuts<'a> {
    mesh: &'a PolyMesh,
    operation: u128,
    ids: IdSpace,
    vertices: Vertices,
    on: BTreeMap<[u32; 2], u32>,
}

impl<'a> Cuts<'a> {
    fn new(mesh: &'a PolyMesh, operation: u128) -> Self {
        Self {
            mesh,
            operation,
            ids: IdSpace::new(mesh.ids()),
            vertices: mesh.vertices().to_vec(),
            on: BTreeMap::new(),
        }
    }

    fn add(&mut self, from: Inputs<'_>, position: Point3) -> Result<u32> {
        let index = u32::try_from(self.vertices.len()).unwrap_or(u32::MAX);
        let id = self.ids.derive(self.operation, from, 0)?;
        self.vertices.push((id, position));
        Ok(index)
    }

    /// The vertex on the edge from `a` to `b`, new at `factor` of the way if there is none.
    fn cut(&mut self, a: u32, b: u32, factor: f64) -> Result<u32> {
        if let Some(vertex) = self.on.get(&key([a, b])) {
            return Ok(*vertex);
        }
        let end = |v: u32| self.mesh.vertices().get(v as usize).copied();
        let (Some((a_id, from)), Some((b_id, to))) = (end(a), end(b)) else {
            return Err(Error::new(codes::MESH_INVALID));
        };
        let position = Point3::from(from.coords * (1.0 - factor) + to.coords * factor);
        let vertex = self.add(Inputs::Set(&[a_id, b_id]), position)?;
        self.on.insert(key([a, b]), vertex);
        Ok(vertex)
    }

    /// `corners` with the new vertices on its sides.
    fn through(&self, corners: &[u32]) -> Vec<u32> {
        sides(corners)
            .flat_map(|[a, b]| [Some(a), self.on.get(&key([a, b])).copied()])
            .flatten()
            .collect()
    }

    /// The mesh in which `pieces` replace the faces with those indices.
    fn finish(
        mut self,
        mut pieces: BTreeMap<usize, Vec<Vec<u32>>>,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let mut out = Vec::with_capacity(self.mesh.faces().len());
        for (index, (id, corners)) in self.mesh.faces().iter().enumerate() {
            let Some(parts) = pieces.remove(&index) else {
                out.push((*id, self.through(corners)));
                continue;
            };
            for (ordinal, part) in (0..).zip(parts) {
                let face = self
                    .ids
                    .derive(self.operation, Inputs::Ordered(&[*id]), ordinal)?;
                out.push((face, part));
            }
        }
        PolyMesh::new(self.vertices, out, limits)
    }
}

/// Splits each of `faces` (every face when empty) into one quadrilateral per corner, which meet
/// in the middle of the face.
///
/// # Errors
/// `mb.model.face_not_found` and the errors of [`PolyMesh::new`], such as
/// `mb.model.limit_exceeded`.
// shortcut: the middle is the average of the corners, which lies outside a strongly concave
// face; split such a face into convex ones first when they are common.
pub fn subdivide_faces(
    mesh: &PolyMesh,
    faces: &[ComponentId],
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let mut cuts = Cuts::new(mesh, operation);
    let mut pieces = BTreeMap::new();
    for index in select(mesh, faces)? {
        let Some((id, corners)) = mesh.faces().get(index) else {
            continue;
        };
        let center = middle(&mesh.corner_positions(corners));
        let center = cuts.add(Inputs::Ordered(&[*id]), center)?;
        let middles = sides(corners)
            .map(|[a, b]| cuts.cut(a, b, 0.5))
            .collect::<Result<Vec<u32>>>()?;
        let before = middles.iter().cycle().skip(middles.len().saturating_sub(1));
        let parts = corners
            .iter()
            .zip(middles.iter().zip(before))
            .map(|(corner, (after, before))| vec![*corner, *after, center, *before])
            .collect();
        pieces.insert(index, parts);
    }
    cuts.finish(pieces, limits)
}

/// Cuts a loop of edges into the band of quadrilaterals that `edge` crosses. The band runs over
/// opposite sides both ways until it closes or meets a border, a face without four corners or an
/// edge of more than two faces. The loop crosses every edge at `factor` of its length, seen from
/// the side of the first vertex of `edge`.
///
/// # Errors
/// `mb.model.factor_invalid` unless `factor` lies between 0 and 1, `mb.model.edge_not_found`,
/// `mb.model.vertex_not_found`, `mb.model.loop_unavailable` when no face at the edge has four
/// corners, and the errors of [`PolyMesh::new`].
pub fn insert_edge_loop(
    mesh: &PolyMesh,
    edge: [ComponentId; 2],
    factor: f64,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    if !(factor > 0.0 && factor < 1.0) {
        return Err(Error::new(codes::FACTOR_INVALID));
    }
    edge_keys(mesh, &[edge])?;
    let &[start_a, start_b] = vertex_indices(mesh, &edge)?.as_slice() else {
        return Err(Error::new(codes::MESH_INVALID));
    };
    let mut faces_at: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
    for (index, (_, corners)) in mesh.faces().iter().enumerate() {
        for side in sides(corners) {
            faces_at.entry(key(side)).or_default().push(index);
        }
    }
    let next_to = |edge: [u32; 2]| {
        let faces = faces_at.get(&key(edge)).map_or(&[][..], Vec::as_slice);
        if faces.len() > 2 { &[][..] } else { faces }
    };
    let mut cuts = Cuts::new(mesh, operation);
    let mut pieces: BTreeMap<usize, Vec<Vec<u32>>> = BTreeMap::new();
    for first in next_to([start_a, start_b]) {
        let (mut a, mut b, mut index) = (start_a, start_b, *first);
        while !pieces.contains_key(&index) {
            let Some(&[p, q, r, s]) = mesh.faces().get(index).map(|(_, c)| c.as_slice()) else {
                break;
            };
            // The face turned so that it starts with the side the loop comes from.
            let turns = [[p, q, r, s], [q, r, s, p], [r, s, p, q], [s, p, q, r]];
            let Some([_, _, far, near]) = turns
                .into_iter()
                .find(|[x, y, ..]| key([*x, *y]) == key([a, b]))
            else {
                break;
            };
            let forward = turns.iter().any(|[x, y, ..]| [*x, *y] == [a, b]);
            // `d` is beside `a` and `c` beside `b`.
            let (c, d) = if forward { (far, near) } else { (near, far) };
            let (m, n) = (cuts.cut(a, b, factor)?, cuts.cut(d, c, factor)?);
            let parts = if forward {
                vec![vec![a, m, n, d], vec![m, b, c, n]]
            } else {
                vec![vec![m, a, d, n], vec![b, m, n, c]]
            };
            pieces.insert(index, parts);
            let Some(next) = next_to([d, c]).iter().find(|i| **i != index) else {
                break;
            };
            (a, b, index) = (d, c, *next);
        }
    }
    if pieces.is_empty() {
        return Err(Error::new(codes::LOOP_UNAVAILABLE));
    }
    // A band can pass a face it already split from the side: that cut stays a corner there.
    for part in pieces.values_mut().flatten() {
        *part = cuts.through(part);
    }
    cuts.finish(pieces, limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use crate::primitive::Primitive;
    use arc_base::id::Identifier;

    const LIMITS: Limits = Limits::DEFAULT;

    fn cube() -> PolyMesh {
        let size = Primitive::Box {
            width: 2.0,
            depth: 2.0,
            height: 2.0,
        };
        crate::scene::MeshData::Primitive(size)
            .mesh(arc_base::ObjectId::from_u128(7), &LIMITS)
            .unwrap()
    }

    /// The volume a closed mesh encloses.
    fn volume(mesh: &PolyMesh) -> f64 {
        let triangles = mesh
            .faces()
            .iter()
            .flat_map(|(_, c)| mesh.triangulate_face(c));
        triangles
            .map(|t| {
                let p = mesh.corner_positions(&t);
                p[0].coords.dot(&p[1].coords.cross(&p[2].coords)) / 6.0
            })
            .sum()
    }

    fn counts(mesh: &PolyMesh) -> (usize, usize, usize) {
        let edges = mesh.edges();
        assert_eq!(edges.non_manifold, 0);
        (mesh.vertices().len(), mesh.faces().len(), edges.border)
    }

    #[test]
    fn subdividing_keeps_the_mesh_closed_and_its_volume() {
        let cube = cube();
        let every = subdivide_faces(&cube, &[], 1, &LIMITS).unwrap();
        assert_eq!(counts(&every), (26, 24, 0));
        assert!((volume(&every) - 8.0).abs() < 1e-12);
        // One face: its four neighbors get a corner on the shared edge.
        let face = cube.faces()[0].0;
        let one = subdivide_faces(&cube, &[face], 1, &LIMITS).unwrap();
        assert_eq!(counts(&one), (13, 9, 0));
        assert_eq!(one.faces().iter().filter(|(_, c)| c.len() == 5).count(), 4);
        assert!((volume(&one) - 8.0).abs() < 1e-12);
    }

    #[test]
    fn a_loop_runs_around_and_ends_at_a_border() {
        let cube = cube();
        for [a, b] in cube.edges().all {
            let [a, b] = [a, b].map(|v| cube.vertices()[v as usize]);
            for (edge, factor) in [([a.0, b.0], 0.25), ([b.0, a.0], 0.75)] {
                let cut = insert_edge_loop(&cube, edge, factor, 1, &LIMITS).unwrap();
                assert_eq!(counts(&cut), (12, 10, 0));
                assert!((volume(&cut) - 8.0).abs() < 1e-12);
                // The loop is flat: every new vertex lies a quarter of the way from `a`.
                let axis = (b.1 - a.1) / 2.0;
                for (_, p) in &cut.vertices()[8..] {
                    assert!(((p - a.1).dot(&axis) - 0.5).abs() < 1e-12);
                }
            }
        }
        let open = delete_components(&cube, &[], &[], &[cube.faces()[0].0], &LIMITS).unwrap();
        assert_eq!(counts(&open), (8, 5, 4));
        for [a, b] in open.edges().all {
            let edge = [a, b].map(|v| open.vertices()[v as usize].0);
            let cut = insert_edge_loop(&open, edge, 0.5, 1, &LIMITS).unwrap();
            // Around the opening, or down one side and up the other.
            assert!([(12, 9, 4), (12, 8, 6)].contains(&counts(&cut)));
        }
        let edge = [cube.vertices()[0].0, cube.vertices()[1].0];
        let code = |r: Result<PolyMesh>| r.unwrap_err().code();
        for factor in [0.0, 1.0, f64::NAN] {
            let refused = insert_edge_loop(&cube, edge, factor, 1, &LIMITS);
            assert_eq!(code(refused), "mb.model.factor_invalid");
        }
        let same = insert_edge_loop(&cube, [edge[0], edge[0]], 0.5, 1, &LIMITS);
        assert_eq!(code(same), "mb.model.edge_not_found");
    }

    #[test]
    fn deleting_takes_the_faces_around_and_leaves_no_loose_vertex() {
        let cube = cube();
        let corner = cube.vertices()[0].0;
        let cut = delete_components(&cube, &[corner], &[], &[], &LIMITS).unwrap();
        assert_eq!(counts(&cut), (7, 3, 6));
        assert!(cut.vertices().iter().all(|(id, _)| *id != corner));
        let [a, b] = cube.edges().all[0].map(|v| cube.vertices()[v as usize].0);
        let cut = delete_components(&cube, &[], &[[b, a]], &[], &LIMITS).unwrap();
        assert_eq!(counts(&cut), (8, 4, 6));
        let faces: Vec<ComponentId> = cube.faces().iter().map(|(id, _)| *id).collect();
        let all = delete_components(&cube, &[], &[], &faces, &LIMITS);
        assert_eq!(all.unwrap_err().code(), "mb.model.mesh_empty");
    }

    #[test]
    fn merging_an_edge_leaves_triangles_and_a_folded_face_is_refused() {
        let cube = cube();
        let ids = |list: &[u32]| -> Vec<ComponentId> {
            list.iter()
                .map(|v| cube.vertices()[*v as usize].0)
                .collect()
        };
        let edge = cube.edges().all[0];
        let merged = merge_vertices(&cube, &ids(&edge), &LIMITS).unwrap();
        assert_eq!(counts(&merged), (7, 6, 0));
        assert_eq!(
            merged.faces().iter().filter(|(_, c)| c.len() == 3).count(),
            2
        );
        // Every corner of one face: the face goes, the box becomes a pyramid.
        let pyramid = merge_vertices(&cube, &ids(&cube.faces()[0].1), &LIMITS).unwrap();
        assert_eq!(counts(&pyramid), (5, 5, 0));
        let ring = &cube.faces()[0].1;
        let across = merge_vertices(&cube, &ids(&[ring[0], ring[2]]), &LIMITS);
        assert_eq!(across.unwrap_err().code(), "mb.model.face_degenerate");
        let one = merge_vertices(&cube, &ids(&[0, 0]), &LIMITS);
        assert_eq!(one.unwrap_err().code(), "mb.model.merge_too_few");
    }
}
