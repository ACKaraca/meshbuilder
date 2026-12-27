//! What the viewport draws of a scene object: its faces shaded and its edges as lines, both
//! placed by the object and its parents. The result of a running tool is drawn in place of the
//! mesh of the document, and what is picked in a color of its own.

use std::collections::BTreeMap;

use arc_base::math::Point3;
use arc_base::{Cancel, Color, Limits, ObjectId, Result};
use arc_doc::events::Changes;
use arc_doc::{Object, Snapshot};
use arc_gpu::Extraction;
use arc_gpu::scene::{
    LineItem, LinePath, LineStyle, LineWidth, MeshInstance, MeshItem, RenderItem,
};
use arc_mesh::{AttributeKey, Channel, TriMeshBuilder};
use meshbuilder_model::animation::visible_at;
use meshbuilder_model::attributes::edge_key;
use meshbuilder_model::camera::{Camera, CameraKind};
use meshbuilder_model::material::{Material, SceneSettings, Surface, materials};
use meshbuilder_model::modifier::Refers;
use meshbuilder_model::scene::{self, MATERIAL, MESH, OBJECT, SceneObject};
use meshbuilder_model::{ComponentId, PolyMesh};
use meshbuilder_ui::live::{Display, Edited, Live};
use meshbuilder_ui::pick::Mode;

use crate::shade::{Corners, corners};

/// The color of edges (sRGB).
const EDGE: [u8; 4] = [30, 34, 40, 255];
/// The color of edges without faces, which shows on a dark and a light background (sRGB).
const WIRE: [u8; 4] = [128, 140, 156, 255];
/// The opacity of faces that show what is behind them.
const SEE_THROUGH: u8 = 90;
/// The color of what is picked (sRGB).
const PICKED: [u8; 4] = [255, 145, 30, 255];
/// The width of edges in pixels, of picked ones and of the dots of vertices.
const EDGE_PX: f32 = 1.5;
const PICKED_PX: f32 = 3.0;
const VERTEX_PX: f32 = 6.0;
/// The most edges or vertices drawn of one object.
// shortcut: a denser mesh shows no edges, draw them in the shader when dense meshes are common.
const MAX_EDGES: usize = 100_000;
/// The offset of `to` from `from` as GPU coordinates.
#[allow(
    clippy::cast_possible_truncation,
    reason = "render data is f32 relative to an origin"
)]
fn offset(from: &Point3, to: &Point3) -> [f32; 3] {
    let d = to - from;
    [d.x as f32, d.y as f32, d.z as f32]
}

/// The color of a surface as the viewport shows it.
// shortcut: the viewport shows color, opacity and glow only; roughness and metal show in a
// rendered picture.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a part of 1 as a byte"
)]
fn color_of(surface: &Surface) -> [u8; 4] {
    let byte = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = surface.color.map(|c| byte(c + surface.emission * 0.2 * c));
    [r, g, b, byte(surface.opacity.max(0.05))]
}

/// The faces by the color they are drawn in.
fn colored(
    mesh: &PolyMesh,
    corners: &Corners,
    edited: Option<&Edited>,
    own: Option<ObjectId>,
    materials: &BTreeMap<ObjectId, Material>,
) -> BTreeMap<[u8; 4], Vec<[u32; 3]>> {
    let mut out: BTreeMap<[u8; 4], Vec<[u32; 3]>> = BTreeMap::new();
    let color = |id: &ComponentId| {
        if edited.is_some_and(|e| e.picked.faces.contains(id)) {
            return PICKED;
        }
        let face = mesh.attributes().faces.get(id);
        let material = face.and_then(|f| f.material).or(own);
        let material = material.and_then(|m| materials.get(&m));
        material.map_or_else(|| color_of(&Surface::default()), |m| color_of(&m.surface))
    };
    for ((id, _), triangles) in mesh.faces().iter().zip(&corners.faces) {
        out.entry(color(id)).or_default().extend(triangles);
    }
    out
}

/// The render data of the scene object `object`; a camera and an object without a mesh show as
/// lines.
///
/// # Errors
/// The errors of the model for an invalid object or mesh, and those of `arc-mesh`.
pub fn extract(
    live: &Live,
    snapshot: &Snapshot,
    object: &Object,
    _: &Cancel,
) -> Result<Extraction> {
    let limits = Limits::DEFAULT;
    let mut extraction = Extraction::default();
    if !visible_at(snapshot, object.id, f64::from(live.frame()))? {
        return Ok(extraction);
    }
    let Some(mesh) = live.mesh(snapshot, object.id, &limits)? else {
        return mark(live, snapshot, object, extraction);
    };
    let matrix = live.world_matrix(snapshot, object.id)?;
    let origin = matrix.point(&Point3::origin());
    let edited = live.edited().filter(|e| e.object == object.id);
    let own = SceneObject::read(&object.values)?.material;
    let display = live.display();
    let materials = materials(snapshot)?;
    // While components of a mesh with modifiers are picked, the surface is the result and the
    // mesh itself shows as its edges and the picked faces.
    let modified = live.modified(snapshot, object.id, &limits)?;
    let surfaces = [
        modified.as_ref().map(|result| (result, None)),
        Some((&mesh, edited.as_ref())),
    ];
    for (mesh, edited) in surfaces.into_iter().flatten() {
        let corners = corners(mesh, &matrix);
        let cage = modified.is_some() && edited.is_some();
        for (mut color, triangles) in colored(mesh, &corners, edited, own, &materials) {
            let hidden = (cage || display == Display::Wire) && color != PICKED;
            if triangles.is_empty() || hidden {
                continue;
            }
            if cage || display.shows_behind() {
                color[3] = color[3].min(SEE_THROUGH);
            }
            let normals = Channel::Vec3(corners.normals.clone());
            let part = TriMeshBuilder::new(corners.positions.clone(), triangles)
                .channel(AttributeKey::Normal, normals)
                .build(&limits)?;
            let geometry = extraction.add_geometry(part, origin);
            extraction.items.push(RenderItem::Mesh(MeshItem {
                geometry,
                origin,
                instances: vec![MeshInstance::new(Color::from_srgb8(color))],
            }));
        }
    }
    let vertices = mesh.vertices().iter();
    let points: Vec<[f32; 3]> = vertices
        .map(|(_, p)| offset(&origin, &matrix.point(p)))
        .collect();
    let mut lines = |paths: Vec<Vec<u32>>, color: [u8; 4], width: f32| {
        if paths.is_empty() || paths.len() > MAX_EDGES {
            return;
        }
        let path = |indices: Vec<u32>| LinePath {
            points: indices
                .iter()
                .filter_map(|v| points.get(*v as usize).copied())
                .collect(),
            closed: false,
        };
        extraction.items.push(RenderItem::Lines(LineItem {
            origin,
            paths: paths.into_iter().map(path).collect(),
            style: LineStyle {
                on_faces: true,
                ..LineStyle::round(LineWidth::Screen(width))
            },
            color: Color::from_srgb8(color),
        }));
    };
    let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
    let is_picked = |[a, b]: &[u32; 2]| {
        let Some(edited) = &edited else {
            return false;
        };
        let ends = id(*a).zip(id(*b));
        ends.is_some_and(|(a, b)| edited.picked.edges.contains(&edge_key([a, b])))
    };
    let (picked, plain): (Vec<_>, Vec<_>) = mesh.edges().all.into_iter().partition(is_picked);
    // The edges of an object being edited are its handles: they always show.
    if !matches!(display, Display::Surface | Display::Lit) || edited.is_some() {
        let color = if display == Display::Wire { WIRE } else { EDGE };
        lines(plain.into_iter().map(Vec::from).collect(), color, EDGE_PX);
    }
    lines(
        picked.into_iter().map(Vec::from).collect(),
        PICKED,
        PICKED_PX,
    );
    if let Some(edited) = edited.as_ref().filter(|e| e.mode == Mode::Vertex) {
        let every = (0..).zip(mesh.vertices());
        let (picked, plain): (Vec<_>, Vec<_>) =
            every.partition(|(_, (id, _))| edited.picked.vertices.contains(id));
        let dots = |list: Vec<(u32, &(ComponentId, Point3))>| {
            list.into_iter().map(|(v, _)| vec![v]).collect()
        };
        lines(dots(plain), EDGE, VERTEX_PX);
        lines(dots(picked), PICKED, VERTEX_PX * 1.4);
    }
    Ok(extraction)
}

/// Half the size of the cross of an object without a mesh, and how far in front of a camera its
/// frame is drawn, in meters.
const CROSS: f64 = 0.25;
const FRAME: f64 = 0.6;
/// The color of cameras and of objects without a mesh (sRGB).
const MARK: [u8; 4] = [245, 200, 90, 255];

/// Adds what stands for an object without a mesh: the frame of a camera, else a cross.
fn mark(
    live: &Live,
    snapshot: &Snapshot,
    object: &Object,
    mut extraction: Extraction,
) -> Result<Extraction> {
    let own = SceneObject::read(&object.values)?;
    let paths: Vec<Vec<[f64; 3]>> = if let Some(camera) = Camera::of(&own)? {
        let (_, settings) = SceneSettings::of(snapshot)?;
        let aspect = f64::from(settings.width) / f64::from(settings.height.max(1));
        let (half, back) = match camera.kind {
            CameraKind::Perspective => ((camera.fov.0 / 2.0).tan() * FRAME, 0.0),
            CameraKind::Parallel => (camera.height.0 / 2.0, 1.0),
        };
        let (x, y) = (half * aspect, half);
        let corners = [[-x, -y], [x, -y], [x, y], [-x, y]];
        let ring = corners.iter().chain(corners.first());
        let mut paths = vec![ring.map(|[x, y]| [*x, *y, -FRAME]).collect()];
        paths.extend(corners.map(|[x, y]| vec![[x * back, y * back, 0.0], [x, y, -FRAME]]));
        // The upper side has a tip.
        let tip = [[-x * 0.4, y * 1.1], [0.0, y * 1.5], [x * 0.4, y * 1.1]];
        let tip = tip.iter().chain(tip.first());
        paths.push(tip.map(|[x, y]| [*x, *y, -FRAME]).collect());
        paths
    } else {
        let c = CROSS;
        vec![
            vec![[-c, 0.0, 0.0], [c, 0.0, 0.0]],
            vec![[0.0, -c, 0.0], [0.0, c, 0.0]],
            vec![[0.0, 0.0, -c], [0.0, 0.0, c]],
        ]
    };
    let matrix = live.world_matrix(snapshot, object.id)?;
    let origin = matrix.point(&Point3::origin());
    let path = |points: Vec<[f64; 3]>| LinePath {
        points: points
            .into_iter()
            .map(|p| offset(&origin, &matrix.point(&Point3::from(p))))
            .collect(),
        closed: false,
    };
    extraction.items.push(RenderItem::Lines(LineItem {
        origin,
        paths: paths.into_iter().map(path).collect(),
        style: LineStyle::round(LineWidth::Screen(PICKED_PX * 0.7)),
        color: Color::from_srgb8(MARK),
    }));
    Ok(extraction)
}

/// The scene objects to draw again after `changes`: every object of a changed mesh and everything
/// below a changed object.
#[must_use]
pub fn dependents(snapshot: &Snapshot, changes: &Changes) -> Vec<ObjectId> {
    let Changes::Listed(types) = changes else {
        return Vec::new();
    };
    let changed = |wanted: &str| {
        types
            .iter()
            .filter(|(key, _)| key.as_str() == wanted)
            .flat_map(|(_, groups)| groups.modified.iter().chain(&groups.recreated))
            .copied()
            .collect::<std::collections::BTreeSet<ObjectId>>()
    };
    let meshes = changed(MESH);
    if types.keys().any(|key| key.as_str() == MATERIAL)
        && let Ok(objects) = scene::objects(snapshot)
    {
        return objects.into_keys().collect();
    }
    let mut out = scene::with_descendants(snapshot, changed(OBJECT)).unwrap_or_default();
    if let Ok(objects) = snapshot.iter_type(OBJECT)
        && !meshes.is_empty()
    {
        out.extend(
            objects
                .filter(|(_, o)| {
                    SceneObject::read(&o.values)
                        .ok()
                        .and_then(|o| o.mesh)
                        .is_some_and(|mesh| meshes.contains(&mesh))
                })
                .map(|(_, o)| o.id),
        );
    }
    let everything = scene::objects(snapshot).unwrap_or_default();
    // What refers to a changed object through a modifier, over several steps.
    let users: Vec<(ObjectId, ObjectId)> = everything
        .into_keys()
        .filter_map(|id| Some((id, SceneObject::of(snapshot, id).ok()?)))
        .flat_map(|(id, object)| {
            let refers = object
                .modifiers
                .into_iter()
                .map(|m| m.kind.settings().refers());
            let targets = refers.filter_map(|refers| match refers {
                Refers::Place(target) | Refers::Shape(target) => Some(target),
                Refers::Nowhere => None,
            });
            targets.map(move |target| (id, target)).collect::<Vec<_>>()
        })
        .collect();
    let mut redrawn = changed(OBJECT);
    redrawn.extend(&out);
    loop {
        let next = users
            .iter()
            .filter(|(user, target)| redrawn.contains(target) && !redrawn.contains(user))
            .map(|(user, _)| *user)
            .collect::<Vec<_>>();
        if next.is_empty() {
            break;
        }
        redrawn.extend(&next);
        out.extend(next);
    }
    out
}
