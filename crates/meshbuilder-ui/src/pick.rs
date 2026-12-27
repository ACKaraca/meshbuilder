//! Which vertex, edge or face is under the pointer.
//!
//! A face is the first one the ray through the pointer meets. A vertex or an edge is the nearest
//! one on the screen within [`APERTURE`] pixels that no face hides. Every object of the scene
//! hides what is behind it.

use std::sync::{Arc, OnceLock};

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, ObjectId, Result};
use arc_doc::Snapshot;
use arc_geom::view::{Projection, ViewFrame};
use arc_mesh::{MeshBvh, Ray, TriMesh};
use meshbuilder_model::animation::{visible_at, world_matrix_at};
use meshbuilder_model::scene::{self, OBJECT, SceneObject};
use meshbuilder_model::{ComponentId, PolyMesh};

/// How far from the pointer a vertex or an edge is still picked, in pixels.
pub const APERTURE: f64 = 8.0;

/// The part of the distance to a point by which a face may lie in front of it without hiding it:
/// the faces around a vertex pass through it.
pub(crate) const TOUCH: f64 = 1.0e-6;

/// What a click in the viewport picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Whole objects.
    #[default]
    Object,
    /// Vertices.
    Vertex,
    /// Edges.
    Edge,
    /// Faces.
    Face,
}

/// A part of a mesh, by the identifiers that stay the same through edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Component {
    /// A vertex.
    Vertex(ComponentId),
    /// The edge between two vertices, the smaller identifier first.
    Edge([ComponentId; 2]),
    /// A face.
    Face(ComponentId),
}

/// The pointer in a view.
#[derive(Debug, Clone, Copy)]
pub struct Pointer {
    /// The camera.
    pub camera: ViewFrame,
    /// The point under the pointer on the plane through the camera target that faces the eye.
    pub at: Point3,
    /// The pixels that span one unit on that plane.
    pub pixels_per_unit: f64,
    /// Parts behind a face are picked too: the picture shows them.
    pub through: bool,
}

impl Pointer {
    /// The distance of `p` from the eye along the view direction.
    fn depth(&self, p: &Point3) -> f64 {
        -self.camera.world_to_view_point(p).z
    }

    /// The pixels one unit spans at `p`; `None` for a point the camera does not see because it is
    /// too near or behind.
    fn scale(&self, p: &Point3) -> Option<f64> {
        let depth = self.depth(p);
        (depth >= self.camera.near()).then(|| match self.camera.projection() {
            Projection::Perspective { .. } => {
                self.pixels_per_unit * self.depth(&self.camera.target()) / depth
            }
            Projection::Orthographic { .. } => self.pixels_per_unit,
        })
    }

    /// The length one pixel spans at `p`.
    pub(crate) fn pixel_at(&self, p: &Point3) -> Option<f64> {
        self.scale(p).map(|s| 1.0 / s).filter(|l| l.is_finite())
    }

    /// Where `p` shows, in pixels from the middle of the view; `None` for a point the camera
    /// does not see.
    pub(crate) fn on_screen(&self, p: &Point3) -> Option<[f64; 2]> {
        let (view, scale) = (self.camera.world_to_view_point(p), self.scale(p)?);
        Some([view.x * scale, view.y * scale])
    }

    /// The line of sight through `p`: its start, its unit direction and the distance of `p`;
    /// `None` for the eye itself.
    pub(crate) fn sight(&self, p: &Point3) -> Option<(Point3, Vector3, f64)> {
        let start = match self.camera.projection() {
            Projection::Perspective { .. } => self.camera.eye(),
            Projection::Orthographic { .. } => {
                p + self.camera.forward() * (self.camera.near() - self.depth(p))
            }
        };
        let way = p - start;
        let direction = match self.camera.projection() {
            Projection::Perspective { .. } => way.try_normalize(0.0)?,
            Projection::Orthographic { .. } => self.camera.forward(),
        };
        Some((start, direction, way.norm()))
    }
}

/// A mesh of the scene where it stands.
#[derive(Debug)]
pub(crate) struct Placed {
    pub(crate) object: ObjectId,
    pub(crate) mesh: Arc<PolyMesh>,
    pub(crate) points: Vec<Point3>,
    /// The placement turns the faces inside out.
    pub(crate) mirrored: bool,
    /// The edges of the mesh, listed when they are first asked for.
    pub(crate) edges: OnceLock<Vec<[u32; 2]>>,
}

impl Placed {
    /// The face that triangle `index` of the mesh is a part of.
    fn face_of(&self, index: u32) -> Option<ComponentId> {
        let mut end = 0;
        self.mesh.faces().iter().find_map(|(id, corners)| {
            end += self.mesh.triangulate_face(corners).len();
            ((index as usize) < end).then_some(*id)
        })
    }
}

/// The visible meshes of a document, prepared for picking.
#[derive(Debug, Default)]
pub struct Scene {
    meshes: Vec<(Placed, TriMesh)>,
}

/// The search trees over the faces of a [`Scene`].
// shortcut: built for every click, keep them when `arc-mesh` has a tree that owns its mesh.
struct Trees<'a>(Vec<(&'a Placed, MeshBvh<'a>)>);

impl<'a> Trees<'a> {
    /// The first face `ray` meets: the distance, its mesh and the triangle.
    fn first(&self, ray: &Ray) -> Result<Option<(f64, &'a Placed, u32)>> {
        let mut best: Option<(f64, &Placed, u32)> = None;
        for (placed, tree) in &self.0 {
            if let Some(hit) = tree.first_hit(ray)?
                && best.is_none_or(|(distance, _, _)| hit.distance < distance)
            {
                best = Some((hit.distance, *placed, hit.triangle));
            }
        }
        Ok(best)
    }
}

impl Scene {
    /// The meshes of `snapshot` at `frame` as `mode` picks them: whole objects as they are drawn, their
    /// components in the mesh that is edited. An object that cannot be read is not drawn either,
    /// so it is left out.
    ///
    /// # Errors
    /// `doc.type.*` when the types are not registered.
    pub fn read(snapshot: &Snapshot, mode: Mode, frame: i32) -> Result<Self> {
        let objects = snapshot.iter_type(OBJECT)?;
        let meshes =
            objects.filter_map(|(_, object)| place(snapshot, object.id, mode, frame).ok()?);
        Ok(Self {
            meshes: meshes.collect(),
        })
    }

    pub(crate) fn placed(&self) -> impl Iterator<Item = &Placed> {
        self.meshes.iter().map(|(placed, _)| placed)
    }

    fn trees(&self) -> Result<Trees<'_>> {
        let meshes = self.meshes.iter();
        meshes
            .map(|(placed, mesh)| Ok((placed, MeshBvh::build(mesh, &Limits::DEFAULT)?)))
            .collect::<Result<_>>()
            .map(Trees)
    }

    /// The vertex nearest to the pointer on the screen, less those that `skip` names.
    pub(crate) fn vertex_near(
        &self,
        pointer: &Pointer,
        skip: impl Fn(ObjectId, ComponentId) -> bool,
    ) -> Option<Point3> {
        let every = self.placed().flat_map(|p| {
            let found = near(pointer, p, Mode::Vertex).into_iter();
            found.map(|(distance, at, component)| (distance, at, p.object, component))
        });
        every
            .filter(|(_, _, object, component)| {
                matches!(component, Component::Vertex(id) if !skip(*object, *id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, at, ..)| at)
    }

    /// The place on the first face under the pointer.
    ///
    /// # Errors
    /// The errors of `arc-mesh`.
    pub fn surface(&self, pointer: &Pointer) -> Result<Option<(ObjectId, Point3)>> {
        let Some((start, direction, _)) = pointer.sight(&pointer.at) else {
            return Ok(None);
        };
        let hit = self.trees()?.first(&Ray::new(start, direction)?)?;
        Ok(hit.map(|(distance, placed, _)| (placed.object, start + direction * distance)))
    }
}

fn place(
    snapshot: &Snapshot,
    id: ObjectId,
    mode: Mode,
    frame: i32,
) -> Result<Option<(Placed, TriMesh)>> {
    let limits = Limits::DEFAULT;
    if !visible_at(snapshot, id, f64::from(frame))? || SceneObject::of(snapshot, id)?.locked {
        return Ok(None);
    }
    let mesh = if mode == Mode::Object {
        scene::evaluated(snapshot, id, &limits)?.map(|e| Arc::clone(&e.mesh))
    } else {
        scene::mesh_of(snapshot, id, &limits)?
    };
    let Some(mesh) = mesh else {
        return Ok(None);
    };
    let matrix = world_matrix_at(snapshot, id, f64::from(frame))?;
    let triangles = mesh.to_triangles(&matrix, &limits)?;
    if triangles.triangle_count() == 0 {
        return Ok(None);
    }
    let points = mesh.vertices().iter().map(|(_, p)| matrix.point(p));
    let placed = Placed {
        object: id,
        mirrored: matrix.is_mirrored(),
        points: points.collect(),
        mesh,
        edges: OnceLock::new(),
    };
    Ok(Some((placed, triangles)))
}

/// The nearest place to the origin of the screen segment `a`-`b`: its distance and its part of
/// the way from `a` to `b`.
pub(crate) fn nearest(a: [f64; 2], b: [f64; 2]) -> (f64, f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let part = if length > 0.0 {
        (-(a[0] * dx + a[1] * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((a[0] + dx * part).hypot(a[1] + dy * part), part)
}

/// The components of `placed` near the pointer: the distance on the screen, the place in the
/// scene and the component.
pub(crate) fn near(
    pointer: &Pointer,
    placed: &Placed,
    mode: Mode,
) -> Vec<(f64, Point3, Component)> {
    let Some(cursor) = pointer.on_screen(&pointer.at) else {
        return Vec::new();
    };
    let shown: Vec<Option<[f64; 2]>> = placed
        .points
        .iter()
        .map(|p| {
            let [x, y] = pointer.on_screen(p)?;
            Some([x - cursor[0], y - cursor[1]])
        })
        .collect();
    let at = |v: u32| shown.get(v as usize).copied().flatten();
    let vertex = |v: u32| {
        let (id, _) = placed.mesh.vertices().get(v as usize)?;
        Some((*id, *placed.points.get(v as usize)?))
    };
    let edge = |[a, b]: [u32; 2]| {
        // shortcut: an edge that passes the eye is not picked, cut it at the near plane when
        // work inside large models needs it.
        let (distance, part) = nearest(at(a)?, at(b)?);
        let ((a, from), (b, to)) = (vertex(a)?, vertex(b)?);
        // The middle of an edge on the screen is nearer to its near end in the scene.
        let along = match pointer.camera.projection() {
            Projection::Perspective { .. } => {
                let (first, second) = (pointer.depth(&from), pointer.depth(&to));
                part * first / (second + part * (first - second))
            }
            Projection::Orthographic { .. } => part,
        };
        let id = Component::Edge([a.min(b), a.max(b)]);
        Some((distance, from + (to - from) * along, id))
    };
    let mut out: Vec<_> = match mode {
        Mode::Vertex => (0..)
            .zip(placed.mesh.vertices())
            .filter_map(|(v, _)| {
                let ([x, y], (id, point)) = (at(v)?, vertex(v)?);
                Some((x.hypot(y), point, Component::Vertex(id)))
            })
            .collect(),
        Mode::Edge => placed
            .edges
            .get_or_init(|| placed.mesh.edges().all)
            .iter()
            .copied()
            .filter_map(edge)
            .collect(),
        Mode::Object | Mode::Face => Vec::new(),
    };
    out.retain(|(distance, _, _)| *distance <= APERTURE);
    out
}

/// The component under `pointer` and the object it belongs to; only of the object `only` when
/// one is given. [`Mode::Object`] picks nothing.
///
/// # Errors
/// The errors of `arc-mesh`.
pub fn pick(
    scene: &Scene,
    pointer: &Pointer,
    mode: Mode,
    only: Option<ObjectId>,
) -> Result<Option<(ObjectId, Component)>> {
    if mode == Mode::Object {
        return Ok(None);
    }
    let wanted = |object: ObjectId| only.is_none_or(|o| o == object);
    if mode == Mode::Face {
        let Some((start, direction, _)) = pointer.sight(&pointer.at) else {
            return Ok(None);
        };
        return Ok(scene
            .trees()?
            .first(&Ray::new(start, direction)?)?
            .filter(|(_, placed, _)| wanted(placed.object))
            .and_then(|(_, placed, triangle)| {
                Some((placed.object, Component::Face(placed.face_of(triangle)?)))
            }));
    }
    let mut found: Vec<_> = scene
        .placed()
        .filter(|p| wanted(p.object))
        .flat_map(|p| {
            near(pointer, p, mode)
                .into_iter()
                .map(|(distance, point, component)| (distance, point, (p.object, component)))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    if found.is_empty() {
        return Ok(None);
    }
    if pointer.through {
        return Ok(found.first().map(|(_, _, component)| *component));
    }
    let trees = scene.trees()?;
    for (_, point, component) in found {
        let Some((start, direction, distance)) = pointer.sight(&point) else {
            continue;
        };
        if trees
            .first(&Ray::new(start, direction)?)?
            .is_none_or(|(hit, _, _)| hit >= distance * (1.0 - TOUCH))
        {
            return Ok(Some(component));
        }
    }
    Ok(None)
}
