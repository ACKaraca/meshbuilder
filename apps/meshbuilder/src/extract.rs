//! What the viewport draws of a scene object: its faces shaded and its edges as lines, both
//! placed by the object and its parents.

use arc_base::math::{Point3, Vector3};
use arc_base::{Cancel, Color, Limits, ObjectId, Result, Tolerance};
use arc_doc::events::Changes;
use arc_doc::{Object, Snapshot};
use arc_gpu::Extraction;
use arc_gpu::scene::{
    LineItem, LinePath, LineStyle, LineWidth, MeshInstance, MeshItem, RenderItem,
};
use arc_mesh::NormalWeighting;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::mesh::newell;
use meshbuilder_model::scene::{self, MESH, OBJECT, SceneObject};
use meshbuilder_model::transform::Matrix;

/// The color of faces (sRGB).
const FACE: [u8; 4] = [176, 180, 188, 255];
/// The color of edges (sRGB).
const EDGE: [u8; 4] = [30, 34, 40, 255];
/// The width of edges in pixels.
const EDGE_PX: f32 = 1.5;
/// The most edges drawn of one object.
// shortcut: a denser mesh shows no edges, draw them in the shader when dense meshes are common.
const MAX_EDGES: usize = 100_000;
/// How far edges are drawn in front of the faces, as a part of the size of the object: lines and
/// faces have the same depth otherwise and hide each other in patches.
// shortcut: a fixed part shows as a gap in close-ups and still hides some line ends, use the depth
// allowance for lines once arc-gpu has it (arc-core#158).
const EDGE_LIFT: f64 = 2.0e-3;

/// The offset of `to` from `from` as GPU coordinates.
#[allow(
    clippy::cast_possible_truncation,
    reason = "render data is f32 relative to an origin"
)]
fn offset(from: &Point3, to: &Point3) -> [f32; 3] {
    let d = to - from;
    [d.x as f32, d.y as f32, d.z as f32]
}

/// The placed vertices of `mesh`, moved off the surface by [`EDGE_LIFT`].
fn lifted(mesh: &PolyMesh, matrix: &Matrix) -> Vec<Point3> {
    let mut points: Vec<Point3> = mesh
        .vertices()
        .iter()
        .map(|(_, p)| matrix.point(p))
        .collect();
    let mut normals = vec![Vector3::zeros(); points.len()];
    let out = if matrix.is_mirrored() { -1.0 } else { 1.0 };
    for (_, corners) in mesh.faces() {
        let around: Vec<Point3> = corners
            .iter()
            .filter_map(|c| points.get(*c as usize).copied())
            .collect();
        if let Some(normal) = newell(&around) {
            for corner in corners {
                if let Some(sum) = normals.get_mut(*corner as usize) {
                    *sum += normal * out;
                }
            }
        }
    }
    let Some(first) = points.first().copied() else {
        return points;
    };
    let (low, high) = points
        .iter()
        .fold((first, first), |(low, high), p| (low.inf(p), high.sup(p)));
    let lift = (high - low).norm() * EDGE_LIFT;
    for (point, normal) in points.iter_mut().zip(&normals) {
        // No direction where the faces around a vertex cancel out: it stays on the surface.
        *point += normal.try_normalize(0.0).unwrap_or_default() * lift;
    }
    points
}

/// The render data of the scene object `object`; an object without a mesh draws nothing.
///
/// # Errors
/// The errors of the model for an invalid object or mesh, and those of `arc-mesh`.
pub fn extract(snapshot: &Snapshot, object: &Object, _: &Cancel) -> Result<Extraction> {
    let limits = Limits::DEFAULT;
    let mut extraction = Extraction::default();
    let Some(mesh) = scene::mesh_of(snapshot, object.id, &limits)? else {
        return Ok(extraction);
    };
    let matrix = scene::world_matrix(snapshot, object.id)?;
    let origin = matrix.point(&Point3::origin());
    let tolerance = Tolerance::DEFAULT;
    // Two neighbors of a round surface differ by the tessellation angle; twice that still smooths
    // them and keeps the corners of a box sharp.
    let triangles = mesh.to_triangles(&matrix, &limits)?.with_normals(
        NormalWeighting::Angle,
        2.0 * tolerance.tessellation_angle,
        &tolerance,
        &limits,
    )?;
    if triangles.triangle_count() == 0 {
        return Ok(extraction);
    }
    let geometry = extraction.add_geometry(triangles, origin);
    extraction.items.push(RenderItem::Mesh(MeshItem {
        geometry,
        origin,
        instances: vec![MeshInstance::new(Color::from_srgb8(FACE))],
    }));
    let edges = mesh.edges().all;
    if edges.len() <= MAX_EDGES {
        let points = lifted(&mesh, &matrix);
        let paths: Vec<LinePath> = edges
            .iter()
            .map(|edge| LinePath {
                points: edge
                    .iter()
                    .filter_map(|v| points.get(*v as usize))
                    .map(|p| offset(&origin, p))
                    .collect(),
                closed: false,
            })
            .collect();
        extraction.items.push(RenderItem::Lines(LineItem {
            origin,
            paths,
            style: LineStyle::round(LineWidth::Screen(EDGE_PX)),
            color: Color::from_srgb8(EDGE),
        }));
    }
    Ok(extraction)
}

/// The scene objects to draw again after `changes`: every object of a changed mesh and everything
/// below a changed object.
#[must_use]
pub fn dependents(snapshot: &Snapshot, changes: &Changes) -> Vec<ObjectId> {
    let Changes::Listed(types) = changes else {
        return Vec::new();
    };
    let changed = |wanted: &str| {
        types
            .iter()
            .filter(|(key, _)| key.as_str() == wanted)
            .flat_map(|(_, groups)| groups.modified.iter().chain(&groups.recreated))
            .copied()
            .collect::<std::collections::BTreeSet<ObjectId>>()
    };
    let meshes = changed(MESH);
    let mut out = scene::with_descendants(snapshot, changed(OBJECT)).unwrap_or_default();
    if let Ok(objects) = snapshot.iter_type(OBJECT)
        && !meshes.is_empty()
    {
        out.extend(
            objects
                .filter(|(_, o)| {
                    SceneObject::read(&o.values)
                        .ok()
                        .and_then(|o| o.mesh)
                        .is_some_and(|mesh| meshes.contains(&mesh))
                })
                .map(|(_, o)| o.id),
        );
    }
    out
}
