//! Splitting faces into quadrilaterals.

use std::collections::BTreeSet;

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::faces_or_all;
use super::outline::check_shared;
use crate::edit::{Edit, key, middle};
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// Splits each face into one quadrilateral per corner, which meet in the middle of the face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Subdivide {
    /// How often the faces are split.
    #[schemars(range(min = 1, max = 6))]
    pub levels: u32,
}

impl Default for Subdivide {
    fn default() -> Self {
        Self { levels: 1 }
    }
}

impl Operation for Subdivide {
    const NAME: &'static str = "subdivide";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let mut out = Changed::new(mesh.clone(), picked.clone());
        for level in 0..self.levels.clamp(1, 6) {
            let seed = operation.wrapping_add(level.into());
            // Apart from the identifiers of the levels, which count up from the operation.
            triangulate(&mut out, !seed, limits)?;
            let faces = faces_or_all(&out.mesh, &out.picked);
            out = split(&out.mesh, &faces, seed, limits)?;
        }
        Ok(out)
    }
}

/// The point in which the parts of a face meet: the average of the corners, or the center of the
/// area where a concave face does not surround the first; `None` when neither can be joined to
/// every side.
pub(crate) fn center(mesh: &PolyMesh, corners: &[u32]) -> Option<Point3> {
    let points = mesh.corner_positions(corners);
    let average = middle(&points);
    let Some(up) = newell(&points) else {
        return Some(average);
    };
    let sees = |center: &Point3| {
        let next = points.iter().cycle().skip(1);
        points.iter().zip(next).all(|(a, b)| {
            let area = (b - a).cross(&(center - a)).dot(&up);
            area > Tolerance::DEFAULT.linear * (b - a).norm()
        })
    };
    if corners.len() < 4 || sees(&average) {
        return Some(average);
    }
    let triangles = mesh.triangulate_face(corners).into_iter();
    let (mut sum, mut whole) = (Vector3::zeros(), 0.0);
    for p in triangles.map(|t| mesh.corner_positions(&t)) {
        if let &[a, b, c] = p.as_slice() {
            let area = (b - a).cross(&(c - a)).dot(&up);
            sum += (middle(&[a, b, c]) - average) * area;
            whole += area;
        }
    }
    Some(average + sum / whole).filter(sees)
}

/// Cuts the picked faces that have no usable middle into triangles, which have one.
pub(crate) fn triangulate(out: &mut Changed, operation: u128, limits: &Limits) -> Result<()> {
    let mesh = &out.mesh;
    let mut faces = faces_or_all(mesh, &out.picked);
    let corners = |f: usize| mesh.faces().get(f).map(|(_, corners)| corners);
    faces.retain(|f| corners(*f).is_some_and(|c| center(mesh, c).is_none()));
    if faces.is_empty() {
        return Ok(());
    }
    let mut edit = Edit::new(mesh, operation);
    for index in faces {
        let Some((id, corners)) = mesh.faces().get(index) else {
            continue;
        };
        for (ordinal, part) in (0..).zip(mesh.triangulate_face(corners)) {
            let made = edit.face(Some(index), Inputs::Ordered(&[*id]), ordinal, part.to_vec())?;
            if out.picked.faces.contains(id) {
                out.picked.faces.insert(made);
            }
        }
        edit.remove(index);
    }
    let after = edit.finish(limits)?;
    check_shared(mesh, &after)?;
    *out = Changed::new(after, std::mem::take(&mut out.picked));
    Ok(())
}

fn split(
    mesh: &PolyMesh,
    faces: &BTreeSet<usize>,
    operation: u128,
    limits: &Limits,
) -> Result<Changed> {
    let mut edit = Edit::new(mesh, operation);
    let mut on = std::collections::BTreeMap::new();
    let mut made: Vec<ComponentId> = Vec::new();
    for index in faces {
        let Some((id, corners)) = mesh.faces().get(*index) else {
            continue;
        };
        for [a, b] in sides(corners) {
            if let std::collections::btree_map::Entry::Vacant(slot) = on.entry(key([a, b])) {
                let at = middle(&[edit.position(a), edit.position(b)]);
                let ends = [edit.vertex_id(a), edit.vertex_id(b)];
                slot.insert(edit.vertex(Inputs::Set(&ends), 0, at)?);
            }
        }
        let at = center(mesh, corners).unwrap_or_else(|| middle(&mesh.corner_positions(corners)));
        let center = edit.vertex(Inputs::Ordered(&[*id]), 0, at)?;
        let middles: Vec<u32> = sides(corners)
            .filter_map(|s| on.get(&key(s)).copied())
            .collect();
        let before = middles.iter().cycle().skip(middles.len().saturating_sub(1));
        for (ordinal, (corner, (after, before))) in
            (0..).zip(corners.iter().zip(middles.iter().zip(before)))
        {
            let part = vec![*corner, *after, center, *before];
            made.push(edit.face(Some(*index), Inputs::Ordered(&[*id]), ordinal, part)?);
        }
        edit.remove(*index);
    }
    // The faces beside the split ones get the new corners.
    for (index, (_, corners)) in mesh.faces().iter().enumerate() {
        if !faces.contains(&index) && sides(corners).any(|s| on.contains_key(&key(s))) {
            let through = sides(corners).flat_map(|s| [Some(s[0]), on.get(&key(s)).copied()]);
            edit.set_corners(index, through.flatten().collect());
        }
    }
    for ([a, b], m) in &on {
        edit.mark([*a, *b], [*a, *m]);
        edit.mark([*a, *b], [*m, *b]);
    }
    Ok(Changed::new(
        edit.finish(limits)?,
        Selection::of_faces(made),
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{area, assert_near, counts, cube, polygons, run, volume};
    use super::*;

    #[test]
    fn subdividing_keeps_the_mesh_closed_and_its_volume() {
        let cube = cube();
        let every = run(&Subdivide::default(), &cube, &Selection::default());
        assert_eq!(counts(&every.mesh), (26, 24, 0));
        assert_eq!(every.picked.faces.len(), 24);
        assert_near(volume(&every.mesh), 8.0);
        // One face: its four neighbors get a corner on the shared edge.
        let one = Selection::of_faces([cube.faces()[0].0]);
        let split = run(&Subdivide::default(), &cube, &one).mesh;
        assert_eq!(counts(&split), (13, 9, 0));
        assert_eq!(
            split.faces().iter().filter(|(_, c)| c.len() == 5).count(),
            4
        );
        assert_near(volume(&split), 8.0);
        let twice = run(&Subdivide { levels: 2 }, &cube, &one);
        assert_eq!(twice.picked.faces.len(), 16);
        assert_near(volume(&twice.mesh), 8.0);
    }

    #[test]
    fn concave_faces_are_split_inside_their_outline() {
        // An L whose corners average to its inner corner, and a U no point of which sees every
        // side.
        let ell = [[0, 0], [2, 0], [2, 1], [1, 1], [1, 2], [0, 2]];
        let u = [
            [0, 0],
            [3, 0],
            [3, 3],
            [2, 3],
            [2, 1],
            [1, 1],
            [1, 3],
            [0, 3],
        ];
        for (points, size) in [(&ell[..], 3.0), (&u[..], 7.0)] {
            let points = points
                .iter()
                .map(|[x, y]| [f64::from(*x), f64::from(*y), 0.0]);
            let points: Vec<_> = points.collect();
            let ring = (0..6 + 2 * u32::from(size > 3.0)).collect();
            let shape = polygons(&points, &[ring]);
            for levels in [1, 2] {
                let out = run(&Subdivide { levels }, &shape, &Selection::default()).mesh;
                assert_near(area(&out), size);
                let up = crate::edit::face_normals(&out);
                assert!(
                    up.iter().all(|n| n.z > 0.999),
                    "{size}: a face is turned over"
                );
            }
        }
    }
}
