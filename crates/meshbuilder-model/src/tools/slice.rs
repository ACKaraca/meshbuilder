//! Cutting with a plane.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::faces_or_all;
use super::outline::{check_shared, flat, inside, loops, partition, split_ring};
use crate::edit::{Edit, key, middle};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// What stays of the faces that are cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Keep {
    /// Everything; the cut adds edges.
    #[default]
    Both,
    /// The side the normal points to.
    Front,
    /// The other side.
    Back,
}

/// Cuts the picked faces, or the whole mesh, where a plane passes through them. Vertices on the
/// plane are used as they are.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Slice {
    /// A point of the plane in the coordinates of the object; the middle of what is cut by
    /// default.
    pub point: Option<[f64; 3]>,
    /// The direction across the plane.
    pub normal: [f64; 3],
    /// Which side stays.
    pub keep: Keep,
    /// Closes the cut when one side goes.
    pub fill: bool,
}

impl Default for Slice {
    fn default() -> Self {
        Self {
            point: None,
            normal: [1.0, 0.0, 0.0],
            keep: Keep::Both,
            fill: true,
        }
    }
}

/// The side of the plane each vertex is on: its distance, 0 within the tolerance.
struct Distances(Vec<f64>);

impl Distances {
    fn of(&self, v: u32) -> f64 {
        self.0.get(v as usize).copied().unwrap_or(0.0)
    }
}

impl Operation for Slice {
    const NAME: &'static str = "slice";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let normal = Vector3::from(self.normal)
            .try_normalize(Tolerance::DEFAULT.angular)
            .filter(|n| n.iter().all(|c| c.is_finite()))
            .ok_or_else(|| Error::new(codes::DISTANCE_INVALID))?;
        let selected = faces_or_all(mesh, picked);
        let point = self
            .point
            .map_or_else(|| center(mesh, &selected), Point3::from);
        let distance = |p: &Point3| {
            let d = (p - point).dot(&normal);
            if d.abs() < Tolerance::DEFAULT.linear {
                0.0
            } else {
                d
            }
        };
        let mut away = Distances(mesh.vertices().iter().map(|(_, p)| distance(p)).collect());
        if away.0.iter().any(|d| !d.is_finite()) {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let mut edit = Edit::new(mesh, operation);
        split_edges(&mut edit, &selected, &mut away)?;

        let mut cut: Vec<[u32; 2]> = Vec::new();
        let mut gone = false;
        // The faces that stay beside the plane, for closing the cut.
        let mut kept: Vec<(usize, Vec<u32>)> = Vec::new();
        for index in &selected {
            let Some((id, corners)) = mesh.faces().get(*index) else {
                continue;
            };
            let ring = edit.corners(*index).to_vec();
            let up = newell(&mesh.corner_positions(corners)).unwrap_or_default();
            let parts = parts(&edit, &ring, [up, normal], &away, &mut cut);
            let all = parts.len();
            let stays = |ring: &Vec<u32>| {
                let front = match ring.iter().map(|v| away.of(*v)).find(|d| *d != 0.0) {
                    Some(d) => d > 0.0,
                    // A face in the plane belongs to the body behind it.
                    None => up.dot(&normal) < 0.0,
                };
                match self.keep {
                    Keep::Both => true,
                    Keep::Front => front,
                    Keep::Back => !front,
                }
            };
            let parts: Vec<Vec<u32>> = parts.into_iter().filter(stays).collect();
            gone |= parts.len() < all;
            if self.keep != Keep::Both {
                kept.extend(parts.iter().map(|part| (*index, part.clone())));
            }
            match <[Vec<u32>; 1]>::try_from(parts) {
                // What is left of a face is still that face.
                Ok([part]) => edit.set_corners(*index, part),
                Err(parts) => {
                    edit.remove(*index);
                    for (ordinal, part) in (0..).zip(parts) {
                        edit.face(Some(*index), Inputs::Ordered(&[*id]), ordinal, part)?;
                    }
                }
            }
        }
        if cut.is_empty() && !gone {
            return Err(Error::new(codes::SLICE_MISSES));
        }
        let mut caps = Vec::new();
        if gone && self.fill {
            let others = (0..mesh.faces().len()).filter(|f| !selected.contains(f));
            kept.extend(others.map(|f| (f, edit.corners(f).to_vec())));
            let up = if self.keep == Keep::Front {
                -normal
            } else {
                normal
            };
            caps = cap(&mut edit, &kept, &away, up)?;
        }
        let picked = if caps.is_empty() {
            let line = kept.iter().flat_map(|(_, ring)| sides(ring));
            let line = line.filter(|side| side.iter().all(|v| away.of(*v) == 0.0));
            let edges = line.chain(cut).map(|edge| edge.map(|v| edit.vertex_id(v)));
            Selection::of_edges(edges.collect::<Vec<_>>())
        } else {
            Selection::of_faces(caps)
        };
        let out = Changed::new(edit.finish(limits)?, picked);
        check_shared(mesh, &out.mesh)?;
        Ok(out)
    }
}

/// The middle of the box around `faces`.
fn center(mesh: &PolyMesh, faces: &BTreeSet<usize>) -> Point3 {
    let faces = faces.iter().filter_map(|f| mesh.faces().get(*f));
    let points = faces.flat_map(|(_, c)| mesh.corner_positions(c));
    let around = points.fold(None, |around: Option<(Point3, Point3)>, p| {
        Some(around.map_or((p, p), |(low, high)| (low.inf(&p), high.sup(&p))))
    });
    around.map_or_else(Point3::origin, |(low, high)| middle(&[low, high]))
}

/// Puts a vertex on every edge of the `selected` faces that crosses the plane, in the faces
/// beside it as well.
fn split_edges(
    edit: &mut Edit<'_>,
    selected: &BTreeSet<usize>,
    away: &mut Distances,
) -> Result<()> {
    let mesh = edit.source();
    let mut on: BTreeMap<[u32; 2], u32> = BTreeMap::new();
    for (_, corners) in selected.iter().filter_map(|f| mesh.faces().get(*f)) {
        for edge in sides(corners).map(key) {
            let [a, b] = edge;
            let (from, to) = (away.of(a), away.of(b));
            if from * to < 0.0 && !on.contains_key(&edge) {
                let at = edit.position(a).lerp(&edit.position(b), from / (from - to));
                let ids = edge.map(|v| edit.vertex_id(v));
                let made = edit.vertex(Inputs::Set(&ids), 0, at)?;
                on.insert(edge, made);
                away.0.push(0.0);
                edit.mark(edge, [a, made]);
                edit.mark(edge, [made, b]);
            }
        }
    }
    for (index, (_, corners)) in mesh.faces().iter().enumerate() {
        if sides(corners).any(|side| on.contains_key(&key(side))) {
            let ring = sides(corners).flat_map(|s| [Some(s[0]), on.get(&key(s)).copied()]);
            edit.set_corners(index, ring.flatten().collect());
        }
    }
    Ok(())
}

/// The parts of the face `ring`, which looks to `up`, on both sides of the plane; the new edges go to `cut`.
fn parts(
    edit: &Edit<'_>,
    ring: &[u32],
    [up, normal]: [Vector3; 2],
    away: &Distances,
    cut: &mut Vec<[u32; 2]>,
) -> Vec<Vec<u32>> {
    let mut parts = vec![ring.to_vec()];
    let has = |side: f64| ring.iter().any(|v| away.of(*v) * side > 0.0);
    if !(has(1.0) && has(-1.0)) {
        return parts;
    }
    let along = normal.cross(&up);
    let place = |v: u32| (edit.position(v) - Point3::origin()).dot(&along);
    let mut line: Vec<u32> = ring
        .iter()
        .copied()
        .filter(|v| away.of(*v) == 0.0)
        .collect();
    line.sort_by(|a, b| place(*a).total_cmp(&place(*b)));
    let points: Vec<Point3> = ring.iter().map(|v| edit.position(*v)).collect();
    // The outline in the plane of the face, with a point of the line as a last one.
    let within = |a: u32, b: u32| {
        let mut all = points.clone();
        all.push(middle(&[edit.position(a), edit.position(b)]));
        let mut all = flat(&all, &up);
        all.pop().is_some_and(|p| inside(&all, p))
    };
    for pair in line.windows(2) {
        let &[a, b] = pair else {
            continue;
        };
        let beside = sides(ring).any(|side| key(side) == key([a, b]));
        // A convex face has one crossing, whatever the numbers say about its middle.
        if !beside && (line.len() == 2 || within(a, b)) {
            split_ring(&mut parts, a, b);
            cut.push([a, b]);
        }
    }
    // A face that is folded over the plane can keep corners on both sides of it. There the runs of
    // corners on one side are cut off one after the other.
    let mut done = Vec::with_capacity(parts.len());
    while let Some(part) = parts.pop() {
        let turned = part.iter().position(|v| away.of(*v) == 0.0).filter(|_| {
            let side = |side: f64| part.iter().any(|v| away.of(*v) * side > 0.0);
            side(1.0) && side(-1.0)
        });
        let Some(first) = turned else {
            done.push(part);
            continue;
        };
        let on: Vec<u32> = part
            .iter()
            .cycle()
            .skip(first)
            .take(part.len())
            .filter(|v| away.of(**v) == 0.0)
            .copied()
            .collect();
        let mut halves = vec![part];
        for side in sides(&on) {
            if let [_] = halves.as_slice() {
                split_ring(&mut halves, side[0], side[1]);
                if halves.len() > 1 {
                    cut.push(side);
                }
            }
        }
        if halves.len() > 1 {
            parts.append(&mut halves);
        } else {
            done.append(&mut halves);
        }
    }
    done
}

/// Closes the openings that lie in the plane: `kept` are the faces, `up` is where the new ones
/// look.
fn cap(
    edit: &mut Edit<'_>,
    kept: &[(usize, Vec<u32>)],
    away: &Distances,
    up: Vector3,
) -> Result<Vec<ComponentId>> {
    let mut beside: BTreeMap<[u32; 2], usize> = BTreeMap::new();
    for (index, ring) in kept {
        let line = sides(ring).filter(|side| side.iter().all(|v| away.of(*v) == 0.0));
        beside.extend(line.map(|side| (side, *index)));
    }
    let open = beside
        .keys()
        .filter(|[a, b]| !beside.contains_key(&[*b, *a]));
    let rings = loops(open.map(|[a, b]| [*b, *a]));
    let parent = |ring: &[u32]| sides(ring).find_map(|[a, b]| beside.get(&[b, a]).copied());
    let used: Vec<u32> = rings
        .iter()
        .flatten()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let points: Vec<Point3> = used.iter().map(|v| edit.position(*v)).collect();
    let index = |v: &u32| {
        used.binary_search(v)
            .ok()
            .and_then(|i| u32::try_from(i).ok())
    };
    let inner: Vec<Vec<u32>> = rings
        .iter()
        .map(|r| r.iter().filter_map(index).collect())
        .collect();
    let parts = if rings.len() > 1 {
        partition(&flat(&points, &up), &inner, &[])
    } else {
        None
    };
    // One loop needs no search for holes, and loops that touch are closed one by one.
    let faces = match parts {
        Some(parts) => {
            let vertex = |i: u32| used.get(i as usize).copied();
            parts
                .into_iter()
                .map(|part| part.into_iter().filter_map(vertex).collect())
                .collect()
        }
        None => rings.clone(),
    };
    let ids: Vec<ComponentId> = used.iter().map(|v| edit.vertex_id(*v)).collect();
    let first = rings.first().and_then(|ring| parent(ring));
    (0..)
        .zip(faces)
        .map(|(ordinal, ring): (u32, Vec<u32>)| {
            let parent = parent(&ring).or(first);
            edit.face(parent, Inputs::Set(&ids), ordinal, ring)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{
        area, assert_near, counts, cube, facing, polygons, refused, run, sheet, sphere, volume,
    };
    use super::*;
    use crate::operation::Length;
    use crate::tools::extrude::ExtrudeFaces;

    fn all() -> Selection {
        Selection::default()
    }

    fn keep(keep: Keep, point: [f64; 3], normal: [f64; 3]) -> Slice {
        Slice {
            point: Some(point),
            normal,
            keep,
            fill: true,
        }
    }

    #[test]
    fn a_box_is_cut_in_the_middle_and_one_side_closes() {
        let cube = cube();
        let out = run(&Slice::default(), &cube, &all());
        assert_eq!(counts(&out.mesh), (12, 10, 0));
        assert_eq!(out.picked.edges.len(), 4);
        assert_near(volume(&out.mesh), 8.0);
        for (side, x) in [(Keep::Front, 0.5), (Keep::Back, 1.5)] {
            let out = run(&keep(side, [0.5, 0.0, 0.0], [2.0, 0.0, 0.0]), &cube, &all());
            assert_eq!(counts(&out.mesh), (8, 6, 0));
            assert_near(volume(&out.mesh), 4.0 * x);
            let cap = out.picked.faces.first().copied().unwrap();
            let sign = if side == Keep::Front { -1.0 } else { 1.0 };
            assert_eq!(facing(&out.mesh, [sign, 0.0, 0.0]), cap);
        }
        let open = Slice {
            keep: Keep::Front,
            fill: false,
            ..Slice::default()
        };
        assert_eq!(counts(&run(&open, &cube, &all()).mesh), (8, 5, 4));
        // Through four corners, and across a corner.
        let across = keep(Keep::Back, [0.0; 3], [1.0, 1.0, 0.0]);
        assert_near(volume(&run(&across, &cube, &all()).mesh), 4.0);
        let corner = keep(Keep::Front, [0.5, 1.0, 1.0], [1.0, 1.0, 1.0]);
        assert_near(volume(&run(&corner, &cube, &all()).mesh), 0.125 / 6.0);
    }

    #[test]
    fn a_ball_a_tube_and_a_hollow_shape_stay_closed() {
        let sphere = sphere();
        let half = volume(&sphere) / 2.0;
        for side in [Keep::Front, Keep::Back] {
            let out = run(&keep(side, [0.0; 3], [0.3, 0.7, 0.2]), &sphere, &all()).mesh;
            assert_near(volume(&out), half);
        }
        // A frame with a hole in it: the cut across the hole has two outlines, and the one
        // around it a ring.
        let ring = Selection::of_faces((0..9).filter(|n| *n != 4).map(|n| sheet(3).faces()[n].0));
        let up = ExtrudeFaces {
            distance: Length(1.0),
            individual: false,
        };
        let sheet = sheet(3);
        let hole = Selection::of_faces([sheet.faces()[4].0]);
        let sheet = run(&super::super::remove::Delete {}, &sheet, &hole).mesh;
        let frame = run(&up, &sheet, &ring).mesh;
        assert_near(volume(&frame), 8.0);
        let through = run(
            &keep(Keep::Back, [1.5, 0.0, 0.0], [1.0, 0.0, 0.0]),
            &frame,
            &all(),
        );
        assert_near(volume(&through.mesh), 4.0);
        assert_eq!(through.picked.faces.len(), 2);
        let flat = run(
            &keep(Keep::Back, [0.0, 0.0, 0.5], [0.0, 0.0, 1.0]),
            &frame,
            &all(),
        );
        assert_near(volume(&flat.mesh), 4.0);
        assert_eq!(flat.picked.faces.len(), 2);
    }

    #[test]
    fn a_concave_face_is_cut_in_every_arm_and_only_picked_faces_are() {
        // A comb with three teeth.
        let comb = [
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 2.0],
            [4.0, 2.0],
            [4.0, 1.0],
            [3.0, 1.0],
            [3.0, 2.0],
            [2.0, 2.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        let comb = polygons(&comb.map(|[x, y]| [x, y, 0.0]), &[(0..12).collect()]);
        for (y, faces) in [(1.5, 4), (1.0, 4), (0.5, 2)] {
            let cut = keep(Keep::Both, [0.0, y, 0.0], [0.0, 1.0, 0.0]);
            let out = run(&cut, &comb, &all()).mesh;
            assert_eq!(out.faces().len(), faces, "{y}");
            assert_near(area(&out), 8.0);
        }
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let out = run(&Slice::default(), &cube, &top).mesh;
        assert_eq!(counts(&out), (10, 7, 0));
        assert_near(volume(&out), 8.0);
        let far = keep(Keep::Both, [9.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(refused(&far, &cube, &all()), "mb.model.slice_misses");
        let far = keep(Keep::Front, [9.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(refused(&far, &cube, &all()), "mb.model.mesh_empty");
        let none = keep(Keep::Both, [0.0; 3], [0.0; 3]);
        assert_eq!(refused(&none, &cube, &all()), "mb.model.distance_invalid");
    }
}
