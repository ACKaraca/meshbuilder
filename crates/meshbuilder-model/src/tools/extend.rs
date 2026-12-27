//! Extruding edges.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::Vector3;
use arc_base::{Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{check_length, vertex_normals};
use crate::edit::{Edit, Links, key};
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// Pulls new faces out of edges, along the normals and by a given way.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExtrudeEdges {
    /// How far the new edges go along the normals of their vertices.
    pub distance: Length,
    /// A way along X, Y and Z of the object that the new edges go in addition.
    pub offset: [f64; 3],
}

impl Default for ExtrudeEdges {
    fn default() -> Self {
        Self {
            distance: Length(0.25),
            offset: [0.0; 3],
        }
    }
}

impl Operation for ExtrudeEdges {
    const NAME: &'static str = "extrude_edges";
    const TAKES: Takes = Takes::Edges;
    const DRAG: Option<Drag> = Some(Drag::Along("distance"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let (distance, offset) = (self.distance.0, Vector3::from(self.offset));
        check_length(distance.abs().max(offset.norm()))?;
        let edges = picked.edge_indices(mesh);
        let links = Links::of(mesh);
        let normals = vertex_normals(mesh);
        let mut edit = Edit::new(mesh, operation);
        let mut after: BTreeMap<u32, u32> = BTreeMap::new();
        for v in edges.iter().flatten() {
            if after.contains_key(v) {
                continue;
            }
            let normal = normals.get(*v as usize).copied().unwrap_or_default();
            if distance.abs() >= Tolerance::DEFAULT.linear && normal == Vector3::zeros() {
                let face = links
                    .at_vertex(*v)
                    .first()
                    .and_then(|f| mesh.faces().get(*f));
                return Err(super::degenerate(
                    face.map_or(crate::ComponentId(0), |f| f.0),
                ));
            }
            let at = edit.position(*v) + normal * distance + offset;
            after.insert(
                *v,
                edit.vertex(Inputs::Ordered(&[edit.vertex_id(*v)]), 0, at)?,
            );
        }
        let after = |v: u32| after.get(&v).copied().unwrap_or(v);
        let mut made = BTreeSet::new();
        for edge in edges {
            let Some(&index) = links.at_edge(edge).first() else {
                continue;
            };
            let Some((id, corners)) = mesh.faces().get(index) else {
                continue;
            };
            let Some([a, b]) = sides(corners).find(|s| key(*s) == edge) else {
                continue;
            };
            let from = [*id, edit.vertex_id(a), edit.vertex_id(b)];
            let ring = vec![b, a, after(a), after(b)];
            edit.face(Some(index), Inputs::Ordered(&from), 0, ring)?;
            edit.mark(edge, [after(a), after(b)]);
            made.insert([edit.vertex_id(after(a)), edit.vertex_id(after(b))]);
        }
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_edges(made),
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{counts, cube, edges, refused, run};
    use super::*;
    use crate::mesh::newell;
    use crate::primitive::Primitive;

    #[test]
    fn the_border_of_a_plane_grows_walls_that_face_one_way() {
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let plane = plane.mesh(1, &Limits::DEFAULT).unwrap();
        let border = Selection::of_edges(edges(&plane));
        let tray = run(&ExtrudeEdges::default(), &plane, &border);
        assert_eq!(counts(&tray.mesh), (8, 5, 4));
        assert_eq!(tray.picked.edges.len(), 4);
        // The walls run the same way round as the floor: its inner side is theirs.
        assert!(crate::select::non_manifold(&tray.mesh).is_empty());
        for (_, corners) in &tray.mesh.faces()[1..] {
            let points = tray.mesh.corner_positions(corners);
            let out = crate::edit::middle(&points);
            assert!(newell(&points).unwrap().dot(&out.coords) < 0.0);
        }
        // Again from the new edges, with a way instead of the normals.
        let wider = ExtrudeEdges {
            distance: Length(0.0),
            offset: [0.0, 0.0, 1.0],
        };
        assert_eq!(
            counts(&run(&wider, &tray.mesh, &tray.picked).mesh),
            (12, 9, 4)
        );
        let still = ExtrudeEdges {
            distance: Length(0.0),
            offset: [0.0; 3],
        };
        assert_eq!(
            refused(&still, &cube(), &Selection::of_edges([edges(&cube())[0]])),
            "mb.model.distance_invalid"
        );
    }
}
