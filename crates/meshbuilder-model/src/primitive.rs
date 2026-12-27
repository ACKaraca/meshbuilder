//! Parametric primitives: a box, a plane, a cylinder and a sphere, centered on the origin.

use std::f64::consts::{PI, TAU};

use arc_base::math::Point3;
use arc_base::{Limits, Result};

use crate::identity::{IdSpace, Inputs};
use crate::mesh::PolyMesh;

/// The fewest segments around a cylinder or sphere.
pub const MIN_SEGMENTS: u32 = 3;
/// The most segments around a cylinder or sphere.
pub const MAX_SEGMENTS: u32 = 1024;
/// The fewest rings of a sphere from pole to pole.
pub const MIN_RINGS: u32 = 2;
/// The most rings of a sphere from pole to pole.
pub const MAX_RINGS: u32 = 512;

/// A primitive and its parameters; sizes in meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Primitive {
    /// A box.
    Box {
        /// The size along X.
        width: f64,
        /// The size along Y.
        depth: f64,
        /// The size along Z.
        height: f64,
    },
    /// One rectangle in the XY plane, facing up.
    Plane {
        /// The size along X.
        width: f64,
        /// The size along Y.
        depth: f64,
    },
    /// A cylinder about the Z axis, closed by one face at each end.
    Cylinder {
        /// The radius.
        radius: f64,
        /// The size along Z.
        height: f64,
        /// The faces around the axis.
        segments: u32,
    },
    /// A sphere of rings between two poles on the Z axis.
    Sphere {
        /// The radius.
        radius: f64,
        /// The faces around the axis.
        segments: u32,
        /// The bands of faces from pole to pole.
        rings: u32,
    },
}

/// The points of a circle of `radius` at height `z`, counterclockwise seen from above.
pub(crate) fn circle(radius: f64, z: f64, segments: u32) -> impl Iterator<Item = Point3> {
    (0..segments).map(move |i| {
        let (sin, cos) = (TAU * f64::from(i) / f64::from(segments)).sin_cos();
        Point3::new(radius * cos, radius * sin, z)
    })
}

impl Primitive {
    /// The mesh of the primitive. Identifiers derive from `operation` and the place of the
    /// component in the primitive, so another size keeps every identifier.
    ///
    /// # Errors
    /// `mb.model.limit_exceeded` beyond `limits`.
    pub fn mesh(&self, operation: u128, limits: &Limits) -> Result<PolyMesh> {
        let (points, faces) = match *self {
            Self::Box {
                width,
                depth,
                height,
            } => {
                let (x, y, z) = (width / 2.0, depth / 2.0, height / 2.0);
                let points = [-z, z]
                    .into_iter()
                    .flat_map(|z| rectangle(x, y, z))
                    .collect();
                let faces = vec![
                    vec![3, 2, 1, 0],
                    vec![4, 5, 6, 7],
                    vec![0, 1, 5, 4],
                    vec![1, 2, 6, 5],
                    vec![2, 3, 7, 6],
                    vec![3, 0, 4, 7],
                ];
                (points, faces)
            }
            Self::Plane { width, depth } => (
                rectangle(width / 2.0, depth / 2.0, 0.0).to_vec(),
                vec![vec![0, 1, 2, 3]],
            ),
            Self::Cylinder {
                radius,
                height,
                segments: n,
            } => {
                let points = circle(radius, -height / 2.0, n)
                    .chain(circle(radius, height / 2.0, n))
                    .collect();
                let mut faces = vec![(0..n).rev().collect(), (n..2 * n).collect()];
                faces.extend(band(0, n, n));
                (points, faces)
            }
            Self::Sphere {
                radius,
                segments: n,
                rings,
            } => {
                // The south pole, the circles between the bands from south to north, the north
                // pole.
                let mut points = vec![Point3::new(0.0, 0.0, -radius)];
                for ring in 1..rings {
                    let (sin, cos) = (PI * f64::from(ring) / f64::from(rings)).sin_cos();
                    points.extend(circle(radius * sin, -radius * cos, n));
                }
                points.push(Point3::new(0.0, 0.0, radius));
                let last = 1 + (rings - 2) * n;
                let north = last + n;
                let mut faces: Vec<Vec<u32>> =
                    (0..n).map(|i| vec![0, 1 + (i + 1) % n, 1 + i]).collect();
                for ring in 0..rings - 2 {
                    faces.extend(band(1 + ring * n, 1 + (ring + 1) * n, n));
                }
                faces.extend((0..n).map(|i| vec![last + i, last + (i + 1) % n, north]));
                (points, faces)
            }
        };
        assemble(operation, points, faces, limits)
    }
}

/// The mesh of the points and faces a shape is made of. Identifiers derive from `operation` and
/// the place in the lists.
pub(crate) fn assemble(
    operation: u128,
    points: Vec<Point3>,
    faces: Vec<Vec<u32>>,
    limits: &Limits,
) -> Result<PolyMesh> {
    let mut ids = IdSpace::default();
    // Even ordinals for vertices and odd ones for faces: the two never share an identifier.
    let vertices = (0..)
        .step_by(2)
        .zip(points)
        .map(|(n, p)| Ok((ids.derive(operation, Inputs::Ordered(&[]), n)?, p)))
        .collect::<Result<Vec<_>>>()?;
    let faces = (1..)
        .step_by(2)
        .zip(faces)
        .map(|(n, f)| Ok((ids.derive(operation, Inputs::Ordered(&[]), n)?, f)))
        .collect::<Result<Vec<_>>>()?;
    PolyMesh::new(vertices, faces, limits)
}

/// The corners of a rectangle at height `z`, counterclockwise seen from above.
fn rectangle(x: f64, y: f64, z: f64) -> [Point3; 4] {
    [
        Point3::new(-x, -y, z),
        Point3::new(x, -y, z),
        Point3::new(x, y, z),
        Point3::new(-x, y, z),
    ]
}

/// The quadrilaterals between two circles of `n` points that start at the indices `low` and
/// `high`.
fn band(low: u32, high: u32, n: u32) -> impl Iterator<Item = Vec<u32>> {
    (0..n).map(move |i| {
        let next = (i + 1) % n;
        vec![low + i, low + next, high + next, high + i]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::Matrix;

    const ALL: [Primitive; 5] = [
        Primitive::Box {
            width: 1.0,
            depth: 2.0,
            height: 3.0,
        },
        Primitive::Cylinder {
            radius: 1.0,
            height: 2.0,
            segments: 64,
        },
        Primitive::Cylinder {
            radius: 1.0,
            height: 2.0,
            segments: 3,
        },
        Primitive::Sphere {
            radius: 1.0,
            segments: 64,
            rings: 32,
        },
        Primitive::Sphere {
            radius: 1.0,
            segments: 3,
            rings: 2,
        },
    ];

    #[test]
    fn solids_are_closed_face_out_and_have_their_volume() {
        // Two and three segments of a circle give the exact prism and bipyramid volumes.
        let triangle = 3.0 * 3.0_f64.sqrt() / 4.0;
        let volumes = [
            (6.0, 1e-12),
            (2.0 * PI, 0.02),
            (2.0 * triangle, 1e-12),
            (4.0 / 3.0 * PI, 0.02),
            (2.0 / 3.0 * triangle, 1e-12),
        ];
        for (primitive, (volume, error)) in ALL.into_iter().zip(volumes) {
            let mesh = primitive.mesh(7, &Limits::STRICT).unwrap();
            let edges = mesh.edges();
            assert_eq!((edges.border, edges.non_manifold), (0, 0), "{primitive:?}");
            // Euler: V - E + F = 2 for a closed body without holes.
            assert_eq!(
                mesh.vertices().len() + mesh.faces().len(),
                edges.all.len() + 2
            );
            let triangles = mesh
                .to_triangles(&Matrix::identity(), &Limits::STRICT)
                .unwrap();
            // Positive only when the faces point out.
            let found = arc_mesh::measure::volume(&triangles, &Limits::STRICT).unwrap();
            assert!(
                (found - volume).abs() / volume < error,
                "{primitive:?}: {found}"
            );
        }
    }

    #[test]
    fn another_size_keeps_every_identifier() {
        let of = |width| {
            let primitive = Primitive::Plane { width, depth: 1.0 };
            let mesh = primitive.mesh(7, &Limits::STRICT).unwrap();
            mesh.ids().collect::<Vec<_>>()
        };
        assert_eq!(of(1.0), of(5.0));
        assert_eq!(of(1.0).len(), 5);
    }
}
