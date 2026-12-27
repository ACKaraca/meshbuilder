//! Mesh files into scene objects: one object per part of the file, or per node of a glTF scene
//! that draws something, at the place the file gives it, with its materials and texture
//! coordinates. Other files are read only from the folder of the file.
//!
//! The readers of `arc-io-mesh` give triangles. Corners at the same place become one vertex, and
//! two triangles that lie in one plane and form a convex face of four corners become that face,
//! so that the loops and rings of a modeled mesh come back.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "the operators here work on vectors of f64, which cannot overflow or panic"
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Component, Path};

use arc_base::id::Identifier;
use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Permission, Registry, UndoBehavior};
use arc_doc::Header;
use arc_io_common::loss::{Outcome, Reason, Severity};
use arc_io_mesh::{AlphaMode, LossReport, MeshScene, ReadOptions, ReadOutput, Transform};
use arc_io_mesh::{gltf, obj, ply, stl};
use meshbuilder_model::attributes::{Attributes, FaceAttributes};
use meshbuilder_model::identity::{IdSpace, Inputs};
use meshbuilder_model::material::{self, Material, Surface};
use meshbuilder_model::mesh::newell;
use meshbuilder_model::scene::{MATERIAL, MESH, MeshData, OBJECT, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};
use meshbuilder_model::{ComponentId, PolyMesh, scene};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::export::gltf_json;
use crate::{Message, add_loss, codes, color};

/// The identifier of the import command.
pub const IMPORT_MESH: &str = "meshbuilder.file.import_mesh";

/// How far the cosine between the normals of two triangles may be from one for them to lie in
/// one plane: files store coordinates with about seven digits.
const FLAT: f64 = 1.0e-6;
/// The largest cosine between two sides of a joined face: a corner of less than about two
/// degrees, or a straight one, is no corner.
const STRAIGHT: f64 = 0.9994;
/// The most material libraries read for one OBJ file.
const MAX_LIBRARIES: usize = 16;

const TRIANGLES_JOINED: Reason = Reason {
    code: "mb.io.triangles_joined",
    outcome: Outcome::Approximated,
    severity: Severity::Info,
    message_id: "mb-io-triangles-joined",
};
const FACES_SKIPPED: Reason = Reason {
    code: "mb.io.faces_skipped",
    outcome: Outcome::Dropped,
    severity: Severity::Warning,
    message_id: "mb-io-faces-skipped",
};
const ATTRIBUTES_DROPPED: Reason = Reason {
    code: "mb.io.attributes_dropped",
    outcome: Outcome::Dropped,
    severity: Severity::Info,
    message_id: "mb-io-attributes-dropped",
};

/// The format of a file to import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportFormat {
    /// OBJ with the material libraries it names, from its folder.
    Obj,
    /// STL, text or binary.
    Stl,
    /// PLY, text or binary.
    Ply,
    /// glTF: GLB, or JSON with its data inside or in files in its folder.
    Gltf,
}

impl ImportFormat {
    /// The format of the file extension of `path`.
    #[must_use]
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "obj" => Some(Self::Obj),
            "stl" => Some(Self::Stl),
            "ply" => Some(Self::Ply),
            "gltf" | "glb" => Some(Self::Gltf),
            _ => None,
        }
    }
}

/// The axis that points up in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpAxis {
    /// Y, as glTF defines it.
    Y,
    /// Z, as in the documents of MeshBuilder.
    Z,
}

/// A face of a file: its corners, its material and the texture coordinates of the corners.
#[derive(Debug, Clone, PartialEq)]
struct Face {
    corners: Vec<u32>,
    material: Option<String>,
    uv: Option<Vec<[f64; 2]>>,
}

/// One object of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The name; empty when the file gives none.
    pub name: String,
    /// The welded mesh in document coordinates, without identifiers.
    vertices: Vec<Point3>,
    faces: Vec<Face>,
    joined: usize,
    skipped: usize,
    attributes: usize,
}

/// The map of a node of a glTF file into its parent.
fn matrix_of(transform: &Transform) -> Matrix {
    match transform {
        Transform::Matrix(m) => {
            let [ax, ay, az, _, bx, by, bz, _, cx, cy, cz, _, x, y, z, _] = m.map(f64::from);
            let axes = [[ax, ay, az], [bx, by, bz], [cx, cy, cz]].map(Vector3::from);
            Matrix::new(axes, Vector3::new(x, y, z))
        }
        Transform::Trs {
            translation,
            rotation,
            scale,
        } => {
            let [x, y, z, w] = rotation.map(f64::from);
            let axis = Vector3::new(x, y, z);
            // The image of `v` under the unit quaternion.
            let turned = |v: Vector3| {
                let t = axis.cross(&v) * 2.0;
                v + t * w + axis.cross(&t)
            };
            let [sx, sy, sz] = scale.map(f64::from);
            let columns = [
                turned(Vector3::x()) * sx,
                turned(Vector3::y()) * sy,
                turned(Vector3::z()) * sz,
            ];
            Matrix::new(columns, Vector3::from(translation.map(f64::from)))
        }
    }
}

/// The objects of `scene` with their names and places: what each node of its hierarchy draws.
/// Without nodes, the parts of one name in a row are one object, as an OBJ file starts a part at
/// each change of material.
fn placed(scene: &MeshScene) -> Vec<(String, Vec<usize>, Matrix)> {
    if scene.nodes.is_empty() {
        let mut out: Vec<(String, Vec<usize>, Matrix)> = Vec::new();
        for (index, part) in scene.meshes.iter().enumerate() {
            match out.last_mut() {
                Some((name, parts, _)) if *name == part.name && !name.is_empty() => {
                    parts.push(index);
                }
                _ => out.push((part.name.clone(), vec![index], Matrix::identity())),
            }
        }
        return out;
    }
    let mut out = Vec::new();
    // The reader refuses a node that is reached twice, so this ends.
    let mut pending: Vec<(usize, Matrix)> = scene
        .roots
        .iter()
        .rev()
        .map(|root| (*root, Matrix::identity()))
        .collect();
    while let Some((index, outer)) = pending.pop() {
        let Some(node) = scene.nodes.get(index) else {
            continue;
        };
        let matrix = outer.after(&matrix_of(&node.transform));
        if let Some(group) = node.mesh.and_then(|m| scene.mesh_groups.get(m)) {
            let name = if node.name.is_empty() {
                &group.name
            } else {
                &node.name
            };
            out.push((name.clone(), group.primitives.clone(), matrix));
        }
        pending.extend(node.children.iter().rev().map(|child| (*child, matrix)));
    }
    out
}

/// Faces as their corners, each with the triangles it was made from.
type Joined = Vec<(Vec<u32>, [usize; 2])>;

/// `triangles` with the pairs that make a flat convex face of four corners joined, the squarest
/// first, and the number of pairs. A pair is joined only if `alike` says so of its two triangles
/// and the two ends of the shared side. Each face comes with a triangle per corner that has it.
fn join(
    points: &[Point3],
    triangles: &[[u32; 3]],
    alike: impl Fn(usize, usize, [u32; 2]) -> bool,
) -> (Joined, usize) {
    let at = |v: u32| points.get(v as usize).copied().unwrap_or_default();
    let normals: Vec<Option<Vector3>> = triangles.iter().map(|t| newell(&t.map(at))).collect();
    // The triangles at each edge with the direction in which they run along it.
    let mut edges: BTreeMap<[u32; 2], Vec<(usize, bool)>> = BTreeMap::new();
    for (index, [a, b, c]) in triangles.iter().enumerate() {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let uses = edges.entry([*from.min(to), *from.max(to)]).or_default();
            uses.push((index, from < to));
        }
    }
    let mut pairs = Vec::new();
    for ([a, b], uses) in edges {
        let &[(first, forward), (second, back)] = uses.as_slice() else {
            continue;
        };
        if forward == back {
            continue;
        }
        let (first, second) = if forward {
            (first, second)
        } else {
            (second, first)
        };
        let normal = |i: usize| normals.get(i).copied().flatten();
        let (Some(n), Some(m)) = (normal(first), normal(second)) else {
            continue;
        };
        if n.dot(&m) < 1.0 - FLAT || !alike(first, second, [a, b]) {
            continue;
        }
        let across = |i: usize| {
            let corners = triangles.get(i)?;
            corners.iter().copied().find(|v| *v != a && *v != b)
        };
        let (Some(c), Some(d)) = (across(first), across(second)) else {
            continue;
        };
        let ring = [c, a, d, b];
        let [p, q, r, s] = ring.map(at);
        let sides = [q - p, r - q, s - r, p - s].map(|v| v.try_normalize(0.0));
        let [Some(e), Some(f), Some(g), Some(h)] = sides else {
            continue;
        };
        let turns = [(e, f), (f, g), (g, h), (h, e)];
        let worst = turns
            .iter()
            .map(|(u, v)| u.dot(v).abs())
            .fold(0.0, f64::max);
        if c != d && worst < STRAIGHT && turns.iter().all(|(u, v)| u.cross(v).dot(&n) > 0.0) {
            pairs.push((worst, first, second, ring));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: BTreeMap<usize, Option<([u32; 4], usize)>> = BTreeMap::new();
    let mut count = 0_usize;
    for (_, first, second, ring) in pairs {
        if !joined.contains_key(&first) && !joined.contains_key(&second) {
            joined.insert(first, Some((ring, second)));
            joined.insert(second, None);
            count = count.saturating_add(1);
        }
    }
    let faces = triangles
        .iter()
        .enumerate()
        .filter_map(|(index, triangle)| match joined.get(&index) {
            None => Some((triangle.to_vec(), [index, index])),
            Some(pair) => pair.map(|(ring, other)| (ring.to_vec(), [index, other])),
        });
    (faces.collect(), count)
}

/// A triangle of a file, welded: its vertices, its part and the places of its corners there.
struct Triangle {
    corners: [u32; 3],
    part: usize,
    from: [u32; 3],
}

impl Triangle {
    /// The texture coordinates of the file at the welded vertex `v`.
    fn uv(&self, scene: &MeshScene, v: u32) -> Option<[f64; 2]> {
        let at = self.corners.iter().position(|c| *c == v)?;
        let at = *self.from.get(at)?;
        let uv = scene.meshes.get(self.part)?.mesh.uv_set(0)?;
        Some(uv.get(at as usize)?.map(f64::from))
    }
}

/// The objects of `scene`, placed by `outer`; `flip` turns texture coordinates that count from
/// the top.
fn parts_of(scene: &MeshScene, outer: &Matrix, join_triangles: bool, flip: bool) -> Vec<Part> {
    let mut out = Vec::new();
    for (name, parts, matrix) in placed(scene) {
        let matrix = outer.after(&matrix);
        let mut vertices: Vec<Point3> = Vec::new();
        let mut known: HashMap<[u64; 3], u32> = HashMap::new();
        let mut seen = BTreeSet::new();
        let mut triangles: Vec<Triangle> = Vec::new();
        let (mut given, mut attributes) = (0_usize, 0_usize);
        for index in parts {
            let Some(part) = scene.meshes.get(index) else {
                continue;
            };
            let welded: Vec<u32> = part
                .mesh
                .positions()
                .iter()
                .map(|p| {
                    // Zero is added so that the negative zero is the same place.
                    let key = [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits());
                    *known.entry(key).or_insert_with(|| {
                        vertices.push(matrix.point(p));
                        u32::try_from(vertices.len().saturating_sub(1)).unwrap_or(u32::MAX)
                    })
                })
                .collect();
            given = given.saturating_add(part.mesh.triangle_count());
            triangles.extend(part.mesh.triangles().iter().filter_map(|from| {
                let at = |v: u32| welded.get(v as usize).copied();
                let [a, b, c] = if matrix.is_mirrored() {
                    [from[0], from[2], from[1]]
                } else {
                    *from
                };
                let corners = [at(a)?, at(b)?, at(c)?];
                let mut key = corners;
                key.sort_unstable();
                let [x, y, z] = corners;
                (x != y && y != z && z != x && seen.insert(key)).then_some(Triangle {
                    corners,
                    part: index,
                    from: [a, b, c],
                })
            }));
            let kept = |k: &&arc_mesh::AttributeKey| {
                !matches!(
                    k,
                    arc_mesh::AttributeKey::Normal | arc_mesh::AttributeKey::Uv(0)
                )
            };
            let channels = part.mesh.channels().keys().filter(kept).count();
            attributes = attributes.saturating_add(channels);
        }
        let skipped = given.saturating_sub(triangles.len());
        let material = |t: &Triangle| scene.meshes.get(t.part).and_then(|p| p.material.clone());
        let corners: Vec<[u32; 3]> = triangles.iter().map(|t| t.corners).collect();
        let (faces, joined) = if join_triangles {
            // Only triangles of one look join.
            join(&vertices, &corners, |a, b, ends| {
                let (Some(a), Some(b)) = (triangles.get(a), triangles.get(b)) else {
                    return false;
                };
                material(a) == material(b) && ends.iter().all(|&v| a.uv(scene, v) == b.uv(scene, v))
            })
        } else {
            let single = corners.iter().enumerate();
            let single = single.map(|(i, t)| (t.to_vec(), [i, i]));
            (single.collect(), 0)
        };
        if faces.is_empty() {
            continue;
        }
        let faces = faces
            .into_iter()
            .map(|(corners, from)| {
                let from = from.map(|i| triangles.get(i));
                let uv = corners
                    .iter()
                    .map(|&v| {
                        let [x, y] = from.iter().flatten().find_map(|t| t.uv(scene, v))?;
                        Some([x, if flip { 1.0 - y } else { y }])
                    })
                    .collect();
                let [first, _] = from;
                Face {
                    material: first.and_then(material),
                    corners,
                    uv,
                }
            })
            .collect();
        out.push(Part {
            name,
            vertices,
            faces,
            joined,
            skipped,
            attributes,
        });
    }
    out
}

impl Part {
    /// The mesh with identifiers that derive from the mesh object `id`. `materials` gives the
    /// material objects by the names of the file; `shared` is the one of the whole object.
    fn mesh(
        &self,
        id: ObjectId,
        materials: &BTreeMap<String, ObjectId>,
        shared: Option<ObjectId>,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        let mut ids = IdSpace::default();
        let mut next = |n: u32| ids.derive(id.as_u128(), Inputs::Ordered(&[]), n);
        let vertices = (0..)
            .zip(&self.vertices)
            .map(|(n, p)| Ok((next(n)?, *p)))
            .collect::<Result<Vec<(ComponentId, Point3)>>>()?;
        let first = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
        let mut attributes = Attributes::default();
        let faces = (first..)
            .zip(&self.faces)
            .map(|(n, face)| {
                let id = next(n)?;
                let own = face.material.as_ref().and_then(|m| materials.get(m));
                let uv = face.uv.iter().flat_map(|uv| face.corners.iter().zip(uv));
                attributes.set_face(
                    id,
                    FaceAttributes {
                        material: own.copied().filter(|m| Some(*m) != shared),
                        uv: uv
                            .filter_map(|(v, uv)| Some((vertices.get(*v as usize)?.0, *uv)))
                            .collect(),
                        ..FaceAttributes::default()
                    },
                );
                Ok((id, face.corners.clone()))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(PolyMesh::new(vertices, faces, limits)?.with_attributes(attributes))
    }

    /// The material of every face, when they all have the same one.
    fn shared(&self, materials: &BTreeMap<String, ObjectId>) -> Option<ObjectId> {
        let of = |face: &Face| {
            face.material
                .as_ref()
                .and_then(|m| materials.get(m))
                .copied()
        };
        let first = self.faces.first().and_then(of);
        first.filter(|_| self.faces.iter().all(|f| of(f) == first))
    }
}

const fn one() -> f64 {
    1.0
}

const fn yes() -> bool {
    true
}

/// Parameters of [`IMPORT_MESH`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// The file to read, inside the session's read roots.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The format; by default the one the extension of the path names.
    #[serde(default)]
    pub format: Option<ImportFormat>,
    /// The axis that points up in the file: by default Y for glTF and Z for the others, which do
    /// not say.
    #[serde(default)]
    pub up: Option<UpAxis>,
    /// The length of one unit of the file in meters; 1 by default.
    #[serde(default = "one")]
    pub unit: f64,
    /// Whether two triangles that make a flat face of four corners are joined.
    #[serde(default = "yes")]
    pub join_triangles: bool,
}

/// What [`IMPORT_MESH`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Imported {
    /// The new scene objects, which are selected afterwards.
    pub objects: Vec<IdParam>,
    /// Their vertices.
    pub vertices: usize,
    /// Their faces.
    pub faces: usize,
    /// The loss report.
    pub report: serde_json::Value,
}

/// The bytes of the file at `path`, inside the session's read roots. One byte more than the
/// limit lets a reader refuse a file that is too long.
fn contents(ctx: &Context<'_>, path: &Path) -> Result<Vec<u8>> {
    let io = |e| Error::new(arc_command::error::codes::PATH_IO).with_source(e);
    let mut bytes = Vec::new();
    ctx.open_read(path)?
        .take(ctx.limits().input_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    Ok(bytes)
}

/// The text of a URI with its `%20` and the like written out.
fn decoded(uri: &str) -> Option<String> {
    let mut bytes = uri.bytes();
    let mut out = Vec::with_capacity(uri.len());
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            let text = std::str::from_utf8(&digits).ok()?;
            out.push(u8::from_str_radix(text, 16).ok()?);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

/// The file `name` in the folder of `path`; nothing outside that folder.
fn beside(ctx: &Context<'_>, path: &Path, name: &str) -> Option<Vec<u8>> {
    let name = Path::new(name);
    let plain = name
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !plain {
        return None;
    }
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file = folder.join(name);
    // A link may lead elsewhere.
    let inside = file
        .canonicalize()
        .ok()?
        .starts_with(folder.canonicalize().ok()?);
    inside.then(|| contents(ctx, &file).ok()).flatten()
}

/// The material libraries an OBJ file names, one after the other.
fn libraries(ctx: &Context<'_>, path: &Path, obj: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let names = obj
        .split(|b| *b == b'\n')
        .filter_map(|line| line.trim_ascii().strip_prefix(b"mtllib "))
        .filter_map(|name| std::str::from_utf8(name.trim_ascii()).ok());
    let mut seen = BTreeSet::new();
    for name in names.take(MAX_LIBRARIES) {
        if seen.insert(name)
            && let Some(library) = beside(ctx, path, name)
        {
            out.extend(library);
            out.push(b'\n');
        }
    }
    out
}

/// A file read into triangles, with what its materials look like.
struct Source {
    output: ReadOutput,
    looks: BTreeMap<String, Surface>,
}

fn read(ctx: &Context<'_>, path: &Path, format: ImportFormat) -> Result<Source> {
    let limits = *ctx.limits();
    let bytes = contents(ctx, path)?;
    ctx.checkpoint()?;
    let mut options = ReadOptions::with_limits(limits);
    let mut looks = BTreeMap::new();
    let output = match format {
        ImportFormat::Obj => {
            let library = libraries(ctx, path, &bytes);
            let library = (!library.is_empty()).then_some(library.as_slice());
            let output = obj::read(&bytes, library, &mut options)?;
            looks = mtl_looks(&output.scene, library.unwrap_or_default());
            output
        }
        ImportFormat::Stl => stl::read(&bytes, &mut options)?,
        ImportFormat::Ply => ply::read(&bytes, &mut options)?,
        ImportFormat::Gltf => {
            let resolve = |uri: &str| {
                (!uri.contains(':'))
                    .then(|| decoded(uri))
                    .flatten()
                    .and_then(|name| beside(ctx, path, &name))
            };
            let output = gltf::read(&bytes, resolve, &mut options)?;
            looks = gltf_looks(&output.scene, &bytes);
            output
        }
    };
    Ok(Source { output, looks })
}

/// A part from 0 to 1, or `or` for what is no number.
fn part_of(value: f64, or: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        or
    }
}

/// How the materials of an OBJ file look. `Pm`, `Pr` and `Ke`, which the reader leaves out, are
/// read from the text of the libraries.
fn mtl_looks(scene: &MeshScene, library: &[u8]) -> BTreeMap<String, Surface> {
    let mut looks: BTreeMap<String, Surface> = BTreeMap::new();
    for material in &scene.materials {
        let mut look = Surface::default();
        if let Some(color) = material.diffuse {
            look.color = color.map(|c| part_of(c.into(), 0.0));
        }
        look.opacity = part_of(material.opacity.map_or(1.0, f64::from), 1.0);
        looks.insert(material.name.clone(), look);
    }
    let mut name = String::new();
    for line in String::from_utf8_lossy(library).lines() {
        let Some((key, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        if key == "newmtl" {
            rest.trim().clone_into(&mut name);
            continue;
        }
        let Some(look) = looks.get_mut(&name) else {
            continue;
        };
        let numbers = rest
            .split_whitespace()
            .filter_map(|n| n.parse::<f64>().ok());
        let largest = numbers.filter(|n| n.is_finite()).fold(0.0, f64::max);
        match key {
            "Pm" => look.metallic = part_of(largest, look.metallic),
            "Pr" => look.roughness = part_of(largest, look.roughness),
            "Ke" => {
                let color = look.color.iter().copied().fold(0.0, f64::max);
                if color > 0.0 {
                    look.emission = (largest / color).clamp(0.0, 1000.0);
                }
            }
            _ => {}
        }
    }
    looks
}

/// How the materials of a glTF file look, the emission read from its JSON, which the reader
/// leaves out.
fn gltf_looks(scene: &MeshScene, bytes: &[u8]) -> BTreeMap<String, Surface> {
    let json = gltf_json(bytes).map(|(json, _)| json);
    let listed = json.as_ref().and_then(|j| j.get("materials"));
    let mut looks = BTreeMap::new();
    for (index, material) in scene.materials.iter().enumerate() {
        let base = material.base_color_factor.unwrap_or([1.0; 4]);
        let [r, g, b, a] = base.map(|c| part_of(c.into(), 1.0));
        let mut look = Surface {
            color: [r, g, b].map(color::srgb),
            opacity: if material.alpha_mode == Some(AlphaMode::Blend) {
                a
            } else {
                1.0
            },
            // glTF takes metal and matt when a file says nothing.
            metallic: part_of(material.metallic_factor.map_or(1.0, f64::from), 1.0),
            roughness: part_of(material.roughness_factor.map_or(1.0, f64::from), 1.0),
            emission: 0.0,
        };
        let entry = listed.and_then(|m| m.get(index));
        let glow = entry
            .and_then(|m| m.get("emissiveFactor"))
            .and_then(serde_json::Value::as_array)
            .map_or(0.0, |f| {
                f.iter()
                    .filter_map(serde_json::Value::as_f64)
                    .fold(0.0, f64::max)
            });
        let strength = entry
            .and_then(|m| m.pointer("/extensions/KHR_materials_emissive_strength/emissiveStrength"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let color = [r, g, b].into_iter().fold(0.0, f64::max);
        if color > 0.0 {
            look.emission = (glow * strength / color).clamp(0.0, 1000.0);
        }
        looks.insert(material.name.clone(), look);
    }
    looks
}

/// The material objects for the materials that faces of `parts` name: one of the document with
/// the same name and look, else a new one.
fn create_materials(
    ctx: &mut Context<'_>,
    parts: &[Part],
    looks: &BTreeMap<String, Surface>,
) -> Result<BTreeMap<String, ObjectId>> {
    let used: BTreeSet<&String> = parts
        .iter()
        .flat_map(|p| p.faces.iter().filter_map(|f| f.material.as_ref()))
        .collect();
    let existing = material::materials(ctx.txn()?.snapshot())?;
    let mut out = BTreeMap::new();
    for name in used {
        let Some(surface) = looks.get(name) else {
            continue;
        };
        let surface = surface.clone();
        // What the export writes for faces without a material.
        if name == "default" && surface == Surface::default() {
            continue;
        }
        let mut short = name.as_str();
        while short.len() as u64 > scene::NAME_BYTES {
            let mut chars = short.chars();
            chars.next_back();
            short = chars.as_str();
        }
        let wanted = Material {
            name: short.to_owned(),
            surface,
        };
        let same = |m: &Material| m.name == wanted.name && close(&m.surface, &wanted.surface);
        let found = existing.iter().find(|(_, m)| same(m)).map(|(id, _)| *id);
        let id = match found {
            Some(id) => id,
            None => {
                let id = ctx.new_id();
                ctx.txn()?
                    .create(MATERIAL, id, Header::default(), wanted.values())?;
                id
            }
        };
        out.insert(name.clone(), id);
    }
    Ok(out)
}

/// Whether two looks differ by no more than the single precision of a file.
fn close(a: &Surface, b: &Surface) -> bool {
    let list = |s: &Surface| {
        let [r, g, b] = s.color;
        [r, g, b, s.roughness, s.metallic, s.opacity, s.emission]
    };
    list(a)
        .iter()
        .zip(list(b))
        .all(|(a, b)| (a - b).abs() < 1.0e-5)
}

/// `wanted`, with the first free number when it is in `taken`; the result is taken as well.
fn free_name(taken: &mut BTreeMap<String, usize>, wanted: &str) -> String {
    let mut name = wanted.to_owned();
    let mut number = taken.get(wanted).copied().unwrap_or(1);
    while taken.contains_key(&name) {
        number = number.saturating_add(1);
        name = format!("{wanted} {number}");
    }
    taken.insert(wanted.to_owned(), number);
    taken.entry(name.clone()).or_insert(1);
    name
}

fn import(ctx: &mut Context<'_>, p: ImportParams) -> Result<Imported> {
    ctx.checkpoint()?;
    let path = Path::new(&p.path);
    let format = p
        .format
        .or_else(|| ImportFormat::of_path(path))
        .ok_or_else(|| Error::new(codes::IMPORT_FORMAT_UNKNOWN))?;
    if !(p.unit.is_finite() && p.unit > 0.0) {
        return Err(Error::new(codes::UNIT_INVALID));
    }
    let Source { output, looks } = read(ctx, path, format)?;
    let ReadOutput { scene, mut report } = output;
    let up = p.up.unwrap_or(match format {
        ImportFormat::Gltf => UpAxis::Y,
        _ => UpAxis::Z,
    });
    let [x, y, z] = [Vector3::x(), Vector3::y(), Vector3::z()].map(|v| v * p.unit);
    let outer = match up {
        UpAxis::Y => Matrix::new([x, z, -y], Vector3::zeros()),
        UpAxis::Z => Matrix::new([x, y, z], Vector3::zeros()),
    };
    let flip = format == ImportFormat::Gltf;
    let parts = parts_of(&scene, &outer, p.join_triangles, flip);
    if parts.is_empty() {
        return Err(Error::new(codes::NOTHING_TO_IMPORT));
    }
    ctx.checkpoint()?;
    let limits = *ctx.limits();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut taken = BTreeMap::new();
    for (id, parent) in scene::objects(ctx.txn()?.snapshot())? {
        if parent.is_none() {
            let name = SceneObject::of(ctx.txn()?.snapshot(), id)?.name;
            taken.insert(name, 1);
        }
    }
    let materials = create_materials(ctx, &parts, &looks)?;
    let textured =
        |m: &arc_io_mesh::Material| !m.textures.is_empty() || m.base_color_texture.is_some();
    let textures = scene.materials.iter().filter(|m| textured(m)).count();
    let mut made = Vec::with_capacity(parts.len());
    let (mut vertices, mut faces) = (0_usize, 0_usize);
    for part in parts {
        let wanted = part.name.trim();
        let wanted = if wanted.is_empty() { &stem } else { wanted };
        let name = free_name(&mut taken, wanted);
        let (mesh_id, id): (ObjectId, ObjectId) = (ctx.new_id(), ctx.new_id());
        let shared = part.shared(&materials);
        let mesh = part.mesh(mesh_id, &materials, shared, &limits)?;
        vertices = vertices.saturating_add(mesh.vertices().len());
        faces = faces.saturating_add(mesh.faces().len());
        for (reason, count) in [
            (TRIANGLES_JOINED, part.joined),
            (FACES_SKIPPED, part.skipped),
            (
                ATTRIBUTES_DROPPED,
                part.attributes
                    .saturating_add(if made.is_empty() { textures } else { 0 }),
            ),
        ] {
            add_loss(&mut report, reason, id, &name, count);
        }
        let object = SceneObject {
            name,
            placement: Placement::default(),
            mesh: Some(mesh_id),
            material: shared,
            ..SceneObject::default()
        };
        let txn = ctx.txn()?;
        let values = MeshData::Edited(mesh).values();
        txn.create(MESH, mesh_id, Header::default(), values)?;
        txn.create(OBJECT, id, Header::default(), object.values())?;
        made.push(id);
    }
    ctx.set_selection(made.clone())?;
    ctx.set_selection_after(made.clone());
    Ok(Imported {
        objects: made.into_iter().map(IdParam).collect(),
        vertices,
        faces,
        report: report_value(&mut report, path)?,
    })
}

fn report_value(report: &mut LossReport, path: &Path) -> Result<serde_json::Value> {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    report.header.file_name = Some(file.into_owned());
    report.header.application = Some("meshbuilder".to_owned());
    report.header.application_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    serde_json::to_value(report)
        .map_err(|e| Error::new(arc_command::error::codes::RESULT_INVALID).with_source(e))
}

const LABEL: Message = Message {
    message_id: "mb-io-import-mesh",
};
const DESCRIPTION: Message = Message {
    message_id: "mb-io-import-mesh-description",
};

/// Registers [`IMPORT_MESH`]: permission classes `edit` and `file_read`, undoable.
pub(crate) fn register(registry: &mut Registry) -> Result<()> {
    registry.register(
        CommandSpec::new(
            IMPORT_MESH,
            LABEL.message_id,
            DESCRIPTION.message_id,
            import,
        )
        .with_positional(["path"])
        .with_example(serde_json::json!({"path": "part.obj"}))
        .with_undo(UndoBehavior::Undoable)
        .with_permissions([Permission::Edit, Permission::FileRead]),
    )
}
