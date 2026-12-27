//! How objects move over time: keys on channels, and the placements between them.
//!
//! The animation of an object is a JSON text in its field `animation`: for each [`Channel`] a
//! [`Track`] of keys at whole frames. A channel without a track keeps the value of the object.
//! Playing never changes the document; [`placement_at`], [`world_matrix_at`] and [`visible_at`]
//! give what is shown at a frame, which may lie between two whole ones.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use arc_base::math::Vector3;
use arc_base::{Error, ObjectId, Result};
use arc_doc::Snapshot;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::camera::{MAX_FOV, MIN_FOV};
use crate::error::codes;
use crate::scene::{self, MAX_SCALE, SceneObject};
use crate::transform::{Matrix, Placement};

/// The most keys of one object, on all channels together. Their text fits the document field.
pub const MAX_KEYS: usize = 12_000;
/// The first and the last frame a key can have, from zero.
pub const MAX_FRAME: i32 = 1_000_000;
/// The largest way from the parent in meters, and the largest angle in radians.
const MAX_VALUE: f64 = 1.0e9;

/// A number of an object that changes over time.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Channel {
    /// The position along X, in meters.
    TranslationX,
    /// The position along Y, in meters.
    TranslationY,
    /// The position along Z, in meters.
    TranslationZ,
    /// The angle about X, in radians.
    RotationX,
    /// The angle about Y, in radians.
    RotationY,
    /// The angle about Z, in radians.
    RotationZ,
    /// The scale factor along X.
    ScaleX,
    /// The scale factor along Y.
    ScaleY,
    /// The scale factor along Z.
    ScaleZ,
    /// 1 while the object is hidden, else 0; it changes at once.
    Hidden,
    /// The vertical angle a camera sees, in radians.
    Fov,
}

/// The three channels of the position.
pub const TRANSLATION: [Channel; 3] = [
    Channel::TranslationX,
    Channel::TranslationY,
    Channel::TranslationZ,
];
/// The three channels of the rotation.
pub const ROTATION: [Channel; 3] = [Channel::RotationX, Channel::RotationY, Channel::RotationZ];
/// The three channels of the scale.
pub const SCALE: [Channel; 3] = [Channel::ScaleX, Channel::ScaleY, Channel::ScaleZ];

/// How the value runs from a key to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Interpolation {
    /// It stays and jumps at the next key.
    Constant,
    /// Straight.
    Linear,
    /// A curve through all keys that never goes beyond them.
    #[default]
    Smooth,
    /// Slow at first.
    EaseIn,
    /// Slow at the end.
    EaseOut,
    /// Slow at both ends.
    EaseInOut,
}

/// What a channel does before its first and after its last key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Extrapolation {
    /// It keeps the value of that key.
    #[default]
    Hold,
    /// It runs through the keys again and again.
    Repeat,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// The value of a channel at a frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// The frame.
    pub frame: i32,
    /// The value.
    pub value: f64,
    /// The way to the next key.
    #[serde(default, skip_serializing_if = "is_default")]
    pub interpolation: Interpolation,
}

/// The keys of a channel, by frame.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    /// What happens outside the keys.
    #[serde(default, skip_serializing_if = "is_default")]
    pub extrapolation: Extrapolation,
    /// The keys; at least one, with rising frames.
    pub keys: Vec<Key>,
}

impl Track {
    /// Sets the key at the frame of `key`.
    pub fn set(&mut self, key: Key) {
        match self.keys.binary_search_by_key(&key.frame, |k| k.frame) {
            Ok(at) => {
                if let Some(slot) = self.keys.get_mut(at) {
                    *slot = key;
                }
            }
            Err(at) => self.keys.insert(at, key),
        }
    }

    /// The value per frame from the key `at` to the next one.
    fn secant(&self, at: usize) -> Option<(f64, f64)> {
        let (a, b) = (self.keys.get(at)?, self.keys.get(at + 1)?);
        let way = f64::from(b.frame) - f64::from(a.frame);
        Some((way, (b.value - a.value) / way))
    }

    /// The slope of the smooth curve at the key `at`: the weighted harmonic mean of the slopes
    /// beside it, which keeps the curve between the keys (Fritsch and Butland, 1984). It is zero
    /// at a turn and at an end, where a repeated track looks at its other end instead.
    fn slope(&self, at: usize) -> f64 {
        let last = self.keys.len().saturating_sub(1);
        let repeat = self.extrapolation == Extrapolation::Repeat;
        let before = match at.checked_sub(1) {
            Some(before) => self.secant(before),
            None if repeat => last.checked_sub(1).and_then(|l| self.secant(l)),
            None => None,
        };
        let after = if at == last && repeat {
            self.secant(0)
        } else {
            self.secant(at)
        };
        match (before, after) {
            (Some((h0, p)), Some((h1, n))) if (p > 0.0 && n > 0.0) || (p < 0.0 && n < 0.0) => {
                let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                (w0 + w1) / (w0 / p + w1 / n)
            }
            _ => 0.0,
        }
    }

    /// The value at `frame`; zero without keys.
    #[must_use]
    pub fn at(&self, frame: f64) -> f64 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        let (start, end) = (f64::from(first.frame), f64::from(last.frame));
        let outside = frame < start || frame > end;
        let repeat = self.extrapolation == Extrapolation::Repeat;
        let frame = if repeat && outside && end > start {
            start + (frame - start).rem_euclid(end - start)
        } else {
            frame
        };
        let next = self.keys.partition_point(|k| f64::from(k.frame) <= frame);
        let Some(at) = next.checked_sub(1) else {
            return first.value;
        };
        let (Some(a), Some(b)) = (self.keys.get(at), self.keys.get(next)) else {
            return last.value;
        };
        let way = f64::from(b.frame) - f64::from(a.frame);
        let (t, rise) = ((frame - f64::from(a.frame)) / way, b.value - a.value);
        // The rises of the tangents at both ends over the whole piece.
        let (m0, m1) = match a.interpolation {
            Interpolation::Constant => return a.value,
            Interpolation::Linear => return a.value + rise * t,
            Interpolation::Smooth => (self.slope(at) * way, self.slope(next) * way),
            Interpolation::EaseIn => (0.0, 2.0 * rise),
            Interpolation::EaseOut => (2.0 * rise, 0.0),
            Interpolation::EaseInOut => (0.0, 0.0),
        };
        let (t2, t3) = (t * t, t * t * t);
        a.value + rise * (3.0 * t2 - 2.0 * t3) + m0 * (t3 - 2.0 * t2 + t) + m1 * (t3 - t2)
    }
}

impl Channel {
    /// Every channel.
    pub const ALL: [Self; 11] = [
        Self::TranslationX,
        Self::TranslationY,
        Self::TranslationZ,
        Self::RotationX,
        Self::RotationY,
        Self::RotationZ,
        Self::ScaleX,
        Self::ScaleY,
        Self::ScaleZ,
        Self::Hidden,
        Self::Fov,
    ];

    /// The number of `placement` the channel stands for; `None` for another one.
    #[must_use]
    pub fn of(self, placement: &Placement) -> Option<f64> {
        let mut placement = *placement;
        placement.number(self).copied()
    }

    /// Whether `value` can stand on the channel.
    fn allows(self, value: f64) -> bool {
        match self {
            Self::ScaleX | Self::ScaleY | Self::ScaleZ => value.abs() <= MAX_SCALE,
            Self::Hidden => (0.0..=1.0).contains(&value),
            Self::Fov => (MIN_FOV..=MAX_FOV).contains(&value),
            _ => value.abs() <= MAX_VALUE,
        }
    }
}

impl Placement {
    fn number(&mut self, channel: Channel) -> Option<&mut f64> {
        let Self {
            translation: t,
            rotation: r,
            scale: s,
        } = self;
        Some(match channel {
            Channel::TranslationX => &mut t.x,
            Channel::TranslationY => &mut t.y,
            Channel::TranslationZ => &mut t.z,
            Channel::RotationX => &mut r.x,
            Channel::RotationY => &mut r.y,
            Channel::RotationZ => &mut r.z,
            Channel::ScaleX => &mut s.x,
            Channel::ScaleY => &mut s.y,
            Channel::ScaleZ => &mut s.z,
            Channel::Hidden | Channel::Fov => return None,
        })
    }
}

/// The animation of an object.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Animation {
    /// The tracks of the channels that change.
    pub tracks: BTreeMap<Channel, Track>,
}

impl Animation {
    /// Reads the text of the field `animation`.
    ///
    /// # Errors
    /// `mb.model.settings_invalid` for another text, and the errors of [`Animation::check`].
    pub fn read(text: &str) -> Result<Self> {
        let animation: Self = scene::from_text(text)?;
        animation.check()?;
        Ok(animation)
    }

    /// The animation of `object`; one without tracks for an object that has none.
    ///
    /// # Errors
    /// The errors of [`Animation::read`].
    pub fn of(object: &SceneObject) -> Result<Self> {
        match &object.animation {
            Some(text) => Self::read(text),
            None => Ok(Self::default()),
        }
    }

    /// The text for the field `animation`; `None` without tracks.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        // Plain data with texts as the keys of its map: writing it as JSON does not fail.
        (!self.tracks.is_empty()).then(|| serde_json::to_string(self).unwrap_or_default())
    }

    /// Checks the keys.
    ///
    /// # Errors
    /// `mb.model.limit_exceeded` beyond [`MAX_KEYS`]; `mb.model.setting_range` for a track
    /// without keys, frames that do not rise or lie outside [`MAX_FRAME`], and values the
    /// channel does not allow.
    pub fn check(&self) -> Result<()> {
        if self.tracks.values().map(|t| t.keys.len()).sum::<usize>() > MAX_KEYS {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "keys"));
        }
        let fits = self.tracks.iter().all(|(channel, track)| {
            let frames = track.keys.windows(2);
            let mut rising = frames.map(|pair| matches!(pair, [a, b] if a.frame < b.frame));
            !track.keys.is_empty()
                && rising.all(|rises| rises)
                && track
                    .keys
                    .iter()
                    .all(|k| (-MAX_FRAME..=MAX_FRAME).contains(&k.frame) && channel.allows(k.value))
        });
        if fits {
            Ok(())
        } else {
            Err(Error::new(codes::SETTING_RANGE).with_arg("field", "animation"))
        }
    }

    /// Sets a key of `channel`.
    pub fn set(&mut self, channel: Channel, key: Key) {
        self.tracks.entry(channel).or_default().set(key);
    }

    /// The value of `channel` at `frame`, if it has keys.
    #[must_use]
    pub fn at(&self, channel: Channel, frame: f64) -> Option<f64> {
        self.tracks.get(&channel).map(|track| track.at(frame))
    }

    /// The frames that have a key on any channel, in order.
    #[must_use]
    pub fn frames(&self) -> Vec<i32> {
        let keys = self.tracks.values().flat_map(|t| &t.keys);
        let frames: BTreeSet<i32> = keys.map(|k| k.frame).collect();
        frames.into_iter().collect()
    }
}

/// Whether the object has keys.
#[must_use]
pub fn is_animated(object: &SceneObject) -> bool {
    object.animation.is_some()
}

/// The frames at which `object` has a key, for a timeline.
///
/// # Errors
/// The errors of [`Animation::read`].
pub fn key_frames(object: &SceneObject) -> Result<Vec<i32>> {
    Ok(Animation::of(object)?.frames())
}

/// The placement of `object` relative to its parent at `frame`.
///
/// # Errors
/// The errors of [`Animation::read`].
pub fn placement_at(object: &SceneObject, frame: f64) -> Result<Placement> {
    let mut placement = object.placement;
    if is_animated(object) {
        for (channel, track) in &Animation::of(object)?.tracks {
            if let Some(number) = placement.number(*channel) {
                *number = track.at(frame);
            }
        }
    }
    Ok(placement)
}

/// The matrix from the coordinates of the scene object `id` to those of the document at `frame`.
///
/// # Errors
/// The errors of [`scene::world_matrix`] and [`Animation::read`].
pub fn world_matrix_at(snapshot: &Snapshot, id: ObjectId, frame: f64) -> Result<Matrix> {
    let own = |id| Ok(placement_at(&SceneObject::of(snapshot, id)?, frame)?.matrix());
    let mut matrix = own(id)?;
    for parent in scene::ancestors(snapshot, id)? {
        matrix = own(parent)?.after(&matrix);
    }
    matrix
        .is_finite()
        .then_some(matrix)
        .ok_or_else(|| Error::new(codes::TRANSFORM_OUT_OF_RANGE))
}

/// Whether the scene object `id` is drawn at `frame`: neither it nor one above it is hidden.
///
/// # Errors
/// The errors of [`scene::ancestors`] and [`Animation::read`].
pub fn visible_at(snapshot: &Snapshot, id: ObjectId, frame: f64) -> Result<bool> {
    let chain = std::iter::once(id).chain(scene::ancestors(snapshot, id)?);
    for id in chain {
        let object = SceneObject::of(snapshot, id)?;
        let hidden = match Animation::of(&object)?.at(Channel::Hidden, frame) {
            Some(value) => value >= 0.5,
            None => object.hidden,
        };
        if hidden {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The angles of the same rotation as `rotation` that lie nearest to `from`, so that the way
/// between the two is the shortest turn.
#[must_use]
pub fn nearest_turn(rotation: Vector3, from: Vector3) -> Vector3 {
    let whole = |angles: Vector3| angles.zip_map(&from, |a, b| a + TAU * ((b - a) / TAU).round());
    // The same rotation has a second set of angles.
    let second = Vector3::new(rotation.x + PI, PI - rotation.y, rotation.z + PI);
    let (first, second) = (whole(rotation), whole(second));
    let way = |v: Vector3| (v - from).abs().sum();
    // Equal but for rounding: the plain angles.
    if way(second) + 1.0e-9 < way(first) {
        second
    } else {
        first
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    fn track(keys: &[(i32, f64)], interpolation: Interpolation) -> Track {
        let mut track = Track::default();
        for &(frame, value) in keys.iter().rev() {
            track.set(Key {
                frame,
                value,
                interpolation,
            });
        }
        track
    }

    #[test]
    fn values_between_two_keys_are_exact() {
        for (interpolation, quarter, half) in [
            (Interpolation::Constant, 2.0, 2.0),
            (Interpolation::Linear, 3.0, 4.0),
            (Interpolation::Smooth, 2.625, 4.0),
            (Interpolation::EaseInOut, 2.625, 4.0),
            (Interpolation::EaseIn, 2.25, 3.0),
            (Interpolation::EaseOut, 3.75, 5.0),
        ] {
            let track = track(&[(10, 2.0), (20, 6.0)], interpolation);
            let values = [0.0, 10.0, 12.5, 15.0, 20.0, 99.0].map(|f| track.at(f));
            assert_eq!(
                values,
                [2.0, 2.0, quarter, half, 6.0, 6.0],
                "{interpolation:?}"
            );
        }
    }

    #[test]
    fn smooth_curves_stay_between_their_keys_and_have_no_kinks() {
        let keys = [
            (0, 0.0),
            (3, 1.0),
            (30, 1.1),
            (31, 9.0),
            (40, 9.0),
            (60, -4.0),
        ];
        let track = track(&keys, Interpolation::Smooth);
        for pair in keys.windows(2) {
            let ((a, from), (b, to)) = (pair[0], pair[1]);
            let mut before = from;
            for step in 0..=100 {
                let value = track.at(f64::from(a) + f64::from(b - a) * f64::from(step) / 100.0);
                let forward = (value - before) * (to - from);
                assert!(forward >= -1e-12, "{a}..{b} turns at {step}");
                before = value;
            }
            assert!((before - to).abs() < 1e-12);
            let h = 1e-6;
            let speed = |f: f64| (track.at(f + h) - track.at(f)) / h;
            assert!((speed(f64::from(b) - h) - speed(f64::from(b))).abs() < 1e-3);
        }
    }

    #[test]
    fn a_repeated_track_turns_on_at_an_even_speed() {
        let mut track = track(&[(1, 0.0), (11, 5.0), (21, 10.0)], Interpolation::Smooth);
        track.extrapolation = Extrapolation::Repeat;
        for (frame, value) in [(1.0, 0.0), (3.0, 1.0), (19.0, 9.0), (21.0, 10.0)] {
            assert!((track.at(frame) - value).abs() < 1e-12);
        }
        for (frame, value) in [(23.0, 1.0), (-1.0, 9.0), (203.0, 1.0)] {
            assert!((track.at(frame) - value).abs() < 1e-12, "{frame}");
        }
    }

    #[test]
    fn the_nearest_angles_are_the_same_rotation() {
        let turned = |rotation| {
            Placement {
                rotation,
                ..Placement::default()
            }
            .matrix()
        };
        let deg = |x: f64, y: f64, z: f64| Vector3::new(x, y, z) * (PI / 180.0);
        for (to, from, expected) in [
            (
                deg(0.0, 0.0, -170.0),
                deg(0.0, 0.0, 170.0),
                deg(0.0, 0.0, 190.0),
            ),
            // 135 degrees about Y, as a matrix gives it back.
            (
                deg(180.0, 45.0, 180.0),
                deg(0.0, 90.0, 0.0),
                deg(0.0, 135.0, 0.0),
            ),
            (
                deg(10.0, 20.0, 30.0),
                deg(720.0, 0.0, 0.0),
                deg(730.0, 20.0, 30.0),
            ),
        ] {
            let near = nearest_turn(to, from);
            assert!((near - expected).norm() < 1e-9, "{near}");
            let (a, b) = (turned(near), turned(to));
            for axis in [Vector3::x(), Vector3::y(), Vector3::z()] {
                assert!((a.vector(&axis) - b.vector(&axis)).norm() < 1e-9);
            }
        }
    }

    #[test]
    fn texts_round_trip_and_bad_ones_are_refused() {
        let mut animation = Animation::default();
        assert_eq!(animation.text(), None);
        animation.set(
            Channel::ScaleY,
            Key {
                frame: -3,
                value: 0.1,
                interpolation: Interpolation::Linear,
            },
        );
        let text = animation.text().unwrap();
        assert_eq!(Animation::read(&text).unwrap(), animation);
        assert_eq!(animation.frames(), [-3]);
        for (text, code) in [
            ("[]", "mb.model.settings_invalid"),
            (r#"{"speed":{"keys":[]}}"#, "mb.model.settings_invalid"),
            (r#"{"fov":{"keys":[]}}"#, "mb.model.setting_range"),
            (
                r#"{"fov":{"keys":[{"frame":1,"value":4}]}}"#,
                "mb.model.setting_range",
            ),
            (
                r#"{"scale_x":{"keys":[{"frame":2,"value":1},{"frame":2,"value":1}]}}"#,
                "mb.model.setting_range",
            ),
        ] {
            assert_eq!(Animation::read(text).unwrap_err().code(), code, "{text}");
        }
        let keys = (0..=MAX_KEYS).map(|n| Key {
            frame: i32::try_from(n).unwrap(),
            value: 0.123_456_789_012_345_67,
            interpolation: Interpolation::EaseInOut,
        });
        let track = animation.tracks.entry(Channel::ScaleX).or_default();
        track.keys = keys.collect();
        assert_eq!(
            animation.check().unwrap_err().code(),
            "mb.model.limit_exceeded"
        );
        animation.tracks.remove(&Channel::ScaleY);
        animation
            .tracks
            .entry(Channel::ScaleX)
            .or_default()
            .keys
            .pop();
        animation.check().unwrap();
        assert!(animation.text().unwrap().len() as u64 <= scene::TEXT_BYTES);
    }
}
