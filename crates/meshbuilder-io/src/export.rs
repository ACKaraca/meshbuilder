//! Scene objects into mesh files.
//!
//! OBJ keeps the polygons, the texture coordinates and the materials, the latter in an MTL file
//! beside it. glTF keeps the hierarchy, the placements, normals, texture coordinates, materials,
//! cameras and the animation in one GLB file. STL and PLY hold the triangles in document coordinates.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "vectors of f64 and counts bounded by the limits of a mesh"
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, ObjectId, Result};
use arc_doc::Snapshot;
use arc_io_common::loss::{Direction, LossHeader, LossSummary};
use arc_io_mesh::{
    AlphaMode, Camera as FileCamera, Encoding, LossReport, Material as FileMaterial, MeshGroup,
    MeshPart, MeshScene, Node, Preserved, Projection, Transform, WriteOptions, gltf, ply, stl,
};
use arc_mesh::{AttributeKey, Channel, TriMeshBuilder};
use meshbuilder_model::PolyMesh;
use meshbuilder_model::animation::{Animation, Channel as Moving, is_animated, placement_at};
use meshbuilder_model::camera::{Camera, CameraKind};
use meshbuilder_model::edit::corner_normals;
use meshbuilder_model::material::{Material, SceneSettings, Surface, materials};
use meshbuilder_model::scene::{self, MeshData, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};

use crate::{
    ANIMATION_LOST, ATTRIBUTES_LOST, HIERARCHY_FLATTENED, MODIFIER_SKIPPED, PARAMETERS_DROPPED,
    Reason, TRIANGULATED, add_loss, codes, color,
};

/// The format of a mesh file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// OBJ with polygons, one object per scene object, and an MTL file for materials.
    Obj,
    /// Binary STL.
    Stl,
    /// Binary PLY.
    Ply,
    /// Binary glTF.
    Glb,
}

impl Format {
    /// The format of the file extension of `path`.
    #[must_use]
    pub fn of_path(path: &std::path::Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "obj" => Some(Self::Obj),
            "stl" => Some(Self::Stl),
            "ply" => Some(Self::Ply),
            "glb" => Some(Self::Glb),
            _ => None,
        }
    }
}

/// A written mesh file.
#[derive(Debug, Clone, PartialEq)]
pub struct Export {
    /// The bytes of the file.
    pub bytes: Vec<u8>,
    /// The bytes of the MTL file of an OBJ file with materials.
    pub materials: Option<Vec<u8>>,
    /// The objects written.
    pub objects: usize,
    /// The triangles the faces make.
    pub triangles: usize,
    /// What the format could not hold.
    pub report: LossReport,
}

/// An object to write.
struct Item {
    id: ObjectId,
    object: SceneObject,
    /// The mesh the object draws, after its modifiers.
    mesh: Arc<PolyMesh>,
    world: Matrix,
}

impl Item {
    /// The material of each face: its own, else that of the object.
    fn material(&self, face: usize) -> Option<ObjectId> {
        let id = self.mesh.faces().get(face)?.0;
        let own = self.mesh.attributes().faces.get(&id);
        own.and_then(|a| a.material).or(self.object.material)
    }

    /// The texture coordinates of the corners of a face, if it has them.
    fn uv(&self, face: usize) -> Option<Vec<[f64; 2]>> {
        let (id, corners) = self.mesh.faces().get(face)?;
        let uv = &self.mesh.attributes().faces.get(id)?.uv;
        let known: HashMap<_, _> = uv.iter().copied().collect();
        corners
            .iter()
            .map(|v| {
                known
                    .get(&self.mesh.vertices().get(*v as usize)?.0)
                    .copied()
            })
            .collect()
    }
}

/// A loss: the reason, the object with its name and how often.
type Loss = (Reason, ObjectId, String, usize);

/// The objects `ids` as `format` can hold them, and what it cannot hold.
fn read(
    snapshot: &Snapshot,
    ids: Vec<ObjectId>,
    format: Format,
    limits: &Limits,
) -> Result<(Vec<Item>, Vec<ObjectId>, Vec<Loss>)> {
    let mut items = Vec::new();
    let mut losses = Vec::new();
    let mut cameras = Vec::new();
    for id in ids {
        let object = SceneObject::of(snapshot, id)?;
        if format == Format::Glb && object.camera.is_some() {
            cameras.push(id);
        }
        let Some(mesh_id) = object.mesh else {
            continue;
        };
        let primitive = matches!(
            MeshData::of(snapshot, mesh_id, limits)?,
            MeshData::Primitive(_) | MeshData::Generated(_)
        );
        let parameters = primitive || object.modifiers.iter().any(|m| m.enabled);
        let Some(drawn) = scene::evaluated(snapshot, id, limits)? else {
            continue;
        };
        let item = Item {
            id,
            world: scene::world_matrix(snapshot, id)?,
            object,
            mesh: Arc::clone(&drawn.mesh),
        };
        let name = item.object.name.clone();
        losses.push((
            PARAMETERS_DROPPED,
            id,
            name.clone(),
            usize::from(parameters),
        ));
        losses.push((MODIFIER_SKIPPED, id, name.clone(), drawn.problems.len()));
        if format != Format::Glb {
            let parent = !scene::ancestors(snapshot, id)?.is_empty();
            losses.push((HIERARCHY_FLATTENED, id, name.clone(), usize::from(parent)));
        }
        if format != Format::Obj {
            let polygons = item.mesh.faces().iter().filter(|(_, c)| c.len() > 3);
            losses.push((TRIANGULATED, id, name.clone(), polygons.count()));
        }
        if matches!(format, Format::Stl | Format::Ply) {
            let mut faces = 0..item.mesh.faces().len();
            let kept = faces.any(|f| item.material(f).is_some() || item.uv(f).is_some());
            losses.push((ATTRIBUTES_LOST, id, name, usize::from(kept)));
        }
        items.push(item);
    }
    Ok((items, cameras, losses))
}

/// Writes the scene objects `only`, or every one, as a file of `format`. Lengths are meters.
/// An OBJ file names the MTL file `library`.
///
/// # Errors
/// `mb.io.nothing_to_export` when no wanted object has a mesh, the errors of the model for an
/// object that cannot be placed and those of the writers.
pub fn export_mesh(
    snapshot: &Snapshot,
    only: Option<&[ObjectId]>,
    format: Format,
    library: &str,
    limits: &Limits,
) -> Result<Export> {
    let ids = match only {
        Some(ids) => ids.to_vec(),
        None => scene::objects(snapshot)?.into_keys().collect(),
    };
    let (items, cameras, mut losses) = read(snapshot, ids, format, limits)?;
    let triangles = items
        .iter()
        .flat_map(|i| i.mesh.faces())
        .map(|(_, c)| c.len().saturating_sub(2))
        .fold(0_usize, usize::saturating_add);
    if triangles == 0 {
        return Err(Error::new(codes::NOTHING_TO_EXPORT));
    }
    let materials = materials(snapshot)?;
    let mut mtl = None;
    let (bytes, mut report) = match format {
        Format::Obj => {
            let (bytes, library) = obj(&items, &materials, library)?;
            mtl = library;
            let report = LossReport {
                header: LossHeader::new("obj", "", Direction::Export, None),
                summary: LossSummary::default(),
                items: Vec::new(),
                truncated: false,
            };
            (bytes, report)
        }
        Format::Stl | Format::Ply => {
            let mut out = MeshScene::default();
            for item in &items {
                out.meshes.push(MeshPart {
                    name: item.object.name.clone(),
                    mesh: item.mesh.to_triangles(&item.world, limits)?,
                    material: None,
                    preserved: Preserved::default(),
                });
            }
            let mut options = WriteOptions::with_encoding(Encoding::BinaryLittleEndian);
            let written = if format == Format::Stl {
                stl::write(&out, &mut options)?
            } else {
                merged(&mut out, limits)?;
                ply::write(&out, &mut options)?
            };
            (written.bytes, written.report)
        }
        Format::Glb => glb(snapshot, &items, &cameras, &materials, limits)?,
    };
    losses.extend(still(snapshot, format)?);
    for (reason, id, name, count) in losses {
        add_loss(&mut report, reason, id, &name, count);
    }
    Ok(Export {
        bytes,
        materials: mtl,
        objects: items.len(),
        triangles,
        report,
    })
}

/// The animated values a file of `format` has no place for, of every object: one also moves with
/// those above it.
fn still(
    snapshot: &Snapshot,
    format: Format,
) -> Result<Vec<(crate::Reason, ObjectId, String, usize)>> {
    let mut lost = Vec::new();
    for id in scene::objects(snapshot)?.into_keys() {
        let object = SceneObject::of(snapshot, id)?;
        let animation = Animation::of(&object)?;
        let channels = animation.tracks.keys().filter(|channel| {
            format != Format::Glb || matches!(channel, Moving::Hidden | Moving::Fov)
        });
        lost.push((ANIMATION_LOST, id, object.name, channels.count()));
    }
    Ok(lost)
}

/// A PLY file holds one mesh: the parts of `scene` become one.
fn merged(scene: &mut MeshScene, limits: &Limits) -> Result<()> {
    if scene.meshes.len() < 2 {
        return Ok(());
    }
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for part in &scene.meshes {
        let base = u32::try_from(positions.len()).unwrap_or(u32::MAX);
        positions.extend_from_slice(part.mesh.positions());
        triangles.extend(
            part.mesh
                .triangles()
                .iter()
                .map(|t| t.map(|v| v.saturating_add(base))),
        );
    }
    let mesh = TriMeshBuilder::new(positions, triangles).build(limits)?;
    scene.meshes.truncate(1);
    if let Some(part) = scene.meshes.first_mut() {
        part.mesh = mesh;
        part.name.clear();
    }
    Ok(())
}

/// A name as one line of an OBJ or MTL file.
fn line(name: &str) -> String {
    let bad = |c: char| c.is_control() || matches!(c, '#' | '\\');
    name.replace(bad, "_").trim().to_owned()
}

/// The material used by faces without one in a file that has materials.
const NO_MATERIAL: &str = "default";

/// The OBJ file of `items` and, when any face has a material, its MTL file.
fn obj(
    items: &[Item],
    materials: &BTreeMap<ObjectId, Material>,
    library: &str,
) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
    let used: BTreeSet<ObjectId> = items
        .iter()
        .flat_map(|i| (0..i.mesh.faces().len()).filter_map(|f| i.material(f)))
        .collect();
    let mut taken = BTreeSet::from([NO_MATERIAL.to_owned()]);
    let mut names = BTreeMap::new();
    for id in &used {
        let wanted = materials
            .get(id)
            .map_or_else(String::new, |m| line(&m.name));
        let wanted = if wanted.is_empty() {
            "material".to_owned()
        } else {
            wanted
        };
        let mut name = wanted.clone();
        let mut number = 1_usize;
        while !taken.insert(name.clone()) {
            number = number.saturating_add(1);
            name = format!("{wanted} {number}");
        }
        names.insert(*id, name);
    }
    let mut out = String::new();
    // Writing into a string does not fail.
    if !used.is_empty() {
        let _ = writeln!(out, "mtllib {library}");
    }
    let (mut vertex, mut coordinate) = (1_usize, 1_usize);
    let mut plain = false;
    for item in items {
        let _ = writeln!(out, "o {}", line(&item.object.name));
        for (_, position) in item.mesh.vertices() {
            let p = item.world.point(position);
            if !p.iter().all(|c| c.is_finite()) {
                return Err(Error::new(
                    meshbuilder_model::error::codes::TRANSFORM_OUT_OF_RANGE,
                ));
            }
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        let mut faces: Vec<(Option<ObjectId>, usize)> = (0..item.mesh.faces().len())
            .map(|f| (item.material(f), f))
            .collect();
        faces.sort_unstable();
        let mut current = None;
        for (material, f) in faces {
            if !used.is_empty() && current != Some(material) {
                let name = material.and_then(|m| names.get(&m));
                plain |= name.is_none();
                let _ = writeln!(out, "usemtl {}", name.map_or(NO_MATERIAL, String::as_str));
                current = Some(material);
            }
            let Some((_, corners)) = item.mesh.faces().get(f) else {
                continue;
            };
            let uv = item.uv(f);
            let mut text = Vec::with_capacity(corners.len());
            for (at, &v) in corners.iter().enumerate() {
                let v = vertex.saturating_add(v as usize);
                if let Some([x, y]) = uv.as_ref().and_then(|uv| uv.get(at)) {
                    let _ = writeln!(out, "vt {x} {y}");
                    text.push(format!("{v}/{coordinate}"));
                    coordinate = coordinate.saturating_add(1);
                } else {
                    text.push(v.to_string());
                }
            }
            // A mirrored face turns over, so it still faces out.
            if item.world.is_mirrored() {
                text.reverse();
            }
            let _ = writeln!(out, "f {}", text.join(" "));
        }
        vertex = vertex.saturating_add(item.mesh.vertices().len());
    }
    if used.is_empty() {
        return Ok((out.into_bytes(), None));
    }
    let mut mtl = String::new();
    let default = plain.then(|| (NO_MATERIAL, Surface::default()));
    let own = names
        .iter()
        .filter_map(|(id, name)| Some((name.as_str(), materials.get(id)?.surface.clone())));
    for (name, s) in own.chain(default) {
        let [r, g, b] = s.color;
        let [er, eg, eb] = s.color.map(|c| c * s.emission);
        let _ = write!(
            mtl,
            "newmtl {name}\nKd {r} {g} {b}\nd {}\nKe {er} {eg} {eb}\nPm {}\nPr {}\n",
            s.opacity, s.metallic, s.roughness
        );
    }
    Ok((out.into_bytes(), Some(mtl.into_bytes())))
}

/// From the Z-up coordinates of a document to the Y-up ones of glTF.
fn up_y(v: Vector3) -> Vector3 {
    Vector3::new(v.x, v.z, -v.y)
}

/// From the Y-up coordinates of glTF back to those of a document.
fn up_z(v: Vector3) -> Vector3 {
    Vector3::new(v.x, -v.z, v.y)
}

/// The column-major matrix of a node for the placement `local` of an object.
fn node_matrix(local: &Matrix) -> [f32; 16] {
    let origin = local.point(&Point3::origin()).coords;
    let column = |axis: Vector3| {
        let image = local.point(&Point3::from(up_z(axis))).coords - origin;
        up_y(image)
    };
    let columns = [
        column(Vector3::x()),
        column(Vector3::y()),
        column(Vector3::z()),
        up_y(origin),
    ];
    let mut out = [0.0; 16];
    for (i, slot) in (0_usize..).zip(&mut out) {
        let (c, r) = (i / 4, i % 4);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "glTF holds single precision"
        )]
        let value = columns
            .get(c)
            .and_then(|v| v.get(r))
            .copied()
            .unwrap_or(0.0) as f32;
        *slot = if i == 15 { 1.0 } else { value };
    }
    out
}

/// One primitive being filled: the corners as vertices of their own where they differ.
#[derive(Default)]
struct Primitive {
    positions: Vec<Point3>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    triangles: Vec<[u32; 3]>,
    known: HashMap<(u32, [u32; 3], [u32; 2]), u32>,
}

/// The parts of the mesh of `item`, one per material, with normals and texture coordinates.
fn primitives(
    item: &Item,
    material_names: &BTreeMap<ObjectId, String>,
    limits: &Limits,
) -> Result<Vec<MeshPart>> {
    let normals = corner_normals(&item.mesh);
    let mut groups: BTreeMap<(Option<ObjectId>, bool), Primitive> = BTreeMap::new();
    for (f, (_, corners)) in item.mesh.faces().iter().enumerate() {
        let uv = item.uv(f);
        let group = groups.entry((item.material(f), uv.is_some())).or_default();
        for triangle in item.mesh.triangulate_face(corners) {
            let mut out = [0; 3];
            for (slot, v) in out.iter_mut().zip(triangle) {
                let at = corners.iter().position(|c| *c == v).unwrap_or(0);
                let normal = normals.get(f).and_then(|n| n.get(at));
                let normal = up_y(normal.copied().unwrap_or_else(Vector3::z));
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "glTF holds single precision"
                )]
                let normal = [normal.x as f32, normal.y as f32, normal.z as f32];
                // glTF counts the second coordinate from the top.
                let at = uv.as_ref().and_then(|uv| uv.get(at));
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "glTF holds single precision"
                )]
                let at = at.map_or([0.0; 2], |&[x, y]| [x as f32, (1.0 - y) as f32]);
                let key = (v, normal.map(f32::to_bits), at.map(f32::to_bits));
                let next = u32::try_from(group.positions.len()).unwrap_or(u32::MAX);
                *slot = *group.known.entry(key).or_insert_with(|| {
                    let position = item.mesh.vertices().get(v as usize).map(|v| v.1);
                    let position = position.unwrap_or_else(Point3::origin);
                    group.positions.push(Point3::from(up_y(position.coords)));
                    group.normals.push(normal);
                    group.uvs.push(at);
                    next
                });
            }
            group.triangles.push(out);
        }
    }
    groups
        .into_iter()
        .map(|((material, has_uv), group)| {
            let mut builder = TriMeshBuilder::new(group.positions, group.triangles)
                .channel(AttributeKey::Normal, Channel::Vec3(group.normals));
            if has_uv {
                builder = builder.channel(AttributeKey::Uv(0), Channel::Vec2(group.uvs));
            }
            Ok(MeshPart {
                name: String::new(),
                mesh: builder.build(limits)?,
                material: material.and_then(|m| material_names.get(&m).cloned()),
                preserved: Preserved::default(),
            })
        })
        .collect()
}

/// The parts of a node for the placement `p` of an object: translation, rotation as a quaternion
/// and scale. The rotation is the one about X, then Y, then Z of the document.
fn node_parts(p: &Placement) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let half = p.rotation * 0.5;
    let ((sx, cx), (sy, cy), (sz, cz)) = (half.x.sin_cos(), half.y.sin_cos(), half.z.sin_cos());
    let axis = up_y(Vector3::new(
        cz * cy * sx - sz * sy * cx,
        cz * sy * cx + sz * cy * sx,
        sz * cy * cx - cz * sy * sx,
    ));
    let w = cz * cy * cx + sz * sy * sx;
    // The turn between the two systems swaps Y and Z; a factor has no sign to turn over.
    let scale = [p.scale.x, p.scale.z, p.scale.y];
    let translation = up_y(p.translation.coords);
    (translation.into(), [axis.x, axis.y, axis.z, w], scale)
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "glTF holds single precision"
)]
fn singles<const N: usize>(values: [f64; N]) -> [f32; N] {
    values.map(|v| v as f32)
}

/// The camera `own` of an object for pictures of the shape `aspect`, width over height.
fn file_camera(name: &str, own: &Camera, aspect: f64) -> FileCamera {
    let [fov, high, wide, near, far, aspect] = singles([
        own.fov.0,
        own.height.0 / 2.0,
        own.height.0 / 2.0 * aspect,
        own.near.0,
        own.far.0,
        aspect,
    ]);
    FileCamera {
        name: name.to_owned(),
        projection: match own.kind {
            CameraKind::Perspective => Projection::Perspective {
                yfov: fov,
                aspect_ratio: Some(aspect),
                znear: near,
                zfar: Some(far),
            },
            CameraKind::Parallel => Projection::Orthographic {
                xmag: wide,
                ymag: high,
                znear: near,
                zfar: far,
            },
        },
        preserved: Preserved::default(),
    }
}

/// The most frames of an animation in a file, and the most values of all its channels.
const MAX_FRAMES: usize = 100_000;
const MAX_VALUES: usize = 50_000_000;

/// The numbers an animation refers to, behind those of the meshes in the file.
struct Numbers {
    data: Vec<u8>,
    start: usize,
    views: Vec<serde_json::Value>,
    accessors: Vec<serde_json::Value>,
    first: (usize, usize),
}

impl Numbers {
    /// Adds `values` as elements of the glTF type `kind`; the index of their accessor.
    fn add<const N: usize>(&mut self, kind: &str, values: &[[f32; N]]) -> usize {
        let offset = self.start.saturating_add(self.data.len());
        let part = |i: usize| values.iter().filter_map(move |v| v.get(i)).copied();
        let low: Vec<f32> = (0..N).map(|i| part(i).fold(f32::MAX, f32::min)).collect();
        let high: Vec<f32> = (0..N).map(|i| part(i).fold(f32::MIN, f32::max)).collect();
        for value in values.iter().flatten() {
            self.data.extend(value.to_le_bytes());
        }
        let end = self.start.saturating_add(self.data.len());
        self.accessors.push(serde_json::json!({
            "bufferView": self.first.0.saturating_add(self.views.len()),
            "componentType": 5126, "count": values.len(), "type": kind, "min": low, "max": high,
        }));
        self.views.push(serde_json::json!({
            "buffer": 0, "byteOffset": offset, "byteLength": end.saturating_sub(offset),
        }));
        self.first
            .1
            .saturating_add(self.accessors.len().saturating_sub(1))
    }
}

/// `glb` with the animation of the `moving` nodes, one key for every frame of the scene: the
/// writer of `arc-io-mesh` has no animations.
fn with_animation(
    glb: &[u8],
    moving: &[(usize, SceneObject)],
    settings: &SceneSettings,
) -> Result<Vec<u8>> {
    let invalid = || Error::new(arc_io_mesh::codes::MESH_WRITE_VALUE_INVALID);
    let frames: Vec<f64> = (settings.start..=settings.end)
        .take(MAX_FRAMES.saturating_add(1))
        .map(f64::from)
        .collect();
    let values = frames.len().saturating_mul(moving.len()).saturating_mul(10);
    if frames.len() > MAX_FRAMES || values > MAX_VALUES {
        return Err(
            Error::new(meshbuilder_model::error::codes::LIMIT_EXCEEDED).with_arg("what", "keys")
        );
    }
    let (mut document, rest) = gltf_json(glb).ok_or_else(invalid)?;
    let mut data = rest.get(8..).unwrap_or_default().to_vec();
    data.resize(data.len().next_multiple_of(4), 0);
    let count = |name: &str| {
        document
            .get(name)
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len)
    };
    let mut numbers = Numbers {
        start: data.len(),
        data: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
        first: (count("bufferViews"), count("accessors")),
    };
    let first = f64::from(settings.start);
    let rate = f64::from(settings.rate);
    let times: Vec<[f32; 1]> = frames
        .iter()
        .map(|f| singles([(f - first) / rate]))
        .collect();
    let times = numbers.add("SCALAR", &times);
    let (mut samplers, mut channels) = (Vec::new(), Vec::new());
    for (node, object) in moving {
        let mut parts = (Vec::new(), Vec::new(), Vec::new());
        let mut before = [0.0; 4];
        for frame in &frames {
            let (translation, mut turn, scale) = node_parts(&placement_at(object, *frame)?);
            // A quaternion and its negative are one rotation; the way to the nearer one is short.
            if turn.iter().zip(&before).map(|(a, b)| a * b).sum::<f64>() < 0.0 {
                turn = turn.map(|c| -c);
            }
            before = turn;
            parts.0.push(singles(translation));
            parts.1.push(singles(turn));
            parts.2.push(singles(scale));
        }
        for (path, output) in [
            ("translation", numbers.add("VEC3", &parts.0)),
            ("rotation", numbers.add("VEC4", &parts.1)),
            ("scale", numbers.add("VEC3", &parts.2)),
        ] {
            channels.push(serde_json::json!({
                "sampler": samplers.len(), "target": {"node": node, "path": path},
            }));
            samplers.push(serde_json::json!({
                "input": times, "output": output, "interpolation": "LINEAR",
            }));
        }
    }
    data.extend(numbers.data);
    let root = document.as_object_mut().ok_or_else(invalid)?;
    for (name, more) in [
        ("bufferViews", numbers.views),
        ("accessors", numbers.accessors),
        (
            "animations",
            vec![serde_json::json!({"channels": channels, "samplers": samplers})],
        ),
    ] {
        let list = root
            .entry(name)
            .or_insert_with(|| serde_json::json!([]))
            .as_array_mut()
            .ok_or_else(invalid)?;
        list.extend(more);
    }
    let buffer = root
        .get_mut("buffers")
        .and_then(|b| b.get_mut(0))
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(invalid)?;
    buffer.insert("byteLength".to_owned(), data.len().into());
    let mut chunk = u32::try_from(data.len())
        .map_err(|_| invalid())?
        .to_le_bytes()
        .to_vec();
    chunk.extend(b"BIN\0");
    chunk.extend(data);
    pack(glb, &document, &chunk)
}

/// The names of materials in a file, and the emissive color of those that have one by their index.
type Written = (BTreeMap<ObjectId, String>, Vec<(usize, [f64; 3])>);

/// Adds the materials `items` use to `file`.
fn file_materials(
    file: &mut MeshScene,
    items: &[Item],
    materials: &BTreeMap<ObjectId, Material>,
) -> Written {
    let used: BTreeSet<ObjectId> = items
        .iter()
        .flat_map(|i| (0..i.mesh.faces().len()).filter_map(|f| i.material(f)))
        .collect();
    let mut names = BTreeMap::new();
    let mut emissive = Vec::new();
    for (index, id) in used.iter().enumerate() {
        let Some(material) = materials.get(id) else {
            continue;
        };
        let s = &material.surface;
        let base = s.color.map(color::linear);
        // The writer finds a material by its name, so two of one name need another.
        let mut name = material.name.clone();
        while names.values().any(|n| *n == name) {
            name.push('_');
        }
        names.insert(*id, name.clone());
        #[allow(
            clippy::cast_possible_truncation,
            reason = "glTF holds single precision"
        )]
        let single = |v: f64| v as f32;
        let mut preserved = Preserved::default();
        if s.emission > 0.0 {
            emissive.push((index, base.map(|c| c * s.emission.min(1.0))));
            if s.emission > 1.0 {
                preserved.extensions = Some(
                    serde_json::json!({
                        "KHR_materials_emissive_strength": {"emissiveStrength": s.emission}
                    })
                    .to_string(),
                );
            }
        }
        let [r, g, b] = base.map(single);
        file.materials.push(FileMaterial {
            name,
            base_color_factor: Some([r, g, b, single(s.opacity)]),
            metallic_factor: Some(single(s.metallic)),
            roughness_factor: Some(single(s.roughness)),
            alpha_mode: (s.opacity < 1.0).then_some(AlphaMode::Blend),
            preserved,
            ..FileMaterial::default()
        });
    }
    (names, emissive)
}

/// The GLB file of `items` and `cameras`, with a node for each of them and for each object above
/// them.
fn glb(
    snapshot: &Snapshot,
    items: &[Item],
    cameras: &[ObjectId],
    materials: &BTreeMap<ObjectId, Material>,
    limits: &Limits,
) -> Result<(Vec<u8>, LossReport)> {
    let mut file = MeshScene::default();
    let (names, emissive) = file_materials(&mut file, items, materials);
    // The objects written and everything above them, so that each stays where it is.
    let mut nodes: BTreeMap<ObjectId, Option<&Item>> = BTreeMap::new();
    for item in items {
        for above in scene::ancestors(snapshot, item.id)? {
            nodes.entry(above).or_insert(None);
        }
        nodes.insert(item.id, Some(item));
    }
    for camera in cameras {
        for id in std::iter::once(*camera).chain(scene::ancestors(snapshot, *camera)?) {
            nodes.entry(id).or_insert(None);
        }
    }
    let (_, settings) = SceneSettings::of(snapshot)?;
    let aspect = f64::from(settings.width) / f64::from(settings.height);
    let mut lenses = Vec::new();
    let mut moving = Vec::new();
    let index: BTreeMap<ObjectId, usize> = nodes.keys().copied().zip(0..).collect();
    let mut children = vec![Vec::new(); nodes.len()];
    for (&id, &at) in &index {
        match scene::ancestors(snapshot, id)?.first() {
            Some(parent) => {
                if let Some(list) = index.get(parent).and_then(|p| children.get_mut(*p)) {
                    list.push(at);
                }
            }
            None => file.roots.push(at),
        }
    }
    let own = nodes.len();
    for (at, ((id, item), mut children)) in nodes.into_iter().zip(children).enumerate() {
        let object = SceneObject::of(snapshot, id)?;
        if let Some(camera) = Camera::of(&object)?.filter(|_| cameras.contains(&id)) {
            // A camera of the file looks along its own Z axis, which is Y of a turned node: it has
            // a node of its own that turns back.
            children.push(own.saturating_add(lenses.len()));
            let turn = std::f64::consts::FRAC_1_SQRT_2;
            lenses.push(Node {
                transform: Transform::Trs {
                    translation: [0.0; 3],
                    rotation: singles([-turn, 0.0, 0.0, turn]),
                    scale: [1.0; 3],
                },
                camera: Some(file.cameras.len()),
                ..Node::default()
            });
            file.cameras
                .push(file_camera(&object.name, &camera, aspect));
        }
        let mesh = match item {
            Some(item) => {
                let first = file.meshes.len();
                file.meshes.extend(primitives(item, &names, limits)?);
                file.mesh_groups.push(MeshGroup {
                    name: object.name.clone(),
                    primitives: (first..file.meshes.len()).collect(),
                    preserved: Preserved::default(),
                });
                Some(file.mesh_groups.len().saturating_sub(1))
            }
            None => None,
        };
        file.nodes.push(Node {
            name: object.name.clone(),
            transform: if is_animated(&object) {
                let (translation, rotation, scale) = node_parts(&object.placement);
                Transform::Trs {
                    translation: singles(translation),
                    rotation: singles(rotation),
                    scale: singles(scale),
                }
            } else {
                Transform::Matrix(node_matrix(&object.placement.matrix()))
            },
            mesh,
            children,
            ..Node::default()
        });
        if is_animated(&object) {
            moving.push((at, object));
        }
    }
    file.nodes.extend(lenses);
    let mut options = WriteOptions::with_encoding(Encoding::BinaryLittleEndian);
    let written = gltf::write(&file, &mut options)?;
    let bytes = if emissive.is_empty() {
        written.bytes
    } else {
        with_emission(&written.bytes, &emissive)?
    };
    let bytes = if moving.is_empty() {
        bytes
    } else {
        with_animation(&bytes, &moving, &settings)?
    };
    Ok((bytes, written.report))
}

/// The JSON of a GLB file or of a glTF file.
pub(crate) fn gltf_json(bytes: &[u8]) -> Option<(serde_json::Value, &[u8])> {
    if !bytes.starts_with(b"glTF") {
        return Some((serde_json::from_slice(bytes).ok()?, &[]));
    }
    let length = u32::from_le_bytes(bytes.get(12..16)?.try_into().ok()?);
    let end = 20_usize.checked_add(usize::try_from(length).ok()?)?;
    let json = serde_json::from_slice(bytes.get(20..end)?).ok()?;
    Some((json, bytes.get(end..)?))
}

/// `glb` with the emissive color of the materials, which the writer of `arc-io-mesh` leaves out.
fn with_emission(glb: &[u8], emissive: &[(usize, [f64; 3])]) -> Result<Vec<u8>> {
    let invalid = || Error::new(arc_io_mesh::codes::MESH_WRITE_VALUE_INVALID);
    let (mut document, rest) = gltf_json(glb).ok_or_else(invalid)?;
    for (index, factor) in emissive {
        let material = document
            .get_mut("materials")
            .and_then(|m| m.get_mut(index))
            .and_then(serde_json::Value::as_object_mut)
            .ok_or_else(invalid)?;
        material.insert("emissiveFactor".to_owned(), serde_json::json!(factor));
    }
    pack(glb, &document, rest)
}

/// A GLB file with the head of `glb`, the JSON of `document` and the chunks in `rest`.
fn pack(glb: &[u8], document: &serde_json::Value, rest: &[u8]) -> Result<Vec<u8>> {
    let invalid = || Error::new(arc_io_mesh::codes::MESH_WRITE_VALUE_INVALID);
    let mut json = serde_json::to_vec(document).map_err(|_| invalid())?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let total = 20_usize
        .saturating_add(json.len())
        .saturating_add(rest.len());
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(glb.get(..8).ok_or_else(invalid)?);
    for length in [total, json.len()] {
        out.extend_from_slice(&u32::try_from(length).map_err(|_| invalid())?.to_le_bytes());
    }
    out.extend_from_slice(glb.get(16..20).ok_or_else(invalid)?);
    out.extend_from_slice(&json);
    out.extend_from_slice(rest);
    Ok(out)
}
