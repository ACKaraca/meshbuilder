//! The workbench of the operations: a mesh taken apart, changed and put together again.
//!
//! [`Edit`] keeps what every operation has to keep: identifiers are derived, vertices that lose
//! their last face go, and new faces take the material, the shading and the texture coordinates
//! of the face they come from. [`Links`] answers which faces meet at an edge or a vertex.

use std::collections::{BTreeMap, HashMap, HashSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result};

use crate::attributes::{Attributes, FaceAttributes, Shading, edge_key};
use crate::error::codes;
use crate::identity::{ComponentId, IdSpace, Inputs};
use crate::mesh::{PolyMesh, newell, sides};

/// An edge as a pair of vertex indices, the lower one first.
#[must_use]
pub fn key([a, b]: [u32; 2]) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

/// The average of `points`; the origin without any.
#[must_use]
pub fn middle(points: &[Point3]) -> Point3 {
    #[allow(clippy::cast_precision_loss, reason = "a count of corners")]
    let count = points.len().max(1) as f64;
    // Every point is divided first: the sum of large ones could leave the range of numbers.
    Point3::from(points.iter().map(|p| p.coords / count).sum::<Vector3>())
}

/// Which faces meet at the edges and vertices of a mesh, by index.
#[derive(Debug, Clone, Default)]
pub struct Links {
    /// The faces at each edge, in face order.
    pub edges: BTreeMap<[u32; 2], Vec<usize>>,
    /// The faces at each vertex, in face order.
    pub vertices: Vec<Vec<usize>>,
}

impl Links {
    /// The links of `mesh`.
    #[must_use]
    pub fn of(mesh: &PolyMesh) -> Self {
        let mut out = Self {
            edges: BTreeMap::new(),
            vertices: vec![Vec::new(); mesh.vertices().len()],
        };
        let mut every: Vec<([u32; 2], usize)> = Vec::new();
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            every.extend(sides(corners).map(|side| (key(side), index)));
            for v in corners {
                if let Some(faces) = out.vertices.get_mut(*v as usize) {
                    faces.push(index);
                }
            }
        }
        // Sorted first, the map is built in one go: much faster than edge by edge.
        every.sort_unstable();
        let edges = every.chunk_by(|a, b| a.0 == b.0);
        let edges =
            edges.filter_map(|run| Some((run.first()?.0, run.iter().map(|r| r.1).collect())));
        out.edges = edges.collect();
        out
    }

    /// The faces at `edge`.
    #[must_use]
    pub fn at_edge(&self, edge: [u32; 2]) -> &[usize] {
        self.edges.get(&key(edge)).map_or(&[], Vec::as_slice)
    }

    /// The faces at `vertex`.
    #[must_use]
    pub fn at_vertex(&self, vertex: u32) -> &[usize] {
        self.vertices
            .get(vertex as usize)
            .map_or(&[], Vec::as_slice)
    }

    /// The other ends of the edges at `vertex`, in increasing order.
    #[must_use]
    pub fn neighbors(&self, mesh: &PolyMesh, vertex: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .at_vertex(vertex)
            .iter()
            .filter_map(|f| mesh.faces().get(*f))
            .flat_map(|(_, corners)| sides(corners))
            .filter_map(|[a, b]| match (a == vertex, b == vertex) {
                (true, _) => Some(b),
                (_, true) => Some(a),
                _ => None,
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// A mesh being changed.
///
/// Vertices are addressed by index: those of the source keep theirs, new ones follow. Faces of
/// the source are addressed by their index in it until [`Edit::finish`].
#[derive(Debug)]
pub struct Edit<'a> {
    source: &'a PolyMesh,
    operation: u128,
    ids: IdSpace,
    vertices: Vec<(ComponentId, Point3)>,
    /// The faces of the source; `None` for a removed one.
    faces: Vec<Option<(ComponentId, Vec<u32>)>>,
    added: Vec<(ComponentId, Vec<u32>)>,
    /// The face of the source each new face takes its attributes from.
    parents: HashMap<ComponentId, usize>,
    /// Edges that take the marks of an edge of the source.
    marks: Vec<([u32; 2], [u32; 2])>,
}

impl<'a> Edit<'a> {
    /// `source`, to be changed by the operation with the identifier `operation`.
    #[must_use]
    pub fn new(source: &'a PolyMesh, operation: u128) -> Self {
        Self {
            source,
            operation,
            ids: IdSpace::new(source.ids()),
            vertices: source.vertices().to_vec(),
            faces: source.faces().iter().cloned().map(Some).collect(),
            added: Vec::new(),
            parents: HashMap::new(),
            marks: Vec::new(),
        }
    }

    /// The mesh the edit started from.
    #[must_use]
    pub fn source(&self) -> &'a PolyMesh {
        self.source
    }

    /// The position of the vertex `v`; the origin for one that does not exist.
    #[must_use]
    pub fn position(&self, v: u32) -> Point3 {
        self.vertices
            .get(v as usize)
            .map_or(Point3::origin(), |x| x.1)
    }

    /// The identifier of the vertex `v`.
    #[must_use]
    pub fn vertex_id(&self, v: u32) -> ComponentId {
        self.vertices
            .get(v as usize)
            .map_or(ComponentId(0), |x| x.0)
    }

    /// Moves the vertex `v`.
    pub fn set_position(&mut self, v: u32, position: Point3) {
        if let Some(vertex) = self.vertices.get_mut(v as usize) {
            vertex.1 = position;
        }
    }

    /// Adds a vertex made from the components `from`; `ordinal` tells apart several made from
    /// the same ones.
    ///
    /// # Errors
    /// `mb.model.ids_exhausted`, and `mb.model.limit_exceeded` beyond 32-bit indices.
    pub fn vertex(&mut self, from: Inputs<'_>, ordinal: u32, position: Point3) -> Result<u32> {
        let index = u32::try_from(self.vertices.len())
            .map_err(|_| Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "vertices"))?;
        let id = self.ids.derive(self.operation, from, ordinal)?;
        self.vertices.push((id, position));
        Ok(index)
    }

    /// Adds a face made from the components `from`. It takes its attributes from the face with
    /// the index `parent` of the source.
    ///
    /// # Errors
    /// `mb.model.ids_exhausted`.
    pub fn face(
        &mut self,
        parent: Option<usize>,
        from: Inputs<'_>,
        ordinal: u32,
        corners: Vec<u32>,
    ) -> Result<ComponentId> {
        let id = self.ids.derive(self.operation, from, ordinal)?;
        if let Some(parent) = parent {
            self.parents.insert(id, parent);
        }
        self.added.push((id, corners));
        Ok(id)
    }

    /// The corners the face with the index `face` of the source has now; none for a removed one.
    #[must_use]
    pub fn corners(&self, face: usize) -> &[u32] {
        let face = self.faces.get(face).and_then(Option::as_ref);
        face.map_or(&[], |(_, corners)| corners.as_slice())
    }

    /// Gives the face with the index `face` of the source other corners; it keeps its identifier.
    pub fn set_corners(&mut self, face: usize, corners: Vec<u32>) {
        if let Some(Some(face)) = self.faces.get_mut(face) {
            face.1 = corners;
        }
    }

    /// Removes the face with the index `face` of the source.
    pub fn remove(&mut self, face: usize) {
        if let Some(face) = self.faces.get_mut(face) {
            *face = None;
        }
    }

    /// Gives the edge `to` the marks (seam, crease, ...) the edge `from` has in the source.
    pub fn mark(&mut self, from: [u32; 2], to: [u32; 2]) {
        self.marks.push((from, to));
    }

    /// Puts the new vertex `middle` on the edge `edge` of every face that is still there, so no
    /// gap opens beside the edge.
    pub fn split_edge(&mut self, edge: [u32; 2], middle: u32) {
        let [a, b] = edge;
        for face in self.faces.iter_mut().flatten().chain(&mut self.added) {
            let at = sides(&face.1).position(|side| key(side) == key(edge));
            if let Some(at) = at {
                face.1.insert(at + 1, middle);
            }
        }
        self.mark(edge, [a, middle]);
        self.mark(edge, [middle, b]);
    }

    /// The changed mesh. Repeated corners in a row become one, a face that touches itself at a
    /// vertex falls apart there, faces left with fewer than three corners disappear, and so do
    /// the vertices that lost their last face.
    ///
    /// # Errors
    /// `mb.model.mesh_empty` when no face would stay, `mb.model.ids_exhausted`, and the errors of
    /// [`PolyMesh::new`].
    pub fn finish(mut self, limits: &Limits) -> Result<PolyMesh> {
        let mut faces = Vec::with_capacity(self.faces.len() + self.added.len());
        let source = self.faces.into_iter().enumerate();
        let source = source.filter_map(|(index, face)| Some((Some(index), face?)));
        let added = self.added.into_iter().map(|face| (None, face));
        for (index, (id, ring)) in source.chain(added) {
            let mut parts = simple_parts(ring).into_iter();
            // The largest part is the face.
            let Some(first) = parts.next() else {
                continue;
            };
            faces.push((id, first));
            let parent = index.or_else(|| self.parents.get(&id).copied());
            for (ordinal, part) in (0..).zip(parts) {
                let part_id = self
                    .ids
                    .derive(self.operation, Inputs::Ordered(&[id]), ordinal)?;
                if let Some(parent) = parent {
                    self.parents.insert(part_id, parent);
                }
                faces.push((part_id, part));
            }
        }
        if faces.is_empty() {
            return Err(Error::new(codes::MESH_EMPTY));
        }
        let mut attributes = self.source.attributes().clone();
        let id = |v: u32| self.vertices.get(v as usize).map(|(id, _)| *id);
        for (from, to) in &self.marks {
            if let ([Some(a), Some(b)], [Some(c), Some(d)]) = (from.map(id), to.map(id)) {
                let marks = self.source.attributes().edge([a, b]);
                if attributes.edge([c, d]) == Default::default() {
                    attributes.set_edge([c, d], marks);
                }
            }
        }
        for (face, parent) in &self.parents {
            if let Some((parent, _)) = self.source.faces().get(*parent) {
                attributes.set_face(*face, self.source.attributes().face(*parent));
            }
        }
        if attributes.faces.values().any(|f| !f.uv.is_empty()) {
            let source: HashMap<ComponentId, &Vec<u32>> =
                self.source.faces().iter().map(|(id, c)| (*id, c)).collect();
            for (face, corners) in &faces {
                let parent = self.parents.get(face);
                let parent = parent.and_then(|p| self.source.faces().get(*p));
                let origin = match parent {
                    Some((_, corners)) => corners.as_slice(),
                    None => source.get(face).map_or(&[][..], |c| c.as_slice()),
                };
                let mut own = attributes.face(*face);
                if !own.uv.is_empty() {
                    let points: Vec<_> = corners
                        .iter()
                        .filter_map(|v| self.vertices.get(*v as usize).copied())
                        .collect();
                    own.uv = carry_uv(self.source, origin, &own, &points);
                    attributes.set_face(*face, own);
                }
            }
        }

        // Vertices that lost their last face go; loose ones of the source stay.
        let used = |faces: &[(ComponentId, Vec<u32>)]| -> HashSet<u32> {
            faces.iter().flat_map(|(_, c)| c).copied().collect()
        };
        let (had, has) = (used(self.source.faces()), used(&faces));
        let old = self.source.vertices().len();
        let mut after: HashMap<u32, u32> = HashMap::new();
        let mut kept = Vec::with_capacity(self.vertices.len());
        for (index, vertex) in (0..).zip(self.vertices) {
            let loose = (index as usize) < old && !had.contains(&index);
            if has.contains(&index) || loose {
                after.insert(index, u32::try_from(kept.len()).unwrap_or(u32::MAX));
                kept.push(vertex);
            }
        }
        for (_, corners) in &mut faces {
            for corner in corners {
                *corner = after.get(corner).copied().unwrap_or(u32::MAX);
            }
        }
        Ok(PolyMesh::new(kept, faces, limits)?.with_attributes(attributes))
    }
}

/// The parts of `ring` between repeated corners, the largest first, less those with fewer than
/// three corners.
fn simple_parts(ring: Vec<u32>) -> Vec<Vec<u32>> {
    let distinct: HashSet<u32> = ring.iter().copied().collect();
    if distinct.len() == ring.len() {
        return if ring.len() < 3 {
            Vec::new()
        } else {
            vec![ring]
        };
    }
    let mut parts = Vec::new();
    let mut path: Vec<u32> = Vec::with_capacity(ring.len());
    for v in ring {
        if let Some(first) = path.iter().position(|x| *x == v) {
            parts.push(path.split_off(first));
        }
        path.push(v);
    }
    parts.push(path);
    parts.retain(|part| part.len() > 2);
    parts.sort_by_key(|part| std::cmp::Reverse(part.len()));
    parts
}

/// The texture coordinates of `points`, the corners of a face made from the face of `source` with
/// the corners `origin` and these `attributes`: a corner of that face keeps its own, any other
/// place follows the map of the largest triangle of that face.
pub(crate) fn carry_uv(
    source: &PolyMesh,
    origin: &[u32],
    attributes: &FaceAttributes,
    points: &[(ComponentId, Point3)],
) -> Vec<(ComponentId, [f64; 2])> {
    let known: HashMap<ComponentId, [f64; 2]> = attributes.uv.iter().copied().collect();
    if points.iter().all(|(id, _)| known.contains_key(id)) {
        let own = points.iter();
        return own
            .filter_map(|(id, _)| Some((*id, *known.get(id)?)))
            .collect();
    }
    let map = || {
        let corner = |v: u32| {
            let (id, p) = source.vertices().get(v as usize)?;
            Some((*p, *known.get(id)?))
        };
        let triangles = source.triangulate_face(origin).into_iter();
        triangles
            .filter_map(|[a, b, c]| {
                let (a, b, c) = (corner(a)?, corner(b)?, corner(c)?);
                let normal = (b.0 - a.0).cross(&(c.0 - a.0));
                Some((normal.norm_squared(), normal, [a, b, c]))
            })
            .filter(|(size, _, _)| *size > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let Some((size, normal, [a, b, c])) = map() else {
        return Vec::new();
    };
    points
        .iter()
        .map(|(id, p)| {
            let uv = known.get(id).copied().unwrap_or_else(|| {
                let way = p - a.0;
                let s = way.cross(&(c.0 - a.0)).dot(&normal) / size;
                let t = (b.0 - a.0).cross(&way).dot(&normal) / size;
                [0, 1].map(|i| {
                    let at = |uv: [f64; 2]| uv.get(i).copied().unwrap_or_default();
                    at(a.1) + s * (at(b.1) - at(a.1)) + t * (at(c.1) - at(a.1))
                })
            });
            (*id, uv)
        })
        .collect()
}

/// The unit normals of the faces of `mesh`; zero for a face without area.
#[must_use]
pub fn face_normals(mesh: &PolyMesh) -> Vec<Vector3> {
    let corners = mesh.faces().iter().map(|(_, c)| mesh.corner_positions(c));
    corners.map(|p| newell(&p).unwrap_or_default()).collect()
}

/// The attributes of `attributes` whose components `mesh` has.
pub(crate) fn pruned(mesh: &PolyMesh, mut attributes: Attributes) -> Attributes {
    if !attributes.faces.is_empty() {
        let ids: HashMap<ComponentId, &Vec<u32>> =
            mesh.faces().iter().map(|(id, c)| (*id, c)).collect();
        attributes.faces.retain(|id, face| {
            let Some(corners) = ids.get(id) else {
                return false;
            };
            // Coordinates that do not fit the corners are of no use to anyone.
            let vertices = corners
                .iter()
                .filter_map(|v| mesh.vertices().get(*v as usize));
            if !face.uv.is_empty() {
                let known: HashMap<ComponentId, [f64; 2]> = face.uv.iter().copied().collect();
                let uv: Option<Vec<_>> = vertices
                    .map(|(id, _)| Some((*id, *known.get(id)?)))
                    .collect();
                face.uv = uv.unwrap_or_default();
            }
            *face != FaceAttributes::default()
        });
    }
    if !attributes.edges.is_empty() {
        let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        let edges: HashSet<[ComponentId; 2]> = mesh
            .faces()
            .iter()
            .flat_map(|(_, corners)| sides(corners))
            .filter_map(|[a, b]| Some(edge_key([id(a)?, id(b)?])))
            .collect();
        attributes.edges.retain(|key, _| edges.contains(key));
    }
    attributes
}

/// Where each set of `len` items ends up.
pub(crate) struct Sets(Vec<usize>);

impl Sets {
    pub(crate) fn new(len: usize) -> Self {
        Self((0..len).collect())
    }

    pub(crate) fn find(&mut self, mut at: usize) -> usize {
        while let Some(&up) = self.0.get(at) {
            if up == at {
                break;
            }
            let above = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(at) {
                *slot = above;
            }
            at = above;
        }
        at
    }

    pub(crate) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}

/// The largest turn between two faces that automatic shading smooths over.
const SMOOTH_ANGLE: f64 = std::f64::consts::PI / 6.0;

/// The normal of every corner of every face, as the shading of the faces and the sharp edges ask:
/// the normals of the faces that are smoothly joined about a vertex, weighted by their angles.
#[must_use]
pub fn corner_normals(mesh: &PolyMesh) -> Vec<Vec<Vector3>> {
    let faces = face_normals(mesh);
    let mut starts = Vec::with_capacity(faces.len());
    let mut total = 0;
    for (_, corners) in mesh.faces() {
        starts.push(total);
        total += corners.len();
    }
    let corner = |f: usize, v: u32| {
        let at = mesh.faces().get(f)?.1.iter().position(|c| *c == v)?;
        Some(starts.get(f)? + at)
    };
    let shading = |f: usize| {
        let face = mesh.faces().get(f);
        face.map_or_else(Shading::default, |(id, _)| {
            mesh.attributes().face(*id).shading
        })
    };
    let id = |v: u32| mesh.vertices().get(v as usize).map(|v| v.0);
    let mut joined = Sets::new(total);
    for (&edge, at) in &Links::of(mesh).edges {
        let &[a, b] = at.as_slice() else {
            continue;
        };
        let (Some(va), Some(vb)) = (id(edge[0]), id(edge[1])) else {
            continue;
        };
        let smooth = match (shading(a), shading(b)) {
            (Shading::Flat, _) | (_, Shading::Flat) => false,
            (Shading::Smooth, Shading::Smooth) => true,
            _ => faces
                .get(a)
                .zip(faces.get(b))
                .is_some_and(|(a, b)| a.angle(b) <= SMOOTH_ANGLE),
        };
        if smooth && !mesh.attributes().edge([va, vb]).sharp {
            for v in edge {
                if let (Some(a), Some(b)) = (corner(a, v), corner(b, v)) {
                    joined.join(a, b);
                }
            }
        }
    }
    let mut sums = vec![Vector3::zeros(); total];
    let mut at = 0;
    for ((_, corners), normal) in mesh.faces().iter().zip(&faces) {
        let points = mesh.corner_positions(corners);
        let before = points.iter().cycle().skip(points.len().saturating_sub(1));
        let after = points.iter().cycle().skip(1);
        for ((p, a), b) in points.iter().zip(before).zip(after) {
            let angle = (a - p).angle(&(b - p));
            let root = joined.find(at);
            if let (Some(sum), true) = (sums.get_mut(root), angle.is_finite()) {
                *sum += normal * angle;
            }
            at += 1;
        }
    }
    let mut at = 0;
    mesh.faces()
        .iter()
        .zip(&faces)
        .map(|((_, corners), &face)| {
            corners
                .iter()
                .map(|_| {
                    let sum = sums.get(joined.find(at)).copied().unwrap_or(face);
                    at += 1;
                    sum.try_normalize(1.0e-9).unwrap_or(face)
                })
                .collect()
        })
        .collect()
}
