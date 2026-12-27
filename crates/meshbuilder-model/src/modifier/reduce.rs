//! Modifiers that join vertices, leave fewer faces or cut them into triangles.

use std::collections::{BTreeMap, HashMap};

use arc_base::math::Point3;
use arc_base::{Limits, ObjectId, Result, Tolerance};
use arc_mesh::simplify::{SimplifyOptions, simplify};
use arc_mesh::{AttributeKey, Channel, FaceGroup, SubObjectKey, TriMesh, TriMeshBuilder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{Build, corner_uv};
use super::{Modify, Other, check_corners, corner_count, within};
use crate::attributes::{FaceAttributes, Shading};
use crate::identity::Inputs;
use crate::mesh::PolyMesh;
use crate::operation::Length;
use crate::scene::MAX_SIZE;

/// Merges vertices that lie close together. Faces that vanish go, and so do two that then lie on
/// each other back to back.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Weld {
    /// The distance up to which vertices become one.
    pub distance: Length,
}

impl Default for Weld {
    fn default() -> Self {
        Self {
            distance: Length(0.001),
        }
    }
}

impl Modify for Weld {
    fn check(&self) -> Result<()> {
        within("distance", self.distance.0, 0.0, MAX_SIZE)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let mut build = Build::new(mesh, operation);
        build.keep_all();
        build.weld(self.distance.0, |_, _| true)?;
        build.finish(limits)
    }
}

/// Splits every face into triangles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Triangulate {}

impl Modify for Triangulate {
    fn check(&self) -> Result<()> {
        Ok(())
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        check_corners(corner_count(mesh).saturating_mul(3))?;
        let mut build = Build::new(mesh, operation);
        for (id, corners) in mesh.faces() {
            let attributes = mesh.attributes().face(*id);
            let uv: HashMap<u32, [f64; 2]> = corners
                .iter()
                .copied()
                .zip(corner_uv(&attributes))
                .collect();
            for (ordinal, triangle) in (0..).zip(mesh.triangulate_face(corners)) {
                let id = match ordinal {
                    0 => *id,
                    _ => build.derive(Inputs::Ordered(&[*id]), ordinal)?,
                };
                let uv = triangle.iter().filter_map(|v| uv.get(v).copied()).collect();
                build.add(id, triangle.to_vec(), &attributes, uv);
            }
        }
        build.finish(limits)
    }
}

/// Leaves fewer triangles where the shape changes least. Borders and the edges between
/// materials stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Decimate {
    /// The part of the triangles to keep.
    #[schemars(range(min = 0, max = 1))]
    pub ratio: f64,
}

impl Default for Decimate {
    fn default() -> Self {
        Self { ratio: 0.5 }
    }
}

/// What tells the parts of a mesh apart that decimating keeps apart.
type Look = (Option<ObjectId>, Shading);

impl Modify for Decimate {
    fn check(&self) -> Result<()> {
        within("ratio", self.ratio, 0.0, 1.0)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        check_corners(corner_count(mesh).saturating_mul(3))?;
        let (triangles, looks) = grouped(mesh, limits)?;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a part of a count"
        )]
        let target = (triangles.triangle_count() as f64 * self.ratio).round() as usize;
        let options = SimplifyOptions {
            target_triangles: Some(target.max(1)),
            max_error: None,
        };
        let less = simplify(&triangles, &options, &Tolerance::DEFAULT, limits)?;
        if less.collapses == 0 {
            return Ok(mesh.clone());
        }
        ungrouped(mesh, &less.mesh, &looks, operation, limits)
    }
}

fn place(p: &Point3) -> [u64; 3] {
    // Zero is added so that the negative zero is the same place.
    [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits())
}

/// The triangles of `mesh` in one group per look. A vertex with several texture coordinates is
/// there once for each.
fn grouped(mesh: &PolyMesh, limits: &Limits) -> Result<(TriMesh, Vec<Look>)> {
    let mut parts: BTreeMap<(Option<ObjectId>, u8), Vec<usize>> = BTreeMap::new();
    for (index, (id, _)) in mesh.faces().iter().enumerate() {
        let look = mesh.attributes().face(*id);
        let part = parts.entry((look.material, look.shading as u8));
        part.or_default().push(index);
    }
    let has_uv = mesh.attributes().faces.values().any(|f| !f.uv.is_empty());
    let mut corners: HashMap<(u32, [u32; 2]), u32> = HashMap::new();
    let (mut points, mut coordinates) = (Vec::new(), Vec::new());
    let (mut triangles, mut groups, mut looks) = (Vec::new(), Vec::new(), Vec::new());
    let index = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    for (material, faces) in parts {
        let start = index(triangles.len());
        let mut shading = Shading::Auto;
        for (id, ring) in faces.into_iter().filter_map(|f| mesh.faces().get(f)) {
            let attributes = mesh.attributes().face(*id);
            shading = attributes.shading;
            let uv: HashMap<u32, [f64; 2]> =
                ring.iter().copied().zip(corner_uv(&attributes)).collect();
            for triangle in mesh.triangulate_face(ring) {
                triangles.push(triangle.map(|v| {
                    #[allow(clippy::cast_possible_truncation, reason = "texture coordinates")]
                    let uv = uv.get(&v).map_or([0.0; 2], |uv| uv.map(|c| c as f32));
                    *corners.entry((v, uv.map(f32::to_bits))).or_insert_with(|| {
                        let p = mesh.vertices().get(v as usize).map(|(_, p)| *p);
                        points.push(p.unwrap_or_default());
                        coordinates.push(uv);
                        index(points.len() - 1)
                    })
                }));
            }
        }
        let group = index(looks.len());
        looks.push((material.0, shading));
        if index(triangles.len()) > start {
            groups.push(FaceGroup {
                start,
                end: index(triangles.len()),
                material: group,
                key: SubObjectKey {
                    object: None,
                    local: group,
                },
            });
        }
    }
    let mut builder = TriMeshBuilder::new(points, triangles);
    if has_uv {
        builder = builder.channel(AttributeKey::Uv(0), Channel::Vec2(coordinates));
    }
    builder = groups.into_iter().fold(builder, TriMeshBuilder::group);
    Ok((builder.build(limits)?, looks))
}

/// The polygon mesh of `triangles`, made from `mesh`. A vertex that stayed keeps its identifier.
fn ungrouped(
    mesh: &PolyMesh,
    triangles: &TriMesh,
    looks: &[Look],
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let mut build = Build::new(mesh, operation);
    let mut known: HashMap<[u64; 3], u32> = (0..)
        .zip(mesh.vertices())
        .map(|(v, (_, p))| (place(p), v))
        .collect();
    let mut vertices = Vec::with_capacity(triangles.vertex_count());
    // Even ordinals for vertices and odd ones for faces.
    for (ordinal, p) in (0..).step_by(2).zip(triangles.positions()) {
        vertices.push(match known.get(&place(p)) {
            Some(v) => *v,
            None => {
                let v = build.vertex(Inputs::Ordered(&[]), ordinal, *p)?;
                known.insert(place(p), v);
                v
            }
        });
    }
    let uv = triangles.uv_set(0).unwrap_or_default();
    for (index, corners) in (0..).zip(triangles.triangles()) {
        let look = triangles.group_of(index);
        let look = look.and_then(|g| looks.get(g.material as usize));
        let (material, shading) = look.copied().unwrap_or_default();
        let attributes = FaceAttributes {
            material,
            shading,
            uv: Vec::new(),
        };
        let uv = corners.iter().filter_map(|v| uv.get(*v as usize));
        let uv = uv.map(|uv| uv.map(f64::from)).collect();
        let ring: Vec<u32> = corners
            .iter()
            .filter_map(|v| vertices.get(*v as usize).copied())
            .collect();
        // Two vertices of the mesh at one place are one now.
        if matches!(ring.as_slice(), [a, b, c] if a != b && b != c && c != a) {
            let id = build.derive(Inputs::Ordered(&[]), 2 * index + 1)?;
            build.add(id, ring, &attributes, uv);
        }
    }
    build.finish(limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::id::Identifier;

    use super::super::subdivision::CatmullClark;
    use super::super::testing::{refused, run};
    use super::*;
    use crate::attributes::Attributes;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, volume};

    fn sphere() -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 48,
            rings: 24,
        };
        sphere.mesh(1, &LIMITS).unwrap()
    }

    #[test]
    fn close_vertices_become_one_and_a_mesh_without_any_stays() {
        assert_eq!(run(&Weld::default(), &cube()), cube());
        // A triangulated box with its corners torn apart comes back.
        let split = run(&Triangulate {}, &cube());
        let (mut vertices, mut faces) = (Vec::new(), Vec::new());
        for (id, corners) in split.faces() {
            let first = u32::try_from(vertices.len()).unwrap();
            for v in corners {
                let n = vertices.len() as u64;
                let p = split.vertices()[*v as usize].1;
                vertices.push((
                    crate::ComponentId(n),
                    p + arc_base::math::Vector3::x() * 1e-7,
                ));
            }
            faces.push((*id, vec![first, first + 1, first + 2]));
        }
        let torn = PolyMesh::new(vertices, faces, &LIMITS).unwrap();
        assert_eq!(torn.edges().border, 36);
        let out = run(&Weld::default(), &torn);
        assert_eq!(counts(&out), (8, 12, 0));
        assert_near(volume(&out), 8.0);
        let all = Weld {
            distance: Length(10.0),
        };
        assert_eq!(refused(&all, &cube()), "mb.model.mesh_empty");
    }

    #[test]
    fn half_the_triangles_keep_the_shape_the_border_and_the_materials() {
        let out = run(&Decimate::default(), &sphere());
        let before = sphere()
            .faces()
            .iter()
            .map(|(_, c)| c.len() - 2)
            .sum::<usize>();
        assert!(out.faces().len() <= before / 2 + 1);
        let change = volume(&sphere()) - volume(&out);
        assert!(change.abs() < 0.05, "{change}");
        assert_eq!(run(&Decimate { ratio: 1.0 }, &sphere()), sphere());

        let split = CatmullClark {
            levels: 4,
            simple: true,
        };
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        let grid = run(&split, &plane.mesh(1, &LIMITS).unwrap());
        let mut attributes = Attributes::default();
        let middle = |c: &[u32]| crate::edit::middle(&grid.corner_positions(c));
        for (id, corners) in grid.faces() {
            let uv = corners.iter().map(|v| {
                let (id, p) = grid.vertices()[*v as usize];
                (id, [p.x, p.y])
            });
            let face = FaceAttributes {
                material: (middle(corners).x > 0.0).then(|| ObjectId::from_u128(7)),
                uv: uv.collect(),
                ..FaceAttributes::default()
            };
            attributes.set_face(*id, face);
        }
        let border = grid.edges().border;
        let grid = grid.with_attributes(attributes);
        let out = run(&Decimate { ratio: 0.3 }, &grid);
        assert_eq!(counts(&out).2, border);
        assert!(out.faces().len() < 250, "{}", out.faces().len());
        for (id, corners) in out.faces() {
            let face = out.attributes().face(*id);
            let x = crate::edit::middle(&out.corner_positions(corners)).x;
            assert_eq!(face.material.is_some(), x > 0.0);
            for (v, (_, uv)) in corners.iter().zip(&face.uv) {
                let p = out.vertices()[*v as usize].1;
                assert!((p.x - uv[0]).abs() < 1e-6 && (p.y - uv[1]).abs() < 1e-6);
            }
            assert_eq!(face.uv.len(), 3);
        }
    }
}
