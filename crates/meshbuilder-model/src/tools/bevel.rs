//! Cutting off and rounding edges and corners.
//!
//! Around a vertex the faces make a fan. A picked edge is replaced by a strip, so in the fan it
//! becomes an arc from the face on one side to the face on the other; an edge that is not
//! picked keeps one point, its slot, that slid along it away from the vertex. Between two
//! neighboring picked edges the shared face gets a corner where the two moved sides meet. Arcs,
//! slots and corners surround what a cap has to close.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::outline::{Fan, check_room, direction, fans};
use super::{check_length, degenerate};
use crate::edit::{Edit, Links, face_normals, key, middle};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// The most segments across a beveled edge.
const MAX_SEGMENTS: u32 = 32;
/// How much of the widest bevel that fits the clamp allows, so that no edge shrinks to a point.
const FULL: f64 = 0.999;

/// Replaces the picked edges by strips of faces that cut the edge off or round it, and closes
/// the corners where they meet. An edge on a border has no second face and stays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BevelEdges {
    /// How far the sides of the faces move away from the edge.
    pub width: Length,
    /// How many faces lie side by side in the strip.
    #[schemars(range(min = 1, max = 32))]
    pub segments: u32,
    /// The shape across the strip with two or more segments: 0 is flat, 0.5 round and 1 keeps
    /// the sharp corner.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub profile: f64,
    /// Limits the width so that faces do not overlap.
    pub clamp: bool,
}

impl Default for BevelEdges {
    fn default() -> Self {
        Self {
            width: Length(0.1),
            segments: 1,
            profile: 0.5,
            clamp: true,
        }
    }
}

impl Operation for BevelEdges {
    const NAME: &'static str = "bevel";
    const TAKES: Takes = Takes::Edges;
    const DRAG: Option<Drag> = Some(Drag::Width("width"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        if !self.profile.is_finite() {
            return Err(Error::new(codes::FACTOR_INVALID));
        }
        let links = Links::of(mesh);
        let mut edges = picked.edge_indices(mesh);
        edges.retain(|edge| links.at_edge(*edge).len() > 1);
        if edges.is_empty() {
            return Err(Error::new(codes::BEVEL_BORDER));
        }
        let vertices = edges.iter().flatten().copied().collect();
        Plan::of(mesh, links, edges, &vertices)?.build(self, operation, limits)
    }
}

/// Cuts the picked vertices off and closes each cut with a face. Edges that leave the vertex
/// are cut at the same distance from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BevelVertices {
    /// How far from the vertex its edges are cut.
    pub width: Length,
    /// Limits the width so that faces do not overlap.
    pub clamp: bool,
}

impl Default for BevelVertices {
    fn default() -> Self {
        Self {
            width: Length(0.1),
            clamp: true,
        }
    }
}

impl Operation for BevelVertices {
    const NAME: &'static str = "bevel_vertices";
    const TAKES: Takes = Takes::Vertices;
    const DRAG: Option<Drag> = Some(Drag::Width("width"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let vertices = picked.vertex_indices(mesh);
        let settings = BevelEdges {
            width: self.width,
            clamp: self.clamp,
            ..BevelEdges::default()
        };
        Plan::of(mesh, Links::of(mesh), BTreeSet::new(), &vertices)?
            .build(&settings, operation, limits)
    }
}

/// Where everything goes for a width of 1; every way is proportional to the width.
struct Plan<'a> {
    mesh: &'a PolyMesh,
    links: Links,
    /// The edges that become strips.
    picked: BTreeSet<[u32; 2]>,
    /// The fans that change, with their vertex.
    fans: Vec<(u32, Fan)>,
    /// Per vertex and other end of an edge: how far the slot slides along the edge.
    slots: BTreeMap<[u32; 2], f64>,
    /// Per vertex and face between two picked edges: the way of its corner.
    corners: BTreeMap<(u32, usize), Vector3>,
}

impl<'a> Plan<'a> {
    /// The plan for the edges `picked`, or for cutting off `vertices` when there are none.
    fn of(
        mesh: &'a PolyMesh,
        links: Links,
        picked: BTreeSet<[u32; 2]>,
        vertices: &BTreeSet<u32>,
    ) -> Result<Self> {
        let normals = face_normals(mesh);
        let mut plan = Self {
            mesh,
            links,
            picked,
            fans: Vec::new(),
            slots: BTreeMap::new(),
            corners: BTreeMap::new(),
        };
        for v in vertices {
            for fan in fans(mesh, &plan.links, *v)? {
                let count = fan.ends.iter().filter(|e| plan.is_picked([*v, **e]));
                let count = count.count();
                if count == 0 && !plan.picked.is_empty() {
                    continue;
                }
                // Where the edge just runs on in one other edge, the strip ends in the vertex.
                if !(count == 1 && fan.closed && fan.ends.len() == 2) {
                    plan.place(*v, &fan, &normals)?;
                }
                plan.fans.push((*v, fan));
            }
        }
        Ok(plan)
    }

    fn is_picked(&self, edge: [u32; 2]) -> bool {
        self.picked.contains(&key(edge))
    }

    fn point(&self, v: u32) -> Point3 {
        let vertex = self.mesh.vertices().get(v as usize);
        vertex.map_or(Point3::origin(), |(_, p)| *p)
    }

    fn degenerate(&self, face: usize) -> Error {
        let face = self.mesh.faces().get(face);
        degenerate(face.map_or(ComponentId(0), |(id, _)| *id))
    }

    /// Finds the slots and corners of the fan at `v`.
    fn place(&mut self, v: u32, fan: &Fan, normals: &[Vector3]) -> Result<()> {
        let ways = fan
            .ends
            .iter()
            .map(|end| direction(self.point(v), self.point(*end)))
            .collect::<Option<Vec<_>>>();
        let first = fan.faces.first().copied().unwrap_or_default();
        let ways = ways.ok_or_else(|| self.degenerate(first))?;
        for (i, (end, way)) in fan.ends.iter().zip(&ways).enumerate() {
            let next = after(fan, i);
            let beside = |j: Option<usize>| {
                let j = j.filter(|j| fan.ends.get(*j).is_some_and(|e| self.is_picked([v, *e])))?;
                ways.get(j)
            };
            if !self.is_picked([v, *end]) {
                // The side of the strip runs beside the picked edge at the distance 1 and
                // meets this edge here.
                // shortcut: at edges less than 6 degrees apart the slot stops at 10, so the
                // strip is narrower there; follow the side past the edge when that matters.
                let reach = [before(fan, i), next].map(|j| {
                    let other = beside(j)?;
                    Some(1.0 / way.cross(other).norm().max(0.1))
                });
                let slide = match reach {
                    [Some(a), Some(b)] => f64::midpoint(a, b),
                    [Some(a), None] | [None, Some(a)] => a,
                    [None, None] => 1.0,
                };
                self.slots.insert([v, *end], slide);
            } else if let (Some(other), Some(face)) = (beside(next), fan.faces.get(i)) {
                let normal = normals.get(*face).copied().unwrap_or_default();
                if normal == Vector3::zeros() {
                    return Err(self.degenerate(*face));
                }
                // The inward directions of the two sides; their sum meets both moved sides.
                let (m, n) = (normal.cross(way), other.cross(&normal));
                let way = (m + n) / (1.0 + m.dot(&n)).max(1.0e-3);
                self.corners.insert((v, *face), way);
            }
        }
        Ok(())
    }

    /// The greatest width at which no edge of a changed face turns around.
    fn widest(&self) -> f64 {
        // How far the corner `at` of `face` comes toward `to`, with `other` its other neighbor.
        let shift = |face: usize, other: u32, at: u32, to: u32| {
            if !self.is_picked([at, to]) {
                return self.slots.get(&[at, to]).copied().unwrap_or(0.0);
            }
            let way = |end| direction(self.point(at), self.point(end)).unwrap_or_default();
            let moved = self.corners.get(&(at, face)).copied();
            let slid = || Some(way(other) * *self.slots.get(&[at, other])?);
            moved.or_else(slid).unwrap_or_default().dot(&way(to))
        };
        let faces: BTreeSet<usize> = self
            .fans
            .iter()
            .flat_map(|(_, f)| &f.faces)
            .copied()
            .collect();
        let mut widest = f64::INFINITY;
        for (face, corners) in faces
            .iter()
            .filter_map(|f| Some((*f, &self.mesh.faces().get(*f)?.1)))
        {
            let n = corners.len();
            for (i, [a, b]) in sides(corners).enumerate() {
                let at = |i: usize| corners.get(i % n).copied().unwrap_or_default();
                let shift = shift(face, at(i + n - 1), a, b) + shift(face, at(i + 2), b, a);
                if shift > 1.0e-9 {
                    widest = widest.min((self.point(b) - self.point(a)).norm() / shift);
                }
            }
        }
        widest
    }

    fn build(self, settings: &BevelEdges, operation: u128, limits: &Limits) -> Result<Changed> {
        let segments = settings.segments.clamp(1, MAX_SEGMENTS);
        let mut width = settings.width.0;
        if settings.clamp && width.is_finite() {
            width = width.min(self.widest() * FULL);
        }
        check_length(width)?;
        if width < 0.0 {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let room = self.fans.iter().map(|(_, fan)| {
            let half = u64::from(segments / 2 + 1);
            fan.ends.len() as u64 * (u64::from(segments) + half * half)
        });
        check_room(room.sum(), limits)?;
        let mut build = Build {
            edit: Edit::new(self.mesh, operation),
            plan: &self,
            segments: segments as usize,
            profile: settings.profile.clamp(0.0, 1.0),
            slots: BTreeMap::new(),
            corners: BTreeMap::new(),
            arcs: BTreeMap::new(),
            along: BTreeMap::new(),
            made: Vec::new(),
        };
        build.points(width)?;
        for (v, fan) in &self.fans {
            build.vertex(*v, fan)?;
        }
        build.strips()?;
        build.faces();
        let made = Selection::of_faces(build.made);
        Ok(Changed::new(build.edit.finish(limits)?, made))
    }
}

/// The place after `i` in the fan.
fn after(fan: &Fan, i: usize) -> Option<usize> {
    if i + 1 < fan.ends.len() {
        Some(i + 1)
    } else {
        fan.closed.then_some(0)
    }
}

/// The place before `i` in the fan.
fn before(fan: &Fan, i: usize) -> Option<usize> {
    i.checked_sub(1)
        .or_else(|| fan.closed.then(|| fan.ends.len().saturating_sub(1)))
}

/// The curve across the end of a strip, or a side of a cap that runs straight over a face.
struct Side {
    /// The two ends and where the edge was between them.
    from: Point3,
    corner: Point3,
    to: Point3,
    /// The direction in which the surface leaves the strip.
    onward: Vector3,
    /// The vertices from one end to the other.
    points: Vec<u32>,
}

/// The place between the flat, the round and the square shape.
fn shaped(profile: f64, [flat, round, square]: [Point3; 3]) -> Point3 {
    if profile <= 0.5 {
        flat.lerp(&round, 2.0 * profile)
    } else {
        round.lerp(&square, 2.0 * profile - 1.0)
    }
}

impl Side {
    /// The point of the round shape at the part `t`: a circle that touches both faces at the
    /// ends, stretched when the ends are not equally far from the corner.
    fn round(&self, t: f64) -> Point3 {
        let (x, y) = (self.from - self.corner, self.to - self.corner);
        let lengths = x.norm() * y.norm();
        if lengths <= f64::MIN_POSITIVE {
            return self.from.lerp(&self.to, t);
        }
        let cos = (x.dot(&y) / lengths).clamp(-1.0, 1.0);
        // The angle of the arc; the limit keeps the numbers finite where the faces fold back.
        let angle = (std::f64::consts::PI - cos.acos()).min(3.1);
        let (f, g) = if angle < 1.0e-3 {
            ((1.0 - t).powi(2), t.powi(2))
        } else {
            let lift = 1.0 - (angle * (t - 0.5)).cos() / (angle / 2.0).cos();
            let lift = lift / (1.0 - angle.cos());
            let part = |t: f64| (angle * t).sin() / angle.sin();
            (lift + part(1.0 - t), lift + part(t))
        };
        self.corner + x * f + y * g
    }

    fn square(&self, t: f64) -> Point3 {
        if t < 0.5 {
            self.from.lerp(&self.corner, 2.0 * t)
        } else {
            self.corner.lerp(&self.to, 2.0 * t - 1.0)
        }
    }

    fn at(&self, t: f64, profile: f64) -> Point3 {
        let flat = self.from.lerp(&self.to, t);
        shaped(profile, [flat, self.round(t), self.square(t)])
    }
}

struct Build<'a> {
    edit: Edit<'a>,
    plan: &'a Plan<'a>,
    segments: usize,
    profile: f64,
    slots: BTreeMap<[u32; 2], u32>,
    corners: BTreeMap<(u32, usize), u32>,
    /// Per vertex and other end of a picked edge: the arc, counterclockwise around the vertex.
    arcs: BTreeMap<[u32; 2], Vec<u32>>,
    /// Per vertex and face: the points between its two slots, in the direction of the face.
    along: BTreeMap<(u32, usize), Vec<u32>>,
    made: Vec<ComponentId>,
}

fn part_of(step: usize, steps: usize) -> f64 {
    #[allow(clippy::cast_precision_loss, reason = "at most the most segments")]
    let part = step as f64 / steps as f64;
    part
}

impl Build<'_> {
    /// Makes the slots and corners.
    fn points(&mut self, width: f64) -> Result<()> {
        let plan = self.plan;
        for ([v, end], slide) in &plan.slots {
            let p = plan.point(*v);
            let way = direction(p, plan.point(*end)).unwrap_or_default();
            let from = [self.edit.vertex_id(*v), self.edit.vertex_id(*end)];
            let made = self
                .edit
                .vertex(Inputs::Ordered(&from), 0, p + way * (slide * width))?;
            self.slots.insert([*v, *end], made);
        }
        for ((v, face), way) in &plan.corners {
            let id = plan.mesh.faces().get(*face).map(|(id, _)| *id);
            let from = [self.edit.vertex_id(*v), id.unwrap_or(ComponentId(0))];
            let at = plan.point(*v) + way * width;
            let made = self.edit.vertex(Inputs::Ordered(&from), 0, at)?;
            self.corners.insert((*v, *face), made);
        }
        Ok(())
    }

    fn cap(&mut self, v: u32, face: usize, ordinal: u32, ring: Vec<u32>) -> Result<()> {
        let from = [self.edit.vertex_id(v)];
        let id = self
            .edit
            .face(Some(face), Inputs::Ordered(&from), ordinal, ring)?;
        self.made.push(id);
        Ok(())
    }

    /// The arcs of the fan at `v` and the cap between them.
    fn vertex(&mut self, v: u32, fan: &Fan) -> Result<()> {
        let plan = self.plan;
        let count = fan.ends.len();
        let is_picked = |i: usize| fan.ends.get(i).is_some_and(|e| plan.is_picked([v, *e]));
        let picks: Vec<usize> = (0..count).filter(|i| is_picked(*i)).collect();
        // The point of the face `face`, which lies between a picked edge and the edge `other`.
        let point = |build: &Self, other: Option<usize>, face: Option<usize>| {
            let other = other.and_then(|i| fan.ends.get(i)).copied().unwrap_or(v);
            let face = face.and_then(|i| fan.faces.get(i)).copied();
            let corner = face.and_then(|f| build.corners.get(&(v, f)));
            let made = corner.or_else(|| build.slots.get(&[v, other]));
            made.copied().unwrap_or(v)
        };
        let ends = |build: &Self, i: usize| {
            let previous = before(fan, i);
            [
                point(build, previous, previous),
                point(build, after(fan, i), Some(i)),
            ]
        };
        // Two strips that only pass through the vertex share their arc.
        let shared = match *picks {
            [i, j] => {
                let ([a, b], [c, d]) = (ends(self, i), ends(self, j));
                a == d && b == c
            }
            _ => false,
        };
        let flat = shared || count == 3 && picks.len() == 1;
        let mut arcs: BTreeMap<usize, Side> = BTreeMap::new();
        for i in &picks {
            let Some(end) = fan.ends.get(*i).copied() else {
                continue;
            };
            if let (true, Some(first)) = (shared, arcs.values().next()) {
                let points = first.points.iter().rev().copied().collect();
                self.arcs.insert([v, end], points);
                break;
            }
            let [from, to] = ends(self, *i);
            let (p, way) = (plan.point(v), plan.point(end) - plan.point(v));
            let way = way.try_normalize(0.0).unwrap_or_default();
            let [a, b] = [from, to].map(|v| self.edit.position(v));
            let slide = if flat {
                0.0
            } else {
                f64::midpoint((a - p).dot(&way), (b - p).dot(&way))
            };
            let mut side = Side {
                from: a,
                corner: p + way * slide,
                to: b,
                onward: -way,
                points: Vec::new(),
            };
            let from_ids = [self.edit.vertex_id(v), self.edit.vertex_id(end)];
            side.points = self.side_points(&side, [from, to], &from_ids)?;
            self.arcs.insert([v, end], side.points.clone());
            arcs.insert(*i, side);
        }
        self.close(v, fan, &picks, arcs, shared)
    }

    /// The vertices of `side` between its ends `from` and `to`.
    fn side_points(
        &mut self,
        side: &Side,
        [from, to]: [u32; 2],
        ids: &[ComponentId],
    ) -> Result<Vec<u32>> {
        if from == to {
            return Ok(vec![from; self.segments + 1]);
        }
        let mut out = vec![from];
        for (step, ordinal) in (1..self.segments).zip(1..) {
            let at = side.at(part_of(step, self.segments), self.profile);
            out.push(self.edit.vertex(Inputs::Ordered(ids), ordinal, at)?);
        }
        out.push(to);
        Ok(out)
    }

    /// Closes what the arcs and slots around `v` leave open.
    fn close(
        &mut self,
        v: u32,
        fan: &Fan,
        picks: &[usize],
        mut arcs: BTreeMap<usize, Side>,
        shared: bool,
    ) -> Result<()> {
        let count = fan.ends.len();
        let slot = |build: &Self, i: usize| {
            let end = fan.ends.get(i % count).copied().unwrap_or(v);
            build.slots.get(&[v, end]).copied()
        };
        let face = fan.faces.first().copied().unwrap_or_default();
        match (fan.closed, picks) {
            // The strip ends in the vertex, or passes through it.
            (true, [_]) if count == 2 => Ok(()),
            (true, [_, _]) if shared => Ok(()),
            // The face at the end of the edge takes the arc as its side.
            (true, [i]) if count == 3 => {
                let inner = arcs
                    .get(i)
                    .map(|arc| arc.points.clone())
                    .unwrap_or_default();
                if let Some(end) = fan.faces.get((i + 1) % count) {
                    self.along.insert((v, *end), inner);
                }
                Ok(())
            }
            // The strip runs out over the border.
            (false, [_]) if count == 3 => Ok(()),
            (true, [i, j]) => {
                let points = |i: &usize| arcs.get(i).map_or(&[][..], |arc| arc.points.as_slice());
                let chain = |from: usize, to: usize| -> Vec<u32> {
                    let to = if to < from { to + count } else { to };
                    (from + 1..to).filter_map(|i| slot(self, i)).collect()
                };
                let (one, two) = (points(i), points(j));
                let (near, far) = (chain(*i, *j), chain(*j, *i));
                let mut rings = Vec::with_capacity(self.segments);
                for (a, b) in one.windows(2).rev().zip(two.windows(2)) {
                    rings.push([a, b].concat());
                }
                // The slots between the two edges belong to the first and the last ring, less
                // those at which the arcs end.
                if let Some(ring) = rings.first_mut() {
                    ring.splice(2..2, near);
                }
                if let Some(ring) = rings.last_mut() {
                    ring.extend(far);
                }
                for (ordinal, ring) in (0..).zip(rings) {
                    self.cap(v, face, ordinal, ring)?;
                }
                Ok(())
            }
            (true, [_, _, _, ..]) => {
                let mut around = Vec::with_capacity(count);
                for i in 0..count {
                    if let Some(arc) = arcs.remove(&i) {
                        around.push(arc);
                    } else if let (Some(a), Some(b)) = (slot(self, i), slot(self, i + 1)) {
                        around.push(self.straight(v, [a, b], fan.faces.get(i).copied())?);
                    }
                }
                self.patch(v, face, &around)
            }
            _ => {
                let ring: Vec<u32> = (0..count)
                    .flat_map(|i| match arcs.get(&i) {
                        Some(arc) => arc.points.clone(),
                        None => slot(self, i).into_iter().collect(),
                    })
                    .collect();
                self.cap(v, face, 0, ring)
            }
        }
    }

    /// The side of a cap between the slots `ends`, which cuts the corner of `face` off.
    fn straight(&mut self, v: u32, ends: [u32; 2], face: Option<usize>) -> Result<Side> {
        let [from, to] = ends.map(|v| self.edit.position(v));
        let corner = middle(&[from, to]);
        let mut side = Side {
            from,
            corner,
            to,
            onward: direction(corner, self.plan.point(v)).unwrap_or_default(),
            points: Vec::new(),
        };
        let ids = [v, ends[0], ends[1]].map(|v| self.edit.vertex_id(v));
        side.points = self.side_points(&side, ends, &ids)?;
        if let Some(face) = face {
            let back = side.points.iter().rev().copied().collect();
            self.along.insert((v, face), back);
        }
        Ok(side)
    }

    /// Fills the area between three or more `around` with quadrilaterals. Every corner between
    /// two sides gets a square grid that reaches to the middle of both; with an odd number of
    /// segments, strips between the grids and a face in the middle remain.
    fn patch(&mut self, v: u32, face: usize, around: &[Side]) -> Result<()> {
        let (n, count, half) = (self.segments, around.len(), self.segments / 2);
        let even = n % 2 == 0;
        let previous = |j: usize| (j + count - 1) % count;
        // The place of a grid point: `r` steps along the side `j`, `s` along the one before.
        // Points on the line between two grids belong to one of them.
        let place = |j: usize, r: usize, s: usize| match (even && r == half, even && s == half) {
            (true, true) => (0, r, s),
            (false, true) => (previous(j), s, r),
            _ => (j, r, s),
        };
        let surface = Surface::of(self.plan.point(v), around, self.profile);
        let mut inner: HashMap<(usize, usize, usize), u32> = HashMap::new();
        let from = [self.edit.vertex_id(v)];
        let mut ordinal = 0;
        for j in 0..count {
            for (r, s) in (1..=half).flat_map(|r| (1..=half).map(move |s| (r, s))) {
                if place(j, r, s) == (j, r, s) {
                    let at = surface.at(j, 2.0 * part_of(r, n), 2.0 * part_of(s, n));
                    let made = self.edit.vertex(Inputs::Ordered(&from), ordinal, at)?;
                    inner.insert((j, r, s), made);
                    ordinal += 1;
                }
            }
        }
        let at = |j: usize, r: usize, s: usize| {
            let j = j % count;
            let found = if s == 0 {
                around.get(j).and_then(|side| side.points.get(r))
            } else if r == 0 {
                let side = around.get(previous(j));
                side.and_then(|side| side.points.get(n - s))
            } else {
                inner.get(&place(j, r, s))
            };
            found.copied().unwrap_or(v)
        };
        let mut rings = Vec::new();
        for j in 0..count {
            for (r, s) in (0..half).flat_map(|r| (0..half).map(move |s| (r, s))) {
                rings.push(vec![
                    at(j, r, s),
                    at(j, r + 1, s),
                    at(j, r + 1, s + 1),
                    at(j, r, s + 1),
                ]);
            }
            if !even {
                rings.extend((0..half).map(|s| {
                    vec![
                        at(j, half, s),
                        at(j + 1, s, half),
                        at(j + 1, s + 1, half),
                        at(j, half, s + 1),
                    ]
                }));
            }
        }
        if !even {
            rings.push((0..count).map(|j| at(j, half, half)).collect());
        }
        for (ordinal, ring) in (0..).zip(rings) {
            self.cap(v, face, ordinal, ring)?;
        }
        Ok(())
    }

    /// The strips in the place of the picked edges.
    fn strips(&mut self) -> Result<()> {
        let plan = self.plan;
        for [v, w] in &plan.picked {
            let (Some(near), Some(far)) = (self.arcs.get(&[*v, *w]), self.arcs.get(&[*w, *v]))
            else {
                continue;
            };
            let faces = plan.links.at_edge([*v, *w]);
            let left = faces.iter().copied().find(|f| {
                let face = plan.mesh.faces().get(*f);
                face.is_some_and(|(_, c)| sides(c).any(|side| side == [*v, *w]))
            });
            let right = faces.iter().copied().find(|f| Some(*f) != left);
            let from = [self.edit.vertex_id(*v), self.edit.vertex_id(*w)];
            let pairs: Vec<[u32; 2]> = far
                .iter()
                .zip(near.iter().rev())
                .map(|(a, b)| [*a, *b])
                .collect();
            for (step, pair) in pairs.windows(2).enumerate() {
                let &[[a, b], [d, c]] = pair else {
                    continue;
                };
                let parent = if 2 * step < self.segments {
                    left
                } else {
                    right
                };
                let ordinal = u32::try_from(step).unwrap_or_default();
                let ring = vec![a, b, c, d];
                let made = self
                    .edit
                    .face(parent, Inputs::Ordered(&from), ordinal, ring)?;
                self.made.push(made);
            }
            for side in [pairs.first(), pairs.last()].into_iter().flatten() {
                self.edit.mark([*v, *w], *side);
            }
        }
        Ok(())
    }

    /// The changed faces around the cuts.
    fn faces(&mut self) {
        let plan = self.plan;
        let faces: BTreeSet<usize> = plan
            .fans
            .iter()
            .flat_map(|(_, f)| &f.faces)
            .copied()
            .collect();
        for face in faces {
            let Some((_, corners)) = plan.mesh.faces().get(face) else {
                continue;
            };
            let previous = corners.iter().cycle().skip(corners.len().saturating_sub(1));
            let mut ring = Vec::with_capacity(corners.len());
            for ([v, next], previous) in sides(corners).zip(previous) {
                let before = ring.len();
                if let Some(corner) = self.corners.get(&(v, face)) {
                    ring.push(*corner);
                } else {
                    ring.extend(self.slots.get(&[v, *previous]));
                    ring.extend(self.along.get(&(v, face)).into_iter().flatten());
                    ring.extend(self.slots.get(&[v, next]));
                }
                if ring.len() == before {
                    ring.push(v);
                }
            }
            self.edit.set_corners(face, ring);
        }
        for ([v, end], slot) in &self.slots {
            let other = self.slots.get(&[*end, *v]).copied().unwrap_or(*end);
            self.edit.mark([*v, *end], [*slot, other]);
        }
    }
}

/// The surface over the area between the sides of a cap.
struct Surface<'a> {
    around: &'a [Side],
    profile: f64,
    vertex: Point3,
    /// The middle of the flat shape.
    flat: Point3,
    /// The middle of the round shape.
    round: Point3,
    /// The center and the radius of the sphere all sides lie on, if there is one.
    sphere: Option<(Point3, f64)>,
}

impl<'a> Surface<'a> {
    fn of(vertex: Point3, around: &'a [Side], profile: f64) -> Self {
        let ends: Vec<Point3> = around.iter().map(|side| side.from).collect();
        let peaks: Vec<Point3> = around.iter().map(Self::peak).collect();
        // The center of the circle of a side whose ends are equally far from the corner.
        let center = |side: &Side| {
            let (x, y) = (side.from - side.corner, side.to - side.corner);
            let opening = 1.0 + x.normalize().dot(&y.normalize());
            (opening > 1.0e-6).then(|| side.corner + (x + y) / opening)
        };
        let sphere = around.first().and_then(center).and_then(|center| {
            let radius = (ends.first()? - center).norm();
            let mut points = ends
                .iter()
                .copied()
                .chain(around.iter().map(|side| side.round(0.5)));
            points
                .all(|p| ((p - center).norm() - radius).abs() < 1.0e-6 * radius)
                .then_some((center, radius))
        });
        Self {
            around,
            profile,
            vertex,
            flat: middle(&ends),
            round: middle(&peaks),
            sphere,
        }
    }

    /// Where the surface leaving the middle of `side` turns toward the middle of the cap. The
    /// length is the one with which the corner of a box meets a sphere.
    fn peak(side: &Side) -> Point3 {
        let reach = (6.0_f64.sqrt() - 2.0) / 2.0 * (side.to - side.from).norm();
        side.round(0.5) + side.onward * reach
    }

    /// The point at the parts `x` along the half of the side `j` and `y` along the half of the
    /// side before.
    fn at(&self, j: usize, x: f64, y: f64) -> Point3 {
        let count = self.around.len();
        let (Some(side), Some(last)) =
            (self.around.get(j), self.around.get((j + count - 1) % count))
        else {
            return self.vertex;
        };
        let square = |[a, b, c, d]: [Point3; 4]| a.lerp(&b, x).lerp(&d.lerp(&c, x), y);
        let halfway = |side: &Side| side.from.lerp(&side.to, 0.5);
        let flat = square([side.from, halfway(side), self.flat, halfway(last)]);
        let sharp = square([side.from, side.corner, self.vertex, last.corner]);
        // The curve from the middle of a side to the middle of the cap.
        let inward = |side: &Side, t: f64| {
            let (start, peak) = (side.round(0.5), Self::peak(side));
            start.lerp(&peak, t).lerp(&peak.lerp(&self.round, t), t)
        };
        // Both pairs of opposite curves blended, less the corners counted twice.
        let across = side.round(x / 2.0).lerp(&inward(last, x), y);
        let along = last.round(1.0 - y / 2.0).lerp(&inward(side, y), x);
        let corners = square([side.from, side.round(0.5), self.round, last.round(0.5)]);
        let mut round = across + (along - corners);
        if let Some((center, radius)) = self.sphere
            && let Some(way) = (round - center).try_normalize(0.0)
        {
            round = center + way * radius;
        }
        shaped(self.profile, [flat, round, sharp])
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{
        area, assert_near, counts, cube, edges, facing, polygons, refused, run, sheet, sphere,
        volume,
    };
    use super::*;

    fn by(width: f64, segments: u32, profile: f64) -> BevelEdges {
        BevelEdges {
            width: Length(width),
            segments,
            profile,
            clamp: true,
        }
    }

    fn every(mesh: &PolyMesh) -> Selection {
        Selection::of_edges(edges(mesh))
    }

    #[test]
    fn one_edge_is_cut_off_and_the_faces_at_its_ends_follow() {
        let cube = cube();
        for edge in edges(&cube) {
            let picked = Selection::of_edges([edge]);
            let out = run(&by(0.5, 1, 0.5), &cube, &picked);
            assert_eq!(counts(&out.mesh), (10, 7, 0));
            assert_eq!(out.picked.faces.len(), 1);
            assert_near(volume(&out.mesh), 8.0 - 0.125 * 2.0);
            // Sharp: as if nothing had been cut off; flat: like one segment.
            for (profile, wanted) in [(1.0, 8.0), (0.0, 7.75)] {
                let out = run(&by(0.5, 4, profile), &cube, &picked).mesh;
                assert_eq!(counts(&out), (16, 10, 0));
                assert_near(volume(&out), wanted);
            }
        }
    }

    #[test]
    fn a_strip_is_as_wide_at_a_pointed_corner() {
        // A wedge whose top has a corner of 10 degrees.
        let (sin, cos) = 10.0_f64.to_radians().sin_cos();
        let flat = [[0.0, 0.0], [4.0, 0.0], [4.0 * cos, 4.0 * sin]];
        let [low, high] = [0.0, 1.0].map(|z| flat.map(|[x, y]| [x, y, z]));
        let faces = [
            vec![2, 1, 0],
            vec![3, 4, 5],
            vec![0, 1, 4, 3],
            vec![1, 2, 5, 4],
            vec![2, 0, 3, 5],
        ];
        let wedge = polygons(&[low, high].concat(), &faces);
        let id = |v: usize| wedge.vertices()[v].0;
        let picked = Selection::of_edges([[id(3), id(4)]]);
        let out = run(&by(0.05, 1, 0.5), &wedge, &picked).mesh;
        assert_eq!(counts(&out), (8, 6, 0));
        let top = facing(&out, [0.0, 0.0, 1.0]);
        let (_, ring) = out.faces().iter().find(|f| f.0 == top).unwrap();
        let near = out.corner_positions(ring).into_iter().map(|p| p.y);
        assert_near(near.fold(f64::INFINITY, f64::min), 0.05);
    }

    #[test]
    fn a_whole_box_gets_round_edges_and_the_corners_of_a_sphere() {
        let cube = cube();
        let (a, w) = (1.0, 0.5);
        let flat = run(&by(w, 1, 0.5), &cube, &every(&cube)).mesh;
        assert_eq!(counts(&flat), (24, 6 + 12 + 8, 0));
        let block = a * a * a + 6.0 * a * a * w;
        assert_near(
            volume(&flat),
            block + 12.0 * a * w * w / 2.0 + 8.0 * w * w * w / 6.0,
        );
        for segments in [2, 3, 4, 7, 32] {
            let out = run(&by(w, segments, 0.5), &cube, &every(&cube)).mesh;
            assert!(volume(&out) > volume(&flat));
            for (_, p) in out.vertices() {
                // Every point is as far from the inner box as the width.
                let near = p.map(|c| c.clamp(-a / 2.0, a / 2.0));
                assert_near((p - near).norm(), w);
            }
            let sharp = run(&by(w, segments, 1.0), &cube, &every(&cube)).mesh;
            if segments % 2 == 0 {
                assert_near(volume(&sharp), 8.0);
            }
        }
        let round = volume(&run(&by(w, 32, 0.5), &cube, &every(&cube)).mesh);
        let pi = std::f64::consts::PI;
        let exact = block + 12.0 * a * pi * w * w / 4.0 + pi * w * w * w * 4.0 / 3.0;
        assert!((round - exact).abs() < 2e-3, "{round} {exact}");
    }

    #[test]
    fn loops_and_corners_of_two_and_three_edges_stay_closed() {
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let out = run(&by(0.5, 1, 0.5), &cube, &top).mesh;
        assert_eq!(counts(&out), (12, 10, 0));
        // The slab of the cut is a frustum with the areas 4 and 1.
        assert_near(volume(&out), 4.0 * 1.5 + 0.5 / 3.0 * (4.0 + 1.0 + 2.0));
        let corner = cube.vertices()[0].0;
        let at = |n: usize| {
            edges(&cube)
                .into_iter()
                .filter(|e| e.contains(&corner))
                .take(n)
        };
        for n in [2, 3] {
            for segments in [1, 2, 3, 6] {
                let out = run(&by(0.4, segments, 0.5), &cube, &Selection::of_edges(at(n))).mesh;
                let volume = volume(&out);
                assert!((7.0..8.0).contains(&volume), "{n} {segments}: {volume}");
            }
        }
    }

    #[test]
    fn a_sphere_keeps_its_shape_for_every_choice_of_edges() {
        let sphere = sphere();
        let whole = volume(&sphere);
        let all = edges(&sphere);
        for segments in [1, 2, 3] {
            for step in [1, 2, 3, 5, 7, 50] {
                let picked = Selection::of_edges(all.iter().copied().step_by(step));
                let out = run(&by(0.05, segments, 0.5), &sphere, &picked).mesh;
                let found = volume(&out);
                assert!(
                    found < whole + 1e-9 && found > 0.97 * whole,
                    "{step} {found}"
                );
            }
        }
        let wide = run(&by(100.0, 2, 0.5), &sphere, &every(&sphere)).mesh;
        assert!(volume(&wide) > 0.8 * whole);
    }

    #[test]
    fn on_a_flat_sheet_nothing_is_lost_and_border_edges_stay() {
        let sheet = sheet(3);
        for step in [1, 2, 3, 4, 5] {
            let picked = Selection::of_edges(edges(&sheet).into_iter().step_by(step));
            for segments in [1, 2, 3] {
                let out = run(&by(0.2, segments, 0.5), &sheet, &picked).mesh;
                assert_near(area(&out), 9.0);
                assert!(out.vertices().iter().all(|(_, p)| p.z.abs() < 1e-12));
            }
        }
        let border = Selection::of_edges([edges(&sheet)[0]]);
        let code = refused(&by(0.2, 1, 0.5), &sheet, &border);
        assert_eq!(code, "mb.model.bevel_border");
        // An edge that ends at an opening: the opening takes the cut.
        let cube = cube();
        let side = Selection::of_faces([cube.faces()[0].0]);
        let open = run(&Delete {}, &cube, &side).mesh;
        let out = run(&by(0.5, 2, 0.5), &open, &every(&open)).mesh;
        assert_eq!(out.edges().non_manifold, 0);
    }

    #[test]
    fn an_edge_between_hollow_and_bulging_ones_closes() {
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let side = crate::tools::subdivide::Subdivide::default();
        let split = run(&side, &cube, &top);
        let quarter = Selection::of_faces([*split.picked.faces.first().unwrap()]);
        let step = crate::tools::extrude::ExtrudeFaces::default();
        let step = run(&step, &split.mesh, &quarter).mesh;
        let whole = volume(&step);
        for segments in [1, 2, 3, 4] {
            let out = run(&by(0.05, segments, 0.5), &step, &every(&step)).mesh;
            let found = volume(&out);
            assert!((found - whole).abs() < 0.05, "{segments}: {found} {whole}");
        }
    }

    #[test]
    fn the_width_is_limited_and_impossible_ones_are_refused() {
        let cube = cube();
        let wide = run(&by(50.0, 1, 0.5), &cube, &every(&cube)).mesh;
        assert_eq!(counts(&wide), (24, 26, 0));
        for width in [0.0, -1.0, f64::NAN] {
            let code = refused(&by(width, 1, 0.5), &cube, &every(&cube));
            assert_eq!(code, "mb.model.distance_invalid");
        }
    }

    #[test]
    fn corners_are_cut_off() {
        let cube = cube();
        let cut = BevelVertices {
            width: Length(0.5),
            clamp: true,
        };
        let one = Selection::of_vertices([cube.vertices()[0].0]);
        let out = run(&cut, &cube, &one);
        assert_eq!(counts(&out.mesh), (10, 7, 0));
        assert_eq!(out.picked.faces.len(), 1);
        let corner = 0.125 / 6.0;
        assert_near(volume(&out.mesh), 8.0 - corner);
        let all = Selection::of_vertices(cube.vertices().iter().map(|(id, _)| *id));
        assert_near(volume(&run(&cut, &cube, &all).mesh), 8.0 - 8.0 * corner);
        let sheet = sheet(2);
        let all = Selection::of_vertices(sheet.vertices().iter().map(|(id, _)| *id));
        // Only the four corners of the sheet are lost.
        assert_near(
            area(&run(&cut, &sheet, &all).mesh),
            4.0 - 4.0 * 0.125 * FULL * FULL,
        );
    }
}
