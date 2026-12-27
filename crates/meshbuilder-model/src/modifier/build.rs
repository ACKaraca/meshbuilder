//! The workbench of the modifiers: a mesh put together from the vertices of another one, new
//! ones and faces with their own texture coordinates, and vertices joined by distance.

use std::collections::{BTreeMap, HashMap, HashSet};

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result};

use crate::attributes::{Attributes, EdgeAttributes, FaceAttributes, edge_key};
use crate::error::codes;
use crate::identity::{ComponentId, IdSpace, Inputs};
use crate::mesh::PolyMesh;

/// The most distances one search for close vertices measures.
const MAX_DISTANCES: u64 = 200_000_000;

/// A face with the texture coordinates of its corners, or none.
#[derive(Debug, Clone)]
struct Face {
    id: ComponentId,
    corners: Vec<u32>,
    /// The attributes; the texture coordinates are in `uv`.
    attributes: FaceAttributes,
    uv: Vec<[f64; 2]>,
}

/// A mesh being built. It starts with the vertices and the edge marks of the source and no face.
#[derive(Debug)]
pub(crate) struct Build<'a> {
    source: &'a PolyMesh,
    operation: u128,
    ids: IdSpace,
    vertices: Vec<(ComponentId, Point3)>,
    faces: Vec<Face>,
    edges: BTreeMap<[ComponentId; 2], EdgeAttributes>,
    /// Vertices that became another one.
    gone: HashSet<u32>,
}

/// The texture coordinates of the corners of a face of a mesh, in their order; none for a face
/// without them.
pub(crate) fn corner_uv(attributes: &FaceAttributes) -> Vec<[f64; 2]> {
    attributes.uv.iter().map(|(_, uv)| *uv).collect()
}

/// The point at the part `t` of the way from `a` to `b`.
pub(crate) fn between(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    let ([ax, ay], [bx, by]) = (a, b);
    [ax + (bx - ax) * t, ay + (by - ay) * t]
}

impl<'a> Build<'a> {
    pub(crate) fn new(source: &'a PolyMesh, operation: u128) -> Self {
        Self {
            source,
            operation,
            ids: IdSpace::new(source.ids()),
            vertices: source.vertices().to_vec(),
            faces: Vec::with_capacity(source.faces().len()),
            edges: source.attributes().edges.clone(),
            gone: HashSet::new(),
        }
    }

    /// Adds every face of the source as it is.
    pub(crate) fn keep_all(&mut self) {
        for (id, corners) in self.source.faces() {
            let attributes = self.source.attributes().face(*id);
            let uv = corner_uv(&attributes);
            self.add(*id, corners.clone(), &attributes, uv);
        }
    }

    pub(crate) fn points(&self) -> impl Iterator<Item = Point3> + '_ {
        self.vertices.iter().map(|(_, p)| *p)
    }

    pub(crate) fn id(&self, v: u32) -> ComponentId {
        self.vertices
            .get(v as usize)
            .map_or(ComponentId(0), |x| x.0)
    }

    pub(crate) fn position(&self, v: u32) -> Point3 {
        self.vertices
            .get(v as usize)
            .map_or(Point3::origin(), |x| x.1)
    }

    pub(crate) fn set_position(&mut self, v: u32, position: Point3) {
        if let Some(vertex) = self.vertices.get_mut(v as usize) {
            vertex.1 = position;
        }
    }

    /// A new identifier for a component made from `from`.
    pub(crate) fn derive(&mut self, from: Inputs<'_>, ordinal: u32) -> Result<ComponentId> {
        self.ids.derive(self.operation, from, ordinal)
    }

    /// Adds a vertex.
    pub(crate) fn vertex(&mut self, from: Inputs<'_>, ordinal: u32, at: Point3) -> Result<u32> {
        let index = u32::try_from(self.vertices.len())
            .map_err(|_| Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "vertices"))?;
        let id = self.derive(from, ordinal)?;
        self.vertices.push((id, at));
        Ok(index)
    }

    /// Adds a face with the material and the shading of `attributes`; `uv` has one place per
    /// corner or none.
    pub(crate) fn add(
        &mut self,
        id: ComponentId,
        corners: Vec<u32>,
        attributes: &FaceAttributes,
        uv: Vec<[f64; 2]>,
    ) {
        self.faces.push(Face {
            id,
            corners,
            attributes: FaceAttributes {
                uv: Vec::new(),
                ..*attributes
            },
            uv,
        });
    }

    /// Gives an edge marks.
    pub(crate) fn mark(&mut self, edge: [u32; 2], marks: EdgeAttributes) {
        if marks != EdgeAttributes::default() {
            let key = edge_key(edge.map(|v| self.id(v)));
            self.edges.insert(key, marks);
        }
    }

    /// Makes each vertex `v` the vertex `to[v]`. A face that then touches itself becomes several,
    /// one that keeps fewer than three corners goes, and so do two faces that lie on each other
    /// back to back, so that touching bodies become one.
    pub(crate) fn merge(&mut self, to: &[u32]) -> Result<()> {
        let target = |v: u32| to.get(v as usize).copied().unwrap_or(v);
        let mut touched = HashSet::new();
        for v in (0..).take(to.len()) {
            if target(v) != v {
                self.gone.insert(v);
                touched.extend([v, target(v)]);
            }
        }
        if touched.is_empty() {
            return Ok(());
        }
        let mut faces = Vec::with_capacity(self.faces.len());
        for mut face in std::mem::take(&mut self.faces) {
            if !face.corners.iter().any(|v| touched.contains(v)) {
                faces.push(face);
                continue;
            }
            for v in &mut face.corners {
                *v = target(*v);
            }
            for (ordinal, (corners, uv)) in (0..).zip(simple_rings(&face.corners, &face.uv)) {
                let id = match ordinal {
                    0 => face.id,
                    _ => self
                        .ids
                        .derive(self.operation, Inputs::Ordered(&[face.id]), ordinal)?,
                };
                faces.push(Face {
                    id,
                    corners,
                    attributes: face.attributes.clone(),
                    uv,
                });
            }
        }
        self.faces = without_doubles(faces, &touched);
        if !self.edges.is_empty() {
            let after: HashMap<ComponentId, ComponentId> = (0..)
                .zip(&self.vertices)
                .map(|(v, (id, _))| (*id, self.id(target(v))))
                .collect();
            let new = |id: ComponentId| after.get(&id).copied().unwrap_or(id);
            let mut edges = BTreeMap::new();
            for (key, marks) in &self.edges {
                edges.entry(edge_key(key.map(new))).or_insert(*marks);
            }
            self.edges = edges;
        }
        Ok(())
    }

    /// Merges the vertices that are within `distance` of an earlier one, where `may` allows the
    /// pair.
    pub(crate) fn weld(&mut self, distance: f64, may: impl Fn(u32, u32) -> bool) -> Result<()> {
        let points: Vec<Point3> = self.points().collect();
        let to = close(&points, distance, may)?;
        self.merge(&to)
    }

    /// The mesh. Vertices without a face go, except those the source has loose.
    pub(crate) fn finish(self, limits: &Limits) -> Result<PolyMesh> {
        if self.faces.is_empty() {
            return Err(Error::new(codes::MESH_EMPTY));
        }
        let old = self.source.vertices().len();
        let mut used = vec![false; self.vertices.len()];
        for used in used.iter_mut().take(old) {
            *used = true;
        }
        let mut set = |v: u32, value: bool| {
            if let Some(slot) = used.get_mut(v as usize) {
                *slot = value;
            }
        };
        for v in self.source.faces().iter().flat_map(|(_, c)| c) {
            set(*v, false);
        }
        for v in &self.gone {
            set(*v, false);
        }
        for v in self.faces.iter().flat_map(|f| &f.corners) {
            set(*v, true);
        }
        let mut after = Vec::with_capacity(used.len());
        let mut vertices = Vec::with_capacity(used.len());
        for (vertex, used) in self.vertices.iter().zip(used) {
            after.push(u32::try_from(vertices.len()).unwrap_or(u32::MAX));
            if used {
                vertices.push(*vertex);
            }
        }
        let mut attributes = Attributes {
            edges: self.edges,
            ..Attributes::default()
        };
        let mut faces = Vec::with_capacity(self.faces.len());
        for face in self.faces {
            let ids = face
                .corners
                .iter()
                .filter_map(|v| self.vertices.get(*v as usize).map(|x| x.0));
            let uv = ids.zip(face.uv).collect();
            attributes.set_face(
                face.id,
                FaceAttributes {
                    uv,
                    ..face.attributes
                },
            );
            let corners = face.corners.iter();
            let corners = corners.map(|v| after.get(*v as usize).copied().unwrap_or(u32::MAX));
            faces.push((face.id, corners.collect()));
        }
        Ok(PolyMesh::new(vertices, faces, limits)?.with_attributes(attributes))
    }
}

/// The corners of a face with their texture coordinates.
type Ring = (Vec<u32>, Vec<[f64; 2]>);

/// The rings of a face whose ring may pass a vertex several times.
fn simple_rings(corners: &[u32], uv: &[[f64; 2]]) -> Vec<Ring> {
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::with_capacity(corners.len());
    let ring = |part: &[usize]| -> Ring {
        (
            part.iter()
                .filter_map(|i| corners.get(*i).copied())
                .collect(),
            part.iter().filter_map(|i| uv.get(*i).copied()).collect(),
        )
    };
    for (index, v) in corners.iter().enumerate() {
        let seen = open.iter().position(|i| corners.get(*i) == Some(v));
        if let Some(at) = seen {
            let part = open.split_off(at);
            if part.len() > 2 {
                out.push(ring(&part));
            }
        }
        open.push(index);
    }
    if open.len() > 2 {
        out.push(ring(&open));
    }
    out
}

/// `faces` less those that lie on each other with all corners in `touched`: of faces that look
/// the same way one stays, and one that looks each way takes the other along.
fn without_doubles(faces: Vec<Face>, touched: &HashSet<u32>) -> Vec<Face> {
    let from_least = |corners: &mut dyn Iterator<Item = u32>| -> Vec<u32> {
        let mut ring: Vec<u32> = corners.collect();
        let least = (0..ring.len()).min_by_key(|i| ring.get(*i).copied());
        ring.rotate_left(least.unwrap_or(0));
        ring
    };
    let mut seen: HashMap<Vec<u32>, (usize, usize)> = HashMap::new();
    let mut keys = Vec::with_capacity(faces.len());
    for face in &faces {
        if !face.corners.iter().all(|v| touched.contains(v)) {
            keys.push(None);
            continue;
        }
        let ahead = from_least(&mut face.corners.iter().copied());
        let back = from_least(&mut face.corners.iter().rev().copied());
        let forward = ahead <= back;
        let key = if forward { ahead } else { back };
        let count = seen.entry(key.clone()).or_default();
        if forward {
            count.0 += 1;
        } else {
            count.1 += 1;
        }
        keys.push(Some((key, forward)));
    }
    let keep = |key: Option<(Vec<u32>, bool)>| {
        let Some((key, forward)) = key else {
            return true;
        };
        let Some((ahead, back)) = seen.get_mut(&key) else {
            return false;
        };
        let wanted = if forward {
            *ahead > *back
        } else {
            *back > *ahead
        };
        if wanted {
            // Only the first one stays.
            (*ahead, *back) = (0, 0);
        }
        wanted
    };
    let kept: Vec<bool> = keys.into_iter().map(keep).collect();
    let faces = faces.into_iter().zip(kept);
    faces
        .filter(|(_, kept)| *kept)
        .map(|(face, _)| face)
        .collect()
}

/// For each point the first earlier one within `distance` that `may` be the same, or itself.
pub(crate) fn close(
    points: &[Point3],
    distance: f64,
    may: impl Fn(u32, u32) -> bool,
) -> Result<Vec<u32>> {
    let size = distance.max(f64::MIN_POSITIVE);
    // The cell as numbers, not as integers: every size of coordinate has one.
    let cell = |p: &Point3| [p.x, p.y, p.z].map(|c| (c / size).floor());
    let mut cells: HashMap<[u64; 3], Vec<u32>> = HashMap::new();
    let mut to = Vec::with_capacity(points.len());
    let mut measured = 0_u64;
    for (index, p) in (0_u32..).zip(points) {
        let home = cell(p);
        let mut best: Option<(f64, u32)> = None;
        for step in 0..27_u8 {
            let steps = [step % 3, step / 3 % 3, step / 9].map(|s| f64::from(s) - 1.0);
            let [x, y, z] = home;
            let [dx, dy, dz] = steps;
            // Zero is added so that the negative zero is the same cell.
            let key = [x + dx, y + dy, z + dz].map(|c| (c + 0.0).to_bits());
            for other in cells.get(&key).into_iter().flatten() {
                measured += 1;
                let q = points.get(*other as usize).copied().unwrap_or_default();
                let way = (q - p).norm();
                if way <= distance && best.is_none_or(|b| (way, *other) < b) && may(*other, index) {
                    best = Some((way, *other));
                }
            }
        }
        if measured > MAX_DISTANCES {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "distances"));
        }
        if best.is_none() {
            let key = home.map(|c| (c + 0.0).to_bits());
            cells.entry(key).or_default().push(index);
        }
        to.push(best.map_or(index, |(_, other)| other));
    }
    Ok(to)
}
