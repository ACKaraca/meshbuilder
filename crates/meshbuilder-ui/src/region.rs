//! What a dragged rectangle picks. Dragged to the right it takes the components that lie inside,
//! dragged to the left also those it touches. Only components of faces that look at the viewer
//! are taken, except on an open mesh, which is seen from both sides.

use std::collections::HashSet;

use arc_base::math::Point3;
use arc_base::{ObjectId, Result};
use arc_doc::Snapshot;
use arc_geom::view::Projection;
use meshbuilder_model::mesh::newell;

use crate::pick::{Component, Mode, Placed, Pointer, placed};

/// A rectangle on the screen between two corners, in pixels from the middle of the view.
#[derive(Debug, Clone, Copy)]
pub struct Region {
    low: [f64; 2],
    high: [f64; 2],
    crossing: bool,
}

impl Region {
    /// The rectangle dragged from `start` to `end`.
    #[must_use]
    pub fn new(start: [f64; 2], end: [f64; 2]) -> Self {
        Self {
            low: [start[0].min(end[0]), start[1].min(end[1])],
            high: [start[0].max(end[0]), start[1].max(end[1])],
            crossing: end[0] < start[0],
        }
    }

    fn holds(&self, [x, y]: [f64; 2]) -> bool {
        let ([x0, y0], [x1, y1]) = (self.low, self.high);
        (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
    }

    /// Whether the segment from `a` to `b` has a point in the rectangle.
    fn meets(&self, a: [f64; 2], b: [f64; 2]) -> bool {
        // The part of the segment between both pairs of sides.
        let (mut from, mut to) = (0.0_f64, 1.0_f64);
        for axis in 0..2 {
            let way = b[axis] - a[axis];
            let (low, high) = (self.low[axis] - a[axis], self.high[axis] - a[axis]);
            if way == 0.0 {
                if low > 0.0 || high < 0.0 {
                    return false;
                }
            } else {
                let (s, t) = (low / way, high / way);
                from = from.max(s.min(t));
                to = to.min(s.max(t));
            }
        }
        from <= to
    }

    /// Whether an outline with one or two corners, or a closed one with more, is picked.
    fn takes(&self, outline: &[[f64; 2]]) -> bool {
        if !self.crossing {
            return outline.iter().all(|p| self.holds(*p));
        }
        let next = || outline.iter().cycle().skip(1);
        // The rectangle can also lie inside the outline: a ray from its corner leaves once.
        let [x, y] = self.low;
        let crossed = outline.iter().zip(next()).filter(|([ax, ay], [bx, by])| {
            (*ay > y) != (*by > y) && x < ax + (bx - ax) * (y - ay) / (by - ay)
        });
        outline.iter().zip(next()).any(|(a, b)| self.meets(*a, *b)) || crossed.count() % 2 == 1
    }
}

/// The components of `placed` in `region`.
// shortcut: a component behind a part of the same or another object is taken as well, test it
// against the depth image when the viewport offers one.
fn inside(placed: &Placed, pointer: &Pointer, mode: Mode, region: &Region) -> Vec<Component> {
    let shown: Vec<Option<[f64; 2]>> = placed.points.iter().map(|p| pointer.on_screen(p)).collect();
    let takes = |corners: &[u32]| {
        let outline: Option<Vec<[f64; 2]>> = corners
            .iter()
            .map(|v| shown.get(*v as usize).copied().flatten())
            .collect();
        outline.is_some_and(|o| region.takes(&o))
    };
    let edges = placed.mesh.edges();
    let open = edges.border > 0;
    let looks_here = |corners: &[u32]| {
        let ring: Vec<Point3> = corners
            .iter()
            .filter_map(|v| placed.points.get(*v as usize).copied())
            .collect();
        let (Some(normal), Some(first)) = (newell(&ring), ring.first()) else {
            return false;
        };
        let sight = match pointer.camera.projection() {
            Projection::Perspective { .. } => first - pointer.camera.eye(),
            Projection::Orthographic { .. } => pointer.camera.forward(),
        };
        (sight.dot(&normal) < 0.0) != placed.mirrored
    };
    let faces = || {
        let every = placed.mesh.faces().iter();
        every.filter(|(_, corners)| open || looks_here(corners))
    };
    let id = |v: u32| placed.mesh.vertices().get(v as usize).map(|(id, _)| *id);
    match mode {
        Mode::Object => Vec::new(),
        Mode::Face => faces()
            .filter(|(_, corners)| takes(corners))
            .map(|(id, _)| Component::Face(*id))
            .collect(),
        Mode::Vertex => {
            let seen: HashSet<u32> = faces().flat_map(|(_, c)| c).copied().collect();
            seen.into_iter()
                .filter(|v| takes(&[*v]))
                .filter_map(|v| Some(Component::Vertex(id(v)?)))
                .collect()
        }
        Mode::Edge => {
            let seen: HashSet<[u32; 2]> = faces()
                .flat_map(|(_, c)| c.iter().zip(c.iter().cycle().skip(1)))
                .map(|(a, b)| [*a.min(b), *a.max(b)])
                .collect();
            seen.into_iter()
                .filter(|edge| takes(edge))
                .filter_map(|[a, b]| {
                    let (a, b) = (id(a)?, id(b)?);
                    Some(Component::Edge([a.min(b), a.max(b)]))
                })
                .collect()
        }
    }
}

/// The components in `region` and the object they belong to: `first` when it has some there,
/// else, unless `only_first`, the object with the most.
///
/// # Errors
/// The errors of the model for an object that cannot be read or placed.
pub fn pick_region(
    snapshot: &Snapshot,
    pointer: &Pointer,
    region: &Region,
    mode: Mode,
    first: Option<ObjectId>,
    only_first: bool,
) -> Result<Option<(ObjectId, Vec<Component>)>> {
    let found = placed(snapshot)?
        .iter()
        .filter(|p| !only_first || Some(p.object) == first)
        .map(|p| (p.object, inside(p, pointer, mode, region)))
        .filter(|(_, components)| !components.is_empty())
        .max_by_key(|(object, components)| (Some(*object) == first, components.len()));
    Ok(found)
}
