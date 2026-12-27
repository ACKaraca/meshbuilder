//! What changes the mesh of an object before it is drawn, without changing the mesh itself.
//!
//! A new modifier is a variant of [`ModifierKind`] with its settings; it needs no new document
//! field. A modifier that is an operation on the whole mesh runs the one of [`crate::tools`].

use arc_base::{Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mesh::PolyMesh;
use crate::operation::{Operation, Selection};
use crate::tools::subdivide::Subdivide;

/// One entry of the modifiers of an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Modifier {
    /// Whether it is used.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// What it does.
    #[serde(flatten)]
    pub kind: ModifierKind,
}

const fn yes() -> bool {
    true
}

/// What a modifier does, with its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "settings", rename_all = "snake_case")]
pub enum ModifierKind {
    /// Splits every face into quadrilaterals.
    Subdivide(Subdivide),
}

/// The mesh after the enabled `modifiers`, in order.
///
/// # Errors
/// The errors of the operation a modifier runs.
pub fn apply_all(modifiers: &[Modifier], mesh: PolyMesh, limits: &Limits) -> Result<PolyMesh> {
    let mut mesh = mesh;
    for (operation, modifier) in (1_u128..).zip(modifiers) {
        if modifier.enabled {
            mesh = match &modifier.kind {
                ModifierKind::Subdivide(settings) => {
                    settings
                        .apply(&mesh, &Selection::default(), operation, limits)?
                        .mesh
                }
            };
        }
    }
    Ok(mesh)
}
