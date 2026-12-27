//! Extruding faces.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::Vector3;
use arc_base::{Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::outline::{Parts, offset};
use super::{check_length, degenerate, faces_or_all, normal};
use crate::edit::{Edit, Links};
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// Moves faces along their normals and closes the gap with one quadrilateral per side.
/// Neighboring faces move as one region: a vertex between faces of different directions goes to
/// where the moved planes meet. A sheet with nothing beside it becomes a closed body.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExtrudeFaces {
    /// How far the faces move; a negative distance pushes them in.
    pub distance: Length,
    /// Every face moves on its own instead of with its neighbors.
    pub individual: bool,
}

impl Default for ExtrudeFaces {
    fn default() -> Self {
        Self {
            distance: Length(0.25),
            individual: false,
        }
    }
}

impl Operation for ExtrudeFaces {
    const NAME: &'static str = "extrude_faces";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Along("distance"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let distance = self.distance.0;
        check_length(distance)?;
        let selected = faces_or_all(mesh, picked);
        let parts = Parts::of(mesh, &selected, |_| self.individual);
        let sheets = sheets(mesh, &selected, &parts);
        let mut edit = Edit::new(mesh, operation);
        // A vertex stays when something that does not move holds on to it.
        let mut held: HashSet<u32> = HashSet::new();
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if !selected.contains(&index) || is_sheet(&sheets, &parts, index) {
                held.extend(corners);
            }
        }
        let after = place(&mut edit, &selected, &parts, held, distance)?;
        for index in &selected {
            let Some((id, corners)) = mesh.faces().get(*index) else {
                continue;
            };
            let sheet = is_sheet(&sheets, &parts, *index);
            // A sheet pushed back turns over, so that the body still looks out.
            let wound = |mut ring: Vec<u32>| {
                if sheet && distance < 0.0 {
                    ring.reverse();
                }
                ring
            };
            let after = |v: u32| {
                let part = parts.corner.get(&(*index, v)).copied().unwrap_or(*index);
                after.get(&(v, part)).copied().unwrap_or(v)
            };
            for [a, b] in sides(corners) {
                if !parts.inner.contains(&[a, b]) {
                    let from = [*id, edit.vertex_id(a), edit.vertex_id(b)];
                    let wall = wound(vec![a, b, after(b), after(a)]);
                    edit.face(Some(*index), Inputs::Ordered(&from), 0, wall)?;
                }
                edit.mark([a, b], [after(a), after(b)]);
            }
            if sheet {
                let mut back = corners.clone();
                back.reverse();
                edit.face(Some(*index), Inputs::Ordered(&[*id]), 0, wound(back))?;
            }
            let ring = corners.iter().map(|v| after(*v)).collect();
            edit.set_corners(*index, wound(ring));
        }
        let faces = selected.iter().filter_map(|f| mesh.faces().get(*f));
        let picked = Selection::of_faces(faces.map(|(id, _)| *id));
        Ok(Changed::new(edit.finish(limits)?, picked))
    }
}

/// The regions that end only at borders of the mesh. Closed ones are not among them.
fn sheets(mesh: &PolyMesh, faces: &BTreeSet<usize>, parts: &Parts) -> BTreeSet<usize> {
    let links = Links::of(mesh);
    let (mut open, mut joined) = (BTreeSet::new(), BTreeSet::new());
    for face in faces {
        let Some((_, corners)) = mesh.faces().get(*face) else {
            continue;
        };
        for side in sides(corners).filter(|side| !parts.inner.contains(side)) {
            let to = if links.at_edge(side).len() == 1 {
                &mut open
            } else {
                &mut joined
            };
            to.extend(parts.region.get(face));
        }
    }
    &open - &joined
}

fn is_sheet(sheets: &BTreeSet<usize>, parts: &Parts, face: usize) -> bool {
    parts.region.get(&face).is_some_and(|r| sheets.contains(r))
}

/// Moves the vertices of the `selected` faces: in place where nothing is left behind, otherwise
/// as copies, which are returned by the vertex and the part of the faces around it.
fn place(
    edit: &mut Edit<'_>,
    selected: &BTreeSet<usize>,
    parts: &Parts,
    mut held: HashSet<u32>,
    distance: f64,
) -> Result<HashMap<(u32, usize), u32>> {
    let mesh = edit.source();
    // Per vertex and part: the normals of its faces, one per corner.
    let mut moving: BTreeMap<(u32, usize), Vec<Vector3>> = BTreeMap::new();
    for index in selected {
        let Some(face) = mesh.faces().get(*index) else {
            continue;
        };
        let direction = normal(mesh, face)?;
        for v in &face.1 {
            let part = parts.corner.get(&(*index, *v)).copied().unwrap_or(*index);
            moving.entry((*v, part)).or_default().push(direction);
        }
        for side in sides(&face.1).filter(|side| !parts.inner.contains(side)) {
            held.extend(side);
        }
    }
    let mut last = None;
    for (v, _) in moving.keys() {
        // Two parts that meet at a vertex come apart there.
        if last == Some(*v) {
            held.insert(*v);
        }
        last = Some(*v);
    }
    let mut after = HashMap::new();
    for ((v, part), normals) in moving {
        let way = offset(&normals);
        let face = mesh.faces().get(part).map(|(id, _)| *id);
        let face = face.unwrap_or(crate::identity::ComponentId(0));
        if way.norm() <= Tolerance::DEFAULT.linear {
            return Err(degenerate(face));
        }
        let target = edit.position(v) + way * distance;
        if held.contains(&v) {
            let from = [edit.vertex_id(v), face];
            let copy = edit.vertex(Inputs::Ordered(&from), 0, target)?;
            after.insert((v, part), copy);
        } else {
            edit.set_position(v, target);
        }
    }
    Ok(after)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{
        assert_near, counts, cube, facing, polygons, refused, run, sheet, sphere, volume,
    };
    use super::*;
    use crate::identity::ComponentId;

    fn by(distance: f64) -> ExtrudeFaces {
        ExtrudeFaces {
            distance: Length(distance),
            individual: false,
        }
    }

    #[test]
    fn extruding_one_face_adds_a_closed_step() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let picked = Selection::of_faces([top]);
        let out = run(&by(0.5), &cube, &picked);
        assert_eq!(out.picked, picked);
        let out = out.mesh;
        assert_near(volume(&out), 8.0 + 4.0 * 0.5);
        assert_eq!((out.vertices().len(), out.faces().len()), (12, 10));
        // Every old identifier is still there and the untouched faces have their old corners.
        assert_eq!(out.vertices()[..8], cube.vertices()[..]);
        for (old, new) in cube.faces().iter().zip(out.faces()) {
            assert_eq!(old.0, new.0);
            assert_eq!(old == new, old.0 != top);
        }
        assert_near(volume(&run(&by(-0.5), &cube, &picked).mesh), 8.0 - 2.0);
    }

    #[test]
    fn a_region_moves_as_one_and_its_planes_stay_parallel() {
        let cube = cube();
        let region = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]].map(|d| facing(&cube, d));
        let out = run(&by(1.0), &cube, &Selection::of_faces(region)).mesh;
        for (face, axis) in region.iter().zip([2, 0]) {
            let (_, corners) = out.faces().iter().find(|(id, _)| id == face).unwrap();
            for p in out.corner_positions(corners) {
                assert_near(p[axis], 2.0);
            }
        }
        // Six border sides of the two-face region, not eight.
        assert_eq!(out.faces().len(), 6 + 6);
        // All faces of a closed body: nothing to close, every identifier stays.
        let grown = run(&by(1.0), &cube, &Selection::default()).mesh;
        assert_near(volume(&grown), 64.0);
        assert!(grown.ids().eq(cube.ids()));
    }

    #[test]
    fn faces_on_their_own_get_walls_on_every_side() {
        let cube = cube();
        let alone = ExtrudeFaces {
            individual: true,
            ..by(1.0)
        };
        let out = run(&alone, &cube, &Selection::default()).mesh;
        assert_eq!((out.vertices().len(), out.faces().len()), (8 + 24, 6 + 24));
    }

    #[test]
    fn a_sheet_becomes_a_body_that_looks_out_whichever_way_it_goes() {
        for distance in [0.5, -0.5] {
            for (n, vertices, faces) in [(1, 8, 6), (3, 32, 18 + 12)] {
                let out = run(&by(distance), &sheet(n), &Selection::default()).mesh;
                assert_eq!(counts(&out), (vertices, faces, 0));
                assert_near(volume(&out), f64::from(n * n) * 0.5);
            }
        }
        // An L: concave, one face.
        let ell = [[0, 0], [2, 0], [2, 1], [1, 1], [1, 2], [0, 2]];
        let ell = ell.map(|[x, y]| [f64::from(x), f64::from(y), 0.0]);
        let ell = polygons(&ell, &[(0..6).collect()]);
        assert_near(
            volume(&run(&by(1.0), &ell, &Selection::default()).mesh),
            3.0,
        );
    }

    #[test]
    fn regions_with_a_hole_and_regions_that_touch_at_a_vertex_stay_closed() {
        let slab = run(&by(1.0), &sheet(3), &Selection::default());
        let face = |n: usize| slab.mesh.faces()[n].0;
        let ring = Selection::of_faces((0..9).filter(|n| *n != 4).map(face));
        let out = run(&by(1.0), &slab.mesh, &ring).mesh;
        assert_near(volume(&out), 9.0 + 8.0);
        assert_eq!(out.faces().len(), slab.mesh.faces().len() + 12 + 4);
        let checkers: Vec<ComponentId> = (0..9).step_by(2).map(face).collect();
        let out = run(&by(1.0), &slab.mesh, &Selection::of_faces(checkers)).mesh;
        assert_near(volume(&out), 9.0 + 5.0);
    }

    #[test]
    fn the_number_of_faces_at_a_vertex_does_not_tilt_the_planes() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let split = crate::tools::subdivide::Subdivide::default();
        let split = run(&split, &cube, &Selection::of_faces([top])).mesh;
        assert_near(
            volume(&run(&by(1.0), &split, &Selection::default()).mesh),
            64.0,
        );
        let sphere = sphere();
        let grown = run(&by(0.1), &sphere, &Selection::default()).mesh;
        assert_eq!(counts(&grown), counts(&sphere));
        let growth = volume(&grown) / volume(&sphere);
        // The faces lie a little nearer to the center than the vertices.
        assert!((1.331..1.36).contains(&growth), "{growth}");
    }

    #[test]
    fn impossible_distances_are_refused() {
        let cube = cube();
        for distance in [0.0, f64::NAN, f64::INFINITY, 1e-9] {
            let code = refused(&by(distance), &cube, &Selection::default());
            assert_eq!(code, "mb.model.distance_invalid");
        }
    }
}
