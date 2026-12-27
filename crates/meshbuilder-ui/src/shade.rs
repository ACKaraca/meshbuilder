//! The corners of a mesh for drawing: a vertex once for every group of faces around it over which
//! the light runs smoothly, with the normal of that group.

use std::collections::HashMap;

use arc_base::math::{Point3, Vector3};
use meshbuilder_model::PolyMesh;
use meshbuilder_model::attributes::{Shading, edge_key};
use meshbuilder_model::edit::{Links, face_normals, key};
use meshbuilder_model::transform::Matrix;

/// Faces that differ by up to this angle look smooth unless they say otherwise: twice the angle
/// between two faces of a round shape, and less than that of a box.
const AUTO: f64 = 0.62;

/// The placed corners and the triangles of each face.
#[derive(Debug, Default)]
pub struct Corners {
    /// The positions.
    pub positions: Vec<Point3>,
    /// The unit normals.
    pub normals: Vec<[f32; 3]>,
    /// The triangles of each face, in face order.
    pub faces: Vec<Vec<[u32; 3]>>,
}

/// The index of `at` in a list of this crate.
fn index(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "render data is f32, a normal is at most 1"
)]
fn to_gpu(v: Vector3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

/// The interior angle of the face with `corners` at its corner `at`.
fn angle_at(points: &[Point3], corners: &[u32], at: usize) -> f64 {
    let count = corners.len().max(1);
    let point = |i: usize| {
        let v = corners.get(i % count).copied().unwrap_or_default();
        points.get(v as usize).copied().unwrap_or_default()
    };
    let here = point(at);
    let (to, from) = (point(at + 1) - here, point(at + count - 1) - here);
    let angle = to.angle(&from);
    if angle.is_finite() { angle } else { 0.0 }
}

/// The corners of `mesh` placed by `matrix`.
#[must_use]
pub fn corners(mesh: &PolyMesh, matrix: &Matrix) -> Corners {
    let points: Vec<Point3> = mesh
        .vertices()
        .iter()
        .map(|(_, p)| matrix.point(p))
        .collect();
    let mirrored = matrix.is_mirrored();
    let placed = mesh.moved(|v, _| points.get(v as usize).copied().unwrap_or_default());
    let mut normals = placed.as_ref().map(face_normals).unwrap_or_default();
    if mirrored {
        normals.iter_mut().for_each(|n| *n = -*n);
    }
    let links = Links::of(mesh);
    let shading: Vec<Shading> = mesh
        .faces()
        .iter()
        .map(|(id, _)| {
            mesh.attributes()
                .faces
                .get(id)
                .map(|f| f.shading)
                .unwrap_or_default()
        })
        .collect();
    let smooth = |a: u32, b: u32, first: usize, second: usize| {
        let (Some(one), Some(two)) = (shading.get(first), shading.get(second)) else {
            return false;
        };
        let flat = [one, two].contains(&&Shading::Flat);
        let bent = || {
            let (Some(m), Some(n)) = (normals.get(first), normals.get(second)) else {
                return true;
            };
            m.dot(n) < AUTO.cos()
        };
        let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        let sharp = || match (id(a), id(b)) {
            (Some(a), Some(b)) => mesh.attributes().edge(edge_key([a, b])).sharp,
            _ => false,
        };
        !flat && !sharp() && ((*one, *two) == (Shading::Smooth, Shading::Smooth) || !bent())
    };
    let mut out = Corners::default();
    // The drawn vertex of each corner, by face and vertex.
    let mut drawn: HashMap<(usize, u32), u32> = HashMap::new();
    for vertex in 0..index(points.len()) {
        let around = links.at_vertex(vertex);
        for start in around {
            if drawn.contains_key(&(*start, vertex)) {
                continue;
            }
            // Everything reached from this face over smooth edges at the vertex.
            let mut group = vec![*start];
            let new = index(out.positions.len());
            drawn.insert((*start, vertex), new);
            let mut next = 0;
            let mut sum = Vector3::zeros();
            while let Some(face) = group.get(next).copied() {
                next += 1;
                let Some((_, corners)) = mesh.faces().get(face) else {
                    continue;
                };
                let Some(at) = corners.iter().position(|v| *v == vertex) else {
                    continue;
                };
                let normal = normals.get(face).copied().unwrap_or_default();
                sum += normal * angle_at(&points, corners, at);
                let count = corners.len();
                for beside in [at + 1, at + count - 1] {
                    let Some(other) = corners.get(beside % count).copied() else {
                        continue;
                    };
                    for neighbor in links.at_edge(key([vertex, other])) {
                        if !drawn.contains_key(&(*neighbor, vertex))
                            && smooth(vertex, other, face, *neighbor)
                        {
                            drawn.insert((*neighbor, vertex), new);
                            group.push(*neighbor);
                        }
                    }
                }
            }
            let own = normals.get(*start).copied().unwrap_or_default();
            let normal = sum.try_normalize(0.0).unwrap_or(own);
            out.positions
                .push(points.get(vertex as usize).copied().unwrap_or_default());
            out.normals.push(to_gpu(normal));
        }
    }
    for (face, (_, corners)) in mesh.faces().iter().enumerate() {
        let at = |v: u32| drawn.get(&(face, v)).copied();
        let triangles = mesh.triangulate_face(corners).into_iter();
        let triangles = triangles.filter_map(|[a, b, c]| Some([at(a)?, at(b)?, at(c)?]));
        out.faces.push(
            triangles
                .map(|[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] })
                .collect(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use meshbuilder_model::attributes::{Attributes, EdgeAttributes, FaceAttributes};
    use meshbuilder_model::generator::{Cone, Generator};
    use meshbuilder_model::operation::Length;

    fn cube() -> PolyMesh {
        // A cylinder with four sides is a box.
        let cone = Generator::Cone(Cone {
            radius: Length(1.0),
            top_radius: Length(1.0),
            height: Length(1.0),
            segments: 4,
        });
        cone.mesh(1, &arc_base::Limits::DEFAULT).unwrap()
    }

    fn attributes(mesh: &PolyMesh, shading: Shading) -> Attributes {
        let face = FaceAttributes {
            shading,
            ..FaceAttributes::default()
        };
        Attributes {
            faces: mesh
                .faces()
                .iter()
                .map(|(id, _)| (*id, face.clone()))
                .collect(),
            ..Attributes::default()
        }
    }

    #[test]
    fn a_vertex_is_drawn_once_for_every_smooth_group() {
        let cube = cube();
        let count = |mesh: &PolyMesh| corners(mesh, &Matrix::identity()).positions.len();
        assert_eq!(count(&cube), 24, "a box has sharp edges");
        let mut smooth = attributes(&cube, Shading::Smooth);
        assert_eq!(count(&cube.clone().with_attributes(smooth.clone())), 8);
        // One sharp edge does not split the vertices: the light still runs around it.
        let ring: Vec<_> = {
            let (_, corners) = &cube.faces()[0];
            corners
                .iter()
                .map(|v| cube.vertices()[*v as usize].0)
                .collect()
        };
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let sharp = EdgeAttributes {
                sharp: true,
                ..EdgeAttributes::default()
            };
            smooth.edges.insert(edge_key([*a, *b]), sharp);
        }
        // A sharp ring cuts the face it goes around off.
        assert_eq!(count(&cube.clone().with_attributes(smooth)), 12);
        let flat = attributes(&cube, Shading::Flat);
        assert_eq!(count(&cube.with_attributes(flat)), 24);
    }
}
