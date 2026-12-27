//! Extruding faces.

use std::collections::{BTreeMap, HashMap, HashSet};

use arc_base::math::Vector3;
use arc_base::{Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{check_length, degenerate, faces_or_all, normal};
use crate::edit::Edit;
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// Moves faces along their normals and closes the gap with one quadrilateral per side.
/// Neighboring faces move as one region: a vertex between faces of different directions goes to
/// where the moved planes meet.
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
        let mut edit = Edit::new(mesh, operation);
        let regions: Vec<Vec<usize>> = if self.individual {
            selected.iter().map(|f| vec![*f]).collect()
        } else {
            vec![selected.iter().copied().collect()]
        };
        // A vertex stays when something that does not move holds on to it.
        let mut held: HashSet<u32> = HashSet::new();
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if self.individual || !selected.contains(&index) {
                held.extend(corners);
            }
        }
        for region in regions {
            extrude(&mut edit, &region, distance, &held)?;
        }
        let picked = Selection::of_faces(
            selected
                .iter()
                .filter_map(|f| mesh.faces().get(*f).map(|(id, _)| *id)),
        );
        Ok(Changed::new(edit.finish(limits)?, picked))
    }
}

fn extrude(
    edit: &mut Edit<'_>,
    region: &[usize],
    distance: f64,
    held: &HashSet<u32>,
) -> Result<()> {
    let mesh = edit.source();
    let faces = || {
        region
            .iter()
            .filter_map(|f| Some((*f, mesh.faces().get(*f)?)))
    };
    // Per vertex of the region: the sum of its face normals, their number and one of the faces.
    let mut moving: BTreeMap<u32, (Vector3, f64, _)> = BTreeMap::new();
    let mut inner: HashSet<[u32; 2]> = HashSet::new();
    for (_, face) in faces() {
        let direction = normal(mesh, face)?;
        for v in &face.1 {
            let entry = moving.entry(*v).or_insert((Vector3::zeros(), 0.0, face.0));
            entry.0 += direction;
            entry.1 += 1.0;
        }
        inner.extend(sides(&face.1));
    }
    let border = |[a, b]: [u32; 2]| !inner.contains(&[b, a]);
    let on_border: HashSet<u32> = inner
        .iter()
        .filter(|s| border(**s))
        .flatten()
        .copied()
        .collect();
    let mut after: HashMap<u32, u32> = HashMap::new();
    for (v, (sum, count, face)) in moving {
        // With unit normals n, this offset o has o · n = distance on average over the faces.
        let square = sum.norm_squared();
        if square <= Tolerance::DEFAULT.linear {
            return Err(degenerate(face));
        }
        let target = edit.position(v) + sum * (distance * count / square);
        if held.contains(&v) || on_border.contains(&v) {
            // Without a neighbor in the region the face tells its copies of a vertex apart.
            let from = [edit.vertex_id(v), face];
            let from = if region.len() == 1 {
                &from[..]
            } else {
                &from[..1]
            };
            after.insert(v, edit.vertex(Inputs::Ordered(from), 0, target)?);
        } else {
            edit.set_position(v, target);
        }
    }
    let after = |v: u32| after.get(&v).copied().unwrap_or(v);
    for (index, (id, corners)) in faces() {
        for [a, b] in sides(corners).filter(|side| border(*side)) {
            let from = [*id, edit.vertex_id(a), edit.vertex_id(b)];
            let wall = vec![a, b, after(b), after(a)];
            edit.face(Some(index), Inputs::Ordered(&from), 0, wall)?;
        }
        for [a, b] in sides(corners) {
            edit.mark([a, b], [after(a), after(b)]);
        }
        edit.set_corners(index, corners.iter().map(|v| after(*v)).collect());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{assert_near, cube, facing, refused, run, volume};
    use super::*;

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
    fn impossible_distances_are_refused() {
        let cube = cube();
        for distance in [0.0, f64::NAN, f64::INFINITY, 1e-9] {
            let code = refused(&by(distance), &cube, &Selection::default());
            assert_eq!(code, "mb.model.distance_invalid");
        }
    }
}
