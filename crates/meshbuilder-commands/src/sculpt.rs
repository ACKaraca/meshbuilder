//! The command that sculpts: it replays the samples of a stroke of the brush.

use std::sync::Arc;

use arc_base::{Error, Result};
use arc_command::{CommandSpec, Context, IdParam, Registry};
use meshbuilder_model::error::codes::BRUSH_MISSES;
use meshbuilder_model::operation::{Changed, Selection};
use meshbuilder_model::sculpt::{Brush, Sample, Stroke};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mesh::{edit_mesh, target};
use crate::{Message, edit};

/// Leads a brush over the mesh of an object.
pub const SCULPT: &str = "meshbuilder.mesh.sculpt";

/// Parameters of [`SCULPT`].
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(extend("additionalProperties" = false))]
struct Params {
    /// The scene object; the selected one by default.
    #[serde(default)]
    id: Option<IdParam>,
    /// The brush.
    #[serde(flatten)]
    brush: Brush,
    /// The touches of the brush in their order, `spacing` radii apart.
    #[schemars(length(min = 1, max = 10_000))]
    samples: Vec<Sample>,
}

/// The result of a stroke.
#[derive(Debug, Serialize, JsonSchema)]
struct Sculpted {
    /// The object whose mesh was edited.
    id: IdParam,
    /// The number of vertices that moved.
    moved: usize,
}

fn sculpt(ctx: &mut Context<'_>, p: Params) -> Result<Sculpted> {
    let object = target(ctx, p.id)?;
    let mut moved = 0;
    edit_mesh(ctx, object, |mesh, _| {
        let mut stroke = Stroke::new(Arc::new(mesh.clone()), p.brush)?;
        for sample in &p.samples {
            stroke.add(sample)?;
        }
        let out = stroke.mesh()?;
        let pairs = mesh.vertices().iter().zip(out.vertices());
        moved = pairs.filter(|(a, b)| a != b).count();
        if moved == 0 {
            return Err(Error::new(BRUSH_MISSES));
        }
        Ok(Changed {
            mesh: out,
            picked: Selection::default(),
        })
    })?;
    Ok(Sculpted {
        id: IdParam(object),
        moved,
    })
}

const LABEL: Message = Message {
    message_id: "mb-cmd-mesh-sculpt",
};
const DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-sculpt-description",
};

/// Registers the command of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
pub(crate) fn register(registry: &mut Registry) -> Result<()> {
    edit(
        registry,
        CommandSpec::new(SCULPT, LABEL.message_id, DESCRIPTION.message_id, sculpt),
    )
}
