//! The commands on materials: make, change, rename, copy, delete and assign.

use arc_base::{Error, ObjectId, Result, id::Identifier};
use arc_command::schema::schema_for;
use arc_command::{Context, IdParam, Registry};
use arc_doc::{FieldPath, Header, Snapshot, Value};
use meshbuilder_model::material::{Material, Surface, materials};
use meshbuilder_model::operation::{Changed as Edited, Selection};
use meshbuilder_model::scene::{self, MATERIAL, MATERIAL_FIELDS, MESH, MeshData, SceneObject};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::mesh::{edit_mesh, target};
use crate::object::write_mesh;
use crate::{Changed, command, patched, settings_schema, targets};

/// Creates a material.
pub const CREATE: &str = "meshbuilder.material.create";
/// Changes settings of a material.
pub const SET: &str = "meshbuilder.material.set";
/// Renames a material.
pub const RENAME: &str = "meshbuilder.material.rename";
/// Copies a material.
pub const DUPLICATE: &str = "meshbuilder.material.duplicate";
/// Deletes a material.
pub const DELETE: &str = "meshbuilder.material.delete";
/// Gives objects or faces a material.
pub const ASSIGN: &str = "meshbuilder.material.assign";

/// The JSON Schema of the settings of a material, for a panel.
#[must_use]
pub fn surface_schema() -> serde_json::Value {
    schema_for::<Surface>()
}

/// Parameters of [`CREATE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// The name; a number is added to a taken one.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// The settings, such as `{"color": [1, 0, 0], "roughness": 0.2}`. What is left out has its
    /// default.
    #[serde(default)]
    #[schemars(schema_with = "settings_schema")]
    pub settings: Map<String, serde_json::Value>,
}

/// The result of a command that makes a material.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Created {
    /// The new material.
    pub id: IdParam,
}

/// `wanted`, with a number when another material than `except` has the name.
fn free_name(snapshot: &Snapshot, wanted: &str, except: Option<ObjectId>) -> Result<String> {
    let all = materials(snapshot)?;
    let taken = |name: &str| {
        all.iter()
            .any(|(id, m)| Some(*id) != except && m.name == name)
    };
    let numbered = (2..=all.len() + 2).map(|n| format!("{wanted} {n}"));
    // One more number than there are materials, so one of them is free.
    Ok(std::iter::once(wanted.to_owned())
        .chain(numbered)
        .find(|name| !taken(name))
        .unwrap_or_else(|| wanted.to_owned()))
}

fn material(snapshot: &Snapshot, id: ObjectId) -> Result<Material> {
    let found = materials(snapshot)?.remove(&id);
    // Not a material: the error says whether there is an object at all.
    found.ok_or_else(|| match snapshot.resolve(id) {
        Ok(_) => Error::new(meshbuilder_model::error::codes::WRONG_TYPE),
        Err(error) => error,
    })
}

fn add(ctx: &mut Context<'_>, mut material: Material) -> Result<Created> {
    let id: ObjectId = ctx.new_id();
    let txn = ctx.txn()?;
    material.name = free_name(txn.snapshot(), &material.name, None)?;
    txn.create(MATERIAL, id, Header::default(), material.values())?;
    Ok(Created { id: IdParam(id) })
}

/// Writes the fields of the material `id` that differ.
fn write(ctx: &mut Context<'_>, id: ObjectId, from: &Material, to: &Material) -> Result<()> {
    let values = from.values().into_iter().zip(to.values());
    for (field, (old, new)) in MATERIAL_FIELDS.iter().zip(values) {
        if old != new {
            ctx.txn()?.modify(id, FieldPath::new(*field), new)?;
        }
    }
    Ok(())
}

fn create(ctx: &mut Context<'_>, p: Create) -> Result<Created> {
    let surface = patched(&Surface::default(), p.settings)?;
    let name = p.name.unwrap_or_else(|| "Material".to_owned());
    add(ctx, Material { name, surface })
}

/// Parameters of [`SET`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Set {
    /// The material.
    pub id: IdParam,
    /// The settings to change; the others stay.
    #[schemars(schema_with = "settings_schema")]
    pub settings: Map<String, serde_json::Value>,
}

fn set(ctx: &mut Context<'_>, p: Set) -> Result<()> {
    let from = material(ctx.txn()?.snapshot(), p.id.0)?;
    let to = Material {
        surface: patched(&from.surface, p.settings)?,
        ..from.clone()
    };
    write(ctx, p.id.0, &from, &to)
}

/// Parameters of [`RENAME`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    /// The material.
    pub id: IdParam,
    /// The name; a number is added to a taken one.
    #[schemars(length(min = 1, max = 256))]
    pub name: String,
}

fn rename(ctx: &mut Context<'_>, p: Rename) -> Result<()> {
    let snapshot = ctx.txn()?.snapshot();
    let from = material(snapshot, p.id.0)?;
    let to = Material {
        name: free_name(snapshot, &p.name, Some(p.id.0))?,
        ..from.clone()
    };
    write(ctx, p.id.0, &from, &to)
}

/// Parameters of [`DUPLICATE`] and [`DELETE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct One {
    /// The material.
    pub id: IdParam,
}

fn duplicate(ctx: &mut Context<'_>, p: One) -> Result<Created> {
    let copy = material(ctx.txn()?.snapshot(), p.id.0)?;
    add(ctx, copy)
}

/// Deletes a material; the objects and faces that had it have none afterwards.
fn delete(ctx: &mut Context<'_>, p: One) -> Result<Changed> {
    let gone = p.id.0;
    let limits = *ctx.limits();
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot().clone();
    material(&snapshot, gone)?;
    let mut objects = 0;
    for id in scene::objects(&snapshot)?.into_keys() {
        if SceneObject::of(&snapshot, id)?.material == Some(gone) {
            txn.modify(id, FieldPath::new("material"), None)?;
            objects += 1;
        }
    }
    for (_, object) in snapshot.iter_type(MESH)? {
        let MeshData::Edited(mesh) = MeshData::read(&object.values, &limits)? else {
            continue;
        };
        let mut attributes = mesh.attributes().clone();
        let with: Vec<_> = attributes
            .faces
            .iter()
            .filter(|(_, face)| face.material == Some(gone))
            .map(|(id, face)| (*id, face.clone()))
            .collect();
        if with.is_empty() {
            continue;
        }
        for (id, mut face) in with {
            face.material = None;
            attributes.set_face(id, face);
        }
        let mesh = mesh.with_attributes(attributes);
        write_mesh(txn, object.id, &MeshData::Edited(mesh))?;
    }
    txn.delete(gone)?;
    Ok(Changed { objects })
}

/// Parameters of [`ASSIGN`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Assign {
    /// The material; none takes it away.
    #[serde(default)]
    pub material: Option<IdParam>,
    /// The objects that get the material on every face without one of its own; the selection when
    /// empty. Not used with `faces`.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
    /// The object of `faces`; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The faces that get a material of their own, as `meshbuilder.mesh.faces` lists them.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub faces: Vec<String>,
}

fn assign(ctx: &mut Context<'_>, p: Assign) -> Result<Changed> {
    let wanted = p.material.map(|m| m.0);
    if let Some(id) = wanted {
        material(ctx.txn()?.snapshot(), id)?;
    }
    if !p.faces.is_empty() {
        let object = target(ctx, p.id)?;
        let faces = p
            .faces
            .iter()
            .map(|f| f.parse())
            .collect::<Result<Vec<_>>>()?;
        let picked = Selection::of_faces(faces);
        edit_mesh(ctx, object, |mesh, _| {
            picked.check(mesh)?;
            let mut attributes = mesh.attributes().clone();
            for id in &picked.faces {
                let mut face = attributes.face(*id);
                face.material = wanted;
                attributes.set_face(*id, face);
            }
            Ok(Edited::new(
                mesh.clone().with_attributes(attributes),
                picked,
            ))
        })?;
        return Ok(Changed { objects: 1 });
    }
    let named: Vec<IdParam> = p.objects.into_iter().chain(p.id).collect();
    let ids = targets(ctx, &named)?;
    let txn = ctx.txn()?;
    for id in &ids {
        if SceneObject::of(txn.snapshot(), *id)?.material != wanted {
            let value = wanted.map(Value::Reference);
            txn.modify(*id, FieldPath::new("material"), value)?;
        }
    }
    Ok(Changed { objects: ids.len() })
}

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[rustfmt::skip]
pub fn register(registry: &mut Registry) -> Result<()> {
    let id = ObjectId::from_u128(1).to_string();
    command!(registry, CREATE, create, {"name": "Red", "settings": {"color": [0.8, 0.1, 0.1]}},
        message_id: "mb-cmd-material-create", message_id: "mb-cmd-material-create-description")?;
    command!(registry, SET, set, {"id": id, "settings": {"roughness": 0.2}},
        message_id: "mb-cmd-material-set", message_id: "mb-cmd-material-set-description")?;
    command!(registry, RENAME, rename, {"id": id, "name": "Steel"},
        message_id: "mb-cmd-material-rename", message_id: "mb-cmd-material-rename-description")?;
    command!(registry, DUPLICATE, duplicate, {"id": id},
        message_id: "mb-cmd-material-duplicate", message_id: "mb-cmd-material-duplicate-description")?;
    command!(registry, DELETE, delete, {"id": id},
        message_id: "mb-cmd-material-delete", message_id: "mb-cmd-material-delete-description")?;
    command!(registry, ASSIGN, assign, {"material": id},
        message_id: "mb-cmd-material-assign", message_id: "mb-cmd-material-assign-description")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every setting of the panels of materials, cameras and the scene has a name.
    #[test]
    fn every_setting_has_a_label() {
        for schema in [
            surface_schema(),
            crate::scene::camera_schema(),
            crate::scene::scene_schema(),
        ] {
            let properties = schema["properties"].as_object().unwrap();
            assert!(!properties.is_empty());
            for name in properties.keys() {
                assert!(crate::tools::setting_label(name).is_some(), "{name}");
            }
        }
        for choice in ["perspective", "parallel"] {
            assert!(crate::scene::camera_schema().to_string().contains(choice));
            assert!(crate::tools::setting_label(choice).is_some(), "{choice}");
        }
    }
}
