//! Commands on scene objects: create a primitive or an instance, place, parent, change a field
//! and delete.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Dimension, Error, Limits, ObjectId, Quantity, Result, Tolerance};
use arc_command::{CommandSpec, Context, IdParam, QuantityParam, Registry};
use arc_doc::{FieldPath, Header, Snapshot, Txn, TypeKey, Value, ValueType};
use meshbuilder_model::animation::{is_animated, world_matrix_at};
use meshbuilder_model::edit::middle;
use meshbuilder_model::error::codes::SHAPE_FIELDS;
use meshbuilder_model::scene::{
    self, MESH, MeshData, OBJECT, OBJECT_FIELDS, SceneObject, placement_values,
};
use meshbuilder_model::transform::{Matrix, Placement};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::animation::key_changes;
use crate::error::codes;
use crate::mesh::target;
use crate::{Changed, Message, edit, quantity, shapes, targets};

/// Creates a primitive.
pub const CREATE: &str = "meshbuilder.primitive.create";
/// Changes the settings of a shape that was not edited.
pub const SET: &str = "meshbuilder.primitive.set";
/// Creates another object with the mesh of an object.
pub const INSTANCE: &str = "meshbuilder.object.instance";
/// Places an object.
pub const TRANSFORM: &str = "meshbuilder.object.transform";
/// Changes the parent of an object.
pub const PARENT: &str = "meshbuilder.object.parent";
/// Sets one field of objects or meshes.
pub const SET_FIELD: &str = "meshbuilder.object.set_field";
/// Moves objects in the scene.
pub const MOVE_OBJECTS: &str = "meshbuilder.object.move";
/// Turns objects in the scene.
pub const ROTATE_OBJECTS: &str = "meshbuilder.object.rotate";
/// Scales objects.
pub const SCALE_OBJECTS: &str = "meshbuilder.object.scale";
/// Copies objects with their meshes.
pub const DUPLICATE: &str = "meshbuilder.object.duplicate";
/// Deletes objects.
pub const DELETE: &str = "meshbuilder.object.delete";

/// Parameters of [`CREATE`]. A size of another shape is refused.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// The shape.
    #[schemars(schema_with = "shapes::name_schema")]
    pub shape: String,
    /// The object name; by default the name of the shape. A number is added to a taken name.
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub name: Option<String>,
    /// The position of the center in meters; the origin by default.
    #[serde(default)]
    pub position: [f64; 3],
    /// The size along X.
    #[serde(default)]
    pub width: Option<QuantityParam>,
    /// The size along Y.
    #[serde(default)]
    pub depth: Option<QuantityParam>,
    /// The size along Z.
    #[serde(default)]
    pub height: Option<QuantityParam>,
    /// The radius.
    #[serde(default)]
    pub radius: Option<QuantityParam>,
    /// The radius at the top of a cone; zero ends in a point.
    #[serde(default)]
    pub top_radius: Option<QuantityParam>,
    /// The faces around the axis.
    #[serde(default)]
    pub segments: Option<u32>,
    /// The bands of a sphere from pole to pole, or of each end of a capsule.
    #[serde(default)]
    pub rings: Option<u32>,
    /// Any settings of the shape, such as `{"major_radius": 1}` for a torus. What is left out
    /// has its default.
    #[serde(default)]
    #[schemars(schema_with = "shapes::settings_schema")]
    pub settings: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Parameters of [`SET`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetShape {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The settings to change; the others stay.
    #[schemars(schema_with = "shapes::settings_schema")]
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// Changes the settings of a shape that was not edited.
fn set_shape(ctx: &mut Context<'_>, p: SetShape) -> Result<Changed> {
    let object = target(ctx, p.id)?;
    let limits = *ctx.limits();
    let txn = ctx.txn()?;
    let id = SceneObject::of(txn.snapshot(), object)?
        .mesh
        .ok_or_else(|| Error::new(codes::NO_MESH))?;
    let (name, mut settings) = shapes::settings_of(&MeshData::of(txn.snapshot(), id, &limits)?)?;
    shapes::merge(&mut settings, p.settings)?;
    write_mesh(txn, id, &shapes::data(&name, settings)?)?;
    Ok(Changed { objects: 1 })
}

/// The result of a creating command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Created {
    /// The new scene object.
    pub id: IdParam,
    /// Its mesh.
    pub mesh: IdParam,
}

/// Selects `ids` now, and again when the command is undone and redone.
pub(crate) fn choose(ctx: &mut Context<'_>, ids: Vec<ObjectId>) -> Result<()> {
    ctx.set_selection(ids.clone())?;
    ctx.set_selection_after(ids);
    Ok(())
}

/// Creates a scene object below `parent` and selects it.
pub(crate) fn create_object(
    ctx: &mut Context<'_>,
    parent: Option<ObjectId>,
    mut object: SceneObject,
) -> Result<ObjectId> {
    let id = ctx.new_id();
    let txn = ctx.txn()?;
    object.name = scene::free_name(txn.snapshot(), parent, &object.name, None)?;
    let header = Header {
        owner: parent,
        ..Header::default()
    };
    txn.create(OBJECT, id, header, object.values())?;
    choose(ctx, vec![id])?;
    Ok(id)
}

fn create(ctx: &mut Context<'_>, p: Create) -> Result<Created> {
    let shape = shapes::shapes()
        .into_iter()
        .find(|s| s.name == p.shape)
        .ok_or_else(|| Error::new(codes::FIELD_VALUE).with_arg("field", "shape"))?;
    let serde_json::Value::Object(mut settings) = shape.defaults else {
        return Err(Error::new(SHAPE_FIELDS));
    };
    let mut given = p.settings.unwrap_or_default();
    for (name, length) in [
        ("width", &p.width),
        ("depth", &p.depth),
        ("height", &p.height),
        ("radius", &p.radius),
        ("top_radius", &p.top_radius),
    ] {
        if let Some(length) = length {
            let value = quantity(ctx, length, Dimension::LENGTH)?.value();
            given.insert(name.into(), value.into());
        }
    }
    for (name, count) in [("segments", p.segments), ("rings", p.rings)] {
        if let Some(count) = count {
            given.insert(name.into(), count.into());
        }
    }
    shapes::merge(&mut settings, given)?;
    let values = shapes::data(shape.name, settings)?.values();
    let mesh: ObjectId = ctx.new_id();
    ctx.txn()?.create(MESH, mesh, Header::default(), values)?;
    let object = SceneObject {
        name: p.name.unwrap_or_else(|| shape.object_name.to_owned()),
        placement: Placement {
            translation: Point3::from(p.position),
            ..Placement::default()
        },
        mesh: Some(mesh),
        ..SceneObject::default()
    };
    let id = create_object(ctx, None, object)?;
    Ok(Created {
        id: IdParam(id),
        mesh: IdParam(mesh),
    })
}

/// Parameters of [`INSTANCE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    /// The object whose mesh the new object shares; an edit of the mesh shows on both.
    pub id: IdParam,
    /// The offset from it in meters, in the coordinates of its parent.
    #[serde(default)]
    pub offset: [f64; 3],
}

fn instance(ctx: &mut Context<'_>, p: Instance) -> Result<Created> {
    let snapshot = ctx.txn()?.snapshot().clone();
    let mut object = SceneObject::of(&snapshot, p.id.0)?;
    let mesh = object.mesh.ok_or_else(|| Error::new(codes::NO_MESH))?;
    object.placement.translation += Vector3::from(p.offset);
    let parent = snapshot.get(snapshot.resolve(p.id.0)?)?.header.owner;
    let id = create_object(ctx, parent, object)?;
    Ok(Created {
        id: IdParam(id),
        mesh: IdParam(mesh),
    })
}

/// Parameters of [`TRANSFORM`]. A part that is left out stays as it is.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    /// The scene object.
    pub id: IdParam,
    /// The position in the coordinates of the parent, in meters.
    #[serde(default)]
    pub translation: Option<[f64; 3]>,
    /// The angles about X, Y and Z, applied in this order.
    #[serde(default)]
    pub rotation: Option<[QuantityParam; 3]>,
    /// The scale factors along X, Y and Z; none is zero.
    #[serde(default)]
    pub scale: Option<[f64; 3]>,
}

/// Writes the placement fields of `id` that differ from `from`.
pub(crate) fn write_placement(
    txn: &mut Txn,
    id: ObjectId,
    from: &Placement,
    to: &Placement,
) -> Result<()> {
    let fields = OBJECT_FIELDS.iter().skip(1);
    let values = placement_values(from).into_iter().zip(placement_values(to));
    for (field, (old, new)) in fields.zip(values) {
        if !old.bits_eq(&new) {
            txn.modify(id, FieldPath::new(*field), Some(new))?;
        }
    }
    Ok(())
}

fn transform(ctx: &mut Context<'_>, p: Transform) -> Result<()> {
    let id = p.id.0;
    let from = SceneObject::of(ctx.txn()?.snapshot(), id)?.placement;
    let mut to = from;
    if let Some(translation) = p.translation {
        to.translation = Point3::from(translation);
    }
    if let Some([x, y, z]) = &p.rotation {
        let angle = |q| quantity(ctx, q, Dimension::ANGLE).map(Quantity::value);
        to.rotation = Vector3::new(angle(x)?, angle(y)?, angle(z)?);
    }
    if let Some(scale) = p.scale {
        to.scale = Vector3::from(scale);
    }
    write_placement(ctx.txn()?, id, &from, &to)
}

const fn yes() -> bool {
    true
}

/// Parameters of [`PARENT`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Parent {
    /// The scene object.
    pub id: IdParam,
    /// The new parent; none puts the object at the top.
    #[serde(default)]
    pub parent: Option<IdParam>,
    /// Whether the object stays where it is in the scene (the default) or keeps the numbers of
    /// its placement and moves with the new parent.
    #[serde(default = "yes")]
    pub keep_world: bool,
}

fn parent(ctx: &mut Context<'_>, p: Parent) -> Result<()> {
    let parent = p.parent.map(|parent| parent.0);
    place_below(ctx.txn()?, p.id.0, parent, p.keep_world)
}

/// Puts `id` below `parent`; with `keep_world` it stays where it is in the scene.
pub(crate) fn place_below(
    txn: &mut Txn,
    id: ObjectId,
    parent: Option<ObjectId>,
    keep_world: bool,
) -> Result<()> {
    let object = SceneObject::of(txn.snapshot(), id)?;
    let world = scene::world_matrix(txn.snapshot(), id)?;
    txn.relink(id, parent)?;
    // Cycles, the depth of everything below and a parent of another type show up here.
    for below in scene::with_descendants(txn.snapshot(), [id])? {
        scene::ancestors(txn.snapshot(), below)?;
    }
    if keep_world {
        let local = match parent {
            Some(parent) => scene::world_matrix(txn.snapshot(), parent)?
                .inverse()?
                .after(&world),
            None => world,
        };
        let to = Placement::from_matrix(&local)?;
        write_placement(txn, id, &object.placement, &to)?;
    }
    rename(txn, id, &object.name)
}

/// Names `id` `wanted`, with a number when a sibling has the name.
pub(crate) fn rename(txn: &mut Txn, id: ObjectId, wanted: &str) -> Result<()> {
    let snapshot = txn.snapshot();
    let parent = snapshot.get(snapshot.resolve(id)?)?.header.owner;
    let name = scene::free_name(snapshot, parent, wanted, Some(id))?;
    if SceneObject::of(snapshot, id)?.name != name {
        txn.modify(id, FieldPath::new("name"), Some(Value::String(name)))?;
    }
    Ok(())
}

/// Parameters of [`SET_FIELD`], the shape of the property grid's edits.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetField {
    /// The scene objects or meshes; each must have the field.
    #[schemars(length(min = 1, max = 10000))]
    pub objects: Vec<IdParam>,
    /// The field: `name`, `translation`, `rotation_x` to `rotation_z`, `scale_x` to `scale_z`,
    /// `hidden` or `locked` of an object; `width`, `depth`, `height`, `radius`, `segments` or `rings` of a mesh.
    #[schemars(length(max = 64))]
    pub field: String,
    /// The value: a text for the name, `[x, y, z]` in meters for the translation, a number in
    /// meters or radians or a text with a unit for sizes and angles, a number for the rest.
    pub value: serde_json::Value,
}

/// The value of a field of type `value_type` from its JSON form.
fn field_value(
    ctx: &Context<'_>,
    field: &str,
    value_type: &ValueType,
    json: &serde_json::Value,
) -> Result<Value> {
    let read = || -> Option<Result<Value>> {
        Some(Ok(match value_type {
            // The other texts are JSON that their own commands write.
            ValueType::String if field == "name" => Value::String(json.as_str()?.to_owned()),
            ValueType::Bool => Value::Bool(json.as_bool()?),
            ValueType::F64 => Value::F64(json.as_f64()?),
            ValueType::I64 => Value::I64(json.as_i64()?),
            ValueType::Quantity(dimension) => {
                let param = match json.as_str() {
                    Some(text) => QuantityParam::Text(text.to_owned()),
                    None => QuantityParam::Si(json.as_f64()?),
                };
                return Some(quantity(ctx, &param, *dimension).map(Value::Quantity));
            }
            ValueType::Point3 => {
                let list = json.as_array()?;
                let numbers: Vec<f64> = list.iter().filter_map(|v| v.as_f64()).collect();
                match (list.len(), numbers.as_slice()) {
                    (3, &[x, y, z]) => Value::Point3(Point3::new(x, y, z)),
                    _ => return None,
                }
            }
            _ => {
                return Some(Err(
                    Error::new(codes::FIELD_NOT_EDITABLE).with_arg("field", field)
                ));
            }
        }))
    };
    read().unwrap_or_else(|| Err(Error::new(codes::FIELD_VALUE).with_arg("field", field)))
}

fn set_field(ctx: &mut Context<'_>, p: SetField) -> Result<Changed> {
    let ids = targets(ctx, &p.objects)?;
    for id in &ids {
        let snapshot = ctx.txn()?.snapshot().clone();
        let key = snapshot
            .type_key(snapshot.resolve(*id)?)
            .map_or("", TypeKey::as_str);
        let value_type = snapshot
            .registry()
            .get(key)
            .and_then(|decl| decl.schema.fields.iter().find(|f| f.name == p.field))
            .map(|f| &f.value_type)
            .ok_or_else(|| {
                Error::new(codes::FIELD_NOT_EDITABLE).with_arg("field", p.field.as_str())
            })?;
        match field_value(ctx, &p.field, value_type, &p.value)? {
            Value::String(name) if p.field == "name" => rename(ctx.txn()?, *id, &name)?,
            // The other texts are settings with commands of their own.
            Value::String(_) => {
                return Err(
                    Error::new(codes::FIELD_NOT_EDITABLE).with_arg("field", p.field.as_str())
                );
            }
            value => ctx
                .txn()?
                .modify(*id, FieldPath::new(p.field.as_str()), Some(value))?,
        }
    }
    Ok(Changed { objects: ids.len() })
}

/// Parameters of [`MOVE_OBJECTS`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveObjects {
    /// The way along X, Y and Z of the scene, in meters.
    pub translation: [f64; 3],
    /// The frame the objects are shown at: one with keys gets a key there instead of a new place
    /// for every frame.
    #[serde(default)]
    pub frame: Option<i32>,
    /// The scene objects; the selection when empty. What is below an object moves with it.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// The objects a command works on without those below another one of them.
pub(crate) fn top_targets(ctx: &mut Context<'_>, named: &[IdParam]) -> Result<Vec<ObjectId>> {
    let ids = targets(ctx, named)?;
    let snapshot = ctx.txn()?.snapshot();
    let mut top = Vec::with_capacity(ids.len());
    for id in &ids {
        SceneObject::of(snapshot, *id)?;
        let above = scene::ancestors(snapshot, *id)?;
        if !above.iter().any(|a| ids.binary_search(a).is_ok()) {
            top.push(*id);
        }
    }
    Ok(top)
}

fn move_objects(ctx: &mut Context<'_>, p: MoveObjects) -> Result<Changed> {
    let way = Matrix::translation(Vector3::from(p.translation));
    place_objects(ctx, &p.objects, None, true, p.frame, |world, _| {
        way.after(world)
    })
}

/// Parameters of [`ROTATE_OBJECTS`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RotateObjects {
    /// The angle, counterclockwise seen from the tip of the axis.
    pub angle: QuantityParam,
    /// The direction of the axis in the scene; Z by default.
    #[serde(default = "up")]
    pub axis: [f64; 3],
    /// A point of the axis in the scene; the middle of the objects by default.
    #[serde(default)]
    pub pivot: Option<[f64; 3]>,
    /// Whether each object turns about its own origin instead.
    #[serde(default)]
    pub individual: bool,
    /// The frame the objects are shown at: one with keys gets a key there instead of a new place
    /// for every frame.
    #[serde(default)]
    pub frame: Option<i32>,
    /// The scene objects; the selection when empty. What is below an object turns with it.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

const fn up() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

/// Parameters of [`SCALE_OBJECTS`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScaleObjects {
    /// The factors along the axes of each object; none is zero.
    pub factors: [f64; 3],
    /// The point of the scene that stays; the middle of the objects by default.
    #[serde(default)]
    pub pivot: Option<[f64; 3]>,
    /// Whether each object keeps its own origin instead.
    #[serde(default)]
    pub individual: bool,
    /// The frame the objects are shown at: one with keys gets a key there instead of a new place
    /// for every frame.
    #[serde(default)]
    pub frame: Option<i32>,
    /// The scene objects; the selection when empty. What is below an object is scaled with it.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// The scene matrix of the object `id`, at `frame` when one is given.
fn matrix_at(snapshot: &Snapshot, id: ObjectId, frame: Option<i32>) -> Result<Matrix> {
    match frame {
        Some(frame) => world_matrix_at(snapshot, id, f64::from(frame)),
        None => scene::world_matrix(snapshot, id),
    }
}

/// The placements of `objects`, at `frame` when one is given, after `change`, which gets the scene matrix of an object and the
/// point that stays: its own origin when `individual`, else `pivot` or the middle of the origins.
/// The objects stand side by side: none is below another one.
///
/// # Errors
/// The errors of [`scene::world_matrix`] and [`Placement::from_matrix`].
pub fn changed_placements(
    snapshot: &Snapshot,
    objects: &[ObjectId],
    pivot: Option<Point3>,
    individual: bool,
    frame: Option<i32>,
    change: impl Fn(&Matrix, Point3) -> Matrix,
) -> Result<Vec<(ObjectId, Placement)>> {
    let of = |id: &ObjectId| Ok((*id, matrix_at(snapshot, *id, frame)?));
    let worlds: Vec<(ObjectId, Matrix)> = objects.iter().map(of).collect::<Result<_>>()?;
    let origins: Vec<Point3> = worlds
        .iter()
        .map(|(_, m)| m.point(&Point3::origin()))
        .collect();
    let pivot = pivot.unwrap_or_else(|| middle(&origins));
    let placements = worlds.iter().zip(origins).map(|((id, world), origin)| {
        let to = change(world, if individual { origin } else { pivot });
        let local = match scene::ancestors(snapshot, *id)?.first() {
            Some(parent) => matrix_at(snapshot, *parent, frame)?.inverse()?.after(&to),
            None => to,
        };
        Ok((*id, Placement::from_matrix(&local)?))
    });
    placements.collect()
}

fn place_objects(
    ctx: &mut Context<'_>,
    named: &[IdParam],
    pivot: Option<[f64; 3]>,
    individual: bool,
    frame: Option<i32>,
    change: impl Fn(&Matrix, Point3) -> Matrix,
) -> Result<Changed> {
    let ids = top_targets(ctx, named)?;
    let snapshot = ctx.txn()?.snapshot().clone();
    let pivot = pivot.map(Point3::from);
    for (id, to) in changed_placements(&snapshot, &ids, pivot, individual, frame, change)? {
        let object = SceneObject::of(&snapshot, id)?;
        match frame.filter(|_| is_animated(&object)) {
            Some(frame) => key_changes(ctx, id, &object, frame, &to)?,
            None => write_placement(ctx.txn()?, id, &object.placement, &to)?,
        }
    }
    Ok(Changed { objects: ids.len() })
}

fn rotate_objects(ctx: &mut Context<'_>, p: RotateObjects) -> Result<Changed> {
    let angle = quantity(ctx, &p.angle, Dimension::ANGLE)?.value();
    let axis = Vector3::from(p.axis)
        .try_normalize(Tolerance::DEFAULT.angular)
        .ok_or_else(|| Error::new(codes::FIELD_VALUE).with_arg("field", "axis"))?;
    place_objects(
        ctx,
        &p.objects,
        p.pivot,
        p.individual,
        p.frame,
        |world, pivot| Matrix::rotation(pivot, axis, angle).after(world),
    )
}

fn scale_objects(ctx: &mut Context<'_>, p: ScaleObjects) -> Result<Changed> {
    let factors = Vector3::from(p.factors);
    place_objects(
        ctx,
        &p.objects,
        p.pivot,
        p.individual,
        p.frame,
        |world, pivot| scaled(world, pivot, factors),
    )
}

/// `world` scaled by `factors` along its own axes, with its origin moved away from `pivot`.
#[must_use]
pub fn scaled(world: &Matrix, pivot: Point3, factors: Vector3) -> Matrix {
    let own = Placement {
        scale: factors,
        ..Placement::default()
    };
    let origin = world.point(&Point3::origin());
    let to = pivot + (origin - pivot).component_mul(&factors);
    let shift = Matrix::translation(to - origin);
    shift.after(&world.after(&own.matrix()))
}

/// Parameters of [`DUPLICATE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Duplicate {
    /// The scene objects; the selection when empty. What is below an object is copied with it.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// What [`DUPLICATE`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Duplicated {
    /// The copies of the named objects, which are selected afterwards.
    pub objects: Vec<IdParam>,
}

/// Copies objects with everything below them. The copies have meshes of their own; copies of
/// objects that share a mesh share the copy of it.
fn duplicate(ctx: &mut Context<'_>, p: Duplicate) -> Result<Duplicated> {
    let roots = top_targets(ctx, &p.objects)?;
    let snapshot = ctx.txn()?.snapshot().clone();
    let mut copies: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    // An object comes before those below it, so the copy of its parent exists already.
    for id in scene::with_descendants(&snapshot, roots.iter().copied())? {
        let mut object = SceneObject::of(&snapshot, id)?;
        if let Some(mesh) = object.mesh {
            let copy = match copies.get(&mesh) {
                Some(copy) => *copy,
                None => {
                    let values = snapshot.get(snapshot.resolve(mesh)?)?.values.clone();
                    let copy = ctx.new_id();
                    ctx.txn()?.create(MESH, copy, Header::default(), values)?;
                    copies.insert(mesh, copy);
                    copy
                }
            };
            object.mesh = Some(copy);
        }
        let parent = snapshot.get(snapshot.resolve(id)?)?.header.owner;
        let parent = parent.map(|p| copies.get(&p).copied().unwrap_or(p));
        copies.insert(id, create_object(ctx, parent, object)?);
    }
    // The modifiers of the copies refer to the copies of what was copied with them.
    for copy in copies.values() {
        let txn = ctx.txn()?;
        let Ok(mut object) = SceneObject::of(txn.snapshot(), *copy) else {
            continue; // A mesh.
        };
        for modifier in &mut object.modifiers {
            if let Some(reference) = modifier.kind.settings_mut().reference() {
                reference.0 = copies.get(&reference.0).copied().unwrap_or(reference.0);
            }
        }
        write_object(txn, *copy, &object)?;
    }
    let made: Vec<ObjectId> = roots
        .iter()
        .filter_map(|r| copies.get(r).copied())
        .collect();
    choose(ctx, made.clone())?;
    Ok(Duplicated {
        objects: made.into_iter().map(IdParam).collect(),
    })
}

/// Parameters of [`DELETE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    /// The scene objects; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// Deletes the objects, everything below them and the meshes no other object uses.
fn delete(ctx: &mut Context<'_>, p: Delete) -> Result<Changed> {
    let limits = *ctx.limits();
    let roots = targets(ctx, &p.objects)?;
    let txn = ctx.txn()?;
    let snapshot = txn.snapshot().clone();
    for id in &roots {
        SceneObject::of(&snapshot, *id)?;
    }
    let doomed: BTreeSet<ObjectId> = scene::with_descendants(&snapshot, roots)?
        .into_iter()
        .collect();
    remove(txn, &doomed, &limits)?;
    Ok(Changed {
        objects: doomed.len(),
    })
}

/// Deletes `doomed`, below which no other object stands, and the meshes no other object uses.
pub(crate) fn remove(txn: &mut Txn, doomed: &BTreeSet<ObjectId>, limits: &Limits) -> Result<()> {
    let snapshot = txn.snapshot().clone();
    let mut unused = BTreeSet::new();
    let mut used = BTreeSet::new();
    for id in scene::objects(&snapshot)?.into_keys() {
        if let Some(mesh) = SceneObject::of(&snapshot, id)?.mesh {
            let set = if doomed.contains(&id) {
                &mut unused
            } else {
                &mut used
            };
            set.insert(mesh);
        }
    }
    for id in doomed.iter().chain(unused.difference(&used)) {
        txn.delete(*id)?;
    }
    txn.apply_delete_rules(limits)?;
    Ok(())
}

/// Writes `data` over the content of the mesh object `id`.
pub(crate) fn write_mesh(txn: &mut Txn, id: ObjectId, data: &MeshData) -> Result<()> {
    write(txn, id, &scene::MESH_FIELDS, data.values())
}

/// Writes `object` over the content of the scene object `id`.
pub(crate) fn write_object(txn: &mut Txn, id: ObjectId, object: &SceneObject) -> Result<()> {
    write(txn, id, &OBJECT_FIELDS, object.values())
}

/// Writes the `values` of `fields` that `id` does not have yet.
fn write(txn: &mut Txn, id: ObjectId, fields: &[&str], values: Vec<Option<Value>>) -> Result<()> {
    let snapshot = txn.snapshot();
    let old = snapshot.get(snapshot.resolve(id)?)?.values.clone();
    // An object of an earlier version has fewer fields.
    let old = old.into_iter().chain(std::iter::repeat(None));
    for (field, (old, new)) in fields.iter().zip(old.zip(values)) {
        if old != new {
            txn.modify(id, FieldPath::new(*field), new)?;
        }
    }
    Ok(())
}

const CREATE_LABEL: Message = Message {
    message_id: "mb-cmd-primitive-create",
};
const CREATE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-primitive-create-description",
};
const SET_LABEL: Message = Message {
    message_id: "mb-cmd-primitive-set",
};
const SET_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-primitive-set-description",
};
const INSTANCE_LABEL: Message = Message {
    message_id: "mb-cmd-object-instance",
};
const INSTANCE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-instance-description",
};
const TRANSFORM_LABEL: Message = Message {
    message_id: "mb-cmd-object-transform",
};
const TRANSFORM_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-transform-description",
};
const PARENT_LABEL: Message = Message {
    message_id: "mb-cmd-object-parent",
};
const PARENT_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-parent-description",
};
const SET_FIELD_LABEL: Message = Message {
    message_id: "mb-cmd-object-set-field",
};
const SET_FIELD_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-set-field-description",
};
const MOVE_OBJECTS_LABEL: Message = Message {
    message_id: "mb-cmd-object-move",
};
const MOVE_OBJECTS_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-move-description",
};
const ROTATE_OBJECTS_LABEL: Message = Message {
    message_id: "mb-cmd-object-rotate",
};
const ROTATE_OBJECTS_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-rotate-description",
};
const SCALE_OBJECTS_LABEL: Message = Message {
    message_id: "mb-cmd-object-scale",
};
const SCALE_OBJECTS_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-scale-description",
};
const DUPLICATE_LABEL: Message = Message {
    message_id: "mb-cmd-object-duplicate",
};
const DUPLICATE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-duplicate-description",
};
const DELETE_LABEL: Message = Message {
    message_id: "mb-cmd-object-delete",
};
const DELETE_DESCRIPTION: Message = Message {
    message_id: "mb-cmd-object-delete-description",
};

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[allow(clippy::too_many_lines, reason = "a list")]
pub fn register(registry: &mut Registry) -> Result<()> {
    edit(
        registry,
        CommandSpec::new(
            CREATE,
            CREATE_LABEL.message_id,
            CREATE_DESCRIPTION.message_id,
            create,
        )
        .with_positional(["shape"])
        .with_example(serde_json::json!({"shape": "box", "width": "2 m", "height": 0.5})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            SET,
            SET_LABEL.message_id,
            SET_DESCRIPTION.message_id,
            set_shape,
        )
        .with_example(serde_json::json!({"settings": {"segments": 12}})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            INSTANCE,
            INSTANCE_LABEL.message_id,
            INSTANCE_DESCRIPTION.message_id,
            instance,
        ),
    )?;
    edit(
        registry,
        CommandSpec::new(
            TRANSFORM,
            TRANSFORM_LABEL.message_id,
            TRANSFORM_DESCRIPTION.message_id,
            transform,
        ),
    )?;
    edit(
        registry,
        CommandSpec::new(
            PARENT,
            PARENT_LABEL.message_id,
            PARENT_DESCRIPTION.message_id,
            parent,
        ),
    )?;
    edit(
        registry,
        CommandSpec::new(
            SET_FIELD,
            SET_FIELD_LABEL.message_id,
            SET_FIELD_DESCRIPTION.message_id,
            set_field,
        ),
    )?;
    edit(
        registry,
        CommandSpec::new(
            MOVE_OBJECTS,
            MOVE_OBJECTS_LABEL.message_id,
            MOVE_OBJECTS_DESCRIPTION.message_id,
            move_objects,
        )
        .with_positional(["translation"])
        .with_example(serde_json::json!({"translation": [1, 0, 0]})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            ROTATE_OBJECTS,
            ROTATE_OBJECTS_LABEL.message_id,
            ROTATE_OBJECTS_DESCRIPTION.message_id,
            rotate_objects,
        )
        .with_positional(["angle"])
        .with_example(serde_json::json!({"angle": "45 deg"})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            SCALE_OBJECTS,
            SCALE_OBJECTS_LABEL.message_id,
            SCALE_OBJECTS_DESCRIPTION.message_id,
            scale_objects,
        )
        .with_positional(["factors"])
        .with_example(serde_json::json!({"factors": [2, 2, 2]})),
    )?;
    edit(
        registry,
        CommandSpec::new(
            DUPLICATE,
            DUPLICATE_LABEL.message_id,
            DUPLICATE_DESCRIPTION.message_id,
            duplicate,
        ),
    )?;
    edit(
        registry,
        CommandSpec::new(
            DELETE,
            DELETE_LABEL.message_id,
            DELETE_DESCRIPTION.message_id,
            delete,
        ),
    )
}
