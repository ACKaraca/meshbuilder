//! The mesh operations of `meshbuilder-model` as commands.
//!
//! A [`Tool`] is one operation with everything the command, the live preview of the window and
//! its settings panel need. [`Tool::of`] makes one from an [`Operation`] type; [`crate::tools`]
//! lists them all.

use std::sync::Arc;

use arc_base::id::Identifier;
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::error::codes::PARAMS_INVALID;
use arc_command::schema::schema_for;
use arc_command::{CommandSpec, Context, IdParam, Registry};
use meshbuilder_model::operation::{Changed, Drag, Operation, Selection, Takes};
use meshbuilder_model::{ComponentId, PolyMesh};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::codes;
use crate::mesh::{edit_mesh, target};
use crate::{Message, edit};

type Apply = dyn Fn(&Value, &PolyMesh, &Selection, u128, &Limits) -> Result<Changed> + Send + Sync;

/// One mesh operation as the commands and the window use it.
#[derive(Clone)]
pub struct Tool {
    /// The command identifier.
    pub command: String,
    /// The message identifier of the name.
    pub label: &'static str,
    /// The message identifier of the description.
    pub description: &'static str,
    /// What has to be picked.
    pub takes: Takes,
    /// Whether the operation works on the whole mesh when nothing is picked.
    pub whole: bool,
    /// The setting a drag of the pointer changes.
    pub drag: Option<Drag>,
    /// The JSON Schema of the settings.
    pub settings: Value,
    /// The settings with their defaults.
    pub defaults: Value,
    apply: Arc<Apply>,
    register: fn(&Tool, &mut Registry) -> Result<()>,
}

impl std::fmt::Debug for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Tool").field(&self.command).finish()
    }
}

/// Parameters of the command of an operation with the settings `S`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(extend("additionalProperties" = false))]
struct Params<S> {
    /// The scene object; the selected one by default.
    #[serde(default)]
    id: Option<IdParam>,
    /// The vertex identifiers.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    vertices: Vec<String>,
    /// The edges, each as the identifiers of its two vertices.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    edges: Vec<[String; 2]>,
    /// The face identifiers as `meshbuilder.mesh.faces` lists them.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    faces: Vec<String>,
    /// The settings of the operation.
    #[serde(flatten)]
    settings: S,
}

/// The components a command picked for the next one, by identifier.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Picked {
    /// The vertices.
    pub vertices: Vec<String>,
    /// The edges, each as its two vertices.
    pub edges: Vec<[String; 2]>,
    /// The faces.
    pub faces: Vec<String>,
}

impl From<&Selection> for Picked {
    fn from(selection: &Selection) -> Self {
        let text = |id: &ComponentId| id.to_string();
        Self {
            vertices: selection.vertices.iter().map(text).collect(),
            edges: selection
                .edges
                .iter()
                .map(|[a, b]| [text(a), text(b)])
                .collect(),
            faces: selection.faces.iter().map(text).collect(),
        }
    }
}

impl Picked {
    /// The components.
    ///
    /// # Errors
    /// `mb.model.component_id_invalid` for a text that is no identifier.
    pub fn selection(&self) -> Result<Selection> {
        let ids = |texts: &[String]| texts.iter().map(|t| t.parse()).collect::<Result<Vec<_>>>();
        let edges = self
            .edges
            .iter()
            .map(|[a, b]| Ok([a.parse()?, b.parse()?]))
            .collect::<Result<Vec<_>>>()?;
        Ok(Selection {
            vertices: ids(&self.vertices)?.into_iter().collect(),
            faces: ids(&self.faces)?.into_iter().collect(),
            ..Selection::of_edges(edges)
        })
    }
}

/// The result of an operation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Edited {
    /// The object whose mesh was edited.
    pub id: IdParam,
    /// The number of vertices.
    pub vertices: usize,
    /// The number of faces.
    pub faces: usize,
    /// What the operation leaves picked, such as the faces it moved.
    pub picked: Picked,
}

/// `picked` with components of the kind `takes` in it. Without any, they follow from the
/// others: the faces whose corners are all picked, the edges whose ends are.
fn fitting(mesh: &PolyMesh, picked: &Selection, takes: Takes) -> Selection {
    let mut out = picked.clone();
    let vertices = || picked.vertex_indices(mesh);
    let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
    match takes {
        Takes::Faces if picked.faces.is_empty() && !picked.is_empty() => {
            let vertices = vertices();
            let faces = mesh.faces().iter();
            let inside = faces.filter(|(_, c)| c.iter().all(|v| vertices.contains(v)));
            out.faces = inside.map(|(id, _)| *id).collect();
        }
        Takes::Edges if picked.edges.is_empty() && picked.faces.is_empty() => {
            let vertices = vertices();
            let edges = mesh.edges().all.into_iter();
            let inside = edges.filter(|e| e.iter().all(|v| vertices.contains(v)));
            let ids = inside.filter_map(|[a, b]| Some([id(a)?, id(b)?]));
            out.edges = Selection::of_edges(ids).edges;
        }
        _ => {}
    }
    out
}

fn has(picked: &Selection, takes: Takes) -> bool {
    match takes {
        Takes::Faces => !picked.faces.is_empty(),
        Takes::Edges => !picked.edges.is_empty() || !picked.faces.is_empty(),
        Takes::Vertices | Takes::Any => !picked.is_empty(),
    }
}

/// Runs `settings` on `mesh` with what `picked` gives it.
fn run<O: Operation>(
    settings: &O,
    mesh: &PolyMesh,
    picked: &Selection,
    operation: u128,
    limits: &Limits,
) -> Result<Changed> {
    picked.check(mesh)?;
    let fitting = fitting(mesh, picked, O::TAKES);
    let whole = O::WHOLE && picked.is_empty();
    if !(whole || has(&fitting, O::TAKES)) {
        return Err(Error::new(match O::TAKES {
            Takes::Faces => codes::NO_FACES,
            Takes::Edges => codes::NO_EDGES,
            Takes::Vertices | Takes::Any => codes::NOTHING_NAMED,
        }));
    }
    settings.apply(mesh, &fitting, operation, limits)
}

fn command<O: Operation>(ctx: &mut Context<'_>, p: &Params<O>) -> Result<Edited> {
    let object = target(ctx, p.id)?;
    let picked = Picked {
        vertices: p.vertices.clone(),
        edges: p.edges.clone(),
        faces: p.faces.clone(),
    }
    .selection()?;
    let seed: ObjectId = ctx.new_id();
    let changed = edit_mesh(ctx, object, |mesh, limits| {
        run(&p.settings, mesh, &picked, seed.as_u128(), limits)
    })?;
    Ok(Edited {
        id: IdParam(object),
        vertices: changed.0,
        faces: changed.1,
        picked: Picked::from(&changed.2),
    })
}

fn register<O: Operation>(tool: &Tool, registry: &mut Registry) -> Result<()> {
    let positional = match O::DRAG {
        Some(
            Drag::Along(name)
            | Drag::Width(name)
            | Drag::Part(name)
            | Drag::Turn(name)
            | Drag::Way(name),
        ) => vec![name],
        None => Vec::new(),
    };
    edit(
        registry,
        CommandSpec::new(
            tool.command.as_str(),
            tool.label,
            tool.description,
            |ctx, p: Params<O>| command(ctx, &p),
        )
        .with_positional(positional),
    )
}

impl Tool {
    /// The tool of the operation `O`.
    pub(crate) fn of<O: Operation>(label: Message, description: Message) -> Self {
        let read = |settings: &Value| {
            serde_json::from_value::<O>(settings.clone()).map_err(|_| Error::new(PARAMS_INVALID))
        };
        Self {
            command: format!("meshbuilder.mesh.{}", O::NAME),
            label: label.message_id,
            description: description.message_id,
            takes: O::TAKES,
            whole: O::WHOLE,
            drag: O::DRAG,
            settings: schema_for::<O>(),
            defaults: serde_json::to_value(O::default()).unwrap_or_default(),
            apply: Arc::new(move |settings, mesh, picked, operation, limits| {
                run(&read(settings)?, mesh, picked, operation, limits)
            }),
            register: register::<O>,
        }
    }

    /// Registers the command.
    pub(crate) fn register(&self, registry: &mut Registry) -> Result<()> {
        (self.register)(self, registry)
    }

    /// What the operation makes of `mesh` with these settings; settings that are left out take
    /// their defaults.
    ///
    /// # Errors
    /// `cmd.params.invalid` for settings of another form, and the errors of the operation.
    pub fn preview(
        &self,
        settings: &Value,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        (self.apply)(settings, mesh, picked, operation, limits)
    }
}
