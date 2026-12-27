//! The command set of MeshBuilder: primitives and scene objects ([`object`]) and polygon
//! operations ([`mesh`]), modifiers ([`modifier`]) and whole bodies ([`combine`]), with the export command of `meshbuilder-io`.
//!
//! Every change of a document is one of these commands in one transaction. [`product`] bundles
//! the types and the commands for the headless runner of `arc-command`.

use std::sync::Arc;

use arc_base::{Dimension, Error, ObjectId, Quantity, Result};
use arc_command::headless::Product;
use arc_command::{Clock, CommandSpec, Permission, QuantityParam, Registry, UndoBehavior};
use arc_doc::graph::Evaluators;
use arc_doc::package::LockOwner;
use meshbuilder_model::operation::parse_quantity;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Registers an undoable command with its name, its description and an example.
macro_rules! command {
    ($registry:expr, $id:expr, message_id: $label:literal, message_id: $description:literal, $run:expr, $example:tt) => {
        crate::edit(
            $registry,
            arc_command::CommandSpec::new(
                $id,
                crate::Message { message_id: $label }.message_id,
                crate::Message {
                    message_id: $description,
                }
                .message_id,
                $run,
            )
            .with_example(serde_json::json!($example)),
        )
    };
    ($registry:expr, $id:expr, $run:expr, $example:tt,
     message_id: $label:literal, message_id: $description:literal) => {
        crate::command!($registry, $id, message_id: $label, message_id: $description, $run, $example)
    };
}
pub(crate) use command;

pub mod animation;
pub mod combine;
pub mod error;
pub mod material;
pub mod mesh;
pub mod modifier;
pub mod object;
pub mod scene;
pub mod sculpt;
pub mod shapes;
pub mod tool;
pub mod tools;

pub use meshbuilder_model::scene::types;

/// A message of this crate.
pub(crate) struct Message {
    message_id: &'static str,
}

/// The number of objects a command changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Changed {
    /// The number of objects.
    pub objects: usize,
}

/// Registers `spec` as an undoable command of the permission class `edit`.
pub(crate) fn edit(registry: &mut Registry, spec: CommandSpec) -> Result<()> {
    registry.register(
        spec.with_undo(UndoBehavior::Undoable)
            .with_permissions([Permission::Edit]),
    )
}

/// `current` with the settings in `changes`; the others stay.
///
/// # Errors
/// `mb.cmd.field_not_editable` for a setting there is not and `mb.cmd.field_value` for a value
/// of another kind.
pub(crate) fn patched<T: Serialize + DeserializeOwned>(
    current: &T,
    changes: Map<String, Value>,
) -> Result<T> {
    let mut settings = serde_json::to_value(current).unwrap_or_default();
    let mut names = Vec::with_capacity(changes.len());
    for (name, value) in changes {
        let slot = settings.get_mut(&name).ok_or_else(|| {
            Error::new(error::codes::FIELD_NOT_EDITABLE).with_arg("field", name.as_str())
        })?;
        *slot = value;
        names.push(name);
    }
    serde_json::from_value(settings).map_err(|e| {
        Error::new(error::codes::FIELD_VALUE)
            .with_arg("field", names.join(", "))
            .with_source(e)
    })
}

/// The schema of some settings, of which any can be left out.
pub(crate) fn settings_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "object", "additionalProperties": true})
}

/// The value of `param` in `dimension`. A number without a unit is in meters or radians, also in
/// a text: the command line hands over every value as text. A text may have a decimal comma.
pub(crate) fn quantity(
    ctx: &arc_command::Context<'_>,
    param: &QuantityParam,
    dimension: Dimension,
) -> Result<Quantity> {
    let param = match param {
        QuantityParam::Text(text) => QuantityParam::Si(parse_quantity(text, dimension)?),
        QuantityParam::Si(number) => QuantityParam::Si(*number),
    };
    ctx.quantity(&param, dimension)
}

/// The objects a command works on: those named, else the selection.
pub(crate) fn targets(
    ctx: &arc_command::Context<'_>,
    named: &[arc_command::IdParam],
) -> Result<Vec<ObjectId>> {
    let mut ids: Vec<ObjectId> = if named.is_empty() {
        ctx.selection().to_vec()
    } else {
        named.iter().map(|id| id.0).collect()
    };
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err(Error::new(error::codes::NO_OBJECTS));
    }
    Ok(ids)
}

/// The commands of MeshBuilder.
///
/// # Errors
/// The registry's errors; none occur for these specifications.
pub fn registry() -> Result<Registry> {
    let mut registry = Registry::new();
    object::register(&mut registry)?;
    mesh::register(&mut registry)?;
    modifier::register(&mut registry)?;
    combine::register(&mut registry)?;
    sculpt::register(&mut registry)?;
    material::register(&mut registry)?;
    scene::register(&mut registry)?;
    animation::register(&mut registry)?;
    meshbuilder_io::register(&mut registry)?;
    Ok(registry)
}

/// The product of the headless binaries: types and commands with `clock` and the edit-lock
/// `owner`.
///
/// # Errors
/// The registries' errors; none occur for this set.
pub fn product(clock: Arc<dyn Clock>, owner: LockOwner) -> Result<Product> {
    Ok(Product {
        name: "meshbuilder".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        types: Arc::new(types()?),
        evaluators: Arc::new(Evaluators::new()),
        registry: registry()?,
        clock,
        owner,
        last: None,
    })
}
