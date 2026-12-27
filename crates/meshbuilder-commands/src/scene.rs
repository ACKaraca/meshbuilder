//! The commands on what a scene has beside its meshes: cameras, empties that group objects, and
//! the settings of the scene.

use arc_base::math::Point3;
use arc_base::{Error, ObjectId, Result};
use arc_command::schema::schema_for;
use arc_command::{Context, IdParam, Registry};
use arc_doc::{FieldPath, Header, Value};
use meshbuilder_model::animation::{Animation, TRANSLATION, is_animated};
use meshbuilder_model::camera::{Camera, camera_placement, scene_camera};
use meshbuilder_model::edit::middle;
use meshbuilder_model::error::codes::NO_CAMERA;
use meshbuilder_model::material::SceneSettings;
use meshbuilder_model::scene::{self, SETTINGS, SETTINGS_FIELDS, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::mesh::target;
use crate::object::{choose, create_object, rename, top_targets, write_placement};
use crate::{command, patched, settings_schema};

/// Creates a camera.
pub const CREATE_CAMERA: &str = "meshbuilder.camera.create";
/// Changes a camera.
pub const SET_CAMERA: &str = "meshbuilder.camera.set";
/// Changes the settings of the scene.
pub const SET_SCENE: &str = "meshbuilder.scene.set";
/// Creates an object without a mesh.
pub const CREATE_EMPTY: &str = "meshbuilder.object.create_empty";
/// Puts objects below a new empty.
pub const GROUP: &str = "meshbuilder.object.group";

/// The JSON Schema of the settings of a camera, for a panel.
#[must_use]
pub fn camera_schema() -> serde_json::Value {
    schema_for::<Camera>()
}

/// The JSON Schema of the settings of the scene, for a panel.
#[must_use]
pub fn scene_schema() -> serde_json::Value {
    schema_for::<SceneSettings>()
}

const fn default_eye() -> [f64; 3] {
    [4.0, -5.6, 3.6]
}

/// Parameters of [`CREATE_CAMERA`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCamera {
    /// The object name; a number is added to a taken one.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// Where the camera stands, in meters.
    #[serde(default = "default_eye")]
    pub position: [f64; 3],
    /// The point the camera looks at; the origin by default.
    #[serde(default)]
    pub target: [f64; 3],
    /// The settings, such as `{"fov": "35 deg"}`. What is left out has its default.
    #[serde(default)]
    #[schemars(schema_with = "settings_schema")]
    pub settings: Map<String, serde_json::Value>,
}

/// The result of a command that makes an object without a mesh.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Created {
    /// The new scene object.
    pub id: IdParam,
}

/// Creates a camera and selects it. The first camera of a scene takes its pictures.
fn create_camera(ctx: &mut Context<'_>, p: CreateCamera) -> Result<Created> {
    let object = SceneObject {
        name: p.name.unwrap_or_else(|| "Camera".to_owned()),
        placement: camera_placement(Point3::from(p.position), Point3::from(p.target))?,
        camera: Some(patched(&Camera::default(), p.settings)?.text()),
        ..SceneObject::default()
    };
    let first = scene_camera(ctx.txn()?.snapshot())?.is_none();
    let id = create_object(ctx, None, object)?;
    if first {
        let (_, mut settings) = SceneSettings::of(ctx.txn()?.snapshot())?;
        settings.camera = Some(id.to_string());
        write_settings(ctx, &settings)?;
    }
    Ok(Created { id: IdParam(id) })
}

/// Parameters of [`SET_CAMERA`]. What is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCamera {
    /// The camera; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The settings to change.
    #[serde(default)]
    #[schemars(schema_with = "settings_schema")]
    pub settings: Map<String, serde_json::Value>,
    /// Where the camera stands in the scene, in meters.
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    /// The point of the scene the camera turns to.
    #[serde(default)]
    pub target: Option<[f64; 3]>,
}

fn set_camera(ctx: &mut Context<'_>, p: SetCamera) -> Result<()> {
    let id = target(ctx, p.id)?;
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot().clone();
    let object = SceneObject::of(&snapshot, id)?;
    let from = Camera::of(&object)?.ok_or_else(|| Error::new(NO_CAMERA))?;
    let to = patched(&from, p.settings)?;
    if from != to {
        let text = Value::String(to.text());
        txn.modify(id, FieldPath::new("camera"), Some(text))?;
    }
    if p.position.is_none() && p.target.is_none() {
        return Ok(());
    }
    let world = scene::world_matrix(&snapshot, id)?;
    let here = world.point(&Point3::origin());
    let eye = p.position.map_or(here, Point3::from);
    let world = match p.target {
        Some(target) => camera_placement(eye, Point3::from(target))?.matrix(),
        None => Matrix::translation(eye - here).after(&world),
    };
    let local = match scene::ancestors(&snapshot, id)?.first() {
        Some(parent) => scene::world_matrix(&snapshot, *parent)?
            .inverse()?
            .after(&world),
        None => world,
    };
    let to = Placement::from_matrix(&local)?;
    write_placement(txn, id, &object.placement, &to)
}

/// Parameters of [`SET_SCENE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetScene {
    /// The settings to change, such as `{"end": 250, "rate": 30}`; the others stay.
    #[schemars(schema_with = "settings_schema")]
    pub settings: Map<String, serde_json::Value>,
}

/// Writes the settings of the scene; the first change makes the object that holds them.
fn write_settings(ctx: &mut Context<'_>, settings: &SceneSettings) -> Result<()> {
    let (holder, from) = SceneSettings::of(ctx.txn()?.snapshot())?;
    let [field] = SETTINGS_FIELDS;
    match holder {
        Some(_) if from == *settings => {}
        Some(id) => {
            let value = settings.values().into_iter().next().flatten();
            ctx.txn()?.modify(id, FieldPath::new(field), value)?;
        }
        None => {
            let id: ObjectId = ctx.new_id();
            let header = Header::default();
            ctx.txn()?.create(SETTINGS, id, header, settings.values())?;
        }
    }
    Ok(())
}

fn set_scene(ctx: &mut Context<'_>, p: SetScene) -> Result<SceneSettings> {
    let snapshot = ctx.txn()?.snapshot().clone();
    let (_, from) = SceneSettings::of(&snapshot)?;
    let to = patched(&from, p.settings)?;
    if let Some(camera) = to.camera.as_ref().filter(|_| from.camera != to.camera) {
        let id = camera.parse().map_err(|_| Error::new(NO_CAMERA))?;
        if Camera::of(&SceneObject::of(&snapshot, id)?)?.is_none() {
            return Err(Error::new(NO_CAMERA));
        }
    }
    write_settings(ctx, &to)?;
    Ok(to)
}

/// Parameters of [`CREATE_EMPTY`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateEmpty {
    /// The object name; a number is added to a taken one.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// The position in meters; the origin by default.
    #[serde(default)]
    pub position: [f64; 3],
}

fn empty(name: Option<String>, fallback: &str, position: Point3) -> SceneObject {
    SceneObject {
        name: name.unwrap_or_else(|| fallback.to_owned()),
        placement: Placement {
            translation: position,
            ..Placement::default()
        },
        ..SceneObject::default()
    }
}

fn create_empty(ctx: &mut Context<'_>, p: CreateEmpty) -> Result<Created> {
    let object = empty(p.name, "Empty", Point3::from(p.position));
    let id = create_object(ctx, None, object)?;
    Ok(Created { id: IdParam(id) })
}

/// Parameters of [`GROUP`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// The name of the group; a number is added to a taken one.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// The scene objects; the selection when empty. What is below an object stays below it.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// Puts objects below a new empty in the middle of their origins; none of them moves. The empty
/// stands below their parent when they have the same one, else at the top.
fn group(ctx: &mut Context<'_>, p: Group) -> Result<Created> {
    let ids = top_targets(ctx, &p.objects)?;
    let snapshot = ctx.txn()?.snapshot().clone();
    let mut members = Vec::with_capacity(ids.len());
    for id in ids {
        let parent = scene::ancestors(&snapshot, id)?.first().copied();
        members.push((id, parent, SceneObject::of(&snapshot, id)?));
    }
    let shared = members.first().and_then(|(_, parent, _)| *parent);
    let one_parent = members.iter().all(|(_, parent, _)| *parent == shared);
    let mut origins = Vec::with_capacity(members.len());
    for (id, _, object) in &members {
        origins.push(if one_parent {
            object.placement.translation
        } else {
            scene::world_matrix(&snapshot, *id)?.point(&Point3::origin())
        });
    }
    let center = middle(&origins);
    let parent = shared.filter(|_| one_parent);
    let group = create_object(ctx, parent, empty(p.name, "Group", center))?;
    let txn = ctx.txn()?;
    for (id, _, object) in members {
        let mut to = object.placement;
        if one_parent {
            to.translation -= center.coords;
        } else {
            // shortcut: the keys of an animated object are kept as numbers, so one that comes
            // from another parent moves; bake its keys when groups across parents are animated.
            let back = Matrix::translation(-center.coords);
            to = Placement::from_matrix(&back.after(&scene::world_matrix(&snapshot, id)?))?;
        }
        txn.relink(id, Some(group))?;
        write_placement(txn, id, &object.placement, &to)?;
        if one_parent && is_animated(&object) {
            let mut animation = Animation::of(&object)?;
            for (channel, shift) in TRANSLATION.iter().zip(center.coords.iter()) {
                let track = animation.tracks.get_mut(channel);
                for key in track.into_iter().flat_map(|t| &mut t.keys) {
                    key.value -= shift;
                }
            }
            let text = animation.text().map(Value::String);
            txn.modify(id, FieldPath::new("animation"), text)?;
        }
        rename(txn, id, &object.name)?;
    }
    // The hierarchy below may have become too deep.
    for below in scene::with_descendants(txn.snapshot(), [group])? {
        scene::ancestors(txn.snapshot(), below)?;
    }
    choose(ctx, vec![group])?;
    Ok(Created { id: IdParam(group) })
}

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[rustfmt::skip]
pub fn register(registry: &mut Registry) -> Result<()> {
    command!(registry, CREATE_CAMERA, create_camera, {"position": [5, -5, 3], "settings": {"fov": "35 deg"}},
        message_id: "mb-cmd-camera-create", message_id: "mb-cmd-camera-create-description")?;
    command!(registry, SET_CAMERA, set_camera, {"settings": {"kind": "parallel", "height": "4 m"}},
        message_id: "mb-cmd-camera-set", message_id: "mb-cmd-camera-set-description")?;
    command!(registry, SET_SCENE, set_scene, {"settings": {"start": 1, "end": 250}},
        message_id: "mb-cmd-scene-set", message_id: "mb-cmd-scene-set-description")?;
    command!(registry, CREATE_EMPTY, create_empty, {"position": [0, 0, 1]},
        message_id: "mb-cmd-object-create-empty", message_id: "mb-cmd-object-create-empty-description")?;
    command!(registry, GROUP, group, {"name": "Table"},
        message_id: "mb-cmd-object-group", message_id: "mb-cmd-object-group-description")
}
