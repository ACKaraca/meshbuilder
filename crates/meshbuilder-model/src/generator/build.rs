//! The ways shapes are put together: a profile turned about an axis, rings joined along a path
//! and an outline pushed up.

use std::collections::HashMap;
use std::f64::consts::TAU;

use arc_base::Tolerance;
use arc_base::math::{Point3, Vector3};

use super::Built;

/// An index; every count here is bounded by [`super::MAX_VERTICES`].
pub(crate) fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Turns all faces of a closed solid so that they face out: the signed volume is positive then.
pub(crate) fn outward((points, mut faces): Built) -> Built {
    let at = |v: u32| {
        points
            .get(v as usize)
            .map_or_else(Vector3::zeros, |p| p.coords)
    };
    let mut volume = 0.0;
    for face in &faces {
        if let Some((&first, rest)) = face.split_first() {
            for pair in rest.windows(2) {
                if let &[b, c] = pair {
                    volume += at(first).dot(&at(b).cross(&at(c)));
                }
            }
        }
    }
    if volume < 0.0 {
        faces.iter_mut().for_each(|face| face.reverse());
    }
    (points, faces)
}

/// The profile of points `(radius, z)` turned by `angle` about the Z axis in `steps`. A point
/// on the axis becomes one vertex. A `closed` profile joins its ends. With `sides`, the two ends
/// of a partial turn are closed by the profile as a face. A profile that runs upwards faces out.
pub(crate) fn revolve(
    profile: &[[f64; 2]],
    closed: bool,
    angle: f64,
    steps: u32,
    sides: bool,
) -> Built {
    let full = angle >= TAU - 1.0e-9;
    let angle = if full { TAU } else { angle };
    let rings = if full { steps } else { steps + 1 };
    let mut points = Vec::new();
    let columns: Vec<(u32, bool)> = profile
        .iter()
        .map(|&[radius, z]| {
            let first = index(points.len());
            let pole = radius < Tolerance::DEFAULT.linear;
            if pole {
                points.push(Point3::new(0.0, 0.0, z));
            } else {
                points.extend((0..rings).map(|s| {
                    let (sin, cos) = (angle * f64::from(s) / f64::from(steps)).sin_cos();
                    Point3::new(radius * cos, radius * sin, z)
                }));
            }
            (first, pole)
        })
        .collect();
    let vertex = |(first, pole): (u32, bool), s: u32| first + if pole { 0 } else { s % rings };
    let mut faces = Vec::new();
    let next = columns.iter().cycle().skip(1);
    let spans = profile.len() - usize::from(!closed);
    for (&low, &high) in columns.iter().zip(next).take(spans) {
        if low.1 && high.1 {
            continue;
        }
        for s in 0..steps {
            let mut face = vec![
                vertex(low, s),
                vertex(low, s + 1),
                vertex(high, s + 1),
                vertex(high, s),
            ];
            face.dedup();
            faces.push(face);
        }
    }
    if !full && sides {
        faces.push(columns.iter().map(|&c| vertex(c, 0)).collect());
        faces.push(columns.iter().rev().map(|&c| vertex(c, steps)).collect());
    }
    (points, faces)
}

/// Rings of `n` points each, joined in order, the last to the first when `closed`; `caps` closes
/// the two ends of an open run by one face each.
pub(crate) fn loft(points: Vec<Point3>, n: u32, closed: bool, caps: bool) -> Built {
    let rings = index(points.len()) / n.max(1);
    let mut faces = Vec::new();
    let spans = if closed { rings } else { rings - 1 };
    for ring in 0..spans {
        let (low, high) = (ring * n, (ring + 1) % rings * n);
        faces.extend((0..n).map(|i| {
            let next = (i + 1) % n;
            vec![low + i, low + next, high + next, high + i]
        }));
    }
    if caps && !closed {
        faces.push((0..n).rev().collect());
        faces.push(((rings - 1) * n..rings * n).collect());
    }
    (points, faces)
}

/// The outline in a plane pushed from `-height / 2` to `height / 2`; `place` puts the outline
/// coordinates and the height into space.
pub(crate) fn prism(
    outline: &[[f64; 2]],
    height: f64,
    place: impl Fn(f64, f64, f64) -> Point3,
) -> Built {
    let points: Vec<Point3> = [-height / 2.0, height / 2.0]
        .into_iter()
        .flat_map(|h| outline.iter().map(move |&[u, v]| (u, v, h)))
        .map(|(u, v, h)| place(u, v, h))
        .collect();
    outward(loft(points, index(outline.len()), false, true))
}

/// The triangles of a regular solid: every three of its `points` that are all the shortest
/// distance apart, facing away from the origin.
pub(crate) fn hull_triangles(points: &[Point3]) -> Vec<Vec<u32>> {
    let least = points
        .iter()
        .skip(1)
        .filter_map(|p| points.first().map(|first| (p - first).norm()))
        .fold(f64::MAX, f64::min);
    let near = |a: &Point3, b: &Point3| (a - b).norm() < least * 1.001;
    let mut faces = Vec::new();
    for (i, a) in (0..).zip(points) {
        for (j, b) in (0..).zip(points).skip(i as usize + 1) {
            for (k, c) in (0..).zip(points).skip(j as usize + 1) {
                if near(a, b) && near(b, c) && near(a, c) {
                    let out = (b - a).cross(&(c - a)).dot(&a.coords) > 0.0;
                    faces.push(if out { vec![i, j, k] } else { vec![i, k, j] });
                }
            }
        }
    }
    faces
}

/// The triangles with each side halved `levels` times, the new points moved by `place`.
pub(crate) fn split_triangles(
    mut points: Vec<Point3>,
    mut faces: Vec<Vec<u32>>,
    levels: u32,
    place: impl Fn(Vector3) -> Point3,
) -> Built {
    for _ in 0..levels {
        let mut middles: HashMap<[u32; 2], u32> = HashMap::new();
        let mut finer = Vec::with_capacity(faces.len() * 4);
        for face in &faces {
            let &[a, b, c] = face.as_slice() else {
                continue;
            };
            let [ab, bc, ca] = [[a, b], [b, c], [c, a]].map(|[u, v]| {
                *middles.entry([u.min(v), u.max(v)]).or_insert_with(|| {
                    let at = |v: u32| {
                        points
                            .get(v as usize)
                            .map_or_else(Vector3::zeros, |p| p.coords)
                    };
                    let middle = (at(u) + at(v)) / 2.0;
                    points.push(place(middle));
                    index(points.len() - 1)
                })
            });
            finer.extend([
                vec![a, ab, ca],
                vec![ab, b, bc],
                vec![ca, bc, c],
                vec![ab, bc, ca],
            ]);
        }
        faces = finer;
    }
    (points, faces)
}
