//! Pictures of a document without a window: what the camera of the scene sees at a frame.
//!
//! A [`Painter`] uploads the meshes once and then draws any number of frames, so a sequence of an
//! animation only moves what is there. The shading is the one of the viewport, without edges.
//!
//! The command [`PICTURE`] writes one such picture to a file, [`SEQUENCE`] one for each frame.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use arc_base::math::{Point3, Vector3};
use arc_base::{Color, Error, Limits, ObjectId, Result, Tolerance};
use arc_command::error::codes::{PARAMS_INVALID, PATH_IO};
use arc_command::{CommandSpec, Context, Permission, Registry, UndoBehavior};
use arc_doc::Snapshot;
use arc_geom::view::{Projection, ViewFrame};
use arc_gpu::scene::{MeshInstance, MeshItem, RenderItem};
use arc_gpu::{
    Corners, DisplayOverrides, FrameExtras, GeometryId, Gpu, GpuSettings, Image, Light, Lighting,
    Look, OverrideStyle, RenderSettings, Renderer, Scene, SceneLimits, SunLight, category_flags,
};
use arc_mesh::{AttributeKey, Channel, TriMeshBuilder};
use image::{ExtendedColorType, ImageEncoder};
use meshbuilder_model::animation::{MAX_FRAME, visible_at, world_matrix_at};
use meshbuilder_model::camera::{camera_of, scene_camera};
use meshbuilder_model::material::{MAX_SIDE, SceneSettings, Surface, materials};
use meshbuilder_model::scene::{self, SceneObject};
use meshbuilder_model::transform::Matrix;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::shade::corners;

/// The direction to the eye and the angle of view of a picture without a camera.
const TOWARD_EYE: [f64; 3] = [1.0, -1.4, 0.9];
const FOV: f64 = 0.6;
/// The room around the objects of such a picture, as a factor.
const ROOM: f64 = 1.05;
/// The category of transparent faces. An opacity below 1 is what makes the renderer blend them
/// over the others; the rest of their opacity is in their color.
const TRANSPARENT: u8 = 1;
const NEARLY: f32 = 0.999;

/// The light of pictures and of the lit view.
pub(crate) const DAYLIGHT: Light = Light {
    sunlight: Some(SunLight { sun: 1.0, sky: 1.0 }),
    shadows: 0.6,
    corners: Corners {
        strength: 0.5,
        radius: 0.3,
    },
    ..Light::DEFAULT
};

/// The faces of an object in one color.
struct Part {
    geometry: GeometryId,
    color: Color,
}

/// An object as it was uploaded: in the coordinates of the scene, at its place in the document.
struct Drawn {
    id: ObjectId,
    origin: Point3,
    /// From the coordinates of the scene back to those of the object.
    back: Matrix,
    parts: Vec<Part>,
}

/// Draws pictures of one snapshot.
pub struct Painter {
    snapshot: Snapshot,
    settings: SceneSettings,
    scene: Scene,
    renderer: Renderer,
    drawn: Vec<Drawn>,
    camera: Option<ObjectId>,
    view: Option<ViewFrame>,
}

impl std::fmt::Debug for Painter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painter")
            .field("objects", &self.drawn.len())
            .finish_non_exhaustive()
    }
}

/// A color of the document as bytes.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a part of 1 as a byte"
)]
fn bytes(color: [f64; 3]) -> [u8; 3] {
    color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The color of a surface.
// shortcut: color, opacity and glow only; roughness and metal show once arc-gpu shades them.
#[allow(clippy::cast_possible_truncation, reason = "a part of 1 as a single")]
fn color_of(surface: &Surface) -> Color {
    let [r, g, b] = bytes(surface.color.map(|c| c + surface.emission * 0.2 * c));
    Color {
        a: surface.opacity as f32,
        ..Color::from_srgb8([r, g, b, 255])
    }
}

/// The linear part of `m` as the three rows of an instance transform around the origin of an item.
#[allow(
    clippy::cast_possible_truncation,
    reason = "render data is f32 relative to an origin"
)]
fn rows(m: &Matrix) -> [[f32; 4]; 3] {
    let [x, y, z] = [Vector3::x(), Vector3::y(), Vector3::z()].map(|axis| m.vector(&axis));
    let row = |a: f64, b: f64, c: f64| [a as f32, b as f32, c as f32, 0.0];
    [row(x.x, y.x, z.x), row(x.y, y.y, z.y), row(x.z, y.z, z.z)]
}

impl Painter {
    /// Uploads every object of `snapshot`. The size, the background and the camera of the
    /// pictures are those of `settings`, which are [`SceneSettings::of`] the snapshot unless
    /// the caller wants others.
    ///
    /// # Errors
    /// The errors of the model for an invalid object or mesh, and the `gpu.*` errors.
    pub fn new(gpu: &Gpu, snapshot: &Snapshot, settings: SceneSettings) -> Result<Self> {
        let limits = Limits::DEFAULT;
        let mut scene = Scene::new(gpu, SceneLimits::DEFAULT)?;
        let looks: BTreeMap<ObjectId, Color> = materials(snapshot)?
            .iter()
            .map(|(id, material)| (*id, color_of(&material.surface)))
            .collect();
        let plain = color_of(&Surface::default());
        let mut drawn = Vec::new();
        for id in scene::objects(snapshot)?.into_keys() {
            let Some(drawn_as) = scene::evaluated(snapshot, id, &limits)? else {
                continue;
            };
            let mesh = &drawn_as.mesh;
            let own = SceneObject::of(snapshot, id)?.material;
            let world = scene::world_matrix(snapshot, id)?;
            let origin = world.point(&Point3::origin());
            let corners = corners(mesh, &world);
            let mut groups: BTreeMap<Option<ObjectId>, Vec<[u32; 3]>> = BTreeMap::new();
            for ((face, _), triangles) in mesh.faces().iter().zip(&corners.faces) {
                let face = mesh.attributes().faces.get(face);
                let material = face.and_then(|f| f.material).or(own);
                groups.entry(material).or_default().extend(triangles);
            }
            let mut parts = Vec::with_capacity(groups.len());
            for (material, triangles) in groups {
                if triangles.is_empty() {
                    continue;
                }
                let normals = Channel::Vec3(corners.normals.clone());
                let part = TriMeshBuilder::new(corners.positions.clone(), triangles)
                    .channel(AttributeKey::Normal, normals)
                    .build(&limits)?;
                parts.push(Part {
                    geometry: scene.add_geometry(&part, &origin)?,
                    color: material
                        .and_then(|m| looks.get(&m))
                        .copied()
                        .unwrap_or(plain),
                });
            }
            drawn.push(Drawn {
                id,
                origin,
                back: world.inverse()?,
                parts,
            });
        }
        Ok(Self {
            snapshot: snapshot.clone(),
            settings,
            scene,
            renderer: Renderer::new(gpu),
            drawn,
            camera: scene_camera(snapshot)?,
            view: None,
        })
    }

    /// Draws from `view` instead of the camera of the scene, for example what a window shows.
    pub fn set_view(&mut self, view: ViewFrame) {
        self.camera = None;
        self.view = Some(view);
    }

    /// The items of `object` at `frame`.
    fn items(&self, object: &Drawn, frame: f64) -> Result<Vec<RenderItem>> {
        if !visible_at(&self.snapshot, object.id, frame)? {
            return Ok(Vec::new());
        }
        let world = world_matrix_at(&self.snapshot, object.id, frame)?;
        let way = world.after(&object.back);
        let transform = rows(&way);
        let origin = way.point(&object.origin);
        let item = |part: &Part| {
            let mut instance = MeshInstance::new(part.color);
            instance.transform = transform;
            if part.color.a < 1.0 {
                instance.color.a = part.color.a / NEARLY;
                instance.flags = category_flags(instance.flags, TRANSPARENT);
            }
            RenderItem::Mesh(MeshItem {
                geometry: part.geometry,
                origin,
                instances: vec![instance],
            })
        };
        Ok(object.parts.iter().map(item).collect())
    }

    /// The picture at `frame`: 8-bit sRGB with straight alpha. Without a camera the view shows
    /// everything from the front right, and stays where it is for the frames after the first one.
    ///
    /// # Errors
    /// The errors of the animation and of the camera, and the `gpu.*` errors.
    pub fn paint(&mut self, frame: f64) -> Result<Image> {
        let mut changes = Vec::with_capacity(self.drawn.len());
        for object in &self.drawn {
            changes.push((object.id, self.items(object, frame)?));
        }
        self.scene.update(changes)?;
        let (width, height) = (self.settings.width, self.settings.height);
        let view = match (self.camera, self.view) {
            (Some(camera), _) => camera_of(&self.snapshot, camera, frame)?,
            (None, Some(view)) => view,
            (None, None) => {
                let view = self.overview(f64::from(width) / f64::from(height.max(1)))?;
                *self.view.insert(view)
            }
        };
        let [r, g, b] = bytes(self.settings.background);
        let alpha = if self.settings.transparent { 0 } else { 255 };
        let settings = RenderSettings {
            sample_count: 4,
            lighting: Lighting::Soft,
            look: Look {
                light: DAYLIGHT,
                ..Look::DEFAULT
            },
            background: Color::from_srgb8([r, g, b, alpha]),
            ..RenderSettings::DEFAULT
        };
        let overrides = DisplayOverrides {
            categories: vec![(TRANSPARENT, OverrideStyle::transparent(NEARLY))],
            ..DisplayOverrides::default()
        };
        let extras = FrameExtras {
            overrides: Some(&overrides),
            ..FrameExtras::default()
        };
        let mut image =
            self.renderer
                .render_with(&mut self.scene, &view, width, height, &settings, &extras)?;
        if self.settings.transparent {
            straighten(&mut image.rgba8);
        }
        Ok(image)
    }

    /// A view of everything that is drawn.
    fn overview(&self, aspect: f64) -> Result<ViewFrame> {
        let (center, radius) = self
            .scene
            .bounding_sphere(None)
            .unwrap_or((Point3::origin(), 1.0));
        let view = ViewFrame::new(
            center + Vector3::from(TOWARD_EYE),
            center,
            Vector3::z(),
            Projection::Perspective { vertical_fov: FOV },
            0.01,
            1000.0,
        )?;
        arc_gpu::navigation::zoom_to_sphere(
            &view,
            &center,
            radius * ROOM,
            aspect,
            &Tolerance::DEFAULT,
        )
    }
}

/// Over a transparent background the renderer leaves colors multiplied by their alpha, which a
/// PNG file does not have.
fn straighten(rgba8: &mut [u8]) {
    for pixel in rgba8.chunks_exact_mut(4) {
        let &mut [r, g, b, a] = pixel else {
            continue;
        };
        if a == 0 || a == 255 {
            continue;
        }
        let mut color = Color::from_srgb8([r, g, b, a]);
        color.r /= color.a;
        color.g /= color.a;
        color.b /= color.a;
        pixel.copy_from_slice(&color.to_srgb8());
    }
}

/// The PNG file of a picture.
///
/// # Errors
/// `cmd.path.io` when the picture cannot be encoded.
pub fn png(image: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &image.rgba8,
            image.width,
            image.height,
            ExtendedColorType::Rgba8,
        )
        .map_err(|_| Error::new(PATH_IO).with_detail("reason", "encoding"))?;
    Ok(out)
}

/// Draws a picture of the document into a PNG file.
pub const PICTURE: &str = "meshbuilder.render.picture";
/// Draws a picture of every frame into numbered files.
pub const SEQUENCE: &str = "meshbuilder.render.sequence";

/// A message of this crate.
struct Message {
    message_id: &'static str,
}

const LABEL: Message = Message {
    message_id: "mb-ui-picture",
};
const DESCRIPTION: Message = Message {
    message_id: "mb-ui-picture-description",
};
const SEQUENCE_LABEL: Message = Message {
    message_id: "mb-ui-sequence",
};
const SEQUENCE_DESCRIPTION: Message = Message {
    message_id: "mb-ui-sequence-description",
};

/// Where a picture is taken from, in scene coordinates: in perspective with `fov`, or parallel
/// with `height`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The place of the eye.
    pub eye: [f64; 3],
    /// The point in the middle of the picture.
    pub target: [f64; 3],
    /// The direction that is up in the picture.
    pub up: [f64; 3],
    /// The angle from the bottom to the top of the picture in radians.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
    /// The height in meters of what a parallel view shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}

impl View {
    fn frame(&self) -> Result<ViewFrame> {
        let projection = match (self.fov, self.height) {
            (Some(vertical_fov), None) => Projection::Perspective { vertical_fov },
            (None, Some(height)) => Projection::Orthographic { height },
            _ => return Err(Error::new(PARAMS_INVALID)),
        };
        let [eye, target] = [self.eye, self.target].map(Point3::from);
        let distance = (target - eye).norm();
        let (near, far) = (distance * 1e-3, distance * 1e3);
        ViewFrame::new(eye, target, Vector3::from(self.up), projection, near, far)
    }
}

/// Gives the parameters of [`PICTURE`] the view `camera` when neither they nor a camera of the
/// scene say where the picture is taken from: a window draws what it shows.
pub(crate) fn add_view(params: &mut Map<String, Value>, snapshot: &Snapshot, camera: &ViewFrame) {
    if params.contains_key("view") || !matches!(scene_camera(snapshot), Ok(None)) {
        return;
    }
    let (fov, height) = match camera.projection() {
        Projection::Perspective { vertical_fov } => (Some(vertical_fov), None),
        Projection::Orthographic { height } => (None, Some(height)),
    };
    let view = View {
        eye: camera.eye().coords.into(),
        target: camera.target().coords.into(),
        up: camera.up().into(),
        fov,
        height,
    };
    params.insert("view".into(), json!(view));
}

/// Parameters of [`PICTURE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PictureParams {
    /// The PNG file to write, inside the session's write roots; an existing file is replaced.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The frame of the animation; by default the first one of the scene.
    #[serde(default)]
    #[schemars(range(min = -MAX_FRAME, max = MAX_FRAME))]
    pub frame: Option<i32>,
    /// The width in pixels; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_SIDE))]
    pub width: Option<u32>,
    /// The height in pixels; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_SIDE))]
    pub height: Option<u32>,
    /// Where the picture is taken from, in place of the camera of the scene. Without both, it
    /// shows everything from the front right.
    #[serde(default)]
    pub view: Option<View>,
}

/// What [`PICTURE`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Pictured {
    /// The name of the file, without its directory.
    pub file: String,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The frame that was drawn.
    pub frame: i32,
}

// shortcut: every picture uploads the meshes again, keep the painter by revision when the frames of
// large scenes take too long.
/// The graphics device, opened by the first picture and kept for the next ones.
type Device = Mutex<Option<Gpu>>;

/// Draws `frames` of the scene and writes each to the file that `path` names for it.
fn draw(
    device: &Device,
    ctx: &mut Context<'_>,
    settings: SceneSettings,
    view: Option<&View>,
    frames: RangeInclusive<i32>,
    path: impl Fn(i32) -> PathBuf,
) -> Result<()> {
    let view = view.map(View::frame).transpose()?;
    let mut kept = device.lock().unwrap_or_else(PoisonError::into_inner);
    let gpu = match kept.take() {
        Some(gpu) => gpu,
        None => Gpu::new(&GpuSettings::default())?,
    };
    let mut painter = Painter::new(&gpu, ctx.snapshot(), settings)?;
    if let Some(view) = view {
        painter.set_view(view);
    }
    for frame in frames {
        // A device that failed is not kept: the next picture opens a new one.
        let bytes = png(&painter.paint(f64::from(frame))?)?;
        ctx.checkpoint()?;
        meshbuilder_io::replace(ctx, &path(frame), &bytes)?;
    }
    drop(painter);
    *kept = Some(gpu);
    Ok(())
}

fn picture(device: &Device, ctx: &mut Context<'_>, p: PictureParams) -> Result<Pictured> {
    ctx.checkpoint()?;
    let (_, mut settings) = SceneSettings::of(ctx.snapshot())?;
    settings.width = p.width.unwrap_or(settings.width);
    settings.height = p.height.unwrap_or(settings.height);
    let (width, height) = (settings.width, settings.height);
    let frame = p.frame.unwrap_or(settings.start);
    let path = PathBuf::from(p.path);
    let view = p.view.as_ref();
    draw(device, ctx, settings, view, frame..=frame, |_| path.clone())?;
    Ok(Pictured {
        file: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        width,
        height,
        frame,
    })
}

/// Parameters of [`SEQUENCE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SequenceParams {
    /// The PNG files to write, inside the session's write roots. The last `#` signs of the name
    /// become the number of the frame; without any, a four-digit number is added.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The first frame; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = -MAX_FRAME, max = MAX_FRAME))]
    pub start: Option<i32>,
    /// The last frame; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = -MAX_FRAME, max = MAX_FRAME))]
    pub end: Option<i32>,
    /// The width in pixels; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_SIDE))]
    pub width: Option<u32>,
    /// The height in pixels; by default that of the scene.
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_SIDE))]
    pub height: Option<u32>,
    /// Where the pictures are taken from, in place of the camera of the scene.
    #[serde(default)]
    pub view: Option<View>,
}

/// What [`SEQUENCE`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Sequenced {
    /// The first frame that was drawn.
    pub start: i32,
    /// The last frame that was drawn.
    pub end: i32,
}

/// The frames of a sequence: those asked for, else those of the scene.
///
/// # Errors
/// `cmd.params.invalid` when the first frame is after the last one.
pub(crate) fn frames_of(
    settings: &SceneSettings,
    start: Option<i32>,
    end: Option<i32>,
) -> Result<RangeInclusive<i32>> {
    let (start, end) = (start.unwrap_or(settings.start), end.unwrap_or(settings.end));
    if start > end {
        return Err(Error::new(PARAMS_INVALID).with_detail("start", i64::from(start)));
    }
    Ok(start..=end)
}

/// `path` for one frame: the last run of `#` signs in its name is replaced by `frame`, filled
/// with zeros; a name without any gets a number of four digits at its end.
#[must_use]
pub fn numbered(path: &Path, frame: i32) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some(end) = name.rfind('#').map(|at| at + 1) else {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let tail = name.strip_prefix(&*stem).unwrap_or_default();
        return path.with_file_name(format!("{stem}-{frame:04}{tail}"));
    };
    let (head, after) = name.split_at(end);
    let before = head.trim_end_matches('#');
    let width = end - before.len();
    path.with_file_name(format!("{before}{frame:0width$}{after}"))
}

fn sequence(device: &Device, ctx: &mut Context<'_>, p: &SequenceParams) -> Result<Sequenced> {
    ctx.checkpoint()?;
    let (_, mut settings) = SceneSettings::of(ctx.snapshot())?;
    settings.width = p.width.unwrap_or(settings.width);
    settings.height = p.height.unwrap_or(settings.height);
    let frames = frames_of(&settings, p.start, p.end)?;
    let (start, end) = (*frames.start(), *frames.end());
    let path = Path::new(&p.path);
    draw(device, ctx, settings, p.view.as_ref(), frames, |frame| {
        numbered(path, frame)
    })?;
    Ok(Sequenced { start, end })
}

/// Registers [`PICTURE`] and [`SEQUENCE`], which have the permission classes `read` and
/// `file_write` and are not undoable.
///
/// # Errors
/// `cmd.duplicate` when the identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    let device = Arc::new(Device::default());
    let shared = Arc::clone(&device);
    let run = move |ctx: &mut Context<'_>, p: SequenceParams| sequence(&shared, ctx, &p);
    registry.register(
        CommandSpec::new(
            SEQUENCE,
            SEQUENCE_LABEL.message_id,
            SEQUENCE_DESCRIPTION.message_id,
            run,
        )
        .with_positional(["path"])
        .with_example(json!({"path": "frame-####.png", "start": 1, "end": 24}))
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read, Permission::FileWrite]),
    )?;
    let run = move |ctx: &mut Context<'_>, p: PictureParams| picture(&device, ctx, p);
    registry.register(
        CommandSpec::new(PICTURE, LABEL.message_id, DESCRIPTION.message_id, run)
            .with_positional(["path"])
            .with_example(json!({"path": "picture.png", "frame": 1}))
            .with_undo(UndoBehavior::NotUndoable)
            .with_permissions([Permission::Read, Permission::FileWrite]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_numbered_at_the_signs() {
        let name = |name: &str, frame| numbered(Path::new(name), frame);
        assert_eq!(name("a-####.png", 7), Path::new("a-0007.png"));
        assert_eq!(name("b/a#b##.png", 123), Path::new("b/a#b123.png"));
        assert_eq!(name("####", -5), Path::new("-005"));
        assert_eq!(name("c#/a.b.png", 1), Path::new("c#/a.b-0001.png"));
    }
}
