//! The commands that make one body of several scene objects or several objects of one.

use std::collections::BTreeSet;
use std::sync::Arc;

use arc_base::{Error, ObjectId, Result, id::Identifier};
use arc_command::{Context, IdParam, Registry};
use arc_doc::Header;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::combine::{append, only, parts};
use meshbuilder_model::modifier::boolean::{Combination, combine};
use meshbuilder_model::modifier::{MAX_CORNERS, Modifier, Other};
use meshbuilder_model::scene::{self, MESH, MeshData, SceneObject};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::mesh::target;
use crate::modifier::{Modified, bake, baked, one_and_others, report};
use crate::object::{choose, create_object, place_below, remove};
use crate::tool::Picked;

/// Unites, subtracts or intersects objects.
pub const BOOLEAN: &str = "meshbuilder.object.boolean";
/// Joins objects into one.
pub const JOIN: &str = "meshbuilder.object.join";
/// Takes a mesh apart into several objects.
pub const SEPARATE: &str = "meshbuilder.object.separate";

/// The most objects one call of [`SEPARATE`] makes.
// shortcut: each part goes through the whole mesh once, sort the faces by part when meshes of a
// million faces with hundreds of parts are taken apart.
const MAX_PARTS: usize = 1000;

/// What `others` draw, placed relative to `id`.
fn drawn(ctx: &mut Context<'_>, id: ObjectId, others: &[ObjectId]) -> Result<Vec<Other>> {
    let limits = *ctx.limits();
    let snapshot = ctx.txn()?.snapshot().clone();
    let into = scene::world_matrix(&snapshot, id)?.inverse()?;
    let own = SceneObject::of(&snapshot, id)?.material;
    let mut corners = 0_u64;
    let mut out = Vec::with_capacity(others.len());
    for other in others {
        ctx.checkpoint()?;
        let made = scene::evaluated(&snapshot, *other, &limits)?;
        let mesh = made.ok_or_else(|| Error::new(codes::NO_MESH))?.mesh.clone();
        let count = mesh.faces().iter().map(|(_, c)| c.len() as u64);
        corners = corners.saturating_add(count.sum());
        if corners > MAX_CORNERS {
            let code = meshbuilder_model::error::codes::LIMIT_EXCEEDED;
            return Err(Error::new(code).with_arg("what", "corners"));
        }
        let material = SceneObject::of(&snapshot, *other)?.material;
        out.push(Other {
            mesh,
            matrix: into.after(&scene::world_matrix(&snapshot, *other)?),
            // A face that would look the same anyway goes on following its object.
            material: material.filter(|m| Some(*m) != own),
        });
    }
    Ok(out)
}

/// What `id` draws, which becomes its mesh, and its modifiers that are turned off, which stay.
fn body(ctx: &mut Context<'_>, id: ObjectId) -> Result<(Arc<PolyMesh>, Vec<Modifier>)> {
    let mut modifiers = SceneObject::of(ctx.txn()?.snapshot(), id)?.modifiers;
    let mesh = baked(ctx, id, &modifiers)?;
    modifiers.retain(|m| !m.enabled);
    Ok((mesh, modifiers))
}

/// Gives `id` its new mesh and deletes `others` unless `keep`. What stood below a deleted object
/// stays where it is in the scene, below the next object above.
fn finish(
    ctx: &mut Context<'_>,
    id: ObjectId,
    (mesh, left): (PolyMesh, Vec<Modifier>),
    others: Vec<ObjectId>,
    keep: bool,
) -> Result<Modified> {
    bake(ctx, id, mesh, left)?;
    if !keep {
        let limits = *ctx.limits();
        let gone: BTreeSet<ObjectId> = others.into_iter().collect();
        let txn = ctx.txn()?;
        let snapshot = txn.snapshot().clone();
        for (child, parent) in scene::objects(&snapshot)? {
            if parent.is_some_and(|p| gone.contains(&p)) && !gone.contains(&child) {
                let above = scene::ancestors(&snapshot, child)?;
                let parent = above.into_iter().find(|a| !gone.contains(a));
                place_below(txn, child, parent, true)?;
            }
        }
        remove(txn, &gone, &limits)?;
    }
    choose(ctx, vec![id])?;
    report(ctx, id)
}

/// Parameters of [`BOOLEAN`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BooleanObjects {
    /// What is left of the object that stays.
    #[serde(default)]
    pub operation: Combination,
    /// The object that stays; the last one of the others by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The objects that are added to it, cut away from it or intersected with it; the selection
    /// when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
    /// Whether the other objects stay too.
    #[serde(default)]
    pub keep: bool,
}

fn boolean(ctx: &mut Context<'_>, p: BooleanObjects) -> Result<Modified> {
    let (id, others) = one_and_others(ctx, p.id, &p.objects)?;
    let limits = *ctx.limits();
    let bodies = drawn(ctx, id, &others)?;
    let (mut mesh, left) = body(ctx, id)?;
    for other in &bodies {
        ctx.checkpoint()?;
        let seed: ObjectId = ctx.new_id();
        let made = combine(&mesh, other, p.operation, seed.as_u128(), &limits)?;
        mesh = Arc::new(made);
    }
    let mesh = PolyMesh::clone(&mesh);
    finish(ctx, id, (mesh, left), others, p.keep)
}

/// Parameters of [`JOIN`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JoinObjects {
    /// The object that stays; the last one of the others by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The objects whose meshes go into it; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
    /// Whether the other objects stay too.
    #[serde(default)]
    pub keep: bool,
}

fn join(ctx: &mut Context<'_>, p: JoinObjects) -> Result<Modified> {
    let (id, others) = one_and_others(ctx, p.id, &p.objects)?;
    let limits = *ctx.limits();
    let bodies = drawn(ctx, id, &others)?;
    let (mesh, left) = body(ctx, id)?;
    let seed: ObjectId = ctx.new_id();
    let mesh = append(&mesh, &bodies, seed.as_u128(), &limits)?;
    finish(ctx, id, (mesh, left), others, p.keep)
}

/// Parameters of [`SEPARATE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Separate {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The faces that become a new object; without any, every part that hangs together becomes
    /// one.
    #[serde(default)]
    #[schemars(length(max = 1_000_000))]
    pub faces: Vec<String>,
}

/// What [`SEPARATE`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Separated {
    /// The object and the new ones beside it, which are selected afterwards.
    pub objects: Vec<IdParam>,
}

fn separate(ctx: &mut Context<'_>, p: Separate) -> Result<Separated> {
    let id = target(ctx, p.id)?;
    let limits = *ctx.limits();
    let snapshot = ctx.txn()?.snapshot().clone();
    let object = SceneObject::of(&snapshot, id)?;
    let parent = scene::ancestors(&snapshot, id)?.first().copied();
    let mesh = scene::mesh_of(&snapshot, id, &limits)?;
    let mesh = mesh.ok_or_else(|| Error::new(codes::NO_MESH))?;
    // The part each face goes to; the first one stays in the object.
    let numbers = if p.faces.is_empty() {
        parts(&mesh)
    } else {
        let picked = Picked {
            faces: p.faces,
            ..Picked::default()
        };
        let picked = picked.selection()?;
        picked.check(&mesh)?;
        let faces = mesh.faces().iter();
        let faces = faces.map(|(face, _)| usize::from(picked.faces.contains(face)));
        faces.collect()
    };
    let count = numbers.iter().max().map_or(0, |last| last + 1);
    if count < 2 || !numbers.contains(&0) {
        return Err(Error::new(codes::ONE_PART));
    }
    if count > MAX_PARTS {
        let max = i64::try_from(MAX_PARTS).unwrap_or(i64::MAX);
        return Err(Error::new(codes::TOO_MANY_PARTS).with_arg("max", max));
    }
    let part = |n: usize| only(&mesh, |face| numbers.get(face) == Some(&n), &limits);
    let mut objects = vec![id];
    for n in 1..count {
        ctx.checkpoint()?;
        let own: ObjectId = ctx.new_id();
        let values = MeshData::Edited(part(n)?).values();
        ctx.txn()?.create(MESH, own, Header::default(), values)?;
        let mut object = object.clone();
        object.mesh = Some(own);
        objects.push(create_object(ctx, parent, object)?);
    }
    bake(ctx, id, part(0)?, object.modifiers)?;
    choose(ctx, objects.clone())?;
    Ok(Separated {
        objects: objects.into_iter().map(IdParam).collect(),
    })
}

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[rustfmt::skip]
pub fn register(registry: &mut Registry) -> Result<()> {
    command!(registry, BOOLEAN, message_id: "mb-cmd-object-boolean", message_id: "mb-cmd-object-boolean-description", boolean, {"operation": "difference", "keep": true})?;
    command!(registry, JOIN, message_id: "mb-cmd-object-join", message_id: "mb-cmd-object-join-description", join, {"keep": true})?;
    command!(registry, SEPARATE, message_id: "mb-cmd-object-separate", message_id: "mb-cmd-object-separate-description", separate, {})
}
