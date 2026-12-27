//! Joining two openings.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::inset::InsetFaces;
use super::outline::{Parts, check_room, check_shared};
use crate::edit::{Edit, Links, middle};
use crate::error::codes;
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Changed, Length, Operation, Selection, Takes};
use crate::transform::Matrix;

/// The most bands of faces between the two ends.
const MAX_SEGMENTS: u32 = 64;
/// How many places along a loop are compared to find how two loops face each other.
const SAMPLES: usize = 64;
/// How often the frame around a hole is halved until it fits the picked faces.
const MAX_HALVINGS: usize = 10;

/// Joins two picked groups of faces, or two rows of border edges, with side faces. The picked
/// faces go, so two faces on opposite sides of a body become a hole through it. The two ends
/// may have different numbers of edges; triangles make up for the difference. Faces that take up a
/// whole side of the body keep a frame, so the hole through it has walls.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Bridge {
    /// How many faces lie one behind the other on the way.
    #[schemars(range(min = 1, max = 64))]
    pub segments: u32,
    /// By how many edges the second end is turned against the first; without effect on rows of
    /// edges that are not closed.
    #[schemars(range(min = -1000, max = 1000))]
    pub twist: i32,
    /// How thick the walls around the hole are where the picked faces reach the sides of the
    /// body; thinner when the faces are too small for that.
    pub thickness: Length,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            segments: 1,
            twist: 0,
            thickness: Length(0.1),
        }
    }
}

/// One end of a bridge.
struct End {
    /// The vertices in the direction in which the new faces run along them.
    row: Vec<u32>,
    closed: bool,
}

impl Operation for Bridge {
    const NAME: &'static str = "bridge";
    const TAKES: Takes = Takes::Edges;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let joined = self.join(mesh, picked, operation, limits);
        let touches = |e: &Error| e.code() == codes::BRIDGE_TOUCHES.code;
        if picked.faces.is_empty() || !joined.as_ref().is_err_and(touches) {
            return joined;
        }
        // Walls from outline to outline would lie on the sides of the body: leave a frame.
        let mut frame = InsetFaces {
            distance: self.thickness,
            clamp: false,
            ..InsetFaces::default()
        };
        let mut framed = frame.apply(mesh, picked, operation, limits);
        let large = |e: &Error| e.code() == codes::INSET_TOO_LARGE.code;
        for _ in 0..MAX_HALVINGS {
            if !framed.as_ref().is_err_and(large) {
                break;
            }
            frame.distance.0 /= 2.0;
            framed = frame.apply(mesh, picked, operation, limits);
        }
        self.join(&framed?.mesh, picked, operation, limits)
    }
}

impl Bridge {
    /// The bridge between the ends as they are picked.
    fn join(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let links = Links::of(mesh);
        let faces = picked.face_indices(mesh);
        let ends = if faces.is_empty() {
            rows(mesh, &links, picked)?
        } else {
            outlines(mesh, &faces)?
        };
        let Ok([one, mut two]) = <[End; 2]>::try_from(ends) else {
            return Err(Error::new(codes::BRIDGE_LOOPS));
        };
        if one.closed != two.closed {
            return Err(Error::new(codes::BRIDGE_LOOPS));
        }
        // Along the second end the faces run the other way.
        two.row.reverse();
        let steps = one.row.len().max(two.row.len());
        let bands = self.segments.clamp(1, MAX_SEGMENTS);
        let segments = bands as usize;
        check_room((steps * segments) as u64, limits)?;
        let pairs = pairs(mesh, &one, &two, self.twist);

        let mut edit = Edit::new(mesh, operation);
        for face in &faces {
            edit.remove(*face);
        }
        let mut columns: Vec<Vec<u32>> = Vec::with_capacity(pairs.len());
        for [a, b] in &pairs {
            let mut column = vec![*a];
            let stay = links.at_edge([*a, *b]).iter();
            let stay = stay.filter(|f| !faces.contains(f)).count();
            if stay > 1 {
                return Err(Error::new(codes::BRIDGE_TOUCHES));
            }
            let from = [edit.vertex_id(*a), edit.vertex_id(*b)];
            let (p, q) = (edit.position(*a), edit.position(*b));
            for (step, ordinal) in (1..segments).zip(0..) {
                let part = f64::from(ordinal + 1) / f64::from(bands);
                let made = edit.vertex(Inputs::Ordered(&from), ordinal, p.lerp(&q, part))?;
                // The bridge runs along a border: the face there gets the corner as well.
                if let (1, Some(last)) = (stay, column.get(step - 1)) {
                    edit.split_edge([*last, *b], made);
                }
                column.push(made);
            }
            column.push(*b);
            columns.push(column);
        }
        if one.closed {
            columns.extend(columns.first().cloned());
        }
        let mut made = Vec::new();
        for (n, two) in (0..).zip(columns.windows(2)) {
            let [Some(left), Some(right)] = [two.first(), two.last()] else {
                continue;
            };
            let side = [left, right].map(|c| c.first().copied().unwrap_or_default());
            let beside = links.at_edge(side);
            let inside = beside.iter().find(|f| faces.contains(f));
            let parent = inside.or(beside.first()).copied();
            let from = side.map(|v| edit.vertex_id(v));
            let rings = left.windows(2).zip(right.windows(2));
            for (m, (l, r)) in (0..).zip(rings) {
                if let (&[a, d], &[b, c]) = (l, r) {
                    let ordinal: u32 = n * MAX_SEGMENTS + m;
                    let ring = vec![a, b, c, d];
                    made.push(edit.face(parent, Inputs::Ordered(&from), ordinal, ring)?);
                }
            }
        }
        let out = Changed::new(edit.finish(limits)?, Selection::of_faces(made));
        check_shared(mesh, &out.mesh)?;
        Ok(out)
    }
}

/// The outlines of the groups of `faces`; each must have one.
fn outlines(mesh: &PolyMesh, faces: &BTreeSet<usize>) -> Result<Vec<End>> {
    let parts = Parts::of(mesh, faces, |_| false);
    let mut steps: BTreeMap<usize, Vec<[u32; 2]>> = BTreeMap::new();
    for (face, region) in &parts.region {
        let corners = mesh.faces().get(*face).map_or(&[][..], |(_, c)| c);
        let border = sides(corners).filter(|side| !parts.inner.contains(side));
        steps.entry(*region).or_default().extend(border);
    }
    steps.into_values().map(|steps| single(&steps)).collect()
}

/// The rows of picked edges, all of them on a border.
fn rows(mesh: &PolyMesh, links: &Links, picked: &Selection) -> Result<Vec<End>> {
    let refuse = || Error::new(codes::BRIDGE_LOOPS);
    let mut steps: BTreeMap<u32, u32> = BTreeMap::new();
    for edge in picked.edge_indices(mesh) {
        let [face] = links.at_edge(edge) else {
            return Err(refuse());
        };
        let corners = mesh.faces().get(*face).map_or(&[][..], |(_, c)| c);
        // The new face runs against the one that is there.
        let [a, b] = edge;
        let along = sides(corners).any(|side| side == edge);
        let [a, b] = if along { [b, a] } else { [a, b] };
        if steps.insert(a, b).is_some() {
            return Err(refuse());
        }
    }
    let mut out = Vec::new();
    while let Some(first) = {
        let ends: BTreeSet<u32> = steps.values().copied().collect();
        let start = steps.keys().find(|v| !ends.contains(v));
        start.or_else(|| steps.keys().next()).copied()
    } {
        if out.len() == 2 {
            return Err(refuse());
        }
        let mut part = Vec::new();
        let mut at = first;
        while let Some(next) = steps.remove(&at) {
            part.push([at, next]);
            at = next;
        }
        out.push(single(&part)?);
    }
    Ok(out)
}

/// The one row or loop that `steps` make.
fn single(steps: &[[u32; 2]]) -> Result<End> {
    let refuse = || Error::new(codes::BRIDGE_LOOPS);
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    for [a, b] in steps {
        if next.insert(*a, *b).is_some() {
            return Err(refuse());
        }
    }
    let ends: BTreeSet<u32> = next.values().copied().collect();
    let start = next.keys().find(|v| !ends.contains(v)).copied();
    let closed = start.is_none();
    let first = start.or_else(|| next.keys().next().copied());
    let first = first.ok_or_else(refuse)?;
    let mut row = vec![first];
    let mut at = first;
    while let Some(to) = next.remove(&at) {
        if to != first {
            row.push(to);
        }
        at = to;
    }
    if next.is_empty() {
        Ok(End { row, closed })
    } else {
        Err(refuse())
    }
}

/// The vertices of the two ends that belong together, in the direction of the first.
fn pairs(mesh: &PolyMesh, one: &End, two: &End, twist: i32) -> Vec<[u32; 2]> {
    let (n, m) = (one.row.len(), two.row.len());
    // The end with more vertices is followed one by one, the other in proportion.
    let (long, short) = if n < m { (two, one) } else { (one, two) };
    let (steps, few) = (long.row.len(), short.row.len());
    let at = |row: &[u32], i: usize| row.get(i % row.len().max(1)).copied().unwrap_or_default();
    let beside = |i: usize| {
        if long.closed {
            (2 * i * few + steps) / (2 * steps) % few
        } else {
            let (edges, few) = (steps.max(2) - 1, few.max(1) - 1);
            (2 * i * few + edges) / (2 * edges)
        }
    };
    let shift = if long.closed {
        let shift = alignment(mesh, long, short, &beside);
        let twist = if n < m {
            -i64::from(twist)
        } else {
            i64::from(twist)
        };
        let steps = i64::try_from(steps).unwrap_or(i64::MAX);
        shift + usize::try_from(twist.rem_euclid(steps)).unwrap_or_default()
    } else {
        0
    };
    (0..steps)
        .map(|i| {
            let (a, b) = (at(&long.row, i + shift), at(&short.row, beside(i)));
            if n < m { [b, a] } else { [a, b] }
        })
        .collect()
}

/// By how many vertices the loop `long` has to be turned so that its vertices lie nearest to
/// those of `short`, once both loops look in the same direction.
fn alignment(mesh: &PolyMesh, long: &End, short: &End, beside: &impl Fn(usize) -> usize) -> usize {
    let (a, b) = (
        mesh.corner_positions(&long.row),
        mesh.corner_positions(&short.row),
    );
    let (center, other) = (middle(&a), middle(&b));
    let turned = match (newell(&a), newell(&b)) {
        (Some(up), Some(from)) => {
            let axis = from.cross(&up);
            // Two loops side by side that look the same way: over the way from one to the other.
            let over = || up.cross(&(other - center));
            let axis = axis.try_normalize(Tolerance::DEFAULT.angular).or_else(|| {
                (from.dot(&up) < 0.0)
                    .then(over)?
                    .try_normalize(Tolerance::DEFAULT.linear)
            });
            let angle = from.dot(&up).clamp(-1.0, 1.0).acos();
            axis.map_or(Matrix::identity(), |axis| {
                Matrix::rotation(other, axis, angle)
            })
        }
        _ => Matrix::identity(),
    };
    let from = |list: &[Point3], center: Point3| -> Vec<Vector3> {
        list.iter().map(|p| p - center).collect()
    };
    let moved: Vec<Point3> = b.iter().map(|p| turned.point(p)).collect();
    let (a, b) = (from(&a, center), from(&moved, other));
    let steps = a.len();
    let stride = steps.div_ceil(SAMPLES).max(1);
    let mut best = (f64::INFINITY, 0);
    for shift in 0..steps {
        let far = (0..steps).step_by(stride).filter_map(|i| {
            let (p, q) = (a.get((i + shift) % steps)?, b.get(beside(i))?);
            Some((p - q).norm_squared())
        });
        let far: f64 = far.sum();
        // The first of several that are as good.
        if far < best.0 * (1.0 - 1.0e-9) {
            best = (far, shift);
        }
    }
    best.1
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{
        LIMITS, assert_near, counts, cube, edges, facing, polygons, refused, run, sheet, volume,
    };
    use super::*;
    use crate::primitive::Primitive;

    fn faces(mesh: &PolyMesh, directions: &[[f64; 3]]) -> Selection {
        Selection::of_faces(directions.iter().map(|d| facing(mesh, *d)))
    }

    #[test]
    fn two_opposite_faces_become_a_hole_through_the_box() {
        let cube = cube();
        let ends = faces(&cube, &[[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]]);
        // Whole sides keep a frame, a thinner one where the wanted one does not fit.
        for (thickness, wall) in [(0.1, 0.1), (0.5, 0.5), (1.5, 0.75)] {
            let bridge = Bridge {
                thickness: Length(thickness),
                ..Bridge::default()
            };
            let out = run(&bridge, &cube, &ends);
            assert_eq!(counts(&out.mesh), (16, 4 + 8 + 4, 0));
            let hole = 2.0 - 2.0 * wall;
            assert_near(volume(&out.mesh), 8.0 - 2.0 * hole * hole);
            assert_eq!(out.picked.faces.len(), 4);
        }
        let inset = InsetFaces {
            distance: Length(0.5),
            ..InsetFaces::default()
        };
        let frame = run(&inset, &cube, &ends).mesh;
        for segments in [1, 3] {
            let bridge = Bridge {
                segments,
                ..Bridge::default()
            };
            let out = run(&bridge, &frame, &ends);
            assert_near(volume(&out.mesh), 8.0 - 2.0);
            assert_eq!(out.picked.faces.len(), 4 * segments as usize);
            assert_eq!(out.mesh.faces().len(), 4 + 8 + 4 * segments as usize);
        }
        let twisted = Bridge {
            segments: 8,
            twist: 1,
            ..Bridge::default()
        };
        assert!(volume(&run(&twisted, &frame, &ends).mesh) > 6.0);
    }

    /// Two boxes in one mesh, side by side along X with a gap of 1 m.
    fn boxes() -> PolyMesh {
        let cube = cube();
        let mut points: Vec<[f64; 3]> = Vec::new();
        for x in [0.0, 3.0] {
            points.extend(cube.vertices().iter().map(|(_, p)| [p.x + x, p.y, p.z]));
        }
        let faces: Vec<Vec<u32>> = [0, 8]
            .iter()
            .flat_map(|n| {
                cube.faces()
                    .iter()
                    .map(move |(_, c)| c.iter().map(|v| v + n).collect())
            })
            .collect();
        polygons(&points, &faces)
    }

    #[test]
    fn bodies_are_joined_straight_and_over_a_corner() {
        let boxes = boxes();
        // The faces that look at each other, and the two tops.
        let id = |n: usize| boxes.faces()[n].0;
        let near = Selection::of_faces([id(3), id(6 + 5)]);
        let out = run(&Bridge::default(), &boxes, &near).mesh;
        assert_eq!(counts(&out), (16, 14, 0));
        assert_near(volume(&out), 8.0 + 8.0 + 4.0);
        let tops = Selection::of_faces([id(1), id(6 + 1)]);
        let out = run(&Bridge::default(), &boxes, &tops).mesh;
        assert_eq!(counts(&out).2, 0);
        // The outer sides are joined over the inner ones: no face crosses over.
        for (_, corners) in &out.faces()[10..] {
            let p = out.corner_positions(corners);
            let y: Vec<f64> = p.iter().map(|p| p.y).collect();
            assert!(y[0] == y[3] && y[1] == y[2], "{p:?}");
        }
    }

    #[test]
    fn ends_with_different_numbers_of_edges_are_joined_with_triangles() {
        let ring = |n: u32, z: f64| {
            let cylinder = Primitive::Cylinder {
                radius: 1.0,
                height: 1.0,
                segments: n,
            };
            let mesh = cylinder.mesh(1, &LIMITS).unwrap();
            let points = mesh.vertices().iter().map(|(_, p)| [p.x, p.y, p.z + z]);
            (points.collect::<Vec<_>>(), mesh)
        };
        for (n, m) in [(12, 5), (5, 12), (8, 8), (3, 64)] {
            let ((mut points, low), (above, high)) = (ring(n, 0.0), ring(m, 2.0));
            points.extend(above);
            let mut rings: Vec<Vec<u32>> = low.faces().iter().map(|(_, c)| c.clone()).collect();
            let top = rings.len();
            let lifted = high.faces().iter();
            rings.extend(lifted.map(|(_, c)| c.iter().map(|v| v + 2 * n).collect::<Vec<_>>()));
            let both = polygons(&points, &rings);
            let id = |i: usize| both.faces()[i].0;
            let ends = Selection::of_faces([id(1), id(top)]);
            let out = run(
                &Bridge {
                    segments: 2,
                    ..Bridge::default()
                },
                &both,
                &ends,
            );
            assert_eq!(out.picked.faces.len(), 2 * n.max(m) as usize);
            let solid = volume(&low) + volume(&high);
            let found = volume(&out.mesh) - solid;
            assert!(found > 0.9 * solid.min(3.0) / 2.0, "{n} {m}: {found}");
        }
    }

    #[test]
    fn rows_of_border_edges_are_joined() {
        // A sheet without its middle column.
        let sheet = sheet(3);
        let column = Selection::of_faces([1, 4, 7].map(|n| sheet.faces()[n].0));
        let open = run(&Delete {}, &sheet, &column).mesh;
        assert_eq!(counts(&open), (16, 6, 16));
        let place = |id| open.vertices().iter().find(|(v, _)| *v == id).unwrap().1.x;
        let inner = edges(&open).into_iter().filter(|[a, b]| {
            let (a, b) = (place(*a), place(*b));
            a == b && (a == 1.0 || a == 2.0)
        });
        let out = run(&Bridge::default(), &open, &Selection::of_edges(inner)).mesh;
        assert_eq!(counts(&out), counts(&sheet));
        let up = crate::edit::face_normals(&out);
        assert!(up.iter().all(|n| n.z > 0.999));
        // An open side of a box: two rows whose ends are joined by edges already.
        let cube = cube();
        let side = Selection::of_faces([cube.faces()[0].0]);
        let ring = cube.faces()[0].1.clone();
        let open = run(&Delete {}, &cube, &side).mesh;
        let id = |i: usize| cube.vertices()[ring[i] as usize].0;
        let rows = Selection::of_edges([[id(0), id(1)], [id(2), id(3)]]);
        let out = run(
            &Bridge {
                segments: 3,
                ..Bridge::default()
            },
            &open,
            &rows,
        )
        .mesh;
        assert_near(volume(&out), 8.0);
        let refuse = |picked| refused(&Bridge::default(), &open, &picked);
        assert_eq!(
            refuse(Selection::of_edges([[id(0), id(1)]])),
            "mb.model.bridge_loops"
        );
        let inner = Selection::of_edges(edges(&open));
        assert_eq!(refuse(inner), "mb.model.bridge_loops");
    }
}
