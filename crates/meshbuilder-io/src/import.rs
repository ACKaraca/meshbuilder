//! Mesh files into scene objects: one object per part of the file, or per drawn part of a node
//! of a glTF scene, at the place the file gives it.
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
use std::path::Path;

use arc_base::id::Identifier;
use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Permission, Registry, UndoBehavior};
use arc_doc::Header;
use arc_io_common::loss::{Outcome, Reason, Severity};
use arc_io_mesh::{LossReport, MeshScene, ReadOptions, ReadOutput, Transform};
use arc_io_mesh::{gltf, obj, ply, stl};
use meshbuilder_model::identity::{IdSpace, Inputs};
use meshbuilder_model::mesh::newell;
use meshbuilder_model::scene::{MESH, MeshData, OBJECT, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};
use meshbuilder_model::{ComponentId, PolyMesh, scene};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Message, add_loss, codes};

/// The identifier of the import command.
pub const IMPORT_MESH: &str = "meshbuilder.file.import_mesh";

/// How far the cosine between the normals of two triangles may be from one for them to lie in
/// one plane: files store coordinates with about seven digits.
const FLAT: f64 = 1.0e-6;
/// The largest cosine between two sides of a joined face: a corner of less than about two
/// degrees, or a straight one, is no corner.
const STRAIGHT: f64 = 0.9994;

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
    /// OBJ; its material library is not read.
    Obj,
    /// STL, text or binary.
    Stl,
    /// PLY, text or binary.
    Ply,
    /// glTF as one file: GLB, or JSON with its data inside.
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

/// One object of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The name; empty when the file gives none.
    pub name: String,
    /// The welded mesh in document coordinates, without identifiers.
    vertices: Vec<Point3>,
    faces: Vec<Vec<u32>>,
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

/// The parts of `scene` with their names and places: those the nodes of its hierarchy draw, or
/// every one for a file without nodes.
fn placed(scene: &MeshScene) -> Vec<(String, usize, Matrix)> {
    if scene.nodes.is_empty() {
        let parts = scene.meshes.iter().enumerate();
        return parts
            .map(|(index, part)| (part.name.clone(), index, Matrix::identity()))
            .collect();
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
            let parts = group.primitives.iter();
            out.extend(parts.map(|part| (name.clone(), *part, matrix)));
        }
        pending.extend(node.children.iter().rev().map(|child| (*child, matrix)));
    }
    out
}

/// `triangles` with the pairs that make a flat convex face of four corners joined, the squarest
/// first, and the number of pairs.
fn join(points: &[Point3], triangles: &[[u32; 3]]) -> (Vec<Vec<u32>>, usize) {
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
        if n.dot(&m) < 1.0 - FLAT {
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
    let mut joined: BTreeMap<usize, Option<[u32; 4]>> = BTreeMap::new();
    let mut count = 0_usize;
    for (_, first, second, ring) in pairs {
        if !joined.contains_key(&first) && !joined.contains_key(&second) {
            joined.insert(first, Some(ring));
            joined.insert(second, None);
            count = count.saturating_add(1);
        }
    }
    let faces = triangles
        .iter()
        .enumerate()
        .filter_map(|(index, triangle)| match joined.get(&index) {
            None => Some(triangle.to_vec()),
            Some(ring) => ring.map(Vec::from),
        });
    (faces.collect(), count)
}

/// The objects of `scene`, placed by `outer`.
fn parts_of(scene: &MeshScene, outer: &Matrix, join_triangles: bool) -> Vec<Part> {
    let mut out = Vec::new();
    for (name, index, matrix) in placed(scene) {
        let Some(part) = scene.meshes.get(index) else {
            continue;
        };
        let matrix = outer.after(&matrix);
        let mut vertices: Vec<Point3> = Vec::new();
        let mut known: HashMap<[u64; 3], u32> = HashMap::new();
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
        let mut seen = BTreeSet::new();
        let triangles: Vec<[u32; 3]> = part
            .mesh
            .triangles()
            .iter()
            .filter_map(|corners| {
                let at = |v: u32| welded.get(v as usize).copied();
                let [a, b, c] = *corners;
                let [a, b, c] = [at(a)?, at(b)?, at(c)?];
                let turned = if matrix.is_mirrored() {
                    [a, c, b]
                } else {
                    [a, b, c]
                };
                let mut key = turned;
                key.sort_unstable();
                (a != b && b != c && c != a && seen.insert(key)).then_some(turned)
            })
            .collect();
        let skipped = part.mesh.triangle_count().saturating_sub(triangles.len());
        let (faces, joined) = if join_triangles {
            join(&vertices, &triangles)
        } else {
            (triangles.iter().map(|t| t.to_vec()).collect(), 0)
        };
        if faces.is_empty() {
            continue;
        }
        let material = usize::from(part.material.is_some());
        out.push(Part {
            name,
            vertices,
            faces,
            joined,
            skipped,
            attributes: part.mesh.channels().len().saturating_add(material),
        });
    }
    out
}

impl Part {
    /// The mesh with identifiers that derive from the mesh object `id`.
    fn mesh(&self, id: ObjectId, limits: &Limits) -> Result<PolyMesh> {
        let mut ids = IdSpace::default();
        let mut next = |n: u32| ids.derive(id.as_u128(), Inputs::Ordered(&[]), n);
        let vertices = (0..)
            .zip(&self.vertices)
            .map(|(n, p)| Ok((next(n)?, *p)))
            .collect::<Result<Vec<(ComponentId, Point3)>>>()?;
        let first = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
        let faces = (first..)
            .zip(&self.faces)
            .map(|(n, corners)| Ok((next(n)?, corners.clone())))
            .collect::<Result<Vec<_>>>()?;
        PolyMesh::new(vertices, faces, limits)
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

fn read(ctx: &Context<'_>, path: &Path, format: ImportFormat) -> Result<ReadOutput> {
    let io = |e| Error::new(arc_command::error::codes::PATH_IO).with_source(e);
    let limits = *ctx.limits();
    let mut bytes = Vec::new();
    // One byte more than the limit lets the reader refuse a file that is too long.
    ctx.open_read(path)?
        .take(limits.input_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    ctx.checkpoint()?;
    let mut options = ReadOptions::with_limits(limits);
    match format {
        ImportFormat::Obj => obj::read(&bytes, None, &mut options),
        ImportFormat::Stl => stl::read(&bytes, &mut options),
        ImportFormat::Ply => ply::read(&bytes, &mut options),
        // shortcut: files beside the glTF file are not opened, resolve them inside the read roots
        // when glTF files in several parts are common.
        ImportFormat::Gltf => gltf::read(&bytes, |_| None, &mut options),
    }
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
    let ReadOutput { scene, mut report } = read(ctx, path, format)?;
    let up = p.up.unwrap_or(match format {
        ImportFormat::Gltf => UpAxis::Y,
        _ => UpAxis::Z,
    });
    let [x, y, z] = [Vector3::x(), Vector3::y(), Vector3::z()].map(|v| v * p.unit);
    let outer = match up {
        UpAxis::Y => Matrix::new([x, z, -y], Vector3::zeros()),
        UpAxis::Z => Matrix::new([x, y, z], Vector3::zeros()),
    };
    let parts = parts_of(&scene, &outer, p.join_triangles);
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
    let mut made = Vec::with_capacity(parts.len());
    let (mut vertices, mut faces) = (0_usize, 0_usize);
    for part in parts {
        let wanted = part.name.trim();
        let wanted = if wanted.is_empty() { &stem } else { wanted };
        let name = free_name(&mut taken, wanted);
        let (mesh_id, id): (ObjectId, ObjectId) = (ctx.new_id(), ctx.new_id());
        let mesh = part.mesh(mesh_id, &limits)?;
        vertices = vertices.saturating_add(mesh.vertices().len());
        faces = faces.saturating_add(mesh.faces().len());
        for (reason, count) in [
            (TRIANGLES_JOINED, part.joined),
            (FACES_SKIPPED, part.skipped),
            (ATTRIBUTES_DROPPED, part.attributes),
        ] {
            add_loss(&mut report, reason, id, &name, count);
        }
        let object = SceneObject {
            name,
            placement: Placement::default(),
            mesh: Some(mesh_id),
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
