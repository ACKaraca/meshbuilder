//! Polygon operations. Each takes a mesh and returns a new one; `operation` is the identifier
//! new components derive theirs from. Faces and vertices an operation leaves in place keep
//! their identifiers, and so does the face that moves or shrinks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};

use crate::error::codes;
use crate::identity::{ComponentId, IdSpace, Inputs};
use crate::mesh::{PolyMesh, newell, sides};

/// The indices of `faces` in `mesh`; every face when the list is empty.
pub(crate) fn select(mesh: &PolyMesh, faces: &[ComponentId]) -> Result<BTreeSet<usize>> {
    if faces.is_empty() {
        return Ok((0..mesh.faces().len()).collect());
    }
    let index: HashMap<ComponentId, usize> =
        mesh.faces().iter().map(|(id, _)| *id).zip(0..).collect();
    faces
        .iter()
        .map(|id| {
            index
                .get(id)
                .copied()
                .ok_or_else(|| Error::new(codes::FACE_NOT_FOUND).with_arg("face", id.to_string()))
        })
        .collect()
}

fn degenerate(face: ComponentId) -> Error {
    Error::new(codes::FACE_DEGENERATE).with_arg("face", face.to_string())
}

fn check_distance(distance: f64, least: f64) -> Result<()> {
    if distance.is_finite() && least >= Tolerance::DEFAULT.linear {
        Ok(())
    } else {
        Err(Error::new(codes::DISTANCE_INVALID))
    }
}

/// Moves `faces` (every face when empty) by `distance` along their normals and closes the gap
/// with one quadrilateral per side of the moved region. Neighboring faces of the list move as
/// one region: a vertex between faces of different directions goes to where the moved planes
/// meet. A negative distance pushes the faces in.
///
/// # Errors
/// `mb.model.distance_invalid`, `mb.model.face_not_found`, `mb.model.face_degenerate` for a face
/// without a normal or a vertex whose faces point in opposite directions, and the errors of
/// [`PolyMesh::new`].
pub fn extrude_faces(
    mesh: &PolyMesh,
    faces: &[ComponentId],
    distance: f64,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    check_distance(distance, distance.abs())?;
    let selected = select(mesh, faces)?;
    // Per vertex of the region: the sum of its face normals and their number.
    let mut moving: BTreeMap<u32, (Vector3, f64, ComponentId)> = BTreeMap::new();
    let mut region_sides: HashSet<[u32; 2]> = HashSet::new();
    let mut kept_vertices: HashSet<u32> = HashSet::new();
    for (index, (id, corners)) in mesh.faces().iter().enumerate() {
        if !selected.contains(&index) {
            kept_vertices.extend(corners);
            continue;
        }
        let normal = newell(&mesh.corner_positions(corners)).ok_or_else(|| degenerate(*id))?;
        for v in corners {
            let entry = moving.entry(*v).or_insert((Vector3::zeros(), 0.0, *id));
            entry.0 += normal;
            entry.1 += 1.0;
        }
        region_sides.extend(sides(corners));
    }
    let on_border = |[a, b]: [u32; 2]| !region_sides.contains(&[b, a]);
    for [a, b] in &region_sides {
        if on_border([*a, *b]) {
            kept_vertices.extend([*a, *b]);
        }
    }

    let mut ids = IdSpace::new(mesh.ids());
    let mut vertices = mesh.vertices().to_vec();
    let mut moved: HashMap<u32, u32> = HashMap::new();
    for (v, (sum, count, face)) in moving {
        let Some((id, position)) = mesh.vertices().get(v as usize).copied() else {
            continue;
        };
        // With unit normals n, this offset o has o · n = distance on average over the faces.
        let square = sum.norm_squared();
        if square <= Tolerance::DEFAULT.linear {
            return Err(degenerate(face));
        }
        let target = position + sum * (distance * count / square);
        if kept_vertices.contains(&v) {
            moved.insert(v, u32::try_from(vertices.len()).unwrap_or(u32::MAX));
            vertices.push((ids.derive(operation, Inputs::Ordered(&[id]), 0)?, target));
        } else if let Some(vertex) = vertices.get_mut(v as usize) {
            vertex.1 = target;
        }
    }
    let after = |v: u32| moved.get(&v).copied().unwrap_or(v);
    let vertex_id = |v: u32| {
        mesh.vertices()
            .get(v as usize)
            .map_or(ComponentId(0), |(id, _)| *id)
    };
    let mut out = Vec::with_capacity(mesh.faces().len());
    let mut walls = Vec::new();
    for (index, (id, corners)) in mesh.faces().iter().enumerate() {
        if !selected.contains(&index) {
            out.push((*id, corners.clone()));
            continue;
        }
        out.push((*id, corners.iter().map(|v| after(*v)).collect()));
        for [a, b] in sides(corners).filter(|side| on_border(*side)) {
            let from = [*id, vertex_id(a), vertex_id(b)];
            let wall = ids.derive(operation, Inputs::Ordered(&from), 0)?;
            walls.push((wall, vec![a, b, after(b), after(a)]));
        }
    }
    out.append(&mut walls);
    PolyMesh::new(vertices, out, limits)
}

/// Moves `vertices` and the corners of `faces` (every vertex when both are empty) by `offset`.
///
/// # Errors
/// `mb.model.vertex_not_found`, `mb.model.face_not_found` and the errors of [`PolyMesh::new`],
/// such as `mb.model.mesh_invalid` for a position that is not finite.
pub fn move_components(
    mesh: &PolyMesh,
    vertices: &[ComponentId],
    faces: &[ComponentId],
    offset: Vector3,
    limits: &Limits,
) -> Result<PolyMesh> {
    let mut wanted: HashSet<ComponentId> = vertices.iter().copied().collect();
    let mut corners: HashSet<u32> = HashSet::new();
    if !faces.is_empty() {
        for index in select(mesh, faces)? {
            corners.extend(mesh.faces().get(index).into_iter().flat_map(|(_, c)| c));
        }
    }
    let every = vertices.is_empty() && faces.is_empty();
    let moved = (0..)
        .zip(mesh.vertices())
        .map(|(index, (id, position))| {
            let moves = wanted.remove(id) || corners.contains(&index) || every;
            (*id, if moves { position + offset } else { *position })
        })
        .collect();
    if let Some(id) = wanted.iter().min() {
        return Err(Error::new(codes::VERTEX_NOT_FOUND).with_arg("vertex", id.to_string()));
    }
    PolyMesh::new(moved, mesh.faces().to_vec(), limits)
}

/// Shrinks each of `faces` (every face when empty) in its plane, every side by `distance`, and
/// surrounds it with one quadrilateral per side.
///
/// # Errors
/// `mb.model.distance_invalid` for a distance that is not positive, `mb.model.face_not_found`,
/// `mb.model.face_degenerate` for a face without a normal or with a side folded back on the one
/// before, `mb.model.inset_too_large` when a side would vanish, and the errors of
/// [`PolyMesh::new`].
pub fn inset_faces(
    mesh: &PolyMesh,
    faces: &[ComponentId],
    distance: f64,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    check_distance(distance, distance)?;
    let selected = select(mesh, faces)?;
    let mut ids = IdSpace::new(mesh.ids());
    let mut vertices = mesh.vertices().to_vec();
    let mut out = mesh.faces().to_vec();
    for index in selected {
        let Some((id, corners)) = mesh.faces().get(index) else {
            continue;
        };
        let inner = inset_outline(&mesh.corner_positions(corners), *id, distance)?;
        let first = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
        for (v, position) in corners.iter().zip(inner) {
            let source = mesh.vertices().get(*v as usize).map_or(*id, |(id, _)| *id);
            let vertex = ids.derive(operation, Inputs::Ordered(&[*id, source]), 0)?;
            vertices.push((vertex, position));
        }
        let ring: Vec<u32> = (first..).take(corners.len()).collect();
        for (side, ([a, b], [ia, ib])) in (1..).zip(sides(corners).zip(sides(&ring))) {
            let wall = ids.derive(operation, Inputs::Ordered(&[*id]), side)?;
            out.push((wall, vec![a, b, ib, ia]));
        }
        if let Some(face) = out.get_mut(index) {
            face.1 = ring;
        }
    }
    PolyMesh::new(vertices, out, limits)
}

/// The corners of the outline `positions` with every side moved inward by `distance`.
fn inset_outline(positions: &[Point3], face: ComponentId, distance: f64) -> Result<Vec<Point3>> {
    let normal = newell(positions).ok_or_else(|| degenerate(face))?;
    let next = || positions.iter().cycle().skip(1);
    let directions = positions
        .iter()
        .zip(next())
        .map(|(a, b)| {
            (b - a)
                .try_normalize(Tolerance::DEFAULT.linear)
                .ok_or_else(|| degenerate(face))
        })
        .collect::<Result<Vec<Vector3>>>()?;
    let before = directions
        .iter()
        .cycle()
        .skip(directions.len().saturating_sub(1));
    let inner = positions
        .iter()
        .zip(before.zip(&directions))
        .map(|(p, (before, after))| {
            // The inward directions of the two sides; their miter meets both moved sides.
            let (m, n) = (normal.cross(before), normal.cross(after));
            let opening = 1.0 + m.dot(&n);
            if opening <= Tolerance::DEFAULT.angular {
                return Err(degenerate(face));
            }
            Ok(p + (m + n) * (distance / opening))
        })
        .collect::<Result<Vec<Point3>>>()?;
    // shortcut: only sides that vanish or turn around are found; a narrow neck of a concave face
    // can still cross itself, upgrade to a polygon offset when faces of that kind are common.
    let vanishes = inner
        .iter()
        .zip(inner.iter().cycle().skip(1))
        .zip(&directions)
        .any(|((a, b), direction)| (b - a).dot(direction) <= Tolerance::DEFAULT.linear);
    if vanishes {
        return Err(Error::new(codes::INSET_TOO_LARGE).with_arg("face", face.to_string()));
    }
    Ok(inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::Primitive;
    use crate::transform::Matrix;

    const LIMITS: Limits = Limits::STRICT;

    fn cube() -> PolyMesh {
        Primitive::Box {
            width: 2.0,
            depth: 2.0,
            height: 2.0,
        }
        .mesh(1, &LIMITS)
        .unwrap()
    }

    /// The face of `mesh` whose normal is `direction`.
    fn facing(mesh: &PolyMesh, direction: [f64; 3]) -> ComponentId {
        let direction = Vector3::from(direction);
        let found = mesh.faces().iter().find(|(_, corners)| {
            let normal = newell(&mesh.corner_positions(corners)).unwrap();
            normal.dot(&direction) > 0.999
        });
        found.unwrap().0
    }

    fn volume(mesh: &PolyMesh) -> f64 {
        let edges = mesh.edges();
        assert_eq!((edges.border, edges.non_manifold), (0, 0), "not closed");
        let triangles = mesh.to_triangles(&Matrix::identity(), &LIMITS).unwrap();
        arc_mesh::measure::volume(&triangles, &LIMITS).unwrap()
    }

    fn assert_near(found: f64, wanted: f64) {
        assert!((found - wanted).abs() < 1e-9, "{found} is not {wanted}");
    }

    #[test]
    fn extruding_one_face_adds_a_closed_step() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let out = extrude_faces(&cube, &[top], 0.5, 2, &LIMITS).unwrap();
        assert_near(volume(&out), 8.0 + 4.0 * 0.5);
        assert_eq!((out.vertices().len(), out.faces().len()), (12, 10));
        // Every old identifier is still there and the untouched faces have their old corners.
        assert_eq!(out.vertices()[..8], cube.vertices()[..]);
        for (old, new) in cube.faces().iter().zip(out.faces()) {
            assert_eq!(old.0, new.0);
            assert_eq!(old == new, old.0 != top);
        }
        let inward = extrude_faces(&cube, &[top], -0.5, 2, &LIMITS).unwrap();
        assert_near(volume(&inward), 8.0 - 4.0 * 0.5);
    }

    #[test]
    fn a_region_moves_as_one_and_its_planes_stay_parallel() {
        let cube = cube();
        let region = [
            facing(&cube, [0.0, 0.0, 1.0]),
            facing(&cube, [1.0, 0.0, 0.0]),
        ];
        let out = extrude_faces(&cube, &region, 1.0, 2, &LIMITS).unwrap();
        for (face, axis) in region.iter().zip([2, 0]) {
            let (_, corners) = out.faces().iter().find(|(id, _)| id == face).unwrap();
            for p in out.corner_positions(corners) {
                assert_near(p[axis], 2.0);
            }
        }
        // Six border sides of the two-face region, not eight.
        assert_eq!(out.faces().len(), 6 + 6);
        // All faces of a closed body: nothing to close, every identifier stays.
        let grown = extrude_faces(&cube, &[], 1.0, 2, &LIMITS).unwrap();
        assert_near(volume(&grown), 64.0);
        assert!(grown.ids().eq(cube.ids()));
    }

    #[test]
    fn inset_keeps_the_face_and_its_plane() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let out = inset_faces(&cube, &[top], 0.25, 2, &LIMITS).unwrap();
        assert_near(volume(&out), 8.0);
        assert_eq!(out.faces().len(), 10);
        let (_, corners) = out.faces().iter().find(|(id, _)| *id == top).unwrap();
        let p = out.corner_positions(corners);
        assert_near((p[1] - p[0]).norm(), 1.5);
        assert_near((p[2] - p[1]).norm(), 1.5);
        // Inset, then extrude the same face: the identifier still names it.
        let step = extrude_faces(&out, &[top], 1.0, 3, &LIMITS).unwrap();
        assert_near(volume(&step), 8.0 + 1.5 * 1.5);
    }

    #[test]
    fn impossible_requests_are_refused() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let code = |r: Result<PolyMesh>| r.unwrap_err().code();
        for distance in [0.0, f64::NAN, f64::INFINITY, 1e-9] {
            let out = extrude_faces(&cube, &[top], distance, 2, &LIMITS);
            assert_eq!(code(out), "mb.model.distance_invalid");
        }
        let negative = inset_faces(&cube, &[top], -0.1, 2, &LIMITS);
        assert_eq!(code(negative), "mb.model.distance_invalid");
        let large = inset_faces(&cube, &[top], 1.0, 2, &LIMITS);
        assert_eq!(code(large), "mb.model.inset_too_large");
        let unknown = extrude_faces(&cube, &[ComponentId(5)], 1.0, 2, &LIMITS);
        assert_eq!(code(unknown), "mb.model.face_not_found");
    }

    #[test]
    fn the_same_operation_gives_the_same_identifiers() {
        let cube = cube();
        let ids = |operation| {
            let out = inset_faces(&cube, &[], 0.1, operation, &LIMITS).unwrap();
            out.ids().collect::<Vec<_>>()
        };
        assert_eq!(ids(2), ids(2));
        assert_ne!(ids(2), ids(3));
    }
}
