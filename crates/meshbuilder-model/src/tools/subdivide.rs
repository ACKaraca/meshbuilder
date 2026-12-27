//! Splitting faces into quadrilaterals.

use std::collections::BTreeSet;

use arc_base::{Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::faces_or_all;
use crate::edit::{Edit, key, middle};
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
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
            let faces = faces_or_all(&out.mesh, &out.picked);
            out = split(
                &out.mesh,
                &faces,
                operation.wrapping_add(level.into()),
                limits,
            )?;
        }
        Ok(out)
    }
}

// shortcut: the middle is the average of the corners, which lies outside a strongly concave
// face; split such a face into convex ones first when they are common.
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
        let center = middle(&mesh.corner_positions(corners));
        let center = edit.vertex(Inputs::Ordered(&[*id]), 0, center)?;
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

    use super::super::testing::{assert_near, counts, cube, run, volume};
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
}
