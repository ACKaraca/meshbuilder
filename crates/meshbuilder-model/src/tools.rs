//! The operations on meshes. Each is a type with its settings that implements
//! [`Operation`](crate::operation::Operation).
//!
//! What an operation leaves in place keeps its identifiers, a face that moves or shrinks keeps
//! its own, and a split puts its new vertices into the neighboring faces as well, so no gap
//! opens beside it.

pub mod bevel;
pub mod bridge;
pub mod clean;
pub mod copy;
pub mod extend;
pub mod extrude;
pub mod fill;
pub mod inset;
pub mod knife;
pub mod loop_cut;
pub(crate) mod outline;
pub mod place;
pub mod remove;
pub mod slice;
pub mod subdivide;
pub mod uv;
pub mod normals;
pub mod place;
pub mod remove;
pub mod shape;
pub mod subdivide;
pub mod topology;

use std::collections::{BTreeSet, HashMap};

use arc_base::math::Vector3;
use arc_base::{Error, Result, Tolerance};

use crate::error::codes;
use crate::identity::ComponentId;
use crate::mesh::{PolyMesh, newell};
use crate::operation::Selection;

/// The indices of the picked faces; every face when none is picked.
pub(crate) fn faces_or_all(mesh: &PolyMesh, picked: &Selection) -> BTreeSet<usize> {
    if picked.faces.is_empty() {
        (0..mesh.faces().len()).collect()
    } else {
        picked.face_indices(mesh)
    }
}

/// The error for the face `face`, which has no normal or would touch itself.
pub(crate) fn degenerate(face: ComponentId) -> Error {
    Error::new(codes::FACE_DEGENERATE).with_arg("face", face.to_string())
}

/// The unit normal of a face of `mesh`.
pub(crate) fn normal(mesh: &PolyMesh, face: &(ComponentId, Vec<u32>)) -> Result<Vector3> {
    newell(&mesh.corner_positions(&face.1)).ok_or_else(|| degenerate(face.0))
}

/// Refuses a length that is not finite or shorter than the linear tolerance.
pub(crate) fn check_length(length: f64) -> Result<()> {
    if length.is_finite() && length.abs() >= Tolerance::DEFAULT.linear {
        Ok(())
    } else {
        Err(Error::new(codes::DISTANCE_INVALID))
    }
}

/// Refuses a request that would leave the mesh as it is.
pub(crate) fn some_change(changed: bool) -> Result<()> {
    if changed {
        Ok(())
    } else {
        Err(Error::new(codes::NOTHING_TO_CHANGE))
    }
}

/// The error for a setting outside its range.
pub(crate) fn out_of_range(field: &'static str) -> Error {
    Error::new(codes::SETTING_RANGE).with_arg("field", field)
}

/// The unit normal of every vertex from the faces around it; zero where they cancel out.
pub(crate) fn vertex_normals(mesh: &PolyMesh) -> Vec<Vector3> {
    let mut out = vec![Vector3::zeros(); mesh.vertices().len()];
    for (_, corners) in mesh.faces() {
        let direction = newell(&mesh.corner_positions(corners)).unwrap_or_default();
        for v in corners {
            if let Some(sum) = out.get_mut(*v as usize) {
                *sum += direction;
            }
        }
    }
    for sum in &mut out {
        *sum = sum
            .try_normalize(Tolerance::DEFAULT.angular)
            .unwrap_or_default();
    }
    out
}

/// The number of the group of each of `count` items, where each pair of `joined` is in one
/// group. A group has the number of its first item.
pub(crate) fn groups(count: usize, joined: impl IntoIterator<Item = [usize; 2]>) -> Vec<usize> {
    fn root(of: &mut [usize], mut item: usize) -> usize {
        while let Some(&up) = of.get(item) {
            if up == item {
                break;
            }
            let above = of.get(up).copied().unwrap_or(up);
            if let Some(slot) = of.get_mut(item) {
                *slot = above;
            }
            item = above;
        }
        item
    }
    let mut of: Vec<usize> = (0..count).collect();
    for [a, b] in joined {
        let (a, b) = (root(&mut of, a), root(&mut of, b));
        if let Some(slot) = of.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
    (0..count).map(|item| root(&mut of, item)).collect()
}

/// `out` with the texture coordinates the faces of `faces` had in `source`: each entry is a face
/// of `out` and the faces of `source` it was made from. `twins` names, for a new vertex, the one
/// of `source` it is a copy of.
pub(crate) fn keep_uv(
    source: &PolyMesh,
    out: PolyMesh,
    faces: &[(ComponentId, Vec<ComponentId>)],
    twins: &HashMap<ComponentId, ComponentId>,
) -> PolyMesh {
    let mut attributes = out.attributes().clone();
    let corners: HashMap<ComponentId, &Vec<u32>> =
        out.faces().iter().map(|(id, c)| (*id, c)).collect();
    for (face, from) in faces {
        let mut known: HashMap<ComponentId, [f64; 2]> = HashMap::new();
        for id in from {
            for (vertex, uv) in source.attributes().face(*id).uv {
                known.entry(vertex).or_insert(uv);
            }
        }
        let Some(ring) = corners.get(face).filter(|_| !known.is_empty()) else {
            continue;
        };
        let uv: Option<Vec<_>> = ring
            .iter()
            .filter_map(|v| out.vertices().get(*v as usize))
            .map(|(id, _)| Some((*id, *known.get(twins.get(id).unwrap_or(id))?)))
            .collect();
        if let Some(uv) = uv {
            let mut own = attributes.face(*face);
            own.uv = uv;
            attributes.set_face(*face, own);
        }
    }
    out.with_attributes(attributes)
}

#[cfg(test)]
pub(crate) mod testing {
    //! Meshes and measurements for the tests of the operations.
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::Limits;
    use arc_base::math::Vector3;

    use crate::identity::ComponentId;
    use crate::mesh::{PolyMesh, newell};
    use crate::operation::{Changed, Operation, Selection};
    use crate::primitive::Primitive;
    use crate::transform::Matrix;

    pub(crate) const LIMITS: Limits = Limits::DEFAULT;

    /// A box of 2 m around the origin.
    pub(crate) fn cube() -> PolyMesh {
        let size = 2.0;
        let cube = Primitive::Box {
            width: size,
            depth: size,
            height: size,
        };
        cube.mesh(1, &LIMITS).unwrap()
    }

    /// A sphere of 1 m around the origin.
    pub(crate) fn sphere() -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 16,
            rings: 8,
        };
        sphere.mesh(1, &LIMITS).unwrap()
    }

    /// A flat sheet of `n` by `n` squares of 1 m from the origin, looking up. The face in the
    /// column `x` and the row `y` is the number `y * n + x`.
    pub(crate) fn sheet(n: u32) -> PolyMesh {
        let row = n + 1;
        let points = (0..row * row).map(|i| [f64::from(i % row), f64::from(i / row), 0.0]);
        let faces = (0..n * n).map(|i| {
            let v = i / n * row + i % n;
            vec![v, v + 1, v + row + 1, v + row]
        });
        polygons(&points.collect::<Vec<_>>(), &faces.collect::<Vec<_>>())
    }

    /// The mesh of these faces.
    pub(crate) fn polygons(points: &[[f64; 3]], faces: &[Vec<u32>]) -> PolyMesh {
        let vertices = points.iter().map(|p| (*p).into());
        let ids = (0..).map(ComponentId);
        let vertices = ids.clone().zip(vertices).collect();
        let faces = ids.skip(points.len()).zip(faces.iter().cloned()).collect();
        PolyMesh::new(vertices, faces, &LIMITS).unwrap()
    }

    /// The area of a mesh.
    pub(crate) fn area(mesh: &PolyMesh) -> f64 {
        let triangles = mesh.faces().iter();
        let triangles = triangles.flat_map(|(_, c)| mesh.triangulate_face(c));
        triangles
            .map(|t| {
                let p = mesh.corner_positions(&t);
                (p[1] - p[0]).cross(&(p[2] - p[0])).norm() / 2.0
            })
            .sum()
    }

    /// The face of `mesh` whose normal is `direction`.
    pub(crate) fn facing(mesh: &PolyMesh, direction: [f64; 3]) -> ComponentId {
        let direction = Vector3::from(direction);
        let found = mesh.faces().iter().find(|(_, corners)| {
            let normal = newell(&mesh.corner_positions(corners)).unwrap();
            normal.dot(&direction) > 0.999
        });
        found.unwrap().0
    }

    /// The edges of `mesh` by identifiers.
    pub(crate) fn edges(mesh: &PolyMesh) -> Vec<[ComponentId; 2]> {
        let id = |v: u32| mesh.vertices()[v as usize].0;
        mesh.edges().all.into_iter().map(|e| e.map(id)).collect()
    }

    /// The volume of a mesh that must be closed.
    pub(crate) fn volume(mesh: &PolyMesh) -> f64 {
        let edges = mesh.edges();
        assert_eq!((edges.border, edges.non_manifold), (0, 0), "not closed");
        let triangles = mesh.to_triangles(&Matrix::identity(), &LIMITS).unwrap();
        arc_mesh::measure::volume(&triangles, &LIMITS).unwrap()
    }

    /// The numbers of vertices, faces and border edges.
    pub(crate) fn counts(mesh: &PolyMesh) -> (usize, usize, usize) {
        let edges = mesh.edges();
        assert_eq!(edges.non_manifold, 0);
        (mesh.vertices().len(), mesh.faces().len(), edges.border)
    }

    pub(crate) fn assert_near(found: f64, wanted: f64) {
        assert!((found - wanted).abs() < 1e-9, "{found} is not {wanted}");
    }

    /// The result of `operation`, which must succeed and give the same again.
    pub(crate) fn run(operation: &impl Operation, mesh: &PolyMesh, picked: &Selection) -> Changed {
        let out = operation.apply(mesh, picked, 2, &LIMITS).unwrap();
        assert_eq!(operation.apply(mesh, picked, 2, &LIMITS).unwrap(), out);
        assert_eq!(out.picked.clone().kept(&out.mesh), out.picked);
        out
    }

    /// The code `operation` refuses the request with.
    pub(crate) fn refused(
        operation: &impl Operation,
        mesh: &PolyMesh,
        picked: &Selection,
    ) -> &'static str {
        operation
            .apply(mesh, picked, 2, &LIMITS)
            .unwrap_err()
            .code()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::testing::{LIMITS, cube, edges, sphere};
    use super::*;
    use crate::operation::{Changed, Length, Operation};

    /// The operations on what earlier ones left: a closed body stays closed, with two faces at
    /// every edge that run along it in opposite directions.
    #[test]
    fn a_body_stays_closed_through_many_operations() {
        for seed in 0..60_usize {
            let mut mesh = if seed % 2 == 0 { cube() } else { sphere() };
            for (step, seed) in (0..4_u32).map(|step| (step, seed * 31 + 7 * step as usize)) {
                let all = edges(&mesh);
                let some = all.iter().copied().skip(seed % 5).step_by(1 + seed % 11);
                let some = Selection::of_edges(some);
                let faces = mesh.faces().iter().skip(seed % 6).step_by(1 + seed % 7);
                let faces = Selection::of_faces(faces.map(|(id, _)| *id));
                let run = |operation: usize| -> Result<Changed> {
                    let id = u128::from(step) + 10;
                    let segments = 1 + step;
                    match operation {
                        0 => bevel::BevelEdges {
                            width: Length(0.05),
                            segments,
                            ..Default::default()
                        }
                        .apply(&mesh, &some, id, &LIMITS),
                        1 => bevel::BevelVertices::default().apply(&mesh, &some, id, &LIMITS),
                        2 => inset::InsetFaces {
                            distance: Length(0.01),
                            ..Default::default()
                        }
                        .apply(&mesh, &faces, id, &LIMITS),
                        3 => extrude::ExtrudeFaces::default().apply(&mesh, &faces, id, &LIMITS),
                        4 => loop_cut::InsertLoop::default().apply(&mesh, &some, id, &LIMITS),
                        5 => subdivide::Subdivide::default().apply(&mesh, &faces, id, &LIMITS),
                        _ => slice::Slice {
                            normal: [0.3, 0.5, 0.8],
                            keep: slice::Keep::Front,
                            ..Default::default()
                        }
                        .apply(&mesh, &Selection::default(), id, &LIMITS),
                    }
                };
                // A refusal, such as an inset that is too large, leaves the body as it is.
                let Ok(out) = run((seed / 3) % 7) else {
                    continue;
                };
                mesh = out.mesh;
                let found = mesh.edges();
                assert_eq!((found.border, found.non_manifold), (0, 0), "{seed} {step}");
                let sides: std::collections::HashSet<[u32; 2]> = mesh
                    .faces()
                    .iter()
                    .flat_map(|(_, c)| crate::mesh::sides(c))
                    .collect();
                assert_eq!(sides.len(), 2 * found.all.len(), "{seed} {step}");
            }
        }
    }
}
