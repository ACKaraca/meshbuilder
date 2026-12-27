//! Picking components from components: loops, rings, neighbors, parts and what is wrong.
//!
//! Nothing here changes a mesh. A pick counts as one of faces when it has faces, else of edges
//! when it has edges, else of vertices.

use std::collections::{BTreeSet, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::edit::{Links, face_normals, key};
use crate::identity::ComponentId;
use crate::mesh::{PolyMesh, sides};
use crate::operation::Selection;
use crate::tools::groups;
use crate::tools::loop_cut::band;

/// A way to pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Select {
    /// The edges that go on in line with the picked ones.
    EdgeLoop,
    /// The edges across the quadrilaterals from the picked ones.
    EdgeRing,
    /// The quadrilaterals of the band that runs through the picked ones.
    FaceLoop,
    /// The pick and its neighbors.
    Grow,
    /// The pick without its outermost components.
    Shrink,
    /// The connected parts that hold the pick.
    Linked,
    /// Everything of the picked kind that is not picked.
    Inverse,
    /// The edges around the picked faces.
    Boundary,
    /// The edges of the open borders.
    Border,
    /// The faces that look the way a picked face does.
    SimilarNormal,
    /// The edges of more than two faces, and those between faces that look opposite ways.
    NonManifold,
    /// Everything of the picked kind; faces without a pick.
    All,
    /// The vertices of the pick.
    Vertices,
    /// The edges of the pick: those of its faces and those between its vertices.
    Edges,
    /// The faces whose corners are all in the pick.
    Faces,
}

#[derive(Clone, Copy)]
enum Kind {
    Vertices,
    Edges,
    Faces,
}

fn kind(picked: &Selection) -> Kind {
    if !picked.faces.is_empty() {
        Kind::Faces
    } else if !picked.edges.is_empty() {
        Kind::Edges
    } else {
        Kind::Vertices
    }
}

fn id_of(mesh: &PolyMesh, v: u32) -> ComponentId {
    mesh.vertices()
        .get(v as usize)
        .map_or(ComponentId(0), |x| x.0)
}

fn vertices_from(mesh: &PolyMesh, indices: &BTreeSet<u32>) -> Selection {
    Selection::of_vertices(indices.iter().map(|v| id_of(mesh, *v)))
}

fn edges_from(mesh: &PolyMesh, edges: impl IntoIterator<Item = [u32; 2]>) -> Selection {
    Selection::of_edges(edges.into_iter().map(|e| e.map(|v| id_of(mesh, v))))
}

fn faces_from(mesh: &PolyMesh, faces: impl IntoIterator<Item = usize>) -> Selection {
    let found = faces.into_iter().filter_map(|f| mesh.faces().get(f));
    Selection::of_faces(found.map(|f| f.0))
}

/// The faces whose corners satisfy `inside`.
fn faces_where(mesh: &PolyMesh, inside: impl Fn(&u32) -> bool) -> Selection {
    let found = mesh.faces().iter().filter(|(_, c)| c.iter().all(&inside));
    Selection::of_faces(found.map(|f| f.0))
}

fn all_edges(mesh: &PolyMesh) -> Vec<[u32; 2]> {
    mesh.edges().all
}

/// The vertices of the pick.
#[must_use]
pub fn to_vertices(mesh: &PolyMesh, picked: &Selection) -> Selection {
    vertices_from(mesh, &picked.vertex_indices(mesh))
}

/// The picked edges, the sides of picked faces, and without either the edges between picked
/// vertices.
#[must_use]
pub fn to_edges(mesh: &PolyMesh, picked: &Selection) -> Selection {
    match kind(picked) {
        Kind::Faces | Kind::Edges => edges_from(mesh, picked.edge_indices(mesh)),
        Kind::Vertices => {
            let inside = picked.vertex_indices(mesh);
            let found = all_edges(mesh).into_iter();
            edges_from(mesh, found.filter(|e| e.iter().all(|v| inside.contains(v))))
        }
    }
}

/// The faces whose corners are all in the pick.
#[must_use]
pub fn to_faces(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let inside = picked.vertex_indices(mesh);
    faces_where(mesh, |v| inside.contains(v))
}

/// The next edge of a loop behind the end `to` of the edge `from`-`to`.
fn onward(mesh: &PolyMesh, links: &Links, from: u32, to: u32) -> Option<u32> {
    let here = links.at_edge([from, to]);
    let mut around = links.neighbors(mesh, to);
    around.retain(|v| *v != from);
    let count = |v: u32| links.at_edge([to, v]).len();
    let only = |mut found: Vec<u32>| (found.len() == 1).then(|| found.pop()).flatten();
    if here.len() == 1 {
        // Along a border.
        around.retain(|v| count(*v) == 1);
        return only(around);
    }
    if around.len() == 3 && around.iter().all(|v| count(*v) == 2) {
        // Four edges meet: the one that shares no face with this one.
        around.retain(|v| links.at_edge([to, *v]).iter().all(|f| !here.contains(f)));
        return only(around);
    }
    // Around a face of many corners, such as the end of a cylinder.
    if around.len() == 2 {
        let large = here
            .iter()
            .copied()
            .find(|f| mesh.faces().get(*f).is_some_and(|(_, c)| c.len() > 4))?;
        around.retain(|v| links.at_edge([to, *v]).contains(&large));
        return only(around);
    }
    None
}

/// The picked edges and those that go on in line with them, until a pole, a border or the start.
#[must_use]
pub fn edge_loop(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let links = Links::of(mesh);
    let mut out = BTreeSet::new();
    for [a, b] in to_edges(mesh, picked).edge_indices(mesh) {
        if !out.insert([a, b]) {
            continue;
        }
        for (mut from, mut to) in [(a, b), (b, a)] {
            while let Some(next) = onward(mesh, &links, from, to) {
                if !out.insert(key([to, next])) {
                    break;
                }
                (from, to) = (to, next);
            }
        }
    }
    edges_from(mesh, out)
}

/// The picked edges and those across the quadrilaterals from them.
#[must_use]
pub fn edge_ring(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let links = Links::of(mesh);
    let mut out = BTreeSet::new();
    for start in to_edges(mesh, picked).edge_indices(mesh) {
        if !out.insert(start) {
            continue;
        }
        for ([a, b, c, d], _) in band(mesh, &links, start).values() {
            out.extend([key([*a, *b]), key([*d, *c])]);
        }
    }
    edges_from(mesh, out)
}

/// The band of quadrilaterals across the picked edges, or through two picked faces that share an
/// edge; through the first side of a face picked alone.
#[must_use]
pub fn face_loop(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let links = Links::of(mesh);
    let chosen = picked.face_indices(mesh);
    let mut starts: Vec<[u32; 2]> = if chosen.is_empty() {
        to_edges(mesh, picked)
            .edge_indices(mesh)
            .into_iter()
            .collect()
    } else {
        links
            .edges
            .iter()
            .filter(|(_, at)| at.iter().filter(|f| chosen.contains(f)).count() == 2)
            .map(|(edge, _)| *edge)
            .collect()
    };
    if starts.is_empty() {
        starts = chosen
            .iter()
            .filter_map(|f| mesh.faces().get(*f))
            .filter_map(|(_, c)| sides(c).next())
            .collect();
    }
    let mut out = chosen;
    let mut done = HashSet::new();
    for start in starts {
        if done.contains(&key(start)) {
            continue;
        }
        for (face, ([a, b, c, d], _)) in band(mesh, &links, start) {
            done.extend([key([a, b]), key([d, c])]);
            out.insert(face);
        }
    }
    faces_from(mesh, out)
}

/// The pick and everything that touches it.
#[must_use]
pub fn grow(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let inside = picked.vertex_indices(mesh);
    match kind(picked) {
        Kind::Faces => {
            let found = mesh.faces().iter();
            let found = found.filter(|(_, c)| c.iter().any(|v| inside.contains(v)));
            Selection::of_faces(found.map(|f| f.0))
        }
        Kind::Edges => {
            let found = all_edges(mesh).into_iter();
            edges_from(mesh, found.filter(|e| e.iter().any(|v| inside.contains(v))))
        }
        Kind::Vertices => {
            let mut out = inside.clone();
            for e in all_edges(mesh) {
                if e.iter().any(|v| inside.contains(v)) {
                    out.extend(e);
                }
            }
            vertices_from(mesh, &out)
        }
    }
}

/// The pick without what touches something that is not picked.
#[must_use]
pub fn shrink(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let inside = picked.vertex_indices(mesh);
    // The vertices that something unpicked holds on to.
    let mut outside: HashSet<u32> = HashSet::new();
    match kind(picked) {
        Kind::Faces => {
            let chosen = picked.face_indices(mesh);
            for (index, (_, corners)) in mesh.faces().iter().enumerate() {
                if !chosen.contains(&index) {
                    outside.extend(corners);
                }
            }
            let found = chosen.iter().copied().filter(|f| {
                mesh.faces()
                    .get(*f)
                    .is_some_and(|(_, c)| c.iter().all(|v| !outside.contains(v)))
            });
            faces_from(mesh, found)
        }
        Kind::Edges => {
            let chosen = picked.edge_indices(mesh);
            for e in all_edges(mesh) {
                if !chosen.contains(&e) {
                    outside.extend(e);
                }
            }
            let found = chosen.into_iter();
            edges_from(
                mesh,
                found.filter(|e| e.iter().all(|v| !outside.contains(v))),
            )
        }
        Kind::Vertices => {
            for e in all_edges(mesh) {
                if e.iter().any(|v| !inside.contains(v)) {
                    outside.extend(e);
                }
            }
            vertices_from(
                mesh,
                &inside
                    .iter()
                    .copied()
                    .filter(|v| !outside.contains(v))
                    .collect(),
            )
        }
    }
}

/// Everything connected to the pick.
#[must_use]
pub fn linked(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let edges = all_edges(mesh);
    let group = groups(
        mesh.vertices().len(),
        edges.iter().map(|e| e.map(|v| v as usize)),
    );
    let of = |v: &u32| group.get(*v as usize).copied();
    let parts: HashSet<Option<usize>> = picked.vertex_indices(mesh).iter().map(of).collect();
    let inside = |v: &u32| parts.contains(&of(v));
    match kind(picked) {
        Kind::Faces => faces_where(mesh, inside),
        Kind::Edges => edges_from(mesh, edges.into_iter().filter(|e| e.iter().all(inside))),
        Kind::Vertices => vertices_from(
            mesh,
            &(0..)
                .take(mesh.vertices().len())
                .filter(|v| inside(v))
                .collect(),
        ),
    }
}

/// Everything of the picked kind, faces without a pick.
#[must_use]
pub fn all(mesh: &PolyMesh, picked: &Selection) -> Selection {
    match kind(picked) {
        Kind::Vertices if !picked.is_empty() => {
            Selection::of_vertices(mesh.vertices().iter().map(|v| v.0))
        }
        Kind::Edges => edges_from(mesh, all_edges(mesh)),
        Kind::Vertices | Kind::Faces => Selection::of_faces(mesh.faces().iter().map(|f| f.0)),
    }
}

/// Everything of the picked kind that is not picked.
#[must_use]
pub fn inverse(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let mut out = all(mesh, picked);
    out.vertices.retain(|v| !picked.vertices.contains(v));
    out.edges.retain(|e| !picked.edges.contains(e));
    out.faces.retain(|f| !picked.faces.contains(f));
    out
}

/// The edges between a picked face and anything else.
#[must_use]
pub fn boundary(mesh: &PolyMesh, picked: &Selection) -> Selection {
    let chosen = to_faces(mesh, picked).face_indices(mesh);
    let links = Links::of(mesh);
    let found = links
        .edges
        .iter()
        .filter(|(_, at)| at.iter().filter(|f| chosen.contains(f)).count() == 1);
    edges_from(mesh, found.map(|(e, _)| *e))
}

/// The edges of one face only.
#[must_use]
pub fn border(mesh: &PolyMesh) -> Selection {
    let links = Links::of(mesh);
    let found = links.edges.iter().filter(|(_, at)| at.len() == 1);
    edges_from(mesh, found.map(|(e, _)| *e))
}

/// The edges of more than two faces, and those whose two faces run the same way along them.
#[must_use]
pub fn non_manifold(mesh: &PolyMesh) -> Selection {
    let mut seen = HashSet::new();
    let mut twice = BTreeSet::new();
    for side in mesh.faces().iter().flat_map(|(_, c)| sides(c)) {
        if !seen.insert(side) {
            twice.insert(key(side));
        }
    }
    let links = Links::of(mesh);
    let found = links.edges.iter().filter(|(_, at)| at.len() > 2);
    twice.extend(found.map(|(e, _)| *e));
    edges_from(mesh, twice)
}

/// The faces whose normal is within `angle` of the normal of a picked face.
#[must_use]
pub fn similar_normal(mesh: &PolyMesh, picked: &Selection, angle: f64) -> Selection {
    let normals = face_normals(mesh);
    let chosen = to_faces(mesh, picked).face_indices(mesh);
    let mut wanted: Vec<_> = chosen.iter().filter_map(|f| normals.get(*f)).collect();
    // shortcut: every face against every distinct picked direction, at most 1000 of them; sort
    // the directions into buckets when picks of many directions are slow.
    wanted.dedup_by(|a, b| (**a - **b).norm() < 1e-6);
    wanted.truncate(1000);
    let least = angle.clamp(0.0, std::f64::consts::PI).cos() - 1e-9;
    let found = normals.iter().enumerate();
    let found = found.filter(|(_, n)| wanted.iter().any(|w| n.dot(w) >= least));
    faces_from(mesh, found.map(|(f, _)| f))
}

/// What `how` picks from `picked`. `angle` is used by [`Select::SimilarNormal`] only.
#[must_use]
pub fn select(how: Select, mesh: &PolyMesh, picked: &Selection, angle: f64) -> Selection {
    match how {
        Select::EdgeLoop => edge_loop(mesh, picked),
        Select::EdgeRing => edge_ring(mesh, picked),
        Select::FaceLoop => face_loop(mesh, picked),
        Select::Grow => grow(mesh, picked),
        Select::Shrink => shrink(mesh, picked),
        Select::Linked => linked(mesh, picked),
        Select::Inverse => inverse(mesh, picked),
        Select::Boundary => boundary(mesh, picked),
        Select::Border => border(mesh),
        Select::SimilarNormal => similar_normal(mesh, picked, angle),
        Select::NonManifold => non_manifold(mesh),
        Select::All => all(mesh, picked),
        Select::Vertices => to_vertices(mesh, picked),
        Select::Edges => to_edges(mesh, picked),
        Select::Faces => to_faces(mesh, picked),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::Limits;

    use super::*;
    use crate::operation::Operation;
    use crate::primitive::Primitive;
    use crate::tools::remove::Delete;
    use crate::tools::testing::{cube, edges, facing};

    fn sphere() -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 8,
            rings: 4,
        };
        sphere.mesh(3, &Limits::DEFAULT).unwrap()
    }

    /// One edge between the vertices with the given indices.
    fn edge(mesh: &PolyMesh, ends: [u32; 2]) -> Selection {
        edges_from(mesh, [ends])
    }

    #[test]
    fn loops_and_rings_stop_at_poles_and_borders() {
        let ball = sphere();
        // Vertices 1..9 are the first circle above the south pole, 9..17 the equator.
        assert_eq!(edge_loop(&ball, &edge(&ball, [9, 10])).edges.len(), 8);
        // A meridian ends at both poles.
        assert_eq!(edge_loop(&ball, &edge(&ball, [1, 9])).edges.len(), 4);
        // The ring across a meridian edge runs around; the faces likewise.
        assert_eq!(edge_ring(&ball, &edge(&ball, [1, 9])).edges.len(), 8);
        assert_eq!(face_loop(&ball, &edge(&ball, [1, 9])).faces.len(), 8);
        let cube = cube();
        let one = Selection::of_edges([edges(&cube)[0]]);
        assert_eq!(edge_loop(&cube, &one).edges.len(), 1);
        assert_eq!(edge_ring(&cube, &one).edges.len(), 4);
        assert_eq!(face_loop(&cube, &one).faces.len(), 4);
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let open = Delete {}
            .apply(&cube, &Selection::of_faces([top]), 2, &Limits::DEFAULT)
            .unwrap()
            .mesh;
        assert_eq!(border(&open).edges.len(), 4);
        let rim = border(&open).edges.into_iter().next().unwrap();
        assert_eq!(edge_loop(&open, &Selection::of_edges([rim])), border(&open));
        let can = Primitive::Cylinder {
            radius: 1.0,
            height: 2.0,
            segments: 12,
        };
        let can = can.mesh(1, &Limits::DEFAULT).unwrap();
        assert_eq!(edge_loop(&can, &edge(&can, [0, 1])).edges.len(), 12);
    }

    #[test]
    fn neighbors_parts_and_kinds() {
        let ball = sphere();
        let pole = vertices_from(&ball, &BTreeSet::from([0]));
        let around = grow(&ball, &pole);
        assert_eq!(around.vertices.len(), 9);
        assert_eq!(shrink(&ball, &around), pole);
        let cap = to_faces(&ball, &around);
        assert_eq!(cap.faces.len(), 8);
        assert_eq!(boundary(&ball, &cap).edges.len(), 8);
        assert_eq!(to_edges(&ball, &cap).edges.len(), 16);
        assert_eq!(grow(&ball, &cap).faces.len(), 16);
        assert_eq!(inverse(&ball, &cap).faces.len(), 24);
        assert_eq!(linked(&ball, &pole).vertices.len(), ball.vertices().len());
        assert_eq!(all(&ball, &Selection::default()).faces.len(), 32);
        assert!(non_manifold(&ball).is_empty() && border(&ball).is_empty());
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        assert_eq!(similar_normal(&cube, &top, 0.1), top);
        assert_eq!(similar_normal(&cube, &top, 1.6).faces.len(), 5);
        assert_eq!(select(Select::Vertices, &cube, &top, 0.0).vertices.len(), 4);
    }
}
