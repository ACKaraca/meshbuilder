//! Changing how vertices, edges and faces are connected.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::clean::without_folds;
use super::outline::{flat, sees, split_ring};
use super::subdivide::{center, triangulate};
use super::{faces_or_all, groups, keep_uv, normal, out_of_range, some_change};
use crate::attributes::edge_key;
use crate::edit::{Edit, Links, face_normals, key, middle};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Angle, Changed, Drag, Length, Operation, Selection, Takes};

fn face_id(mesh: &PolyMesh, index: usize) -> ComponentId {
    mesh.faces()
        .get(index)
        .map_or(ComponentId(0), |(id, _)| *id)
}

/// The one outline of several faces; `None` when they leave a hole, touch at a point only or run
/// against each other.
pub(crate) fn outline(rings: &[&[u32]]) -> Option<Vec<u32>> {
    let mut all = HashSet::new();
    for side in rings.iter().flat_map(|r| sides(r)) {
        if !all.insert(side) {
            return None;
        }
    }
    let outer: Vec<[u32; 2]> = rings
        .iter()
        .flat_map(|r| sides(r))
        .filter(|[a, b]| !all.contains(&[*b, *a]))
        .collect();
    let mut next = HashMap::new();
    for [a, b] in &outer {
        if next.insert(*a, *b).is_some() {
            return None;
        }
    }
    let start = outer.first()?[0];
    let mut ring = vec![start];
    let mut at = *next.get(&start)?;
    while at != start && ring.len() < outer.len() {
        ring.push(at);
        at = *next.get(&at)?;
    }
    (at == start && ring.len() == outer.len() && ring.len() >= 3).then_some(ring)
}

/// Removes the picked faces, edges or vertices and joins the faces around them into one polygon,
/// so no hole opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Dissolve {}

impl Operation for Dissolve {
    const NAME: &'static str = "dissolve";
    const TAKES: Takes = Takes::Any;

    #[allow(
        clippy::too_many_lines,
        clippy::cognitive_complexity,
        reason = "three kinds of pick"
    )]
    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let unavailable = || Error::new(codes::DISSOLVE_UNAVAILABLE);
        let links = Links::of(mesh);
        let mut joined: Vec<[usize; 2]> = Vec::new();
        // Vertices to take out of every ring, and those to take out if they end up on a straight
        // line.
        let mut gone: BTreeSet<u32> = BTreeSet::new();
        let mut straight: BTreeSet<u32> = BTreeSet::new();
        if !picked.faces.is_empty() {
            let faces = picked.face_indices(mesh);
            for at in links.edges.values() {
                if let [a, b] = at[..]
                    && faces.contains(&a)
                    && faces.contains(&b)
                {
                    joined.push([a, b]);
                }
            }
        } else if !picked.edges.is_empty() {
            for edge in picked.edge_indices(mesh) {
                if let [a, b] = *links.at_edge(edge) {
                    joined.push([a, b]);
                    straight.extend(edge);
                }
            }
        } else {
            gone = picked.vertex_indices(mesh);
            for v in &gone {
                // A vertex on one edge only leaves that edge; its two faces stay apart.
                if links.neighbors(mesh, *v).len() != 2 {
                    for pair in links.at_vertex(*v).windows(2) {
                        if let [a, b] = *pair {
                            joined.push([a, b]);
                        }
                    }
                }
            }
        }
        let group = groups(mesh.faces().len(), joined);
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (face, first) in group.iter().enumerate() {
            members.entry(*first).or_default().push(face);
        }
        let mut rings: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (first, faces) in &members {
            let corners: Vec<&[u32]> = faces
                .iter()
                .filter_map(|f| mesh.faces().get(*f))
                .map(|(_, c)| c.as_slice())
                .collect();
            let ring = match corners[..] {
                [one] => one.to_vec(),
                _ => outline(&corners).ok_or_else(unavailable)?,
            };
            rings.insert(*first, ring);
        }
        for ring in rings.values_mut() {
            ring.retain(|v| !gone.contains(v));
        }
        let mut edit = Edit::new(mesh, operation);
        for v in straight {
            let mut here: Vec<usize> = links
                .at_vertex(v)
                .iter()
                .filter_map(|f| group.get(*f).copied())
                .collect();
            here.sort_unstable();
            here.dedup();
            let mut around = BTreeSet::new();
            let mut small = false;
            for ring in here.iter().filter_map(|f| rings.get(f)) {
                for [a, b] in sides(ring) {
                    if a == v {
                        around.insert(b);
                        small |= ring.len() <= 3;
                    } else if b == v {
                        around.insert(a);
                    }
                }
            }
            let &[a, b] = &around.into_iter().collect::<Vec<_>>()[..] else {
                continue;
            };
            let (one, other) = (
                edit.position(a) - edit.position(v),
                edit.position(b) - edit.position(v),
            );
            if small || one.cross(&other).norm() > Tolerance::DEFAULT.linear * one.norm().max(1.0) {
                continue;
            }
            for f in &here {
                if let Some(ring) = rings.get_mut(f) {
                    ring.retain(|x| *x != v);
                }
            }
            edit.mark([a, v], [a, b]);
            edit.mark([v, b], [a, b]);
        }
        let mut made = Vec::new();
        let mut uv = Vec::new();
        let mut changed = false;
        for (first, faces) in &members {
            let Some(ring) = rings.remove(first) else {
                continue;
            };
            if faces.len() > 1 {
                for face in faces.iter().skip(1) {
                    edit.remove(*face);
                }
                made.push(face_id(mesh, *first));
                uv.push((
                    face_id(mesh, *first),
                    faces.iter().map(|f| face_id(mesh, *f)).collect(),
                ));
            }
            changed |= faces.len() > 1 || ring != edit.corners(*first);
            edit.set_corners(*first, ring);
        }
        if !changed {
            return Err(unavailable());
        }
        let out = keep_uv(mesh, edit.finish(limits)?, &uv, &HashMap::new());
        Ok(Changed::new(out, Selection::of_faces(made)))
    }
}

/// A ring with repeated vertices as the simple rings it consists of.
fn simple_rings(ring: &[u32]) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    let mut open: Vec<u32> = Vec::new();
    for v in ring {
        if let Some(at) = open.iter().position(|x| x == v) {
            let closed = open.split_off(at);
            if closed.len() >= 3 {
                out.push(closed);
            }
        }
        open.push(*v);
    }
    if open.len() >= 3 {
        out.push(open);
    }
    out
}

/// Puts `target(v)` in the place of every corner `v`. A face that then touches itself becomes
/// several, one with fewer than three corners disappears.
pub(crate) fn weld(edit: &mut Edit<'_>, target: impl Fn(u32) -> u32) -> Result<()> {
    for (index, (id, corners)) in edit.source().faces().iter().enumerate() {
        let ring: Vec<u32> = corners.iter().map(|v| target(*v)).collect();
        if ring == *corners {
            continue;
        }
        for side in sides(corners) {
            edit.mark(side, side.map(&target));
        }
        let mut parts = simple_rings(&ring).into_iter();
        match parts.next() {
            Some(first) => edit.set_corners(index, first),
            None => edit.remove(index),
        }
        for (ordinal, part) in (0..).zip(parts) {
            edit.face(Some(index), Inputs::Ordered(&[*id]), ordinal, part)?;
        }
    }
    Ok(())
}

/// Pulls each connected group of picked edges together into one vertex in its middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Collapse {}

impl Operation for Collapse {
    const NAME: &'static str = "collapse";
    const TAKES: Takes = Takes::Edges;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let edges = picked.edge_indices(mesh);
        let group = groups(
            mesh.vertices().len(),
            edges.iter().map(|e| e.map(|v| v as usize)),
        );
        let first = |v: u32| {
            group
                .get(v as usize)
                .and_then(|f| u32::try_from(*f).ok())
                .unwrap_or(v)
        };
        let mut members: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for v in edges.iter().flatten() {
            members.entry(first(*v)).or_default().insert(*v);
        }
        some_change(!members.is_empty())?;
        let mut edit = Edit::new(mesh, operation);
        for (to, vertices) in &members {
            let points: Vec<Point3> = vertices.iter().map(|v| edit.position(*v)).collect();
            edit.set_position(*to, middle(&points));
        }
        weld(&mut edit, first)?;
        let made = members.keys().map(|v| edit.vertex_id(*v));
        let made = Selection::of_vertices(made.collect::<Vec<_>>());
        let out = without_folds(edit.finish(limits)?, mesh, limits)?;
        let made = made.kept(&out);
        Ok(Changed::new(out, made))
    }
}

/// Joins the vertices closer than a distance into one. Without a pick the whole mesh is welded.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MergeNear {
    /// Vertices nearer to each other than this become one.
    pub distance: Length,
}

impl Default for MergeNear {
    fn default() -> Self {
        Self {
            distance: Length(0.001),
        }
    }
}

impl Operation for MergeNear {
    const NAME: &'static str = "merge_near";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Width("distance"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let distance = self.distance.0;
        if !distance.is_finite() || distance < Tolerance::DEFAULT.linear {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let mut chosen = picked.vertex_indices(mesh);
        if picked.is_empty() {
            chosen = (0..).take(mesh.vertices().len()).collect();
        }
        // Kept vertices by grid cell; they are a distance apart, so each cell holds only a few.
        #[allow(clippy::cast_possible_truncation, reason = "a cell far out saturates")]
        let cell =
            |p: &Point3| -> [i64; 3] { [p.x, p.y, p.z].map(|c| (c / distance).floor() as i64) };
        let mut grid: HashMap<[i64; 3], Vec<(u32, Point3)>> = HashMap::new();
        let mut to: HashMap<u32, u32> = HashMap::new();
        for v in chosen {
            let Some((_, p)) = mesh.vertices().get(v as usize) else {
                continue;
            };
            let [x, y, z] = cell(p);
            let near = (0..27).find_map(|n: i64| {
                let beside = [
                    x.saturating_add(n / 9 - 1),
                    y.saturating_add(n / 3 % 3 - 1),
                    z.saturating_add(n % 3 - 1),
                ];
                let found = grid.get(&beside)?.iter();
                found
                    .filter(|(_, q)| (p - q).norm() <= distance)
                    .map(|(kept, _)| *kept)
                    .next()
            });
            match near {
                Some(kept) => {
                    to.insert(v, kept);
                }
                None => grid.entry([x, y, z]).or_default().push((v, *p)),
            }
        }
        some_change(!to.is_empty())?;
        let mut edit = Edit::new(mesh, operation);
        weld(&mut edit, |v| to.get(&v).copied().unwrap_or(v))?;
        let made: BTreeSet<ComponentId> = to.values().map(|v| edit.vertex_id(*v)).collect();
        let out = without_folds(edit.finish(limits)?, mesh, limits)?;
        let made = Selection::of_vertices(made).kept(&out);
        Ok(Changed::new(out, made))
    }
}

/// Splits the faces between picked vertices, so that an edge joins the picked vertices of a face.
/// Where a face is hollow, only edges that stay inside it are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Connect {}

impl Operation for Connect {
    const NAME: &'static str = "connect";
    const TAKES: Takes = Takes::Vertices;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let chosen = picked.vertex_indices(mesh);
        let existing = Links::of(mesh);
        let mut edit = Edit::new(mesh, operation);
        let mut made = BTreeSet::new();
        for (index, (id, corners)) in mesh.faces().iter().enumerate() {
            let at: Vec<usize> = (0..corners.len())
                .filter(|i| corners.get(*i).is_some_and(|v| chosen.contains(v)))
                .collect();
            let points = mesh.corner_positions(corners);
            let Some(up) = newell(&points).filter(|_| at.len() > 1) else {
                continue;
            };
            let outline = flat(&points, &up);
            let mut parts = vec![corners.clone()];
            for (from, to) in at.iter().zip(at.iter().cycle().skip(1)) {
                let (Some(a), Some(b)) = (corners.get(*from), corners.get(*to)) else {
                    continue;
                };
                let ids = [edit.vertex_id(*a), edit.vertex_id(*b)];
                // Two faces can have the same two corners: only one of them gets the edge.
                let free = existing.at_edge([*a, *b]).is_empty() && !made.contains(&edge_key(ids));
                if free && sees(&outline, *from, *to) {
                    let before = parts.len();
                    split_ring(&mut parts, *a, *b);
                    if parts.len() > before {
                        made.insert(edge_key(ids));
                    }
                }
            }
            if parts.len() == 1 {
                continue;
            }
            let mut parts = parts.into_iter();
            if let Some(first) = parts.next() {
                edit.set_corners(index, first);
            }
            for (ordinal, part) in (0..).zip(parts) {
                edit.face(Some(index), Inputs::Ordered(&[*id]), ordinal, part)?;
            }
        }
        if made.is_empty() {
            return Err(Error::new(codes::CONNECT_UNAVAILABLE));
        }
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_edges(made),
        ))
    }
}

/// Puts new vertices on the picked edges, evenly spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SplitEdges {
    /// The new vertices on each edge.
    #[schemars(range(min = 1, max = 64))]
    pub count: u32,
}

impl Default for SplitEdges {
    fn default() -> Self {
        Self { count: 1 }
    }
}

impl Operation for SplitEdges {
    const NAME: &'static str = "split_edges";
    const TAKES: Takes = Takes::Edges;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        if !(1..=64).contains(&self.count) {
            return Err(out_of_range("count"));
        }
        let edges = picked.edge_indices(mesh);
        if (edges.len() as u64).saturating_mul(self.count.into()) > limits.array_length {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "vertices"));
        }
        let mut edit = Edit::new(mesh, operation);
        let mut on: BTreeMap<[u32; 2], Vec<u32>> = BTreeMap::new();
        let mut made = Vec::new();
        for [a, b] in edges {
            let ends = [edit.vertex_id(a), edit.vertex_id(b)];
            let (p, q) = (edit.position(a), edit.position(b));
            let chain = (1..=self.count)
                .map(|n| {
                    let part = f64::from(n) / f64::from(self.count + 1);
                    let at = Point3::from(p.coords * (1.0 - part) + q.coords * part);
                    edit.vertex(Inputs::Set(&ends), n - 1, at)
                })
                .collect::<Result<Vec<u32>>>()?;
            let whole: Vec<u32> = [&[a][..], &chain, &[b]].concat();
            for pair in whole.windows(2) {
                if let [from, to] = *pair {
                    edit.mark([a, b], [from, to]);
                }
            }
            made.extend(chain.iter().map(|v| edit.vertex_id(*v)));
            on.insert([a, b], chain);
        }
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if !sides(corners).any(|s| on.contains_key(&key(s))) {
                continue;
            }
            let mut ring = Vec::new();
            for side @ [a, b] in sides(corners) {
                ring.push(a);
                if let Some(chain) = on.get(&key(side)) {
                    if a < b {
                        ring.extend(chain);
                    } else {
                        ring.extend(chain.iter().rev());
                    }
                }
            }
            edit.set_corners(index, ring);
        }
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_vertices(made),
        ))
    }
}

/// Splits each face into a fan of triangles around a new vertex in its middle.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Poke {
    /// How far the middle vertex stands out of the face.
    pub height: Length,
}

impl Operation for Poke {
    const NAME: &'static str = "poke";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Along("height"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        if !self.height.0.is_finite() {
            return Err(out_of_range("height"));
        }
        // A hollow face of which no point sees every side is cut into triangles first.
        let mut whole = Changed::new(mesh.clone(), picked.clone());
        triangulate(&mut whole, !operation, limits)?;
        let (mesh, picked) = (&whole.mesh, &whole.picked);
        let mut edit = Edit::new(mesh, operation);
        let mut made = Vec::new();
        for index in faces_or_all(mesh, picked) {
            let Some(face) = mesh.faces().get(index) else {
                continue;
            };
            let (id, corners) = face;
            let at =
                center(mesh, corners).unwrap_or_else(|| middle(&mesh.corner_positions(corners)));
            let at = at + normal(mesh, face)? * self.height.0;
            let center = edit.vertex(Inputs::Ordered(&[*id]), 0, at)?;
            for (ordinal, [a, b]) in (0..).zip(sides(corners)) {
                if ordinal == 0 {
                    edit.set_corners(index, vec![a, b, center]);
                    made.push(*id);
                } else {
                    let ring = vec![a, b, center];
                    made.push(edit.face(Some(index), Inputs::Ordered(&[*id]), ordinal, ring)?);
                }
            }
        }
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_faces(made),
        ))
    }
}

/// Splits faces with four or more corners into triangles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Triangulate {}

impl Operation for Triangulate {
    const NAME: &'static str = "triangulate";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let mut edit = Edit::new(mesh, operation);
        let mut made = Vec::new();
        let mut changed = false;
        for index in faces_or_all(mesh, picked) {
            let Some((id, corners)) = mesh.faces().get(index) else {
                continue;
            };
            made.push(*id);
            if corners.len() < 4 {
                continue;
            }
            changed = true;
            for (ordinal, triangle) in (0..).zip(mesh.triangulate_face(corners)) {
                if ordinal == 0 {
                    edit.set_corners(index, triangle.to_vec());
                } else {
                    let from = Inputs::Ordered(&[*id]);
                    made.push(edit.face(Some(index), from, ordinal, triangle.to_vec())?);
                }
            }
        }
        some_change(changed)?;
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_faces(made),
        ))
    }
}

/// How far a quadrilateral is from a rectangle; `None` when it is not convex.
fn skew(points: &[Point3]) -> Option<f64> {
    let direction = newell(points)?;
    let n = points.len();
    let mut sum = 0.0;
    for (i, p) in points.iter().enumerate() {
        let before: Vector3 = points.get((i + n - 1) % n)? - p;
        let after: Vector3 = points.get((i + 1) % n)? - p;
        if after.cross(&before).dot(&direction) <= Tolerance::DEFAULT.linear {
            return None;
        }
        sum += (before.angle(&after) - std::f64::consts::FRAC_PI_2).abs();
    }
    Some(sum)
}

/// Joins pairs of triangles into quadrilaterals, the pairs closest to a rectangle first. Edges
/// marked sharp or as seams and borders between materials stay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Quadrangulate {
    /// The greatest angle between the two triangles of a pair.
    pub angle: Angle,
}

impl Default for Quadrangulate {
    fn default() -> Self {
        Self {
            angle: Angle(40.0_f64.to_radians()),
        }
    }
}

impl Operation for Quadrangulate {
    const NAME: &'static str = "quadrangulate";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        if !(self.angle.0.is_finite() && self.angle.0 >= 0.0) {
            return Err(out_of_range("angle"));
        }
        let faces = faces_or_all(mesh, picked);
        let normals = face_normals(mesh);
        let attributes = mesh.attributes();
        let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        let triangle =
            |f: usize| faces.contains(&f) && mesh.faces().get(f).is_some_and(|(_, c)| c.len() == 3);
        let mut pairs: Vec<(f64, usize, usize, Vec<u32>)> = Vec::new();
        for (edge, at) in &Links::of(mesh).edges {
            let &[a, b] = at.as_slice() else {
                continue;
            };
            if !triangle(a) || !triangle(b) {
                continue;
            }
            let (Some(p), Some(q)) = (mesh.faces().get(a), mesh.faces().get(b)) else {
                continue;
            };
            let [Some(u), Some(v)] = edge.map(id) else {
                continue;
            };
            let marks = attributes.edge([u, v]);
            if marks.sharp || marks.seam {
                continue;
            }
            if attributes.face(p.0).material != attributes.face(q.0).material {
                continue;
            }
            let (Some(m), Some(n)) = (normals.get(a), normals.get(b)) else {
                continue;
            };
            let bend = m.angle(n);
            if bend > self.angle.0 + Tolerance::DEFAULT.angular {
                continue;
            }
            let Some(ring) = outline(&[&p.1, &q.1]) else {
                continue;
            };
            if let Some(skew) = skew(&mesh.corner_positions(&ring)) {
                pairs.push((skew + bend, a, b, ring));
            }
        }
        pairs.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut edit = Edit::new(mesh, operation);
        let mut used = HashSet::new();
        let mut made = Vec::new();
        let mut uv = Vec::new();
        for (_, a, b, ring) in pairs {
            if used.contains(&a) || used.contains(&b) {
                continue;
            }
            used.extend([a, b]);
            edit.set_corners(a, ring);
            edit.remove(b);
            made.push(face_id(mesh, a));
            uv.push((face_id(mesh, a), vec![face_id(mesh, a), face_id(mesh, b)]));
        }
        some_change(!made.is_empty())?;
        let out = keep_uv(mesh, edit.finish(limits)?, &uv, &HashMap::new());
        Ok(Changed::new(out, Selection::of_faces(made)))
    }
}

/// Gives the faces of `moved` their own copy of each vertex of `copies`, a map from the vertex to
/// its copy for that face.
fn detach(
    mesh: &PolyMesh,
    edit: &mut Edit<'_>,
    copies: &BTreeMap<usize, HashMap<u32, u32>>,
) -> Vec<(ComponentId, Vec<ComponentId>)> {
    let mut uv = Vec::new();
    for (index, map) in copies {
        let Some((id, corners)) = mesh.faces().get(*index) else {
            continue;
        };
        let new = |v: u32| map.get(&v).copied().unwrap_or(v);
        for side in sides(corners) {
            edit.mark(side, side.map(new));
        }
        edit.set_corners(*index, corners.iter().map(|v| new(*v)).collect());
        uv.push((*id, vec![*id]));
    }
    uv
}

/// Cuts the picked faces loose from their neighbors: the vertices they share are doubled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Separate {}

impl Operation for Separate {
    const NAME: &'static str = "separate";
    const TAKES: Takes = Takes::Faces;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let chosen = picked.face_indices(mesh);
        let mut held: HashSet<u32> = HashSet::new();
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if !chosen.contains(&index) {
                held.extend(corners);
            }
        }
        let mut edit = Edit::new(mesh, operation);
        let mut made: HashMap<u32, u32> = HashMap::new();
        let mut twins = HashMap::new();
        let mut copies = BTreeMap::new();
        for index in &chosen {
            let Some((_, corners)) = mesh.faces().get(*index) else {
                continue;
            };
            let mut map = HashMap::new();
            for v in corners.iter().filter(|v| held.contains(v)) {
                let copy = match made.get(v) {
                    Some(copy) => *copy,
                    None => {
                        let id = edit.vertex_id(*v);
                        let copy = edit.vertex(Inputs::Ordered(&[id]), 0, edit.position(*v))?;
                        twins.insert(edit.vertex_id(copy), id);
                        made.insert(*v, copy);
                        copy
                    }
                };
                map.insert(*v, copy);
            }
            if !map.is_empty() {
                copies.insert(*index, map);
            }
        }
        some_change(!copies.is_empty())?;
        let uv = detach(mesh, &mut edit, &copies);
        let out = keep_uv(mesh, edit.finish(limits)?, &uv, &twins);
        Ok(Changed::new(out, picked.clone()))
    }
}

/// Opens the mesh along the picked edges. A vertex is doubled where the picked edges and the
/// borders divide the faces around it. An edge that this leaves closed, such as a single one
/// inside a surface, gets a doubled vertex in its middle and opens as a slit between its ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Rip {}

impl Operation for Rip {
    const NAME: &'static str = "rip";
    const TAKES: Takes = Takes::Edges;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let edges = picked.edge_indices(mesh);
        let links = Links::of(mesh);
        let mut edit = Edit::new(mesh, operation);
        let mut twins = HashMap::new();
        let mut copies: BTreeMap<usize, HashMap<u32, u32>> = BTreeMap::new();
        let ends: BTreeSet<u32> = edges.iter().flatten().copied().collect();
        for v in ends {
            let faces = links.at_vertex(v);
            let place: HashMap<usize, usize> = faces.iter().copied().zip(0..).collect();
            let joined = links.neighbors(mesh, v).into_iter().filter_map(|to| {
                match *links.at_edge([v, to]) {
                    [a, b] if !edges.contains(&key([v, to])) => {
                        Some([*place.get(&a)?, *place.get(&b)?])
                    }
                    _ => None,
                }
            });
            let group = groups(faces.len(), joined);
            let mut made: HashMap<usize, u32> = HashMap::new();
            for (face, first) in faces.iter().zip(&group) {
                if *first == 0 {
                    continue;
                }
                let copy = match made.get(first) {
                    Some(copy) => *copy,
                    None => {
                        let id = edit.vertex_id(v);
                        let other = faces.get(*first).map(|f| face_id(mesh, *f));
                        let from = [id, other.unwrap_or(id)];
                        let copy = edit.vertex(Inputs::Ordered(&from), 0, edit.position(v))?;
                        twins.insert(edit.vertex_id(copy), id);
                        made.insert(*first, copy);
                        copy
                    }
                };
                copies.entry(*face).or_default().insert(v, copy);
            }
        }
        let uv = detach(mesh, &mut edit, &copies);
        // The side that got the copies stays picked, ready to be moved away.
        let mut opened = BTreeSet::new();
        let copy = |face: usize, v: u32| {
            let map = copies.get(&face);
            map.and_then(|map| map.get(&v)).copied().unwrap_or(v)
        };
        for edge in &edges {
            if let &[f, g] = links.at_edge(*edge)
                && edge.iter().all(|v| copy(f, *v) == copy(g, *v))
            {
                let [a, b] = edge.map(|v| copy(f, v));
                let at = middle(&[edit.position(a), edit.position(b)]);
                let from = [edit.vertex_id(a), edit.vertex_id(b)];
                for (ordinal, face) in (0..).zip([f, g]) {
                    let made = edit.vertex(Inputs::Set(&from), ordinal, at)?;
                    let mut ring = edit.corners(face).to_vec();
                    let place = sides(&ring).position(|s| key(s) == key([a, b]));
                    if let Some(at) = place {
                        ring.insert(at + 1, made);
                    }
                    edit.set_corners(face, ring);
                    for end in [a, b] {
                        edit.mark(*edge, [end, made]);
                        if ordinal == 1 {
                            opened.insert([edit.vertex_id(end), edit.vertex_id(made)]);
                        }
                    }
                }
            } else if let Some(map) = links.at_edge(*edge).last().and_then(|f| copies.get(f)) {
                let ids = edge.map(|v| edit.vertex_id(map.get(&v).copied().unwrap_or(v)));
                opened.insert(ids);
            }
        }
        if opened.is_empty() {
            return Err(Error::new(codes::RIP_UNAVAILABLE));
        }
        let out = keep_uv(mesh, edit.finish(limits)?, &uv, &twins);
        Ok(Changed::new(out, Selection::of_edges(opened)))
    }
}

/// Turns the edge between two faces so that it joins the next corner of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SpinEdge {}

impl Operation for SpinEdge {
    const NAME: &'static str = "spin_edge";
    const TAKES: Takes = Takes::Edges;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let links = Links::of(mesh);
        let mut edit = Edit::new(mesh, operation);
        // Each face turns once; the edges that appeared are not there to be taken again.
        let mut used = HashSet::new();
        let mut added = HashSet::new();
        let mut made = BTreeSet::new();
        for edge in picked.edge_indices(mesh) {
            let &[f, g] = links.at_edge(edge) else {
                continue;
            };
            if used.contains(&f) || used.contains(&g) {
                continue;
            }
            let (Some(first), Some(second)) = (mesh.faces().get(f), mesh.faces().get(g)) else {
                continue;
            };
            let Some([a, b]) = sides(&first.1).find(|s| key(*s) == edge) else {
                continue;
            };
            let Some(ring) = outline(&[&first.1, &second.1]) else {
                continue;
            };
            if ring.len() + 2 != first.1.len() + second.1.len() {
                continue;
            }
            // The outline turned to start at b: the first face runs from there to a.
            let Some(start) = ring.iter().position(|v| *v == b) else {
                continue;
            };
            let ring: Vec<u32> = ring
                .iter()
                .cycle()
                .skip(start)
                .take(ring.len())
                .copied()
                .collect();
            let split = first.1.len();
            let (Some(&x), Some(&y)) = (ring.get(1), ring.get(split)) else {
                continue;
            };
            if ring.get(split - 1) != Some(&a) || !links.at_edge([x, y]).is_empty() {
                continue;
            }
            let one: Vec<u32> = ring.get(1..=split).unwrap_or_default().to_vec();
            let other: Vec<u32> = ring
                .iter()
                .cycle()
                .skip(split)
                .take(ring.len() - split + 2)
                .copied()
                .collect();
            let thin = |ring: &[u32]| {
                let points: Vec<Point3> = ring.iter().map(|v| edit.position(*v)).collect();
                newell(&points).is_none()
            };
            if thin(&one) || thin(&other) || !added.insert(key([x, y])) {
                continue;
            }
            edit.set_corners(f, one);
            edit.set_corners(g, other);
            edit.mark([a, b], [x, y]);
            used.extend([f, g]);
            made.insert([edit.vertex_id(x), edit.vertex_id(y)]);
        }
        if made.is_empty() {
            return Err(Error::new(codes::SPIN_UNAVAILABLE));
        }
        Ok(Changed::new(
            edit.finish(limits)?,
            Selection::of_edges(made),
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::subdivide::Subdivide;
    use super::super::testing::{
        area, assert_near, counts, cube, edges, facing, polygons, refused, run, volume,
    };
    use super::*;
    use crate::primitive::Primitive;

    const LIMITS: Limits = Limits::DEFAULT;

    fn sphere() -> PolyMesh {
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 8,
            rings: 4,
        };
        sphere.mesh(3, &LIMITS).unwrap()
    }

    fn open() -> PolyMesh {
        let top = Selection::of_faces([facing(&cube(), [0.0, 0.0, 1.0])]);
        run(&Delete {}, &cube(), &top).mesh
    }

    fn vertices(mesh: &PolyMesh, list: &[u32]) -> Selection {
        Selection::of_vertices(list.iter().map(|v| mesh.vertices()[*v as usize].0))
    }

    /// The edges of `mesh` whose two ends satisfy `on`.
    fn edges_where(mesh: &PolyMesh, on: impl Fn(&Point3) -> bool) -> Selection {
        let found = mesh.edges().all.into_iter();
        let found = found.filter(|e| e.iter().all(|v| on(&mesh.vertices()[*v as usize].1)));
        Selection::of_edges(found.map(|e| e.map(|v| mesh.vertices()[v as usize].0)))
    }

    #[test]
    fn dissolving_joins_faces_without_a_hole() {
        let cube = cube();
        // One edge: its two faces become one, the corners stay.
        let one = run(&Dissolve {}, &cube, &Selection::of_edges([edges(&cube)[0]]));
        assert_eq!(counts(&one.mesh), (8, 5, 0));
        assert_eq!(one.picked.faces.len(), 1);
        // The edges a subdivision added: the cube again.
        let fine = run(&Subdivide::default(), &cube, &Selection::default()).mesh;
        let inner = fine.edges().all.into_iter().filter(|e| {
            let p = e.map(|v| fine.vertices()[v as usize].1);
            let mid = middle(&p);
            [mid.x, mid.y, mid.z].iter().any(|c| c.abs() < 1e-9)
        });
        let inner = Selection::of_edges(inner.map(|e| e.map(|v| fine.vertices()[v as usize].0)));
        let back = run(&Dissolve {}, &fine, &inner).mesh;
        assert_near(volume(&back), 8.0);
        assert_eq!(back.faces().len(), 6);
        // Two faces, and the pole of a sphere.
        let two = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]].map(|d| facing(&cube, d));
        let joined = run(&Dissolve {}, &cube, &Selection::of_faces(two)).mesh;
        assert_eq!(counts(&joined), (8, 5, 0));
        let ball = sphere();
        let flat = run(&Dissolve {}, &ball, &vertices(&ball, &[0])).mesh;
        assert_eq!(flat.faces().len(), ball.faces().len() - 7);
        assert_eq!(flat.edges().border, 0);
        // A corner of an open box: its faces join and the corner goes.
        let cut = run(&Dissolve {}, &open(), &vertices(&open(), &[4])).mesh;
        assert_eq!(cut.vertices().len(), 7);
        // Opposite faces share nothing.
        let apart = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]].map(|d| facing(&cube, d));
        let code = refused(&Dissolve {}, &cube, &Selection::of_faces(apart));
        assert_eq!(code, "mb.model.dissolve_unavailable");
        // Every side of the box but none of top and bottom leaves a ring with a hole.
        let ring = cube.faces()[2..].iter().map(|(id, _)| *id);
        let code = refused(&Dissolve {}, &cube, &Selection::of_faces(ring));
        assert_eq!(code, "mb.model.dissolve_unavailable");
    }

    #[test]
    fn collapsing_and_welding_pull_vertices_together() {
        let cube = cube();
        let top = edges_where(&cube, |p| p.z > 0.0);
        let pyramid = run(&Collapse {}, &cube, &top);
        assert_eq!(counts(&pyramid.mesh), (5, 5, 0));
        assert_eq!(pyramid.picked.vertices.len(), 1);
        assert_near(volume(&pyramid.mesh), 4.0 * 2.0 / 3.0);
        // Two edges apart from each other stay two.
        let two = edges_where(&cube, |p| p.x > 0.0 && p.y > 0.0);
        let other = edges_where(&cube, |p| p.x < 0.0 && p.y < 0.0);
        let both = Selection::of_edges(two.edges.into_iter().chain(other.edges));
        let wedge = run(&Collapse {}, &cube, &both);
        assert_eq!(wedge.picked.vertices.len(), 2);

        let loose = run(
            &Separate {},
            &cube,
            &Selection::of_faces([cube.faces()[1].0]),
        )
        .mesh;
        assert_eq!(counts(&loose), (12, 6, 8));
        let welded = run(&MergeNear::default(), &loose, &Selection::default()).mesh;
        assert_eq!(counts(&welded), (8, 6, 0));
        assert_near(volume(&welded), 8.0);
        let code = refused(&MergeNear::default(), &cube, &Selection::default());
        assert_eq!(code, "mb.model.nothing_to_change");
        let code = refused(
            &Separate {},
            &cube,
            &Selection::of_faces(cube.faces().iter().map(|f| f.0)),
        );
        assert_eq!(code, "mb.model.nothing_to_change");
    }

    #[test]
    fn connecting_splitting_and_poking_add_edges() {
        let cube = cube();
        let ring = cube.faces()[1].1.clone();
        let diagonal = run(&Connect {}, &cube, &vertices(&cube, &[ring[0], ring[2]]));
        assert_eq!(counts(&diagonal.mesh), (8, 7, 0));
        assert_eq!(diagonal.picked.edges.len(), 1);
        assert_near(volume(&diagonal.mesh), 8.0);
        let next = vertices(&cube, &[ring[0], ring[1]]);
        assert_eq!(
            refused(&Connect {}, &cube, &next),
            "mb.model.connect_unavailable"
        );

        // A hollow face, a U: over the gap and along a side there is no way, elsewhere there is.
        let points = [
            [0, 0],
            [3, 0],
            [3, 3],
            [2, 3],
            [2, 1],
            [1, 1],
            [1, 3],
            [0, 3],
        ];
        let points = points.map(|[x, y]| [f64::from(x), f64::from(y), 0.0]);
        let u = polygons(&points, &[(0..8).collect()]);
        for ends in [[2, 7], [3, 6], [7, 2]] {
            let code = refused(&Connect {}, &u, &vertices(&u, &ends));
            assert_eq!(code, "mb.model.connect_unavailable");
        }
        for ends in [&[0, 5][..], &[1, 4, 5, 0]] {
            let out = run(&Connect {}, &u, &vertices(&u, ends)).mesh;
            assert_near(area(&out), 7.0);
            assert_eq!(out.faces().len(), 1 + ends.len() / 2);
        }
        // No point of it sees every side, so it is cut before it is poked.
        assert_near(
            area(&run(&Poke::default(), &u, &Selection::default()).mesh),
            7.0,
        );

        let split = run(
            &SplitEdges { count: 2 },
            &cube,
            &Selection::of_edges([edges(&cube)[0]]),
        );
        assert_eq!(counts(&split.mesh), (10, 6, 0));
        assert_eq!(split.picked.vertices.len(), 2);
        assert_near(volume(&split.mesh), 8.0);
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let tip = run(
            &Poke {
                height: Length(0.3),
            },
            &cube,
            &top,
        );
        assert_eq!(counts(&tip.mesh), (9, 9, 0));
        assert_near(volume(&tip.mesh), 8.0 + 4.0 * 0.3 / 3.0);
        let fan = run(&Poke::default(), &sphere(), &Selection::default()).mesh;
        assert_eq!(fan.edges().border, 0);
    }

    #[test]
    fn triangles_and_back_again() {
        for mesh in [cube(), sphere(), open()] {
            let all = Selection::default();
            let thin = run(&Triangulate {}, &mesh, &all).mesh;
            assert!(thin.faces().iter().all(|(_, c)| c.len() == 3));
            let quads = run(&Quadrangulate::default(), &thin, &all).mesh;
            // The triangles at the poles of the sphere may pair up as well.
            assert!(quads.faces().len() <= mesh.faces().len());
            assert_eq!(quads.edges().border, mesh.edges().border);
        }
        let thin = run(&Triangulate {}, &cube(), &Selection::default()).mesh;
        assert_eq!(counts(&thin), (8, 12, 0));
        let square = run(&Quadrangulate::default(), &thin, &Selection::default()).mesh;
        assert_eq!(counts(&square), (8, 6, 0));
        assert_eq!(
            refused(&Triangulate {}, &thin, &Selection::default()),
            "mb.model.nothing_to_change"
        );
    }

    #[test]
    fn ripping_opens_and_spinning_turns() {
        let cube = cube();
        let top = edges_where(&cube, |p| p.z > 0.0);
        let lid = run(&Rip {}, &cube, &top);
        assert_eq!(counts(&lid.mesh), (12, 6, 8));
        assert_eq!(lid.picked.edges.len(), 4);
        // One edge of a closed box opens as a slit: a hole of four sides with a doubled middle.
        let one = Selection::of_edges([edges(&cube)[0]]);
        let slit = run(&Rip {}, &cube, &one);
        assert_eq!(counts(&slit.mesh), (10, 6, 4));
        assert_eq!(slit.picked.edges.len(), 2);
        let rim = edges_where(&open(), |p| p.z > 0.0);
        assert_eq!(refused(&Rip {}, &open(), &rim), "mb.model.rip_unavailable");
        // On the border of an open one its end opens.
        let side = edges_where(&open(), |p| p.x > 0.0 && p.y > 0.0);
        let slit = run(&Rip {}, &open(), &side).mesh;
        assert_eq!(slit.vertices().len(), 9);

        for edge in edges(&cube) {
            let turned = run(&SpinEdge {}, &cube, &Selection::of_edges([edge]));
            assert_eq!(counts(&turned.mesh), (8, 6, 0));
            assert!(!turned.picked.edges.contains(&edge));
            assert!(turned.mesh.faces().iter().all(|(_, c)| c.len() == 4));
        }
        // Two triangles with three corners on a line: turned, one has no area.
        let row = polygons(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [2.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            &[vec![0, 1, 3], vec![1, 2, 3]],
        );
        let id = |v: usize| row.vertices()[v].0;
        let code = refused(&SpinEdge {}, &row, &Selection::of_edges([[id(1), id(3)]]));
        assert_eq!(code, "mb.model.spin_unavailable");
        let border = edges_where(&open(), |p| p.z > 0.0);
        let code = refused(&SpinEdge {}, &open(), &border);
        assert_eq!(code, "mb.model.spin_unavailable");
    }
}
