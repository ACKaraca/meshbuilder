//! The polygon mesh: vertices, faces of three or more corners, and an identifier for each.
//!
//! Edges are not stored; [`PolyMesh::edges`] derives them. An edge with more than two faces is
//! allowed and reported by [`Edges`], never repaired.

use std::collections::HashSet;
use std::sync::Arc;

use arc_base::math::{Point2, Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use arc_mesh::TriMesh;

use crate::attributes::Attributes;
use crate::error::codes;
use crate::identity::ComponentId;
use crate::transform::Matrix;

/// The name of the byte form of [`PolyMesh::encode`].
pub const ENCODING: &str = "meshbuilder.poly_mesh";
/// The version of the byte form of [`PolyMesh::encode`].
pub const ENCODING_VERSION: u32 = 1;

/// Bytes of the counts at the start of the byte form.
const HEADER_BYTES: u64 = 12;
/// Bytes per vertex: an identifier and three coordinates.
const VERTEX_BYTES: u64 = 32;
/// Bytes per face: an identifier and a corner count.
const FACE_BYTES: u64 = 12;
/// Bytes per corner: a vertex index.
const CORNER_BYTES: u64 = 4;

/// A polygon mesh. Faces run counterclockwise seen from outside.
///
/// Every value satisfies: positions are finite; every face has at least three corners, all on
/// different vertices of the mesh; identifiers are unique across vertices and faces.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolyMesh {
    vertices: Vec<(ComponentId, Point3)>,
    /// Shared, so that a mesh whose vertices only move is copied in no time.
    faces: Arc<Vec<(ComponentId, Vec<u32>)>>,
    attributes: Arc<Attributes>,
}

/// The edges of a mesh as pairs of vertex indices, lower index first, in increasing order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edges {
    /// Every edge.
    pub all: Vec<[u32; 2]>,
    /// The edges of exactly one face.
    pub border: usize,
    /// The edges of more than two faces.
    pub non_manifold: usize,
}

fn invalid(reason: &'static str) -> Error {
    Error::new(codes::MESH_INVALID).with_detail("reason", reason)
}

fn check_count(name: &'static str, count: u64, limits: &Limits) -> Result<()> {
    // Indices are 32-bit whatever the profile allows.
    if count > limits.array_length.min(u64::from(u32::MAX)) {
        return Err(Error::new(codes::LIMIT_EXCEEDED)
            .with_arg("what", name)
            .with_detail("count", i64::try_from(count).unwrap_or(i64::MAX)));
    }
    Ok(())
}

impl PolyMesh {
    /// The mesh of `vertices` and `faces`, checked against the rules of the type.
    ///
    /// # Errors
    /// `mb.model.mesh_invalid` for a broken rule, `mb.model.limit_exceeded` beyond `limits`.
    pub fn new(
        vertices: Vec<(ComponentId, Point3)>,
        faces: Vec<(ComponentId, Vec<u32>)>,
        limits: &Limits,
    ) -> Result<Self> {
        check_count("vertices", vertices.len() as u64, limits)?;
        check_count("faces", faces.len() as u64, limits)?;
        let corners = faces.iter().map(|(_, c)| c.len() as u64).sum();
        check_count("corners", corners, limits)?;
        let mut ids = HashSet::with_capacity(vertices.len() + faces.len());
        for (id, position) in &vertices {
            if !position.iter().all(|c| c.is_finite()) {
                return Err(invalid("position"));
            }
            if !ids.insert(*id) {
                return Err(invalid("identifier"));
            }
        }
        let mut seen: Vec<u32> = Vec::new();
        for (id, corners) in &faces {
            if !ids.insert(*id) {
                return Err(invalid("identifier"));
            }
            if corners.len() < 3 {
                return Err(invalid("corners"));
            }
            seen.clone_from(corners);
            seen.sort_unstable();
            if seen.windows(2).any(|pair| pair.first() == pair.last()) {
                return Err(invalid("repeated_vertex"));
            }
            if seen.last().is_some_and(|v| *v as usize >= vertices.len()) {
                return Err(invalid("vertex_index"));
            }
        }
        Ok(Self {
            vertices,
            faces: Arc::new(faces),
            attributes: Arc::default(),
        })
    }

    /// The materials, shading, texture coordinates and edge marks.
    #[must_use]
    pub fn attributes(&self) -> &Attributes {
        &self.attributes
    }

    /// This mesh with `attributes`, less those of components it does not have.
    #[must_use]
    pub fn with_attributes(mut self, attributes: Attributes) -> Self {
        self.attributes = Arc::new(crate::edit::pruned(&self, attributes));
        self
    }

    /// This mesh with other positions; `place` gets the index and the position of each vertex.
    ///
    /// # Errors
    /// `mb.model.mesh_invalid` for a position that is not finite.
    pub fn moved(&self, mut place: impl FnMut(u32, Point3) -> Point3) -> Result<Self> {
        let mut out = self.clone();
        for (index, vertex) in (0..).zip(&mut out.vertices) {
            vertex.1 = place(index, vertex.1);
            if !vertex.1.iter().all(|c| c.is_finite()) {
                return Err(invalid("position"));
            }
        }
        Ok(out)
    }

    /// The vertices: identifier and position.
    #[must_use]
    pub fn vertices(&self) -> &[(ComponentId, Point3)] {
        &self.vertices
    }

    /// The faces: identifier and corner vertex indices.
    #[must_use]
    pub fn faces(&self) -> &[(ComponentId, Vec<u32>)] {
        &self.faces
    }

    /// Every identifier of the mesh, vertices first.
    pub fn ids(&self) -> impl Iterator<Item = ComponentId> + '_ {
        let vertices = self.vertices.iter().map(|(id, _)| *id);
        vertices.chain(self.faces.iter().map(|(id, _)| *id))
    }

    /// The positions of the corners of a face of this mesh.
    #[must_use]
    pub fn corner_positions(&self, corners: &[u32]) -> Vec<Point3> {
        corners
            .iter()
            .filter_map(|v| self.vertices.get(*v as usize).map(|(_, p)| *p))
            .collect()
    }

    /// The edges, derived from the faces.
    #[must_use]
    pub fn edges(&self) -> Edges {
        let every = self.faces.iter().flat_map(|(_, corners)| sides(corners));
        let mut all: Vec<[u32; 2]> = every.map(crate::edit::key).collect();
        all.sort_unstable();
        let uses = |count: fn(usize) -> bool| {
            let runs = all.chunk_by(|a, b| a == b);
            runs.filter(|run| count(run.len())).count()
        };
        let (border, non_manifold) = (uses(|n| n == 1), uses(|n| n > 2));
        all.dedup();
        Edges {
            all,
            border,
            non_manifold,
        }
    }

    /// The canonical little-endian byte form: the counts of vertices, faces and corners (`u32`
    /// each); per vertex its identifier (`u64`) and coordinates (`f64`); per face its identifier
    /// (`u64`) and corner count (`u32`); then the corner indices (`u32`).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        // The constructor bounds every count by `u32::MAX`.
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
        let corners: usize = self.faces.iter().map(|(_, c)| c.len()).sum();
        let mut out = Vec::new();
        out.extend(count(self.vertices.len()));
        out.extend(count(self.faces.len()));
        out.extend(count(corners));
        for (id, p) in &self.vertices {
            out.extend(id.0.to_le_bytes());
            for c in p.iter() {
                out.extend(c.to_le_bytes());
            }
        }
        for (id, corners) in self.faces.iter() {
            out.extend(id.0.to_le_bytes());
            out.extend(count(corners.len()));
        }
        for v in self.faces.iter().flat_map(|(_, c)| c) {
            out.extend(v.to_le_bytes());
        }
        out
    }

    /// Reads the byte form of [`PolyMesh::encode`]. The counts are checked against `limits` and
    /// against the length of `bytes` before anything is allocated.
    ///
    /// # Errors
    /// As [`PolyMesh::new`].
    pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Self> {
        let mut reader = Reader(bytes);
        let vertex_count = reader.u32()?;
        let face_count = reader.u32()?;
        let corner_count = reader.u32()?;
        check_count("vertices", vertex_count.into(), limits)?;
        check_count("faces", face_count.into(), limits)?;
        check_count("corners", corner_count.into(), limits)?;
        let expected = HEADER_BYTES
            + VERTEX_BYTES * u64::from(vertex_count)
            + FACE_BYTES * u64::from(face_count)
            + CORNER_BYTES * u64::from(corner_count);
        if bytes.len() as u64 != expected {
            return Err(invalid("length"));
        }
        let vertices = (0..vertex_count)
            .map(|_| {
                let id = ComponentId(reader.u64()?);
                let mut coordinate = || reader.u64().map(f64::from_bits);
                Ok((id, Point3::new(coordinate()?, coordinate()?, coordinate()?)))
            })
            .collect::<Result<Vec<_>>>()?;
        let sizes = (0..face_count)
            .map(|_| Ok((ComponentId(reader.u64()?), reader.u32()?)))
            .collect::<Result<Vec<_>>>()?;
        if sizes.iter().map(|(_, n)| u64::from(*n)).sum::<u64>() != u64::from(corner_count) {
            return Err(invalid("corner_count"));
        }
        let faces = sizes
            .into_iter()
            .map(|(id, n)| Ok((id, (0..n).map(|_| reader.u32()).collect::<Result<_>>()?)))
            .collect::<Result<Vec<_>>>()?;
        Self::new(vertices, faces, limits)
    }

    /// The triangles of one face as vertex indices, wound like the face. A quadrilateral is cut
    /// along the diagonal that keeps both triangles facing the face normal, the shorter one when
    /// both do.
    #[must_use]
    pub fn triangulate_face(&self, corners: &[u32]) -> Vec<[u32; 3]> {
        match *corners {
            [a, b, c] => vec![[a, b, c]],
            [a, b, c, d] => {
                let [first, second] = [[[a, b, c], [a, c, d]], [[b, c, d], [b, d, a]]];
                let position = self.corner_positions(corners);
                let (Some(normal), &[pa, pb, pc, pd]) = (newell(&position), &position[..]) else {
                    return first.to_vec();
                };
                let faces_out =
                    |p: Point3, q: Point3, r: Point3| (q - p).cross(&(r - p)).dot(&normal) > 0.0;
                let first_ok = faces_out(pa, pb, pc) && faces_out(pa, pc, pd);
                let second_ok = faces_out(pb, pc, pd) && faces_out(pb, pd, pa);
                let second_shorter = (pd - pb).norm_squared() < (pc - pa).norm_squared();
                if second_ok && (!first_ok || second_shorter) {
                    second.to_vec()
                } else {
                    first.to_vec()
                }
            }
            _ => self.triangulate_polygon(corners),
        }
    }

    /// The triangles of a face with five or more corners, from its outline seen along the face
    /// normal; a fan when the outline crosses itself or has no normal.
    fn triangulate_polygon(&self, corners: &[u32]) -> Vec<[u32; 3]> {
        let positions = self.corner_positions(corners);
        let outline = (|| {
            let origin = positions.first()?;
            let normal = newell(&positions)?;
            let (u, v) = plane_axes(&normal);
            let points: Vec<Point2> = positions
                .iter()
                .map(|p| Point2::new((p - origin).dot(&u), (p - origin).dot(&v)))
                .collect();
            let ring = (0..u32::try_from(points.len()).ok()?).collect();
            arc_geom::triangulate_graph(&points, &[ring], &[]).ok()
        })();
        let corner = |i: u32| corners.get(i as usize).copied();
        if let Some(triangles) = outline {
            let mapped: Option<Vec<[u32; 3]>> = triangles
                .into_iter()
                .map(|[a, b, c]| Some([corner(a)?, corner(b)?, corner(c)?]))
                .collect();
            // A simple outline of n corners has n - 2 triangles; anything else lost a corner.
            if let Some(mapped) = mapped.filter(|t| t.len() + 2 == corners.len()) {
                return mapped;
            }
        }
        let first = corners.first().copied().unwrap_or_default();
        corners
            .windows(2)
            .skip(1)
            .filter_map(|pair| Some([first, *pair.first()?, *pair.last()?]))
            .collect()
    }

    /// The triangle mesh of this mesh placed by `matrix`. A mirroring matrix reverses the
    /// winding, so the triangles keep facing out.
    ///
    /// # Errors
    /// `mb.model.transform_out_of_range` for a position beyond the range of numbers and the
    /// limits of `arc-mesh`.
    pub fn to_triangles(&self, matrix: &Matrix, limits: &Limits) -> Result<TriMesh> {
        let positions: Vec<Point3> = self.vertices.iter().map(|(_, p)| matrix.point(p)).collect();
        if !positions
            .iter()
            .flat_map(|p| p.iter())
            .all(|c| c.is_finite())
        {
            return Err(Error::new(codes::TRANSFORM_OUT_OF_RANGE));
        }
        let mirrored = matrix.is_mirrored();
        let triangles = self
            .faces
            .iter()
            .flat_map(|(_, corners)| self.triangulate_face(corners))
            .map(|[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] })
            .collect();
        TriMesh::new(positions, triangles, limits)
    }
}

/// The sides of a face as directed pairs of vertex indices, the closing side last.
pub fn sides(corners: &[u32]) -> impl Iterator<Item = [u32; 2]> + Clone + '_ {
    corners
        .iter()
        .copied()
        .zip(corners.iter().copied().cycle().skip(1))
        .map(|(a, b)| [a, b])
}

/// The unit normal of a polygon from the summed cross products of its sides (Newell's method);
/// `None` when the polygon encloses no area.
#[must_use]
pub fn newell(positions: &[Point3]) -> Option<Vector3> {
    let origin = positions.first()?;
    let next = positions.iter().cycle().skip(1);
    let sum = positions
        .iter()
        .zip(next)
        .fold(Vector3::zeros(), |sum, (a, b)| {
            sum + (a - origin).cross(&(b - origin))
        });
    // Twice the area; a face smaller than the square of the linear tolerance has no direction.
    let least = Tolerance::DEFAULT.linear * Tolerance::DEFAULT.linear;
    let length = sum.norm();
    (length.is_finite() && length > least).then(|| sum / length)
}

/// Two unit axes that span the plane across `normal`, so that `u × v` is `normal`.
pub(crate) fn plane_axes(normal: &Vector3) -> (Vector3, Vector3) {
    let helper = if normal.x.abs() < normal.z.abs() {
        Vector3::x()
    } else {
        Vector3::z()
    };
    let u = helper.cross(normal).normalize();
    (u, normal.cross(&u))
}

/// Reads fixed-size numbers from the front of a byte slice.
pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);

impl Reader<'_> {
    pub(crate) fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or_else(|| invalid("length"))?;
        self.0 = rest;
        Ok(*head)
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64> {
        self.take().map(u64::from_le_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(points: &[[f64; 3]], faces: &[&[u32]]) -> Result<PolyMesh> {
        let vertices = (0..)
            .zip(points)
            .map(|(i, [x, y, z])| (ComponentId(i), Point3::new(*x, *y, *z)))
            .collect();
        let faces = (1000..)
            .zip(faces)
            .map(|(i, f)| (ComponentId(i), f.to_vec()))
            .collect();
        PolyMesh::new(vertices, faces, &Limits::STRICT)
    }

    const SQUARE: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];

    fn reason(result: Result<PolyMesh>) -> String {
        let error = result.unwrap_err();
        assert_eq!(error.code(), "mb.model.mesh_invalid");
        format!("{:?}", error.details().get("reason"))
    }

    #[test]
    fn broken_structures_are_refused() {
        assert!(mesh(&SQUARE, &[&[0, 1, 2, 3]]).is_ok());
        assert!(reason(mesh(&SQUARE, &[&[0, 1]])).contains("corners"));
        assert!(reason(mesh(&SQUARE, &[&[0, 1, 1]])).contains("repeated_vertex"));
        assert!(reason(mesh(&SQUARE, &[&[0, 1, 4]])).contains("vertex_index"));
        assert!(reason(mesh(&[[f64::NAN, 0.0, 0.0]], &[])).contains("position"));
        let twice = vec![(ComponentId(1), Point3::origin()); 2];
        assert!(reason(PolyMesh::new(twice, Vec::new(), &Limits::STRICT)).contains("identifier"));
    }

    #[test]
    fn byte_form_round_trips_and_hostile_bytes_are_refused() {
        let mesh = mesh(&SQUARE, &[&[0, 1, 2], &[0, 2, 3]]).unwrap();
        let bytes = mesh.encode();
        assert_eq!(PolyMesh::decode(&bytes, &Limits::STRICT).unwrap(), mesh);
        for end in 0..bytes.len() {
            assert!(PolyMesh::decode(&bytes[..end], &Limits::STRICT).is_err());
        }
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0xff;
            // Either refused or a valid mesh; never a panic.
            if let Ok(read) = PolyMesh::decode(&damaged, &Limits::STRICT) {
                assert_eq!(read.encode(), damaged);
            }
        }
        // Counts that claim gigabytes stop before any allocation.
        let huge = [0xff; 12];
        let error = PolyMesh::decode(&huge, &Limits::DEFAULT).unwrap_err();
        assert_eq!(error.code(), "mb.model.limit_exceeded");
        let mut claimed = Vec::new();
        for _ in 0..3 {
            claimed.extend(1_000_000_u32.to_le_bytes());
        }
        assert!(PolyMesh::decode(&claimed, &Limits::STRICT).is_err());
    }

    #[test]
    fn concave_faces_are_triangulated_inside_their_outline() {
        // An L with the inner corner at (1, 1), area 3.
        let ell = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        // An arrow whose diagonal 0-2 lies outside it, area 1.
        let arrow = [
            [0.0, 0.0, 0.0],
            [2.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
        ];
        for (points, face, area) in [
            (&ell[..], &[0, 1, 2, 3, 4, 5][..], 3.0),
            (&arrow[..], &[0, 1, 2, 3][..], 1.0),
            (&arrow[..], &[1, 2, 3, 0][..], 1.0),
        ] {
            let mesh = mesh(points, &[face]).unwrap();
            let triangles = mesh.triangulate_face(face);
            assert_eq!(triangles.len(), face.len() - 2);
            let mut sum = 0.0;
            for t in triangles {
                let p = mesh.corner_positions(&t);
                let twice = (p[1] - p[0]).cross(&(p[2] - p[0])).z;
                assert!(twice > 0.0, "{face:?}: a triangle is turned over");
                sum += twice / 2.0;
            }
            assert!((sum - area).abs() < 1e-12, "{face:?}: {sum}");
        }
    }

    #[test]
    fn edges_report_borders_and_shared_use() {
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let fan = mesh(&points, &[&[0, 1, 2], &[1, 0, 3], &[0, 1, 4]]).unwrap();
        let edges = fan.edges();
        assert_eq!(
            (edges.all.len(), edges.border, edges.non_manifold),
            (7, 6, 1)
        );
    }
}
