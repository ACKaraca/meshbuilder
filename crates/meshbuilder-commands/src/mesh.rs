//! The commands on the mesh of a scene object: the operations of [`crate::tools`] and the list of
//! faces.
//!
//! An edit turns a primitive into an edited mesh with the same vertex and face identifiers. An
//! edit of a mesh that several objects share shows on all of them. Points and distances are in
//! the coordinates of the object, before its placement.

use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Permission, Registry, UndoBehavior};
use arc_doc::Snapshot;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::mesh::newell;
use meshbuilder_model::operation::{Angle, Changed, Selection};
use meshbuilder_model::scene::{self, MeshData, SceneObject};
use meshbuilder_model::select::{Select, select};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::object::write_mesh;
use crate::tool::Picked;
use crate::{Message, targets};

/// Extrudes faces.
pub const EXTRUDE: &str = "meshbuilder.mesh.extrude_faces";
/// Insets faces.
pub const INSET: &str = "meshbuilder.mesh.inset_faces";
/// Moves components.
pub const MOVE: &str = "meshbuilder.mesh.move";
/// Turns components.
pub const ROTATE: &str = "meshbuilder.mesh.rotate";
/// Scales components.
pub const SCALE: &str = "meshbuilder.mesh.scale";
/// Deletes vertices, edges and faces.
pub const DELETE_COMPONENTS: &str = "meshbuilder.mesh.delete";
/// Merges vertices into one.
pub const MERGE: &str = "meshbuilder.mesh.merge";
/// Splits faces into quadrilaterals.
pub const SUBDIVIDE: &str = "meshbuilder.mesh.subdivide";
/// Cuts loops of edges into bands of quadrilaterals.
pub const LOOP: &str = "meshbuilder.mesh.insert_loop";
/// Lists the faces of a mesh.
pub const FACES: &str = "meshbuilder.mesh.faces";

/// The most faces one call of [`FACES`] lists.
const MAX_LISTED: u32 = 10_000;

/// The object `named` or the one selected object.
pub(crate) fn target(ctx: &Context<'_>, named: Option<IdParam>) -> Result<ObjectId> {
    let ids = targets(ctx, named.as_slice())?;
    match ids.as_slice() {
        [id] => Ok(*id),
        _ => Err(Error::new(codes::NOT_ONE_OBJECT)),
    }
}

fn mesh_id(snapshot: &Snapshot, object: ObjectId) -> Result<ObjectId> {
    SceneObject::of(snapshot, object)?
        .mesh
        .ok_or_else(|| Error::new(codes::NO_MESH))
}

/// Replaces the mesh of `object` by what `operation` makes of it: the numbers of vertices and
/// faces and what is picked afterwards.
pub(crate) fn edit_mesh(
    ctx: &mut Context<'_>,
    object: ObjectId,
    operation: impl FnOnce(&PolyMesh, &Limits) -> Result<Changed>,
) -> Result<(usize, usize, Selection)> {
    let limits = *ctx.limits();
    let txn = ctx.txn()?;
    let id = mesh_id(txn.snapshot(), object)?;
    let mesh = scene::mesh_of(txn.snapshot(), object, &limits)?;
    let mesh = mesh.ok_or_else(|| Error::new(codes::NO_MESH))?;
    let Changed { mesh, picked } = operation(&mesh, &limits)?;
    let size = (mesh.vertices().len(), mesh.faces().len());
    write_mesh(txn, id, &MeshData::Edited(mesh))?;
    Ok((size.0, size.1, picked))
}

const fn default_limit() -> u32 {
    1000
}

/// Parameters of [`FACES`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListFaces {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The faces to skip.
    #[serde(default)]
    pub offset: u32,
    /// The most faces to list.
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 10_000))]
    pub limit: u32,
}

/// One face of a mesh.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Face {
    /// The identifier.
    pub id: String,
    /// The number of corners.
    pub corners: usize,
    /// The average of the corners.
    pub center: [f64; 3],
    /// The unit normal; none for a face without area.
    pub normal: Option<[f64; 3]>,
}

/// The faces and the size of a mesh.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Faces {
    /// The vertices of the mesh.
    pub vertices: usize,
    /// The edges of the mesh.
    pub edges: usize,
    /// The edges of exactly one face; none in a closed mesh.
    pub border_edges: usize,
    /// The edges of more than two faces.
    pub non_manifold_edges: usize,
    /// The faces of the mesh, listed or not.
    pub total: usize,
    /// The listed faces.
    pub faces: Vec<Face>,
}

fn list_faces(ctx: &mut Context<'_>, p: ListFaces) -> Result<Faces> {
    let object = target(ctx, p.id)?;
    let mesh = scene::mesh_of(ctx.snapshot(), object, ctx.limits())?
        .ok_or_else(|| Error::new(codes::NO_MESH))?;
    let edges = mesh.edges();
    let listed = mesh
        .faces()
        .iter()
        .skip(p.offset as usize)
        .take(p.limit.min(MAX_LISTED) as usize);
    let faces = listed
        .map(|(id, corners)| {
            let positions = mesh.corner_positions(corners);
            let count = positions.len().max(1) as f64;
            let center = positions.iter().fold([0.0; 3], |c, p| {
                [c[0] + p.x / count, c[1] + p.y / count, c[2] + p.z / count]
            });
            Face {
                id: id.to_string(),
                corners: corners.len(),
                center,
                normal: newell(&positions).map(Into::into),
            }
        })
        .collect();
    Ok(Faces {
        vertices: mesh.vertices().len(),
        edges: edges.all.len(),
        border_edges: edges.border,
        non_manifold_edges: edges.non_manifold,
        total: mesh.faces().len(),
        faces,
    })
}

/// Picks components from the picked ones.
pub const SELECT: &str = "meshbuilder.mesh.select";

/// Parameters of [`SELECT`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectComponents {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The picked vertex identifiers.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub vertices: Vec<String>,
    /// The picked edges, each as the identifiers of its two vertices.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub edges: Vec<[String; 2]>,
    /// The picked face identifiers.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub faces: Vec<String>,
    /// What to pick.
    pub kind: Select,
    /// For `similar_normal`: the greatest angle to the picked faces; 30 degrees by default.
    #[serde(default)]
    pub angle: Option<Angle>,
}

fn select_components(ctx: &mut Context<'_>, p: SelectComponents) -> Result<Picked> {
    let object = target(ctx, p.id)?;
    let mesh = scene::mesh_of(ctx.snapshot(), object, ctx.limits())?
        .ok_or_else(|| Error::new(codes::NO_MESH))?;
    let picked = Picked {
        vertices: p.vertices,
        edges: p.edges,
        faces: p.faces,
    }
    .selection()?;
    picked.check(&mesh)?;
    let angle = p.angle.map_or(30.0_f64.to_radians(), |a| a.0);
    Ok(Picked::from(&select(p.kind, &mesh, &picked, angle)))
}

const SELECT_LABEL: Message = Message {
    message_id: "mb-cmd-mesh-select",
};
const SELECT_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-select-description",
};

const FACES_LABEL: Message = Message {
    message_id: "mb-cmd-mesh-faces",
};
const FACES_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-faces-description",
};

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
pub fn register(registry: &mut Registry) -> Result<()> {
    for tool in crate::tools::tools() {
        tool.register(registry)?;
    }
    registry.register(
        CommandSpec::new(
            SELECT,
            SELECT_LABEL.message_id,
            SELECT_DESCRIPTION.message_id,
            select_components,
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read]),
    )?;
    registry.register(
        CommandSpec::new(
            FACES,
            FACES_LABEL.message_id,
            FACES_DESCRIPTION.message_id,
            list_faces,
        )
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read]),
    )
}
