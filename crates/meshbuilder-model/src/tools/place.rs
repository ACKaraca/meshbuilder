//! Moving, turning and scaling components.

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::edit::middle;
use crate::error::codes;
use crate::mesh::PolyMesh;
use crate::operation::{Angle, Changed, Drag, Operation, Selection, Takes};
use crate::transform::Matrix;

/// Moves the vertices of the picked components.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Move {
    /// The way along X, Y and Z of the object, in meters.
    pub translation: [f64; 3],
}

impl Operation for Move {
    const NAME: &'static str = "move";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Way("translation"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let way = Vector3::from(self.translation);
        place(mesh, picked, |p, _| p + way)
    }
}

/// Turns the vertices of the picked components.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Rotate {
    /// The angle, counterclockwise seen from the tip of the axis.
    pub angle: Angle,
    /// The direction of the axis in the coordinates of the object.
    pub axis: [f64; 3],
    /// A point of the axis; the middle of the vertices by default.
    pub pivot: Option<[f64; 3]>,
}

impl Default for Rotate {
    fn default() -> Self {
        Self {
            angle: Angle(0.0),
            axis: [0.0, 0.0, 1.0],
            pivot: None,
        }
    }
}

impl Operation for Rotate {
    const NAME: &'static str = "rotate";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Turn("angle"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let axis = Vector3::from(self.axis)
            .try_normalize(Tolerance::DEFAULT.angular)
            .ok_or_else(|| Error::new(codes::DISTANCE_INVALID))?;
        let pivot = self.pivot.map(Point3::from);
        place(mesh, picked, |p, center| {
            Matrix::rotation(pivot.unwrap_or(center), axis, self.angle.0).point(&p)
        })
    }
}

/// Scales the vertices of the picked components.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Scale {
    /// The factors along X, Y and Z of the object.
    pub factors: [f64; 3],
    /// The point that stays; the middle of the vertices by default.
    pub pivot: Option<[f64; 3]>,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            factors: [1.0; 3],
            pivot: None,
        }
    }
}

impl Operation for Scale {
    const NAME: &'static str = "scale";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let factors = Vector3::from(self.factors);
        let pivot = self.pivot.map(Point3::from);
        place(mesh, picked, |p, center| {
            let pivot = pivot.unwrap_or(center);
            pivot + (p - pivot).component_mul(&factors)
        })
    }
}

/// Puts each picked vertex, or every one when none is picked, where `to` says; `to` also gets
/// the middle of them all.
fn place(
    mesh: &PolyMesh,
    picked: &Selection,
    to: impl Fn(Point3, Point3) -> Point3,
) -> Result<Changed> {
    let vertices = picked.vertex_indices(mesh);
    let every = vertices.is_empty();
    let moves = |v: u32| every || vertices.contains(&v);
    let points: Vec<Point3> = (0..)
        .zip(mesh.vertices())
        .filter(|(v, _)| moves(*v))
        .map(|(_, (_, p))| *p)
        .collect();
    let center = middle(&points);
    let mesh = mesh.moved(|v, p| if moves(v) { to(p, center) } else { p })?;
    Ok(Changed::new(mesh, picked.clone()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{assert_near, cube, facing, refused, run, volume};
    use super::*;

    #[test]
    fn a_face_is_moved_turned_and_scaled_about_its_middle() {
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let up = Move {
            translation: [0.0, 0.0, 1.0],
        };
        assert_near(volume(&run(&up, &cube, &top).mesh), 12.0);
        let narrow = Scale {
            factors: [0.5, 0.5, 1.0],
            pivot: None,
        };
        // A frustum: h/3 (A + B + sqrt(AB)).
        assert_near(volume(&run(&narrow, &cube, &top).mesh), 2.0 / 3.0 * 7.0);
        let half = Rotate {
            angle: Angle(std::f64::consts::PI),
            ..Rotate::default()
        };
        let turned = run(&half, &run(&half, &cube, &top).mesh, &top).mesh;
        for ((_, a), (_, b)) in turned.vertices().iter().zip(cube.vertices()) {
            assert_near((a - b).norm(), 0.0);
        }
        let far = Move {
            translation: [f64::INFINITY, 0.0, 0.0],
        };
        assert_eq!(refused(&far, &cube, &top), "mb.model.mesh_invalid");
    }
}
