//! The commands on the modifiers of a scene object, and the list of the modifiers.
//!
//! Modifiers change what an object draws and leave its mesh as it is. They are counted from 0 in
//! the order they work in.

use std::sync::Arc;

use arc_base::{Error, ErrorCode, ObjectId, Result};
use arc_command::error::codes::PARAMS_INVALID;
use arc_command::schema::schema_for;
use arc_command::{Context, IdParam, Registry};
use arc_doc::{Header, Snapshot};
use meshbuilder_model::PolyMesh;
use meshbuilder_model::modifier::{Modifier, ModifierKind};
use meshbuilder_model::scene::{self, MESH, MeshData, SceneObject};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::codes;
use crate::mesh::target;
use crate::object::{write_mesh, write_object};
use crate::{Changed, Message};

/// Adds a modifier to an object.
pub const ADD: &str = "meshbuilder.modifier.add";
/// Changes settings of a modifier.
pub const SET: &str = "meshbuilder.modifier.set";
/// Removes a modifier.
pub const REMOVE: &str = "meshbuilder.modifier.remove";
/// Changes the place of a modifier.
pub const REORDER: &str = "meshbuilder.modifier.move";
/// Turns a modifier on or off.
pub const ENABLE: &str = "meshbuilder.modifier.enable";
/// Makes what modifiers do part of the mesh.
pub const APPLY: &str = "meshbuilder.modifier.apply";
/// Copies the modifiers of an object to others.
pub const COPY: &str = "meshbuilder.modifier.copy";

/// A modifier as the commands and the window use it.
#[derive(Debug, Clone)]
pub struct Kind {
    /// The name in the parameter `kind` of [`ADD`].
    pub name: String,
    /// The message identifier of the name.
    pub label: &'static str,
    /// The message identifier of the description.
    pub description: &'static str,
    /// The JSON Schema of the settings. A setting of the format `uuid` names an object.
    pub settings: Value,
    /// The settings with their defaults.
    pub defaults: Value,
}

fn kind<S: Default + JsonSchema>(
    make: fn(S) -> ModifierKind,
    label: Message,
    description: Message,
) -> Kind {
    // A kind is written as an object with its name and its settings.
    let mut parts = serde_json::to_value(make(S::default())).unwrap_or_default();
    let mut part = |name| parts.get_mut(name).map(Value::take).unwrap_or_default();
    Kind {
        name: part("kind").as_str().unwrap_or_default().to_owned(),
        label: label.message_id,
        description: description.message_id,
        settings: schema_for::<S>(),
        defaults: part("settings"),
    }
}

macro_rules! kinds {
    ($($kind:ident, message_id: $label:literal, message_id: $description:literal;)*) => {
        vec![$(kind(
            ModifierKind::$kind,
            Message { message_id: $label },
            Message { message_id: $description },
        )),*]
    };
}

/// Every modifier, in the order a menu shows them. The names of the settings and of their
/// choices come from [`crate::tools::setting_label`].
#[must_use]
#[rustfmt::skip]
pub fn modifier_kinds() -> Vec<Kind> {
    kinds![
        // What makes more of the mesh.
        CatmullClark, message_id: "mb-mod-catmull-clark", message_id: "mb-mod-catmull-clark-description";
        Mirror, message_id: "mb-mod-mirror", message_id: "mb-mod-mirror-description";
        Array, message_id: "mb-mod-array", message_id: "mb-mod-array-description";
        RadialArray, message_id: "mb-mod-radial-array", message_id: "mb-mod-radial-array-description";
        Solidify, message_id: "mb-mod-solidify", message_id: "mb-mod-solidify-description";
        Boolean, message_id: "mb-mod-boolean", message_id: "mb-mod-boolean-description";
        Wireframe, message_id: "mb-mod-wireframe", message_id: "mb-mod-wireframe-description";
        Lathe, message_id: "mb-mod-lathe", message_id: "mb-mod-lathe-description";
        // What moves its vertices.
        Bend, message_id: "mb-mod-bend", message_id: "mb-mod-bend-description";
        Twist, message_id: "mb-mod-twist", message_id: "mb-mod-twist-description";
        Taper, message_id: "mb-mod-taper", message_id: "mb-mod-taper-description";
        Stretch, message_id: "mb-mod-stretch", message_id: "mb-mod-stretch-description";
        Spherify, message_id: "mb-mod-spherify", message_id: "mb-mod-spherify-description";
        Smooth, message_id: "mb-mod-smooth", message_id: "mb-mod-smooth-description";
        Displace, message_id: "mb-mod-displace", message_id: "mb-mod-displace-description";
        Wave, message_id: "mb-mod-wave", message_id: "mb-mod-wave-description";
        // What tidies it up.
        Weld, message_id: "mb-mod-weld", message_id: "mb-mod-weld-description";
        Decimate, message_id: "mb-mod-decimate", message_id: "mb-mod-decimate-description";
        Triangulate, message_id: "mb-mod-triangulate", message_id: "mb-mod-triangulate-description";
    ]
}

/// The schema of the name of a modifier.
fn kind_names(_: &mut SchemaGenerator) -> Schema {
    let names: Vec<String> = modifier_kinds().into_iter().map(|k| k.name).collect();
    json_schema!({"type": "string", "enum": names})
}

/// The modifier `kind` with `changes` over the settings `from`.
///
/// # Errors
/// `cmd.params.invalid` for a kind or settings that do not exist or have another form, and
/// `mb.model.setting_range`.
pub fn with_settings(kind: &str, from: Value, changes: Map<String, Value>) -> Result<ModifierKind> {
    let mut settings = match from {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    settings.extend(changes);
    let kind: ModifierKind = serde_json::from_value(json!({"kind": kind, "settings": settings}))
        .map_err(|e| Error::new(PARAMS_INVALID).with_source(e))?;
    kind.settings().check()?;
    Ok(kind)
}

/// A modifier that has no effect and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Problem {
    /// The modifier.
    pub index: usize,
    /// The code of the error.
    pub code: &'static str,
}

/// An object after a change of its modifiers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Modified {
    /// The object.
    pub id: IdParam,
    /// The number of its modifiers.
    pub modifiers: usize,
    /// The number of vertices it draws.
    pub vertices: usize,
    /// The number of faces it draws.
    pub faces: usize,
    /// The modifiers that were left out.
    pub problems: Vec<Problem>,
}

/// What `id` draws now.
pub(crate) fn report(ctx: &mut Context<'_>, id: ObjectId) -> Result<Modified> {
    let limits = *ctx.limits();
    let snapshot = ctx.txn()?.snapshot();
    let modifiers = SceneObject::of(snapshot, id)?.modifiers.len();
    let drawn = scene::evaluated(snapshot, id, &limits)?;
    let drawn = drawn.ok_or_else(|| Error::new(codes::NO_MESH))?;
    let problems = drawn.problems.iter().map(|(index, error)| Problem {
        index: *index,
        code: error.code(),
    });
    Ok(Modified {
        id: IdParam(id),
        modifiers,
        vertices: drawn.mesh.vertices().len(),
        faces: drawn.mesh.faces().len(),
        problems: problems.collect(),
    })
}

/// Changes the modifiers of the object `named` or the selected one.
fn change(
    ctx: &mut Context<'_>,
    named: Option<IdParam>,
    change: impl FnOnce(&mut Vec<Modifier>) -> Result<()>,
) -> Result<Modified> {
    let id = target(ctx, named)?;
    let txn = ctx.txn()?;
    let mut object = SceneObject::of(txn.snapshot(), id)?;
    change(&mut object.modifiers)?;
    write_object(txn, id, &object)?;
    report(ctx, id)
}

fn no_modifier() -> Error {
    Error::new(codes::NO_MODIFIER)
}

/// The index of a modifier among `count`.
fn place(index: u32, count: usize) -> Result<usize> {
    let index = index as usize;
    (index < count).then_some(index).ok_or_else(no_modifier)
}

/// Parameters of [`ADD`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add {
    /// What the modifier does.
    #[schemars(schema_with = "kind_names")]
    pub kind: String,
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The settings; those left out take their defaults.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// The place in the order, from 0; after the others by default.
    #[serde(default)]
    pub index: Option<u32>,
}

fn add(ctx: &mut Context<'_>, p: Add) -> Result<Modified> {
    let kind = with_settings(&p.kind, Value::Null, p.settings)?;
    change(ctx, p.id, |modifiers| {
        let count = modifiers.len();
        let index = match p.index {
            Some(index) => place(index, count + 1)?,
            None => count,
        };
        modifiers.insert(
            index,
            Modifier {
                enabled: true,
                kind,
            },
        );
        Ok(())
    })
}

/// Parameters of [`SET`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The modifier, from 0.
    pub index: u32,
    /// The settings to change; the others stay.
    pub settings: Map<String, Value>,
}

fn set(ctx: &mut Context<'_>, p: Set) -> Result<Modified> {
    change(ctx, p.id, |modifiers| {
        let at = place(p.index, modifiers.len())?;
        let modifier = modifiers.get_mut(at).ok_or_else(no_modifier)?;
        let mut now = serde_json::to_value(&modifier.kind).unwrap_or_default();
        let mut part = |name| now.get_mut(name).map(Value::take).unwrap_or_default();
        let (kind, settings) = (part("kind"), part("settings"));
        modifier.kind = with_settings(kind.as_str().unwrap_or_default(), settings, p.settings)?;
        Ok(())
    })
}

/// Parameters of [`REMOVE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remove {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The modifier, from 0.
    pub index: u32,
}

fn remove(ctx: &mut Context<'_>, p: Remove) -> Result<Modified> {
    change(ctx, p.id, |modifiers| {
        let at = place(p.index, modifiers.len())?;
        modifiers.remove(at);
        Ok(())
    })
}

/// Parameters of [`REORDER`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reorder {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The modifier, from 0.
    pub index: u32,
    /// Its new place, from 0.
    pub to: u32,
}

fn reorder(ctx: &mut Context<'_>, p: Reorder) -> Result<Modified> {
    change(ctx, p.id, |modifiers| {
        let count = modifiers.len();
        let (from, to) = (place(p.index, count)?, place(p.to, count)?);
        let modifier = modifiers.remove(from);
        modifiers.insert(to, modifier);
        Ok(())
    })
}

const fn yes() -> bool {
    true
}

/// Parameters of [`ENABLE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Enable {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The modifier, from 0.
    pub index: u32,
    /// Whether it is used.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn enable(ctx: &mut Context<'_>, p: Enable) -> Result<Modified> {
    change(ctx, p.id, |modifiers| {
        let at = place(p.index, modifiers.len())?;
        let modifier = modifiers.get_mut(at).ok_or_else(no_modifier)?;
        modifier.enabled = p.enabled;
        Ok(())
    })
}

/// Parameters of [`APPLY`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Apply {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The last modifier to apply, from 0, with those before it; every one by default. Those
    /// that are turned off stay as they are, except this one.
    #[serde(default)]
    pub index: Option<u32>,
}

/// The mesh of `id` after `modifiers`; unlike in the drawing, none of them may fail.
pub(crate) fn baked(
    ctx: &mut Context<'_>,
    id: ObjectId,
    modifiers: &[Modifier],
) -> Result<Arc<PolyMesh>> {
    let limits = *ctx.limits();
    let made = scene::evaluated_with(ctx.txn()?.snapshot(), id, modifiers, &limits)?;
    let made = made.ok_or_else(|| Error::new(codes::NO_MESH))?;
    if let Some((_, error)) = made.problems.first() {
        let code = ErrorCode {
            code: error.code(),
            category: error.category(),
            message_id: error.message_id(),
        };
        let arguments = error.arguments().iter();
        return Err(arguments.fold(Error::new(code), |e, (name, value)| {
            e.with_arg(name, value.clone())
        }));
    }
    Ok(Arc::clone(&made.mesh))
}

/// Whether an object other than `id` draws `mesh`.
fn is_shared(snapshot: &Snapshot, id: ObjectId, mesh: ObjectId) -> Result<bool> {
    for other in scene::objects(snapshot)?.into_keys() {
        if other != id && SceneObject::of(snapshot, other)?.mesh == Some(mesh) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gives `id` the mesh `mesh` and the modifiers `left`. Other objects keep a mesh they share.
pub(crate) fn bake(
    ctx: &mut Context<'_>,
    id: ObjectId,
    mesh: PolyMesh,
    left: Vec<Modifier>,
) -> Result<()> {
    let own: ObjectId = ctx.new_id();
    let txn = ctx.txn()?;
    let mut object = SceneObject::of(txn.snapshot(), id)?;
    let old = object.mesh.ok_or_else(|| Error::new(codes::NO_MESH))?;
    let data = MeshData::Edited(mesh);
    if is_shared(txn.snapshot(), id, old)? {
        txn.create(MESH, own, Header::default(), data.values())?;
        object.mesh = Some(own);
    } else {
        write_mesh(txn, old, &data)?;
    }
    object.modifiers = left;
    write_object(txn, id, &object)
}

fn apply(ctx: &mut Context<'_>, p: Apply) -> Result<Modified> {
    let id = target(ctx, p.id)?;
    let mut modifiers = SceneObject::of(ctx.txn()?.snapshot(), id)?.modifiers;
    let mut left = Vec::new();
    if let Some(index) = p.index {
        let at = place(index, modifiers.len())?;
        left = modifiers.split_off(at + 1);
        if let Some(last) = modifiers.last_mut() {
            last.enabled = true;
        }
    }
    if !modifiers.iter().any(|m| m.enabled) {
        return Err(no_modifier());
    }
    let mesh = baked(ctx, id, &modifiers)?;
    modifiers.retain(|m| !m.enabled);
    modifiers.append(&mut left);
    bake(ctx, id, PolyMesh::clone(&mesh), modifiers)?;
    report(ctx, id)
}

/// Parameters of [`COPY`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Copy {
    /// The object whose modifiers are copied; the last one of the others by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The objects that get them; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
    /// Whether they take the place of the modifiers an object has, or come after them.
    #[serde(default = "yes")]
    pub replace: bool,
}

/// The object `named`, else the last one of `objects` or of the selection, and the other ones.
///
/// # Errors
/// `mb.cmd.no_objects` without any object and `mb.cmd.no_other_object` with only one.
pub(crate) fn one_and_others(
    ctx: &Context<'_>,
    named: Option<IdParam>,
    objects: &[IdParam],
) -> Result<(ObjectId, Vec<ObjectId>)> {
    let listed: Vec<ObjectId> = if objects.is_empty() {
        ctx.selection().to_vec()
    } else {
        objects.iter().map(|id| id.0).collect()
    };
    let one = named.map(|id| id.0).or_else(|| listed.last().copied());
    let one = one.ok_or_else(|| Error::new(codes::NO_OBJECTS))?;
    let mut seen = std::collections::BTreeSet::from([one]);
    let others: Vec<ObjectId> = listed.into_iter().filter(|id| seen.insert(*id)).collect();
    if others.is_empty() {
        return Err(Error::new(codes::NO_OTHER_OBJECT));
    }
    Ok((one, others))
}

fn copy(ctx: &mut Context<'_>, p: Copy) -> Result<Changed> {
    let (from, others) = one_and_others(ctx, p.id, &p.objects)?;
    let txn = ctx.txn()?;
    let modifiers = SceneObject::of(txn.snapshot(), from)?.modifiers;
    for id in &others {
        let mut object = SceneObject::of(txn.snapshot(), *id)?;
        if p.replace {
            object.modifiers.clear();
        }
        object.modifiers.extend_from_slice(&modifiers);
        write_object(txn, *id, &object)?;
        // Too many modifiers show up here.
        SceneObject::of(txn.snapshot(), *id)?;
    }
    Ok(Changed {
        objects: others.len(),
    })
}

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[rustfmt::skip]
pub fn register(registry: &mut Registry) -> Result<()> {
    command!(registry, ADD, message_id: "mb-cmd-modifier-add", message_id: "mb-cmd-modifier-add-description", add, {"kind": "twist", "settings": {"angle": "45 deg"}})?;
    command!(registry, SET, message_id: "mb-cmd-modifier-set", message_id: "mb-cmd-modifier-set-description", set, {"index": 0, "settings": {}})?;
    command!(registry, REMOVE, message_id: "mb-cmd-modifier-remove", message_id: "mb-cmd-modifier-remove-description", remove, {"index": 0})?;
    command!(registry, REORDER, message_id: "mb-cmd-modifier-move", message_id: "mb-cmd-modifier-move-description", reorder, {"index": 0, "to": 1})?;
    command!(registry, ENABLE, message_id: "mb-cmd-modifier-enable", message_id: "mb-cmd-modifier-enable-description", enable, {"index": 0, "enabled": false})?;
    command!(registry, APPLY, message_id: "mb-cmd-modifier-apply", message_id: "mb-cmd-modifier-apply-description", apply, {})?;
    command!(registry, COPY, message_id: "mb-cmd-modifier-copy", message_id: "mb-cmd-modifier-copy-description", copy, {})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A modifier of the model that is not in the list cannot be added in the window.
    #[test]
    fn the_list_has_every_modifier() {
        let schema = schema_for::<ModifierKind>();
        let variants = schema["oneOf"].as_array().map(Vec::len);
        let kinds = modifier_kinds();
        assert_eq!(variants, Some(kinds.len()));
        for kind in kinds {
            let made = with_settings(&kind.name, kind.defaults.clone(), Map::new());
            assert!(made.is_ok(), "{}: {made:?}", kind.name);
        }
    }
}
