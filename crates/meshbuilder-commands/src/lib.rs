//! The command set of MeshBuilder: primitives and scene objects ([`object`]) and polygon
//! operations ([`mesh`]), modifiers ([`modifier`]) and whole bodies ([`combine`]), with the export command of `meshbuilder-io`.
//!
//! Every change of a document is one of these commands in one transaction. [`product`] bundles
//! the types and the commands for the headless runner of `arc-command`.

use std::sync::Arc;

use arc_base::{Dimension, ObjectId, Quantity, Result};
use arc_command::headless::Product;
use arc_command::{Clock, CommandSpec, Permission, QuantityParam, Registry, UndoBehavior};
use arc_doc::graph::Evaluators;
use arc_doc::package::LockOwner;
use meshbuilder_model::operation::parse_quantity;
use schemars::JsonSchema;
use serde::Serialize;

/// Registers an undoable command with its name, its description and an example.
macro_rules! command {
    ($registry:ident, $id:expr, message_id: $label:literal, message_id: $description:literal, $run:expr, $example:tt) => {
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
}

pub mod combine;
pub mod error;
pub mod mesh;
pub mod modifier;
pub mod object;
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
        return Err(arc_base::Error::new(error::codes::NO_OBJECTS));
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
