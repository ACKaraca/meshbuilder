//! Deleting and merging components.

use std::collections::BTreeSet;

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::clean::without_folds;
use crate::edit::{Edit, key, middle};
use crate::error::codes;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// Deletes the picked faces, the faces at the picked edges and vertices, and the vertices no
/// face uses any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Delete {}

impl Operation for Delete {
    const NAME: &'static str = "delete";
    const TAKES: Takes = Takes::Any;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let edges = Selection {
            faces: BTreeSet::new(),
            ..picked.clone()
        }
        .edge_indices(mesh);
        let vertices = Selection::of_vertices(picked.vertices.iter().copied()).vertex_indices(mesh);
        let faces = picked.face_indices(mesh);
        let mut edit = Edit::new(mesh, operation);
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if faces.contains(&index)
                || corners.iter().any(|v| vertices.contains(v))
                || sides(corners).any(|side| edges.contains(&key(side)))
            {
                edit.remove(index);
            }
        }
        Ok(Changed::new(edit.finish(limits)?, Selection::default()))
    }
}

/// Where merged vertices meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum MergeAt {
    /// In their middle.
    #[default]
    Center,
    /// At the first one in the mesh.
    First,
    /// At the last one in the mesh.
    Last,
}

/// Merges the picked vertices into one, which keeps the identifier of the first one in the mesh.
/// Faces left with fewer than three corners disappear, and a face that touches itself falls
/// apart there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Merge {
    /// Where the vertices meet.
    pub at: MergeAt,
}

impl Operation for Merge {
    const NAME: &'static str = "merge";
    const TAKES: Takes = Takes::Vertices;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let merged = picked.vertex_indices(mesh);
        let (Some(first), Some(last)) = (merged.first(), merged.last()) else {
            return Err(Error::new(codes::MERGE_TOO_FEW));
        };
        if first == last {
            return Err(Error::new(codes::MERGE_TOO_FEW));
        }
        let mut edit = Edit::new(mesh, operation);
        let points: Vec<Point3> = merged.iter().map(|v| edit.position(*v)).collect();
        let place = match self.at {
            MergeAt::Center => middle(&points),
            MergeAt::First => edit.position(*first),
            MergeAt::Last => edit.position(*last),
        };
        edit.set_position(*first, place);
        join(&mut edit, |v| if merged.contains(&v) { *first } else { v });
        let picked = Selection::of_vertices([edit.vertex_id(*first)]);
        let out = without_folds(edit.finish(limits)?, mesh, limits)?;
        let picked = picked.kept(&out);
        Ok(Changed::new(out, picked))
    }
}

/// Puts the vertex `target(v)` in the place of every corner `v`.
pub(crate) fn join(edit: &mut Edit<'_>, target: impl Fn(u32) -> u32) {
    for (index, (_, corners)) in edit.source().faces().iter().enumerate() {
        let ring: Vec<u32> = corners.iter().map(|v| target(*v)).collect();
        if ring != *corners {
            for side in sides(corners) {
                edit.mark(side, side.map(&target));
            }
            edit.set_corners(index, ring);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{counts, cube, edges, polygons, refused, run};
    use super::super::topology::Triangulate;
    use super::*;
    use crate::identity::ComponentId;

    #[test]
    fn deleting_takes_the_faces_around_and_leaves_no_loose_vertex() {
        let cube = cube();
        let corner = cube.vertices()[0].0;
        let cut = run(&Delete {}, &cube, &Selection::of_vertices([corner])).mesh;
        assert_eq!(counts(&cut), (7, 3, 6));
        assert!(cut.vertices().iter().all(|(id, _)| *id != corner));
        let cut = run(&Delete {}, &cube, &Selection::of_edges([edges(&cube)[0]])).mesh;
        assert_eq!(counts(&cut), (8, 4, 6));
        let all = Selection::of_faces(cube.faces().iter().map(|(id, _)| *id));
        assert_eq!(refused(&Delete {}, &cube, &all), "mb.model.mesh_empty");
    }

    #[test]
    fn merging_an_edge_leaves_triangles_and_a_folded_face_goes() {
        let cube = cube();
        let ids = |list: &[u32]| -> Selection {
            let ids = list.iter().map(|v| cube.vertices()[*v as usize].0);
            Selection::of_vertices(ids.collect::<Vec<ComponentId>>())
        };
        let merge = Merge::default();
        let merged = run(&merge, &cube, &ids(&cube.edges().all[0]));
        assert_eq!(merged.picked.vertices.len(), 1);
        assert_eq!(counts(&merged.mesh), (7, 6, 0));
        let triangles = merged.mesh.faces().iter().filter(|(_, c)| c.len() == 3);
        assert_eq!(triangles.count(), 2);
        // Every corner of one face: the face goes, the box becomes a pyramid.
        let pyramid = run(&merge, &cube, &ids(&cube.faces()[0].1)).mesh;
        assert_eq!(counts(&pyramid), (5, 5, 0));
        let ring = &cube.faces()[0].1;
        // Across a face: it folds flat and goes, and its neighbors close over it.
        let across = run(&merge, &cube, &ids(&[ring[0], ring[2]])).mesh;
        assert_eq!(counts(&across), (7, 5, 0));
        // Across two triangles: every pair of triangles that would lie back to back goes.
        let triangles = run(&Triangulate {}, &cube, &Selection::default()).mesh;
        let ring = |face: usize| triangles.faces()[face].1.clone();
        let next = (1..12)
            .find(|f| ring(*f).iter().filter(|v| ring(0).contains(v)).count() == 2)
            .unwrap();
        let ends = ring(0).into_iter().chain(ring(next));
        let ends = ends.filter(|v| !(ring(0).contains(v) && ring(next).contains(v)));
        let across = run(&merge, &triangles, &ids(&ends.collect::<Vec<_>>())).mesh;
        assert_eq!(counts(&across), (5, 6, 0));
        assert_eq!(across.edges().all.len(), 9);
        // Two corners of a longer face: it falls apart into two.
        let ngon = (0..6).map(|i| {
            let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / 6.0).sin_cos();
            [cos, sin, 0.0]
        });
        let ngon = polygons(&ngon.collect::<Vec<_>>(), &[(0..6).collect()]);
        let ends = Selection::of_vertices([0, 3].map(|v: usize| ngon.vertices()[v].0));
        let pinched = run(&merge, &ngon, &ends).mesh;
        assert_eq!(counts(&pinched), (5, 2, 6));
        assert_eq!(refused(&merge, &cube, &ids(&[0])), "mb.model.merge_too_few");
    }
}
