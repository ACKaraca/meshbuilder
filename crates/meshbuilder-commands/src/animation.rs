//! The commands on keys: set, move, delete, and moves that are written as a key at every frame.

use std::collections::BTreeSet;

use arc_base::math::{Point3, Vector3};
use arc_base::{Dimension, Error, ObjectId, Quantity, Result};
use arc_command::{Context, IdParam, QuantityParam, Registry};
use arc_doc::{FieldPath, Snapshot, Value};
use meshbuilder_model::animation::{
    Animation, Channel, Extrapolation, Interpolation, Key, ROTATION, SCALE, TRANSLATION,
    nearest_turn, placement_at, world_matrix_at,
};
use meshbuilder_model::camera::{Camera, looking_at, view_axes};
use meshbuilder_model::error::codes::{LIMIT_EXCEEDED, NO_CAMERA};
use meshbuilder_model::generator::Generator;
use meshbuilder_model::material::SceneSettings;
use meshbuilder_model::scene::{self, MeshData, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

use crate::error::codes;
use crate::mesh::target;
use crate::{Changed, quantity, targets};

/// Keys the placement of objects.
pub const SET_KEY: &str = "meshbuilder.animation.set_key";
/// Sets one key to a value.
pub const KEY_VALUE: &str = "meshbuilder.animation.key_value";
/// Moves keys to other frames.
pub const MOVE_KEYS: &str = "meshbuilder.animation.move_keys";
/// Deletes keys.
pub const DELETE_KEYS: &str = "meshbuilder.animation.delete_keys";
/// Deletes all keys.
pub const CLEAR: &str = "meshbuilder.animation.clear";
/// Sets how values run between and outside keys.
pub const SET_INTERPOLATION: &str = "meshbuilder.animation.set_interpolation";
/// Moves a camera around a point.
pub const ORBIT: &str = "meshbuilder.animation.orbit";
/// Moves an object along a path.
pub const FOLLOW_PATH: &str = "meshbuilder.animation.follow_path";

/// The most frames a move is written for: six channels of them fit an object.
const MAX_BAKED: i64 = 2000;

/// Channels by name, one by one or the three of a part of the placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channels {
    Translation,
    Rotation,
    Scale,
    One(Channel),
}

impl<'de> Deserialize<'de> for Channels {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Ok(match name.as_str() {
            "translation" => Self::Translation,
            "rotation" => Self::Rotation,
            "scale" => Self::Scale,
            _ => {
                let one = serde::de::value::StringDeserializer::new(name);
                Self::One(Channel::deserialize(one)?)
            }
        })
    }
}

impl JsonSchema for Channels {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Channels".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let single = Channel::ALL.map(|c| serde_json::to_value(c).unwrap_or_default());
        let mut names: Vec<serde_json::Value> = ["translation", "rotation", "scale"]
            .map(Into::into)
            .to_vec();
        names.extend(single);
        json_schema!({"type": "string", "enum": names})
    }
}

/// The channels of `named`, or `all` when empty.
fn channels(named: &[Channels], all: &[Channel]) -> BTreeSet<Channel> {
    if named.is_empty() {
        return all.iter().copied().collect();
    }
    let of = |c: &Channels| match c {
        Channels::Translation => TRANSLATION.to_vec(),
        Channels::Rotation => ROTATION.to_vec(),
        Channels::Scale => SCALE.to_vec(),
        Channels::One(channel) => vec![*channel],
    };
    named.iter().flat_map(of).collect()
}

/// Writes the animation of the object `id`.
fn write(ctx: &mut Context<'_>, id: ObjectId, from: &Animation, to: &Animation) -> Result<()> {
    to.check()?;
    if from != to {
        let text = to.text().map(Value::String);
        ctx.txn()?.modify(id, FieldPath::new("animation"), text)?;
    }
    Ok(())
}

fn snapshot(ctx: &mut Context<'_>) -> Result<Snapshot> {
    Ok(ctx.txn()?.snapshot().clone())
}

/// A placement to key instead of the one in the document.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shown {
    /// The scene object.
    pub id: IdParam,
    /// The position in the coordinates of the parent, in meters.
    pub translation: [f64; 3],
    /// The angles about X, Y and Z in radians.
    pub rotation: [f64; 3],
    /// The scale factors along X, Y and Z.
    pub scale: [f64; 3],
}

/// Parameters of [`SET_KEY`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetKey {
    /// The scene objects; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
    /// The frame.
    pub frame: i32,
    /// What gets a key, such as `translation` or `scale_z`; position, rotation and scale when
    /// empty.
    #[serde(default)]
    #[schemars(length(max = 14))]
    channels: Vec<Channels>,
    /// The way to the next key; a key that is there keeps its own, a new one is smooth.
    #[serde(default)]
    pub interpolation: Option<Interpolation>,
    /// The placements the objects are shown at, when they differ from those in the document: an
    /// animated object stands elsewhere at most frames.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub placements: Vec<Shown>,
}

/// Keys the current placement. Angles within half a turn, which is how every command but a typed
/// rotation leaves them, get the full turns that make the way from the key before the shortest.
fn set_key(ctx: &mut Context<'_>, p: SetKey) -> Result<Changed> {
    let shown: Vec<IdParam> = p.placements.iter().map(|s| s.id).collect();
    let ids = targets(
        ctx,
        if p.objects.is_empty() {
            &shown
        } else {
            &p.objects
        },
    )?;
    let all: Vec<Channel> = [TRANSLATION, ROTATION, SCALE].concat();
    let wanted = channels(&p.channels, &all);
    let snapshot = snapshot(ctx)?;
    for id in &ids {
        let object = SceneObject::of(&snapshot, *id)?;
        let shown = p.placements.iter().find(|s| s.id.0 == *id);
        let placement = shown.map_or(object.placement, |s| Placement {
            translation: Point3::from(s.translation),
            rotation: Vector3::from(s.rotation),
            scale: Vector3::from(s.scale),
        });
        key(
            ctx,
            *id,
            &object,
            p.frame,
            placement,
            &wanted,
            p.interpolation,
        )?;
    }
    Ok(Changed { objects: ids.len() })
}

/// Keys `wanted` of `object` at `frame`, where it stands at `placement`.
fn key(
    ctx: &mut Context<'_>,
    id: ObjectId,
    object: &SceneObject,
    frame: i32,
    mut placement: Placement,
    wanted: &BTreeSet<Channel>,
    interpolation: Option<Interpolation>,
) -> Result<()> {
    let from = Animation::of(object)?;
    if placement.rotation.amax() <= std::f64::consts::PI {
        let tracks = ROTATION.iter().filter_map(|c| from.tracks.get(c));
        let before = tracks
            .filter_map(|t| {
                let at = t.keys.partition_point(|k| k.frame < frame);
                t.keys.get(at.checked_sub(1)?).map(|k| k.frame)
            })
            .max();
        if let Some(before) = before {
            let near = placement_at(object, f64::from(before))?.rotation;
            placement.rotation = nearest_turn(placement.rotation, near);
        }
    }
    let mut to = from.clone();
    for channel in wanted {
        let value = match channel {
            Channel::Hidden => f64::from(u8::from(object.hidden)),
            Channel::Fov => {
                let camera = Camera::of(object)?.ok_or_else(|| Error::new(NO_CAMERA))?;
                camera.fov.0
            }
            _ => channel.of(&placement).unwrap_or_default(),
        };
        put(&mut to, *channel, frame, value, interpolation);
    }
    write(ctx, id, &from, &to)
}

/// Keys the position, the rotation or the scale of the animated `object` at `frame`: those that
/// `placement` changes there.
pub(crate) fn key_changes(
    ctx: &mut Context<'_>,
    id: ObjectId,
    object: &SceneObject,
    frame: i32,
    placement: &Placement,
) -> Result<()> {
    let from = placement_at(object, f64::from(frame))?;
    // The way over a matrix and back leaves the last digits different.
    let differs = |channel: &Channel| match (channel.of(&from), channel.of(placement)) {
        (Some(a), Some(b)) => (a - b).abs() > 1.0e-9,
        _ => false,
    };
    let wanted: BTreeSet<Channel> = [TRANSLATION, ROTATION, SCALE]
        .into_iter()
        .filter(|group| group.iter().any(differs))
        .flatten()
        .collect();
    key(ctx, id, object, frame, *placement, &wanted, None)
}

/// Sets a key that keeps the interpolation of the one it replaces unless `interpolation` is given.
fn put(
    animation: &mut Animation,
    channel: Channel,
    frame: i32,
    value: f64,
    interpolation: Option<Interpolation>,
) {
    let keys = animation.tracks.get(&channel).map(|t| t.keys.iter());
    let old = keys.into_iter().flatten().find(|k| k.frame == frame);
    let interpolation = match channel {
        Channel::Hidden => Interpolation::Constant,
        _ => interpolation
            .or(old.map(|k| k.interpolation))
            .unwrap_or_default(),
    };
    let key = Key {
        frame,
        value,
        interpolation,
    };
    animation.set(channel, key);
}

/// Parameters of [`KEY_VALUE`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyValue {
    /// The scene object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The channel.
    pub channel: Channel,
    /// The frame.
    pub frame: i32,
    /// The value: a number, or a text with a unit for lengths and angles. It is taken as it is,
    /// so `"720 deg"` are two turns.
    pub value: QuantityParam,
    /// The way to the next key; a key that is there keeps its own, a new one is smooth.
    #[serde(default)]
    pub interpolation: Option<Interpolation>,
}

fn key_value(ctx: &mut Context<'_>, p: KeyValue) -> Result<Changed> {
    let id = target(ctx, p.id)?;
    let dimension = match p.channel {
        Channel::TranslationX | Channel::TranslationY | Channel::TranslationZ => Dimension::LENGTH,
        Channel::RotationX | Channel::RotationY | Channel::RotationZ | Channel::Fov => {
            Dimension::ANGLE
        }
        _ => Dimension::NONE,
    };
    let value = quantity(ctx, &p.value, dimension).map(Quantity::value)?;
    let object = SceneObject::of(&snapshot(ctx)?, id)?;
    if p.channel == Channel::Fov && object.camera.is_none() {
        return Err(Error::new(NO_CAMERA));
    }
    let from = Animation::of(&object)?;
    let mut to = from.clone();
    put(&mut to, p.channel, p.frame, value, p.interpolation);
    write(ctx, id, &from, &to)?;
    Ok(Changed { objects: 1 })
}

/// Which keys of which objects.
#[derive(Debug, Deserialize, JsonSchema)]
struct Which {
    /// The scene objects; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    objects: Vec<IdParam>,
    /// The frames of the keys; every one when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    frames: Vec<i32>,
    /// The channels, such as `translation` or `scale_z`; every one when empty.
    #[serde(default)]
    #[schemars(length(max = 14))]
    channels: Vec<Channels>,
}

/// Takes the wanted keys of every object out of its animation and hands them to `change` with
/// what is left.
///
/// # Errors
/// `mb.cmd.no_keys` when no object has one of them.
fn change_keys(
    ctx: &mut Context<'_>,
    which: &Which,
    change: impl Fn(&mut Animation, Channel, Vec<Key>),
) -> Result<Changed> {
    let ids = targets(ctx, &which.objects)?;
    let channels = channels(&which.channels, &Channel::ALL);
    let frames: BTreeSet<i32> = which.frames.iter().copied().collect();
    let snapshot = snapshot(ctx)?;
    let mut objects = 0;
    for id in ids {
        let from = Animation::of(&SceneObject::of(&snapshot, id)?)?;
        let mut to = from.clone();
        let mut found = false;
        for channel in &channels {
            let Some(track) = to.tracks.get_mut(channel) else {
                continue;
            };
            let (taken, left) = std::mem::take(&mut track.keys)
                .into_iter()
                .partition::<Vec<Key>, _>(|k| frames.is_empty() || frames.contains(&k.frame));
            track.keys = left;
            if !taken.is_empty() {
                found = true;
                change(&mut to, *channel, taken);
            }
        }
        to.tracks.retain(|_, track| !track.keys.is_empty());
        write(ctx, id, &from, &to)?;
        objects += usize::from(found);
    }
    if objects == 0 {
        return Err(Error::new(codes::NO_KEYS));
    }
    Ok(Changed { objects })
}

/// Parameters of [`MOVE_KEYS`].
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(extend("additionalProperties" = false))]
pub struct MoveKeys {
    /// The keys.
    #[serde(flatten)]
    which: Which,
    /// How many frames later they are, or earlier when negative. A key they land on is replaced.
    pub by: i32,
    /// Whether the keys also stay where they are.
    #[serde(default)]
    pub copy: bool,
}

fn move_keys(ctx: &mut Context<'_>, p: MoveKeys) -> Result<Changed> {
    change_keys(ctx, &p.which, |animation, channel, keys| {
        if p.copy {
            for key in &keys {
                animation.set(channel, *key);
            }
        }
        for mut key in keys {
            key.frame = key.frame.saturating_add(p.by);
            animation.set(channel, key);
        }
    })
}

/// Parameters of [`DELETE_KEYS`].
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(extend("additionalProperties" = false))]
pub struct DeleteKeys {
    /// The keys.
    #[serde(flatten)]
    which: Which,
}

fn delete_keys(ctx: &mut Context<'_>, p: DeleteKeys) -> Result<Changed> {
    change_keys(ctx, &p.which, |_, _, _| {})
}

/// Parameters of [`CLEAR`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Clear {
    /// The scene objects; the selection when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

fn clear(ctx: &mut Context<'_>, p: Clear) -> Result<Changed> {
    let which = Which {
        objects: p.objects,
        frames: Vec::new(),
        channels: Vec::new(),
    };
    change_keys(ctx, &which, |_, _, _| {})
}

/// Parameters of [`SET_INTERPOLATION`].
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(extend("additionalProperties" = false))]
pub struct SetInterpolation {
    /// The keys.
    #[serde(flatten)]
    which: Which,
    /// The way from each of the keys to the next one.
    #[serde(default)]
    pub interpolation: Option<Interpolation>,
    /// What the channels of the keys do before the first and after the last key.
    #[serde(default)]
    pub extrapolation: Option<Extrapolation>,
}

fn set_interpolation(ctx: &mut Context<'_>, p: SetInterpolation) -> Result<Changed> {
    change_keys(ctx, &p.which, |animation, channel, keys| {
        let track = animation.tracks.entry(channel).or_default();
        track.extrapolation = p.extrapolation.unwrap_or(track.extrapolation);
        for mut key in keys {
            if channel != Channel::Hidden {
                key.interpolation = p.interpolation.unwrap_or(key.interpolation);
            }
            track.set(key);
        }
    })
}

/// The first and last frame of a move: those given, else those of the scene.
fn span(snapshot: &Snapshot, start: Option<i32>, end: Option<i32>) -> Result<(i32, i32)> {
    let (_, scene) = SceneSettings::of(snapshot)?;
    let (start, end) = (start.unwrap_or(scene.start), end.unwrap_or(scene.end));
    if start >= end {
        return Err(Error::new(codes::FIELD_VALUE).with_arg("field", "end"));
    }
    if i64::from(end) - i64::from(start) >= MAX_BAKED {
        return Err(Error::new(LIMIT_EXCEEDED).with_arg("what", "frames"));
    }
    Ok((start, end))
}

/// Writes a key at every frame from `start` to `end` for the place `at` gives in the scene, which
/// gets the part of the way from 0 to 1. The keys between them go away; the scale stays.
fn bake(
    ctx: &mut Context<'_>,
    id: ObjectId,
    (start, end): (i32, i32),
    turn: bool,
    at: impl Fn(f64) -> Result<Matrix>,
) -> Result<()> {
    let snapshot = snapshot(ctx)?;
    let object = SceneObject::of(&snapshot, id)?;
    let parent = scene::ancestors(&snapshot, id)?.first().copied();
    let from = Animation::of(&object)?;
    let mut to = from.clone();
    let mut wanted = TRANSLATION.to_vec();
    if turn {
        wanted.extend(ROTATION);
    }
    for channel in &wanted {
        let track = to.tracks.entry(*channel).or_default();
        track.keys.retain(|k| k.frame < start || k.frame > end);
    }
    let mut before = placement_at(&object, f64::from(start))?.rotation;
    let way = f64::from(end) - f64::from(start);
    for frame in start..=end {
        let mut world = at((f64::from(frame) - f64::from(start)) / way)?;
        if let Some(parent) = parent {
            let above = world_matrix_at(&snapshot, parent, f64::from(frame))?;
            world = above.inverse()?.after(&world);
        }
        let mut placement = Placement {
            translation: world.point(&Point3::origin()),
            ..Placement::default()
        };
        if turn {
            let rotation = Placement::from_matrix(&world)?.rotation;
            before = nearest_turn(rotation, before);
            placement.rotation = before;
        }
        for channel in &wanted {
            let value = channel.of(&placement).unwrap_or_default();
            put(&mut to, *channel, frame, value, Some(Interpolation::Linear));
        }
    }
    write(ctx, id, &from, &to)
}

const fn once() -> f64 {
    1.0
}

/// Parameters of [`ORBIT`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Orbit {
    /// The camera or another object; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The point of the scene to go around, in meters; the origin by default.
    #[serde(default)]
    pub center: [f64; 3],
    /// The turns about the vertical axis, counterclockwise seen from above; negative ones go the
    /// other way.
    #[serde(default = "once")]
    #[schemars(range(min = -1000, max = 1000))]
    pub turns: f64,
    /// The first frame; the one of the scene by default.
    #[serde(default)]
    pub start: Option<i32>,
    /// The last frame, at which all turns are done; the one of the scene by default.
    #[serde(default)]
    pub end: Option<i32>,
}

/// Moves an object around a vertical axis from where it stands. A camera looks at the center, any
/// other object turns along.
fn orbit(ctx: &mut Context<'_>, p: Orbit) -> Result<Changed> {
    let id = target(ctx, p.id)?;
    let snapshot = snapshot(ctx)?;
    let frames = span(&snapshot, p.start, p.end)?;
    let center = Point3::from(p.center);
    let mut world = scene::world_matrix(&snapshot, id)?;
    if SceneObject::of(&snapshot, id)?.camera.is_some() {
        world = looking_at(world.point(&Point3::origin()), center)?;
    }
    bake(ctx, id, frames, true, |part| {
        let angle = part * p.turns * std::f64::consts::TAU;
        Ok(Matrix::rotation(center, Vector3::z(), angle).after(&world))
    })?;
    Ok(Changed { objects: 1 })
}

const fn yes() -> bool {
    true
}

/// Parameters of [`FOLLOW_PATH`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowPath {
    /// The object or camera that moves; the selected one by default.
    #[serde(default)]
    pub id: Option<IdParam>,
    /// The points of the path in the scene, in meters.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub path: Vec<[f64; 3]>,
    /// An object made as a profile along a path (the shape `sweep`), whose path is taken instead.
    #[serde(default)]
    pub curve: Option<IdParam>,
    /// Whether the way ends at the first point of `path`.
    #[serde(default)]
    pub closed: bool,
    /// The first frame; the one of the scene by default.
    #[serde(default)]
    pub start: Option<i32>,
    /// The last frame; the one of the scene by default.
    #[serde(default)]
    pub end: Option<i32>,
    /// Whether the object turns into the direction of the path: a camera looks ahead, any other
    /// object has its X axis ahead and Z up.
    #[serde(default = "yes")]
    pub orient: bool,
}

/// A path with the way from its start to each of its points.
struct Path(Vec<(f64, Point3)>);

impl Path {
    fn new(points: impl IntoIterator<Item = Point3>) -> Result<Self> {
        let mut way = 0.0;
        let mut out: Vec<(f64, Point3)> = Vec::new();
        for point in points {
            if let Some((_, last)) = out.last() {
                way += (point - last).norm();
            }
            out.push((way, point));
        }
        // Points too far apart to measure make no path either.
        if way.is_finite() && way > arc_base::Tolerance::DEFAULT.linear {
            Ok(Self(out))
        } else {
            Err(Error::new(codes::NO_PATH))
        }
    }

    fn length(&self) -> f64 {
        self.0.last().map_or(0.0, |(way, _)| *way)
    }

    /// The point after `way` meters.
    fn at(&self, way: f64) -> Point3 {
        let next = self.0.partition_point(|(w, _)| *w <= way);
        let a = next.checked_sub(1).and_then(|a| self.0.get(a));
        match (a, self.0.get(next)) {
            (Some((from, a)), Some((to, b))) => a + (b - a) * ((way - from) / (to - from)),
            (a, b) => a.or(b).map(|(_, p)| *p).unwrap_or_default(),
        }
    }
}

/// The path of an object made as a profile along one, in the scene.
fn curve_points(ctx: &Context<'_>, snapshot: &Snapshot, curve: ObjectId) -> Result<Vec<Point3>> {
    let none = || Error::new(codes::NO_PATH);
    let mesh = SceneObject::of(snapshot, curve)?.mesh.ok_or_else(none)?;
    let MeshData::Generated(Generator::Sweep(sweep)) = MeshData::of(snapshot, mesh, ctx.limits())?
    else {
        return Err(none());
    };
    let world = scene::world_matrix(snapshot, curve)?;
    let mut points: Vec<Point3> = sweep.points().iter().map(|p| world.point(p)).collect();
    if sweep.closed {
        points.extend(points.first().copied());
    }
    Ok(points)
}

fn follow_path(ctx: &mut Context<'_>, p: FollowPath) -> Result<Changed> {
    let id = target(ctx, p.id)?;
    let snapshot = snapshot(ctx)?;
    let frames = span(&snapshot, p.start, p.end)?;
    let points = match p.curve {
        Some(curve) => curve_points(ctx, &snapshot, curve.0)?,
        None => {
            let mut points: Vec<Point3> = p.path.iter().map(|p| Point3::from(*p)).collect();
            if p.closed {
                points.extend(points.first().copied());
            }
            points
        }
    };
    let path = Path::new(points)?;
    let camera = SceneObject::of(&snapshot, id)?.camera.is_some();
    let length = path.length();
    // The direction is the one over the way of a frame to both sides, so that a corner is turned
    // through and not jumped over.
    let step = length / (f64::from(frames.1) - f64::from(frames.0));
    bake(ctx, id, frames, p.orient, |part| {
        let way = part * length;
        let here = path.at(way);
        let ahead = path.at(way + step) - path.at(way - step);
        let ahead = if ahead.norm() > 1.0e-6 * step {
            ahead
        } else {
            path.at(way + step) - here
        };
        let [right, up, back] =
            view_axes(ahead).unwrap_or([Vector3::x(), Vector3::y(), Vector3::z()]);
        let axes = if camera {
            [right, up, back]
        } else {
            [-back, -right, up]
        };
        Ok(Matrix::new(axes, here.coords))
    })?;
    Ok(Changed { objects: 1 })
}

/// Registers the commands of this module.
///
/// # Errors
/// The registry's errors, such as `cmd.duplicate`.
#[rustfmt::skip]
pub fn register(registry: &mut Registry) -> Result<()> {
    command!(registry, SET_KEY, set_key, {"frame": 1, "channels": ["translation"]},
        message_id: "mb-cmd-animation-set-key", message_id: "mb-cmd-animation-set-key-description")?;
    command!(registry, KEY_VALUE, key_value, {"channel": "rotation_z", "frame": 50, "value": "360 deg"},
        message_id: "mb-cmd-animation-key-value", message_id: "mb-cmd-animation-key-value-description")?;
    command!(registry, MOVE_KEYS, move_keys, {"frames": [50], "by": 10},
        message_id: "mb-cmd-animation-move-keys", message_id: "mb-cmd-animation-move-keys-description")?;
    command!(registry, DELETE_KEYS, delete_keys, {"frames": [50]},
        message_id: "mb-cmd-animation-delete-keys", message_id: "mb-cmd-animation-delete-keys-description")?;
    command!(registry, CLEAR, clear, {},
        message_id: "mb-cmd-animation-clear", message_id: "mb-cmd-animation-clear-description")?;
    command!(registry, SET_INTERPOLATION, set_interpolation, {"interpolation": "linear"},
        message_id: "mb-cmd-animation-set-interpolation", message_id: "mb-cmd-animation-set-interpolation-description")?;
    command!(registry, ORBIT, orbit, {"center": [0, 0, 0.5], "turns": 1},
        message_id: "mb-cmd-animation-orbit", message_id: "mb-cmd-animation-orbit-description")?;
    command!(registry, FOLLOW_PATH, follow_path, {"path": [[0, 0, 0], [2, 0, 0], [2, 2, 0]]},
        message_id: "mb-cmd-animation-follow-path", message_id: "mb-cmd-animation-follow-path-description")
}
