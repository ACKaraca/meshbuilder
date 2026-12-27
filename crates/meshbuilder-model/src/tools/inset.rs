//! Insetting faces.

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{degenerate, faces_or_all, normal};
use crate::edit::Edit;
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// Shrinks each face in its plane, every side by the same distance, and surrounds it with one
/// quadrilateral per side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct InsetFaces {
    /// How far every side moves in.
    pub distance: Length,
    /// How far the shrunk face moves along its normal.
    pub depth: Length,
}

impl Default for InsetFaces {
    fn default() -> Self {
        Self {
            distance: Length(0.1),
            depth: Length(0.0),
        }
    }
}

impl Operation for InsetFaces {
    const NAME: &'static str = "inset_faces";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Width("distance"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let distance = self.distance.0;
        let valid = distance.is_finite() && self.depth.0.is_finite();
        if !valid || distance < Tolerance::DEFAULT.linear {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let selected = faces_or_all(mesh, picked);
        let mut edit = Edit::new(mesh, operation);
        for index in &selected {
            let Some(face) = mesh.faces().get(*index) else {
                continue;
            };
            let (id, corners) = face;
            let direction = normal(mesh, face)?;
            let inner = outline(&mesh.corner_positions(corners), direction, *id, distance)?;
            let ring = corners
                .iter()
                .zip(inner)
                .map(|(v, p)| {
                    let from = [*id, edit.vertex_id(*v)];
                    edit.vertex(Inputs::Ordered(&from), 0, p + direction * self.depth.0)
                })
                .collect::<Result<Vec<u32>>>()?;
            for (side, ([a, b], [ia, ib])) in (1..).zip(sides(corners).zip(sides(&ring))) {
                edit.face(
                    Some(*index),
                    Inputs::Ordered(&[*id]),
                    side,
                    vec![a, b, ib, ia],
                )?;
            }
            edit.set_corners(*index, ring);
        }
        let faces = selected.iter().filter_map(|f| mesh.faces().get(*f));
        let picked = Selection::of_faces(faces.map(|(id, _)| *id));
        Ok(Changed::new(edit.finish(limits)?, picked))
    }
}

/// The corners of the outline `positions` with every side moved inward by `distance`.
pub(crate) fn outline(
    positions: &[Point3],
    normal: Vector3,
    face: ComponentId,
    distance: f64,
) -> Result<Vec<Point3>> {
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
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{assert_near, cube, facing, refused, run, volume};
    use super::*;
    use crate::tools::extrude::ExtrudeFaces;

    fn by(distance: f64) -> InsetFaces {
        InsetFaces {
            distance: Length(distance),
            ..InsetFaces::default()
        }
    }

    #[test]
    fn inset_keeps_the_face_and_its_plane() {
        let cube = cube();
        let top = facing(&cube, [0.0, 0.0, 1.0]);
        let picked = Selection::of_faces([top]);
        let out = run(&by(0.25), &cube, &picked).mesh;
        assert_near(volume(&out), 8.0);
        assert_eq!(out.faces().len(), 10);
        let (_, corners) = out.faces().iter().find(|(id, _)| *id == top).unwrap();
        let p = out.corner_positions(corners);
        assert_near((p[1] - p[0]).norm(), 1.5);
        assert_near((p[2] - p[1]).norm(), 1.5);
        // Inset, then extrude the same face: the identifier still names it.
        let up = ExtrudeFaces {
            distance: Length(1.0),
            individual: false,
        };
        let step = run(&up, &out, &picked).mesh;
        assert_near(volume(&step), 8.0 + 1.5 * 1.5);
    }

    #[test]
    fn impossible_requests_are_refused() {
        let cube = cube();
        let code = |distance| refused(&by(distance), &cube, &Selection::default());
        assert_eq!(code(-0.1), "mb.model.distance_invalid");
        assert_eq!(code(1.0), "mb.model.inset_too_large");
    }
}
