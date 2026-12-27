//! Shapes drawn from curves: a profile turned about an axis or drawn along a path.

use std::f64::consts::TAU;

use arc_base::math::{Point3, Vector3};
use arc_base::{Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{loft, outward, revolve};
use super::solids::settings;
use super::{Built, Shape, budget, count, out_of_range, require, size};
use crate::operation::{Angle, Length};
use crate::primitive::{MAX_SEGMENTS, MIN_SEGMENTS};
use crate::scene::MAX_SIZE;

/// The most points of a profile or a path that a person gives.
const MAX_POINTS: usize = 1024;

/// Whether every number is within the range of the document.
fn inside<const N: usize>(points: &[[f64; N]]) -> bool {
    points.iter().flatten().all(|c| c.abs() <= MAX_SIZE)
}

/// Whether two points are the same place.
fn same<const N: usize>(a: &[f64; N], b: &[f64; N]) -> bool {
    let square: f64 = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum();
    square.sqrt() < Tolerance::DEFAULT.linear
}

/// The unit vector of `v`, or `or` when `v` has no length.
fn unit(v: Vector3, or: Vector3) -> Vector3 {
    v.try_normalize(1.0e-12).unwrap_or(or)
}

/// A circle of `segments` points in the plane of a profile.
fn disc(radius: f64, segments: u32) -> Vec<[f64; 2]> {
    (0..segments)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(segments)).sin_cos();
            [radius * cos, radius * sin]
        })
        .collect()
}

/// The profile drawn along the path. The frames turn as little as the path allows (the double
/// reflection method); on a closed path what is left over is spread over its length. At a corner
/// the profile is stretched so that the sides keep their width.
// shortcut: a path or profile that crosses itself gives a surface that does; checking it needs a
// mesh intersection test.
fn along(path: &[Point3], closed: bool, profile: &[[f64; 2]], caps: bool) -> Built {
    let len = path.len();
    let at = |i: usize| path.get(i % len.max(1)).copied().unwrap_or_default();
    // The unit directions into and out of each point.
    let directions: Vec<(Vector3, Vector3)> = (0..len)
        .map(|i| {
            let out = unit(at(i + 1) - at(i), Vector3::x());
            let into = unit(at(i) - at(i + len - 1), out);
            match i {
                0 if !closed => (out, out),
                _ if !closed && i + 1 == len => (into, into),
                _ => (into, out),
            }
        })
        .collect();
    let tangents: Vec<Vector3> = directions
        .iter()
        .map(|&(into, out)| unit(into + out, out))
        .collect();
    let tangent = |i: usize| {
        tangents
            .get(i % len.max(1))
            .copied()
            .unwrap_or_else(Vector3::x)
    };
    let first = tangent(0);
    let helper = if first.z.abs() < 0.9 {
        Vector3::z()
    } else {
        Vector3::y()
    };
    let mut normals = vec![unit(helper.cross(&first), Vector3::x())];
    let mut normal = normals.first().copied().unwrap_or_default();
    for i in 0..len - usize::from(!closed) {
        let step = at(i + 1) - at(i);
        let reflect = |v: Vector3, m: Vector3| v - m * (2.0 * m.dot(&v));
        let first = unit(step, tangent(i));
        let (r, t) = (reflect(normal, first), reflect(tangent(i), first));
        let second = unit(tangent(i + 1) - t, first);
        normal = unit(reflect(r, second), r);
        normals.push(normal);
    }
    // The angle by which the frame that came around misses the first one.
    let twist = match (closed, normals.first()) {
        (true, Some(start)) => normal.cross(start).dot(&first).atan2(normal.dot(start)),
        _ => 0.0,
    };
    // Counterclockwise profiles face out.
    let area: f64 = profile
        .iter()
        .zip(profile.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    let mut ordered = profile.to_vec();
    if area < 0.0 {
        ordered.reverse();
    }
    let mut points = Vec::with_capacity(len * profile.len());
    for (i, (&(into, out), &normal)) in directions.iter().zip(&normals).enumerate() {
        let t = tangent(i);
        #[allow(clippy::cast_precision_loss, reason = "a count of points")]
        let turn = twist * i as f64 / len as f64;
        let normal = normal * turn.cos() + t.cross(&normal) * turn.sin();
        let binormal = t.cross(&normal);
        let bend = (out - into).try_normalize(1.0e-9);
        let stretch = 1.0 / t.dot(&out).max(0.25) - 1.0;
        points.extend(ordered.iter().map(|&[u, v]| {
            let mut offset = normal * u + binormal * v;
            if let Some(bend) = bend {
                offset += bend * (bend.dot(&offset) * stretch);
            }
            at(i) + offset
        }));
    }
    let n = u32::try_from(profile.len()).unwrap_or(u32::MAX);
    let built = loft(points, n, closed, caps);
    if closed || caps {
        outward(built)
    } else {
        built
    }
}

settings!(
    /// The settings of a spring.
    Spring {
        /// The radius of the helix, to the middle of the wire.
        radius: Length = Length(0.4),
        /// The radius of the wire; less than the helix.
        wire_radius: Length = Length(0.05),
        /// The rise from the first to the last turn, along the middle of the wire.
        height: Length = Length(1.0),
        /// The number of turns.
        #[schemars(range(min = 0.1, max = 256.0))]
        turns: f64 = 5.0,
        /// The pieces of one turn.
        #[schemars(range(min = 3, max = 256))]
        segments: u32 = 24,
        /// The faces around the wire.
        #[schemars(range(min = 3, max = 64))]
        sides: u32 = 8,
    }
);

/// The number of pieces of `turns` turns of `segments` each.
fn pieces(turns: f64, segments: u32) -> u32 {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked to be small and positive"
    )]
    let n = (turns * f64::from(segments)).ceil() as u32;
    n.max(2)
}

/// Checks what springs and spirals share.
fn wound(turns: f64, segments: u32, sides: u32) -> Result<()> {
    require((0.1..=256.0).contains(&turns), "turns")?;
    count("segments", segments, MIN_SEGMENTS, 256)?;
    count("sides", sides, MIN_SEGMENTS, 64)?;
    budget(u64::from(pieces(turns, segments) + 1) * u64::from(sides))
}

impl Shape for Spring {
    fn check(&self) -> Result<()> {
        size("radius", self.radius.0, false)?;
        size("wire_radius", self.wire_radius.0, false)?;
        require(self.wire_radius.0 < self.radius.0, "wire_radius")?;
        size("height", self.height.0, false)?;
        wound(self.turns, self.segments, self.sides)?;
        // Turns must not run into each other.
        require(
            self.height.0 / self.turns > 2.0 * self.wire_radius.0,
            "height",
        )
    }

    fn build(&self) -> Built {
        let n = pieces(self.turns, self.segments);
        let path: Vec<Point3> = (0..=n)
            .map(|i| {
                let t = f64::from(i) / f64::from(n);
                let (sin, cos) = (TAU * self.turns * t).sin_cos();
                let r = self.radius.0;
                Point3::new(r * cos, r * sin, self.height.0 * (t - 0.5))
            })
            .collect();
        along(&path, false, &disc(self.wire_radius.0, self.sides), true)
    }
}

settings!(
    /// The settings of a spiral.
    Spiral {
        /// The radius where it starts.
        inner_radius: Length = Length(0.1),
        /// The radius where it ends.
        radius: Length = Length(0.5),
        /// The radius of the wire; less than the inner radius.
        wire_radius: Length = Length(0.03),
        /// The rise along Z; zero is flat.
        height: Length = Length(0.0),
        /// The number of turns.
        #[schemars(range(min = 0.1, max = 256.0))]
        turns: f64 = 3.0,
        /// The pieces of one turn.
        #[schemars(range(min = 3, max = 256))]
        segments: u32 = 32,
        /// The faces around the wire.
        #[schemars(range(min = 3, max = 64))]
        sides: u32 = 8,
    }
);

impl Shape for Spiral {
    fn check(&self) -> Result<()> {
        size("inner_radius", self.inner_radius.0, false)?;
        size("radius", self.radius.0, false)?;
        require(self.inner_radius.0 < self.radius.0, "radius")?;
        size("wire_radius", self.wire_radius.0, false)?;
        require(self.wire_radius.0 < self.inner_radius.0, "wire_radius")?;
        size("height", self.height.0, true)?;
        wound(self.turns, self.segments, self.sides)?;
        let wire = 2.0 * self.wire_radius.0;
        let apart = (self.radius.0 - self.inner_radius.0) / self.turns > wire
            || self.height.0 / self.turns > wire;
        require(apart, "turns")
    }

    fn build(&self) -> Built {
        let n = pieces(self.turns, self.segments);
        let path: Vec<Point3> = (0..=n)
            .map(|i| {
                let t = f64::from(i) / f64::from(n);
                let (sin, cos) = (TAU * self.turns * t).sin_cos();
                let r = self.inner_radius.0 + (self.radius.0 - self.inner_radius.0) * t;
                Point3::new(r * cos, r * sin, self.height.0 * (t - 0.5))
            })
            .collect();
        along(&path, false, &disc(self.wire_radius.0, self.sides), true)
    }
}

settings!(
    /// The settings of a turned profile.
    Lathe {
        /// The points of the profile as radius and height, from the bottom up to face out; the
        /// first point again at the end makes a ring.
        #[schemars(length(min = 2, max = 1024))]
        profile: Vec<[f64; 2]> = vec![[0.3, -0.5], [0.45, -0.25], [0.15, 0.2], [0.25, 0.5]],
        /// How far the profile is turned, up to a full turn.
        angle: Angle = Angle(TAU),
        /// The faces around the axis.
        #[schemars(range(min = 3, max = 1024))]
        steps: u32 = 32,
        /// Whether the ends are closed to make a solid.
        caps: bool = true,
    }
);

impl Lathe {
    fn closed(&self) -> bool {
        match (self.profile.first(), self.profile.last()) {
            (Some(a), Some(b)) => self.profile.len() > 3 && same(a, b),
            _ => false,
        }
    }
}

impl Shape for Lathe {
    fn check(&self) -> Result<()> {
        let profile = &self.profile;
        require((2..=MAX_POINTS).contains(&profile.len()), "profile")?;
        require(inside(profile), "profile")?;
        require(
            profile
                .windows(2)
                .all(|p| matches!(p, [a, b] if !same(a, b))),
            "profile",
        )?;
        // Only the ends of an open profile may touch the axis; elsewhere the surface would pinch.
        let least = Tolerance::DEFAULT.linear;
        let ends = usize::from(!self.closed());
        let middle = profile.len().saturating_sub(2 * ends);
        require(profile.iter().all(|p| p[0] >= 0.0), "profile")?;
        require(
            profile
                .iter()
                .skip(ends)
                .take(middle)
                .all(|p| p[0] >= least),
            "profile",
        )?;
        require(
            profile.len() > 2 || profile.iter().any(|p| p[0] >= least),
            "profile",
        )?;
        require(
            self.angle.0 > 1.0e-6 && self.angle.0 <= TAU + 1.0e-9,
            "angle",
        )?;
        count("steps", self.steps, MIN_SEGMENTS, MAX_SEGMENTS)?;
        budget(profile.len() as u64 * u64::from(self.steps + 1))?;
        // The caps meet the axis at the height of the ends, which must differ.
        match (self.caps && !self.closed(), profile.first(), profile.last()) {
            (true, Some(a), Some(b)) if (a[1] - b[1]).abs() < least => Err(out_of_range("profile")),
            _ => Ok(()),
        }
    }

    fn build(&self) -> Built {
        let mut profile = self.profile.clone();
        let closed = self.closed();
        if closed {
            profile.pop();
        } else if self.caps {
            let least = Tolerance::DEFAULT.linear;
            if let Some(&[_, z]) = profile.first().filter(|p| p[0] >= least) {
                profile.insert(0, [0.0, z]);
            }
            if let Some(&[_, z]) = profile.last().filter(|p| p[0] >= least) {
                profile.push([0.0, z]);
            }
        }
        let built = revolve(&profile, closed, self.angle.0, self.steps, self.caps);
        if self.caps { outward(built) } else { built }
    }
}

settings!(
    /// The settings of a profile drawn along a path.
    Sweep {
        /// The points of the path.
        #[schemars(length(min = 2, max = 1024))]
        path: Vec<[f64; 3]> = vec![
            [-0.5, 0.0, 0.0],
            [-0.15, 0.25, 0.0],
            [0.15, -0.25, 0.0],
            [0.5, 0.0, 0.0],
        ],
        /// Whether the path returns to its first point.
        closed: bool = false,
        /// Whether a smooth curve runs through the points (Catmull-Rom).
        smooth: bool = true,
        /// The pieces of the smooth curve between two points.
        #[schemars(range(min = 1, max = 64))]
        samples: u32 = 8,
        /// The radius of the round profile, when no profile is given.
        radius: Length = Length(0.05),
        /// The points of the profile about the path; a circle when empty.
        #[schemars(length(max = 256))]
        profile: Vec<[f64; 2]> = Vec::new(),
        /// The faces around the round profile.
        #[schemars(range(min = 3, max = 256))]
        segments: u32 = 12,
        /// Whether the ends of an open path are closed.
        caps: bool = true,
    }
);

impl Sweep {
    /// The points the profile stands at.
    #[must_use]
    pub fn points(&self) -> Vec<Point3> {
        let n = self.path.len();
        let at = |i: isize| {
            let last = isize::try_from(n).unwrap_or(isize::MAX) - 1;
            let i = if self.closed {
                i.rem_euclid(last + 1)
            } else {
                i.clamp(0, last)
            };
            let p = usize::try_from(i).ok().and_then(|i| self.path.get(i));
            Vector3::from(p.copied().unwrap_or_default())
        };
        if !self.smooth || n < 3 {
            return self.path.iter().map(|&p| Point3::from(p)).collect();
        }
        let spans = if self.closed { n } else { n - 1 };
        let mut out = Vec::new();
        for i in 0..spans {
            let i = isize::try_from(i).unwrap_or_default();
            let [a, b, c, d] = [-1, 0, 1, 2].map(|k| at(i + k));
            out.extend((0..self.samples).map(|s| {
                let t = f64::from(s) / f64::from(self.samples);
                let (t2, t3) = (t * t, t * t * t);
                Point3::from(
                    (b * 2.0
                        + (c - a) * t
                        + (a * 2.0 - b * 5.0 + c * 4.0 - d) * t2
                        + (b * 3.0 - a - c * 3.0 + d) * t3)
                        * 0.5,
                )
            }));
        }
        if !self.closed {
            out.extend(self.path.last().map(|&p| Point3::from(p)));
        }
        out.dedup_by(|a, b| (*a - *b).norm() < Tolerance::DEFAULT.linear);
        out
    }
}

impl Shape for Sweep {
    fn check(&self) -> Result<()> {
        let path = &self.path;
        let least = if self.closed { 3 } else { 2 };
        require((least..=MAX_POINTS).contains(&path.len()), "path")?;
        require(inside(path), "path")?;
        let next = path.iter().cycle().skip(1);
        let spans = path.len() - usize::from(!self.closed);
        require(
            path.iter().zip(next).take(spans).all(|(a, b)| !same(a, b)),
            "path",
        )?;
        count("samples", self.samples, 1, 64)?;
        size("radius", self.radius.0, false)?;
        count("segments", self.segments, MIN_SEGMENTS, 256)?;
        let profile = &self.profile;
        require(
            profile.is_empty() || (3..=256).contains(&profile.len()),
            "profile",
        )?;
        require(inside(profile), "profile")?;
        let next = profile.iter().cycle().skip(1);
        require(
            profile.iter().zip(next).all(|(a, b)| !same(a, b)),
            "profile",
        )?;
        let around = if profile.is_empty() {
            u64::from(self.segments)
        } else {
            profile.len() as u64
        };
        budget(path.len() as u64 * u64::from(self.samples) * around)
    }

    fn build(&self) -> Built {
        let profile = if self.profile.is_empty() {
            disc(self.radius.0, self.segments)
        } else {
            self.profile.clone()
        };
        along(&self.points(), self.closed, &profile, self.caps)
    }
}
