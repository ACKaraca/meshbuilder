//! Removing what a mesh is better without.

use std::collections::HashSet;

use arc_base::{Error, Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::some_change;
use crate::error::codes;
use crate::mesh::{PolyMesh, newell};
use crate::operation::{Changed, Operation, Selection, Takes};

/// Removes faces without area, faces that double another one and vertices no face uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Clean {}

impl Operation for Clean {
    const NAME: &'static str = "clean";
    const TAKES: Takes = Takes::Any;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        _: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let mut seen: HashSet<Vec<u32>> = HashSet::new();
        let mut faces: Vec<_> = mesh
            .faces()
            .iter()
            .filter(|(_, corners)| {
                let mut set = corners.clone();
                set.sort_unstable();
                newell(&mesh.corner_positions(corners)).is_some() && seen.insert(set)
            })
            .cloned()
            .collect();
        if faces.is_empty() {
            return Err(Error::new(codes::MESH_EMPTY));
        }
        let used: HashSet<u32> = faces.iter().flat_map(|(_, c)| c.iter().copied()).collect();
        let mut after = vec![0; mesh.vertices().len()];
        let mut vertices = Vec::with_capacity(used.len());
        for (index, vertex) in (0_u32..).zip(mesh.vertices()) {
            if used.contains(&index)
                && let Some(slot) = after.get_mut(index as usize)
            {
                *slot = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
                vertices.push(*vertex);
            }
        }
        some_change(faces.len() < mesh.faces().len() || vertices.len() < mesh.vertices().len())?;
        for corner in faces.iter_mut().flat_map(|(_, c)| c) {
            *corner = after.get(*corner as usize).copied().unwrap_or(u32::MAX);
        }
        let out =
            PolyMesh::new(vertices, faces, limits)?.with_attributes(mesh.attributes().clone());
        Ok(Changed::new(out, picked.clone()))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::math::Point3;

    use super::super::testing::{counts, cube, refused, run};
    use super::*;
    use crate::identity::ComponentId;

    #[test]
    fn doubles_slivers_and_loose_vertices_go() {
        let cube = cube();
        let mut vertices = cube.vertices().to_vec();
        vertices.push((ComponentId(1), Point3::new(5.0, 0.0, 0.0)));
        vertices.push((ComponentId(2), Point3::new(1.0, 1.0, 0.0)));
        let mut faces = cube.faces().to_vec();
        let mut twice = faces[0].1.clone();
        twice.reverse();
        faces.push((ComponentId(3), twice));
        // Corners 2 and 6 and the point between them lie on one line.
        faces.push((ComponentId(4), vec![2, 6, 9]));
        let dirty = PolyMesh::new(vertices, faces, &Limits::DEFAULT).unwrap();
        let out = run(&Clean {}, &dirty, &Selection::default()).mesh;
        assert_eq!(counts(&out), (8, 6, 0));
        assert_eq!(out, cube);
        let code = refused(&Clean {}, &cube, &Selection::default());
        assert_eq!(code, "mb.model.nothing_to_change");
    }
}
