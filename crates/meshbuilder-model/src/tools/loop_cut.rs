//! Cutting loops of edges into bands of quadrilaterals.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::attributes::edge_key;
use crate::edit::{Edit, Links, key};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Operation, Selection, Takes};

/// Cuts loops of edges into the band of quadrilaterals each picked edge crosses. The band runs
/// over opposite sides both ways until it closes or meets a border, a face without four corners
/// or an edge of more than two faces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct InsertLoop {
    /// How many loops, evenly spread.
    #[schemars(range(min = 1, max = 64))]
    pub count: u32,
    /// Where the loops sit: 0.5 in the middle, toward 0 and 1 nearer to the ends of the edge.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub factor: f64,
}

impl Default for InsertLoop {
    fn default() -> Self {
        Self {
            count: 1,
            factor: 0.5,
        }
    }
}

impl Operation for InsertLoop {
    const NAME: &'static str = "insert_loop";
    const TAKES: Takes = Takes::Edges;
    const DRAG: Option<Drag> = Some(Drag::Part("factor"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        if !(self.factor > 0.0 && self.factor < 1.0) {
            return Err(Error::new(codes::FACTOR_INVALID));
        }
        let count = self.count.clamp(1, 64);
        // The places of the cuts, spread evenly and pushed toward one end by the factor.
        let parts: Vec<f64> = (1..=count)
            .map(|n| {
                let even = f64::from(n) / f64::from(count + 1);
                let push = 2.0 * self.factor - 1.0;
                let room = if push > 0.0 { 1.0 - even } else { even };
                even + push * room
            })
            .collect();
        let mut out = Changed::new(mesh.clone(), Selection::default());
        let mut made = Selection::default();
        let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        let edges = picked.edge_indices(mesh).into_iter();
        let edges = edges.filter_map(|[a, b]| Some([id(a)?, id(b)?]));
        for (turn, edge) in (0_u128..).zip(edges) {
            // A loop that an earlier one already crossed has no such edge any more.
            let here = Selection::of_edges([edge]).kept(&out.mesh);
            if let Some(edge) = here.edge_indices(&out.mesh).first() {
                let seed = operation.wrapping_add(turn);
                match cut(&out.mesh, *edge, &parts, seed, &made, limits) {
                    Ok(cut) => (made, out.mesh) = (cut.picked, cut.mesh),
                    // An edge without a band beside it; the others may have one.
                    Err(e) if e.code() == codes::LOOP_UNAVAILABLE.code => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if made.is_empty() {
            return Err(Error::new(codes::LOOP_UNAVAILABLE));
        }
        Ok(Changed::new(out.mesh, made))
    }
}

/// The quadrilaterals of the band across `start`, each as its corners `[a, b, c, d]`, where the
/// loop comes in over `a`-`b` and leaves over `d`-`c`, and whether the face runs that way round.
pub(crate) fn band(
    mesh: &PolyMesh,
    links: &Links,
    start: [u32; 2],
) -> BTreeMap<usize, ([u32; 4], bool)> {
    let next_to = |edge: [u32; 2]| {
        let faces = links.at_edge(edge);
        if faces.len() > 2 { &[][..] } else { faces }
    };
    let mut out = BTreeMap::new();
    for first in next_to(start) {
        let ([mut a, mut b], mut index) = (start, *first);
        while !out.contains_key(&index) {
            let Some(&[p, q, r, s]) = mesh.faces().get(index).map(|(_, c)| c.as_slice()) else {
                break;
            };
            // The face turned so that it starts with the side the loop comes from.
            let turns = [[p, q, r, s], [q, r, s, p], [r, s, p, q], [s, p, q, r]];
            let found = turns.iter().find(|[x, y, ..]| key([*x, *y]) == key([a, b]));
            let Some(&[x, _, far, near]) = found else {
                break;
            };
            let forward = x == a;
            let (c, d) = if forward { (far, near) } else { (near, far) };
            out.insert(index, ([a, b, c, d], forward));
            let Some(next) = next_to([d, c]).iter().find(|i| **i != index) else {
                break;
            };
            ([a, b], index) = ([d, c], *next);
        }
    }
    out
}

/// Cuts the band across `start` at `parts` of the way along its edges. The new edges are picked
/// with those of `before`, the loops made earlier, which this one may split.
fn cut(
    mesh: &PolyMesh,
    start: [u32; 2],
    parts: &[f64],
    operation: u128,
    before: &Selection,
    limits: &Limits,
) -> Result<Changed> {
    let links = Links::of(mesh);
    let band = band(mesh, &links, start);
    if band.is_empty() {
        return Err(Error::new(codes::LOOP_UNAVAILABLE));
    }
    let mut edit = Edit::new(mesh, operation);
    // The new vertices on each edge, from its first end in the direction of the loop.
    let mut on: BTreeMap<[u32; 2], (u32, Vec<u32>)> = BTreeMap::new();
    for ([a, b, c, d], _) in band.values() {
        for [from, to] in [[*a, *b], [*d, *c]] {
            if on.contains_key(&key([from, to])) {
                continue;
            }
            let ends = [edit.vertex_id(from), edit.vertex_id(to)];
            let (p, q) = (edit.position(from), edit.position(to));
            let made = (0..)
                .zip(parts)
                .map(|(n, part)| {
                    let at = Point3::from(p.coords * (1.0 - part) + q.coords * *part);
                    edit.vertex(Inputs::Ordered(&ends), n, at)
                })
                .collect::<Result<Vec<u32>>>()?;
            on.insert(key([from, to]), (from, made));
        }
    }
    let along = |[from, to]: [u32; 2]| -> Vec<u32> {
        match on.get(&key([from, to])) {
            Some((first, made)) if *first == from => made.clone(),
            Some((_, made)) => made.iter().rev().copied().collect(),
            None => Vec::new(),
        }
    };
    let through = |corners: &[u32]| -> Vec<u32> {
        sides(corners)
            .flat_map(|side| std::iter::once(side[0]).chain(along(side)))
            .collect()
    };
    let mut picked: BTreeSet<[ComponentId; 2]> = before.edges.clone();
    for (index, (id, corners)) in mesh.faces().iter().enumerate() {
        let Some(([a, b, c, d], forward)) = band.get(&index) else {
            if sides(corners).any(|side| on.contains_key(&key(side))) {
                edit.set_corners(index, through(corners));
            }
            continue;
        };
        let near = [vec![*a], along([*a, *b]), vec![*b]].concat();
        let far = [vec![*d], along([*d, *c]), vec![*c]].concat();
        for (ordinal, (n, f)) in (0..).zip(near.windows(2).zip(far.windows(2))) {
            let (&[n0, n1], &[f0, f1]) = (n, f) else {
                continue;
            };
            let mut ring = vec![n0, n1, f1, f0];
            if !forward {
                ring.reverse();
            }
            // A band can pass a face it already split from the side: that cut stays a corner.
            edit.face(
                Some(index),
                Inputs::Ordered(&[*id]),
                ordinal,
                through(&ring),
            )?;
        }
        for (n, f) in near.iter().zip(&far).skip(1).take(parts.len()) {
            picked.insert([edit.vertex_id(*n), edit.vertex_id(*f)]);
        }
        edit.remove(index);
    }
    for (edge, (first, made)) in &on {
        let [a, b] = *edge;
        let last = if *first == a { b } else { a };
        let chain = [vec![*first], made.clone(), vec![last]].concat();
        let ids = |edge: [u32; 2]| edge_key(edge.map(|v| edit.vertex_id(v)));
        let steps = chain
            .windows(2)
            .filter_map(|pair| <[u32; 2]>::try_from(pair).ok());
        let steps: Vec<[u32; 2]> = steps.collect();
        if before.edges.contains(&ids(*edge)) {
            picked.extend(steps.iter().map(|step| ids(*step)));
        }
        for step in steps {
            edit.mark(*edge, step);
        }
    }
    Ok(Changed::new(
        edit.finish(limits)?,
        Selection::of_edges(picked),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{assert_near, counts, cube, edges, refused, run, sphere, volume};
    use super::*;

    #[test]
    fn a_loop_runs_around_and_ends_at_a_border() {
        let cube = cube();
        for edge in edges(&cube) {
            let quarter = InsertLoop {
                factor: 0.25,
                ..InsertLoop::default()
            };
            let cut = run(&quarter, &cube, &Selection::of_edges([edge]));
            assert_eq!(counts(&cut.mesh), (12, 10, 0));
            assert_eq!(cut.picked.edges.len(), 4);
            assert_near(volume(&cut.mesh), 8.0);
            // The loop is flat: every new vertex lies as far along the edge.
            let place = |id| cube.vertices().iter().find(|(v, _)| *v == id).unwrap().1;
            let axis = (place(edge[1]) - place(edge[0])) / 2.0;
            let along = |p: &Point3| (p - place(edge[0])).dot(&axis);
            let first = along(&cut.mesh.vertices()[8].1);
            assert!((first - 0.5).abs() < 1e-12 || (first - 1.5).abs() < 1e-12);
            for (_, p) in &cut.mesh.vertices()[8..] {
                assert_near(along(p), first);
            }
        }
        let side = Selection::of_faces([cube.faces()[0].0]);
        let open = run(&Delete::default(), &cube, &side).mesh;
        for edge in edges(&open) {
            let cut = run(&InsertLoop::default(), &open, &Selection::of_edges([edge]));
            // Around the opening, or down one side and up the other.
            assert!([(12, 9, 4), (12, 8, 6)].contains(&counts(&cut.mesh)));
        }
        let three = InsertLoop {
            count: 3,
            factor: 0.5,
        };
        let cut = run(&three, &cube, &Selection::of_edges([edges(&cube)[0]])).mesh;
        assert_eq!(counts(&cut), (20, 18, 0));
        for factor in [0.0, 1.0, f64::NAN] {
            let cut = InsertLoop { count: 1, factor };
            let code = refused(&cut, &cube, &Selection::of_edges([edges(&cube)[0]]));
            assert_eq!(code, "mb.model.factor_invalid");
        }
    }

    #[test]
    fn loops_from_several_edges_cross_and_stay_picked() {
        let cube = cube();
        // One edge along each axis.
        let corner = cube.vertices()[0].0;
        let three = edges(&cube).into_iter().filter(|e| e.contains(&corner));
        let three = Selection::of_edges(three);
        for count in [1, 2] {
            let cut = InsertLoop { count, factor: 0.5 };
            let out = run(&cut, &cube, &three);
            let n = count as usize + 1;
            assert_eq!(counts(&out.mesh).1, 6 * n * n);
            assert_eq!(out.picked.edges.len(), 3 * (n - 1) * 4 * n);
            assert_near(volume(&out.mesh), 8.0);
        }
        // Two edges of one band are one loop, and a loop ends at the triangles of a pole.
        let sphere = sphere();
        let all = Selection::of_edges(edges(&sphere));
        let out = run(&InsertLoop::default(), &sphere, &all).mesh;
        assert_near(volume(&out), volume(&sphere));
    }
}
