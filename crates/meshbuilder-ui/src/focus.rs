//! What the next tool works on, where it stands and which way it looks.

use std::sync::Arc;

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, ObjectId, Result};
use arc_doc::Snapshot;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::animation::world_matrix_at;
use meshbuilder_model::edit::{face_normals, middle};
use meshbuilder_model::operation::Selection;
use meshbuilder_model::scene::{self, SceneObject};
use meshbuilder_model::transform::Matrix;

use crate::pick::Mode;

/// The place of what is picked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Focus {
    /// The middle of the picked vertices, or of the origins of the selected objects.
    pub center: Point3,
    /// The average normal of the picked faces, or of those at the picked edges and vertices.
    pub normal: Vector3,
    /// The unit vectors along the axes of the first object.
    pub own_axes: [Vector3; 3],
}

/// The axes of the scene.
pub(crate) const WORLD: [Vector3; 3] = [
    Vector3::new(1.0, 0.0, 0.0),
    Vector3::new(0.0, 1.0, 0.0),
    Vector3::new(0.0, 0.0, 1.0),
];

fn own_axes(matrix: &Matrix) -> [Vector3; 3] {
    WORLD.map(|axis| matrix.vector(&axis).try_normalize(0.0).unwrap_or(axis))
}

/// The place of whole `objects` at `frame`; `None` without any or when one of them has no place, such as a
/// mesh.
pub(crate) fn of_objects(snapshot: &Snapshot, objects: &[ObjectId], frame: i32) -> Option<Focus> {
    let worlds: Result<Vec<Matrix>> = objects
        .iter()
        .map(|id| world_matrix_at(snapshot, *id, f64::from(frame)))
        .collect();
    let worlds = worlds.ok()?;
    let first = worlds.first()?;
    let origins: Vec<Point3> = worlds.iter().map(|m| m.point(&Point3::origin())).collect();
    Some(Focus {
        center: middle(&origins),
        normal: Vector3::z(),
        own_axes: own_axes(first),
    })
}

/// The place of the components `picked` of `mesh`; `None` without any.
pub(crate) fn of_components(mesh: &PolyMesh, world: &Matrix, picked: &Selection) -> Option<Focus> {
    let vertices = picked.vertex_indices(mesh);
    if vertices.is_empty() {
        return None;
    }
    let points = mesh.vertices().iter();
    let points: Vec<Point3> = (0..)
        .zip(points)
        .filter(|(v, _)| vertices.contains(v))
        .map(|(_, (_, p))| world.point(p))
        .collect();
    let faces = mesh.faces().iter().zip(face_normals(mesh));
    let normal: Vector3 = faces
        .filter(|((id, corners), _)| {
            if picked.faces.is_empty() {
                corners.iter().any(|v| vertices.contains(v))
            } else {
                picked.faces.contains(id)
            }
        })
        .map(|(_, normal)| normal)
        .sum();
    // The normal of a plane through the matrix: across two vectors of the plane.
    let least = normal.iamin();
    let u = normal
        .cross(&WORLD.get(least).copied().unwrap_or_default())
        .try_normalize(0.0);
    let turned = u.and_then(|u| {
        let v = normal.cross(&u);
        let out = world.vector(&u).cross(&world.vector(&v));
        let out = if world.is_mirrored() { -out } else { out };
        out.try_normalize(0.0)
    });
    Some(Focus {
        center: middle(&points),
        normal: turned.unwrap_or(Vector3::z()),
        own_axes: own_axes(world),
    })
}

/// The components of the kind `mode` that lie at `picked`: the corners and sides of what is
/// larger, and the edges and faces whose corners are all picked of what is smaller.
pub(crate) fn converted(mesh: &PolyMesh, picked: &Selection, mode: Mode) -> Selection {
    let vertices = picked.vertex_indices(mesh);
    let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
    match mode {
        Mode::Object => Selection::default(),
        Mode::Vertex => Selection::of_vertices(vertices.into_iter().filter_map(id)),
        Mode::Edge if !picked.faces.is_empty() || !picked.edges.is_empty() => {
            let edges = picked.edge_indices(mesh).into_iter();
            Selection::of_edges(edges.filter_map(|[a, b]| Some([id(a)?, id(b)?])))
        }
        Mode::Edge => {
            let edges = mesh.edges().all.into_iter();
            let inside = edges.filter(|e| e.iter().all(|v| vertices.contains(v)));
            Selection::of_edges(inside.filter_map(|[a, b]| Some([id(a)?, id(b)?])))
        }
        Mode::Face if !picked.faces.is_empty() => Selection::of_faces(picked.faces.clone()),
        Mode::Face => {
            let faces = mesh.faces().iter();
            let inside = faces.filter(|(_, c)| c.iter().all(|v| vertices.contains(v)));
            Selection::of_faces(inside.map(|(id, _)| *id))
        }
    }
}

/// The objects that draw the mesh object `mesh`.
pub(crate) fn users(snapshot: &Snapshot, mesh: ObjectId) -> Vec<ObjectId> {
    let Ok(objects) = scene::objects(snapshot) else {
        return Vec::new();
    };
    objects
        .into_keys()
        .filter(|id| SceneObject::of(snapshot, *id).is_ok_and(|o| o.mesh == Some(mesh)))
        .collect()
}

/// The mesh commands edit of `object`; `None` when it has none or it cannot be read.
pub(crate) fn mesh_of(snapshot: &Snapshot, object: ObjectId) -> Option<Arc<PolyMesh>> {
    scene::mesh_of(snapshot, object, &Limits::DEFAULT).ok()?
}
