//! Commands on the mesh of a scene object: extrude and inset faces, move
//! vertices and faces, list faces.
//!
//! An edit turns a primitive into an edited mesh with the same vertex and face identifiers. An
//! edit of a mesh that several objects share shows on all of them. Points and distances are in
//! the coordinates of the object, before its placement.

use arc_base::id::Identifier;
use arc_base::{Dimension, Error, Limits, ObjectId, Result};
use arc_command::{
    CommandSpec, Context, IdParam, Permission, QuantityParam, Registry, UndoBehavior,
};
use arc_doc::Snapshot;
use meshbuilder_model::mesh::newell;
use meshbuilder_model::ops::{extrude_faces, inset_faces, move_components};
use meshbuilder_model::scene::{self, MeshData, SceneObject};
use meshbuilder_model::{ComponentId, PolyMesh};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::object::write_mesh;
use crate::{Message, edit, quantity, targets};

/// Extrudes faces.
pub const EXTRUDE: &str = "meshbuilder.mesh.extrude_faces";
/// Insets faces.
pub const INSET: &str = "meshbuilder.mesh.inset_faces";
/// Moves vertices and faces.
pub const MOVE: &str = "meshbuilder.mesh.move";
/// Lists the faces of a mesh.
pub const FACES: &str = "meshbuilder.mesh.faces";

/// The most faces one call of [`FACES`] lists.
const MAX_LISTED: u32 = 10_000;

/// Parameters of [`EXTRUDE`] and [`INSET`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFaces {
    /// The distance: how far the faces move along their normals, or how far their sides move in.
    pub distance: QuantityParam,
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The face identifiers as `meshbuilder.mesh.faces` lists them; every face when empty.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub faces: Vec<String>,
}

/// Parameters of [`MOVE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveComponents {
    /// The way along X, Y and Z of the object, in meters.
    pub translation: [f64; 3],
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The vertex identifiers; every vertex when `faces` is empty as well.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub vertices: Vec<String>,
    /// The face identifiers as `meshbuilder.mesh.faces` lists them; their corners move.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub faces: Vec<String>,
}

/// The size of an edited mesh.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Edited {
    /// The object whose mesh was edited.
    pub id: IdParam,
    /// The vertices.
    pub vertices: usize,
    /// The faces.
    pub faces: usize,
}

/// The object `named` or the one selected object.
fn target(ctx: &Context<'_>, named: Option<IdParam>) -> Result<ObjectId> {
    let ids = targets(ctx, named.as_slice())?;
    match ids.as_slice() {
        [id] => Ok(*id),
        _ => Err(Error::new(codes::NO_OBJECTS)),
    }
}

fn mesh_id(snapshot: &Snapshot, object: ObjectId) -> Result<ObjectId> {
    SceneObject::of(snapshot, object)?
        .mesh
        .ok_or_else(|| Error::new(codes::NO_MESH))
}

type Operation = fn(&PolyMesh, &[ComponentId], f64, u128, &Limits) -> Result<PolyMesh>;

fn components(texts: &[String]) -> Result<Vec<ComponentId>> {
    texts.iter().map(|text| text.parse()).collect()
}

/// Replaces the mesh of `object` by what `operation` makes of it.
fn edit_mesh(
    ctx: &mut Context<'_>,
    object: ObjectId,
    operation: impl FnOnce(&PolyMesh, &Limits) -> Result<PolyMesh>,
) -> Result<Edited> {
    let limits = *ctx.limits();
    let txn = ctx.txn()?;
    let id = mesh_id(txn.snapshot(), object)?;
    let mesh = MeshData::of(txn.snapshot(), id, &limits)?.mesh(id, &limits)?;
    let edited = operation(&mesh, &limits)?;
    let result = Edited {
        id: IdParam(object),
        vertices: edited.vertices().len(),
        faces: edited.faces().len(),
    };
    write_mesh(txn, id, &MeshData::Edited(edited))?;
    Ok(result)
}

fn move_mesh(ctx: &mut Context<'_>, p: &MoveComponents) -> Result<Edited> {
    let object = target(ctx, p.id)?;
    let (vertices, faces) = (components(&p.vertices)?, components(&p.faces)?);
    edit_mesh(ctx, object, |mesh, limits| {
        move_components(mesh, &vertices, &faces, p.translation.into(), limits)
    })
}

fn edit_faces(ctx: &mut Context<'_>, p: &EditFaces, operation: Operation) -> Result<Edited> {
    let object = target(ctx, p.id)?;
    let distance = quantity(ctx, &p.distance, Dimension::LENGTH)?.value();
    let faces = components(&p.faces)?;
    let seed: ObjectId = ctx.new_id();
    edit_mesh(ctx, object, |mesh, limits| {
        operation(mesh, &faces, distance, seed.as_u128(), limits)
    })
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

const EXTRUDE_LABEL: Message = Message {
    message_id: "mb-cmd-mesh-extrude",
};
const EXTRUDE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-extrude-description",
};
const INSET_LABEL: Message = Message {
    message_id: "mb-cmd-mesh-inset",
};
const INSET_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-inset-description",
};
const MOVE_LABEL: Message = Message {
    message_id: "mb-cmd-mesh-move",
};
const MOVE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-mesh-move-description",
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
    edit(
        registry,
        CommandSpec::new(
            EXTRUDE,
            EXTRUDE_LABEL.message_id,
            EXTRUDE_DESCRIPTION.message_id,
            |ctx, p: EditFaces| edit_faces(ctx, &p, extrude_faces),
        )
        .with_positional(["distance"])
        .with_example(serde_json::json!({"distance": "500 mm"})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            INSET,
            INSET_LABEL.message_id,
            INSET_DESCRIPTION.message_id,
            |ctx, p: EditFaces| edit_faces(ctx, &p, inset_faces),
        )
        .with_positional(["distance"])
        .with_example(serde_json::json!({"distance": 0.1})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            MOVE,
            MOVE_LABEL.message_id,
            MOVE_DESCRIPTION.message_id,
            |ctx, p: MoveComponents| move_mesh(ctx, &p),
        )
        .with_positional(["translation"])
        .with_example(serde_json::json!({"translation": [0, 0, 0.5]})),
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
