//! Moving, turning and scaling components.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::check_length;
use crate::edit::middle;
use crate::error::codes;
use crate::mesh::{PolyMesh, sides};
use crate::near::{Blocks, Bounds, Lists};
use crate::operation::{Angle, Changed, Drag, Falloff, Length, Operation, Selection, Takes};
use crate::transform::Matrix;

/// How the vertices around the picked ones follow them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Soft {
    /// Whether the vertices near the picked ones follow, the farther away the less.
    pub soft: bool,
    /// How far from the picked vertices others still follow.
    pub soft_radius: Length,
    /// How the following gets weaker with the distance.
    pub soft_falloff: Falloff,
    /// Whether the distance runs along the edges, so that parts that are only near in space stay.
    pub connected: bool,
}

impl Default for Soft {
    fn default() -> Self {
        Self {
            soft: false,
            soft_radius: Length(0.5),
            soft_falloff: Falloff::Smooth,
            connected: false,
        }
    }
}

impl Soft {
    /// How far each vertex follows the `picked` ones: 1 entirely, 0 not at all.
    fn weights(&self, mesh: &PolyMesh, picked: &BTreeSet<u32>) -> Result<Vec<f64>> {
        let mut out = vec![0.0; mesh.vertices().len()];
        for v in picked {
            if let Some(weight) = out.get_mut(*v as usize) {
                *weight = 1.0;
            }
        }
        if !self.soft {
            return Ok(out);
        }
        let radius = self.soft_radius.0;
        check_length(radius)?;
        if radius < 0.0 {
            return Err(Error::new(codes::DISTANCE_INVALID));
        }
        let distances = if self.connected {
            along_edges(mesh, picked, radius)
        } else {
            let at = |v: u32| mesh.vertices().get(v as usize).map(|(_, p)| *p);
            let points: Vec<Point3> = picked.iter().filter_map(|v| at(*v)).collect();
            let point = |i: u32| points.get(i as usize).copied().unwrap_or_default();
            let blocks = Blocks::new(&points, |i| Bounds::of([point(i)]));
            let every = mesh.vertices().iter();
            every
                .map(|(_, p)| blocks.nearest(p, radius, point))
                .collect()
        };
        for (weight, distance) in out.iter_mut().zip(distances) {
            *weight = self.soft_falloff.at(distance / radius).max(*weight);
        }
        Ok(out)
    }
}

/// The distance of each vertex from the nearest of `from` along the edges; endless from `radius`
/// on.
fn along_edges(mesh: &PolyMesh, from: &BTreeSet<u32>, radius: f64) -> Vec<f64> {
    let every = mesh.faces().iter().flat_map(|(_, corners)| sides(corners));
    let both = every.flat_map(|[a, b]| [[a, b], [b, a]]);
    let neighbors = Lists::new(mesh.vertices().len(), both);
    let point = |v: u32| mesh.vertices().get(v as usize).map(|(_, p)| *p);
    let mut out = vec![f64::INFINITY; mesh.vertices().len()];
    // The bits of numbers that are not negative are in the order of the numbers.
    let mut next: BinaryHeap<Reverse<(u64, u32)>> = from.iter().map(|v| Reverse((0, *v))).collect();
    while let Some(Reverse((bits, v))) = next.pop() {
        let distance = f64::from_bits(bits);
        let Some(slot) = out.get_mut(v as usize).filter(|d| distance < **d) else {
            continue;
        };
        *slot = distance;
        for other in neighbors.of(v) {
            let Some(length) = point(v).zip(point(*other)).map(|(a, b)| (a - b).norm()) else {
                continue;
            };
            let far = distance + length;
            if far < radius && out.get(*other as usize).is_some_and(|d| far < *d) {
                next.push(Reverse((far.to_bits(), *other)));
            }
        }
    }
    out
}

/// Moves the vertices of the picked components.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Move {
    /// The way along X, Y and Z of the object, in meters.
    pub translation: [f64; 3],
    /// How the vertices around follow.
    #[serde(flatten)]
    pub around: Soft,
}

impl Operation for Move {
    const NAME: &'static str = "move";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Way("translation"));

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let way = Vector3::from(self.translation);
        place(mesh, picked, &self.around, |p, _, part| p + way * part)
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
    /// How the vertices around follow.
    #[serde(flatten)]
    pub around: Soft,
}

impl Default for Rotate {
    fn default() -> Self {
        Self {
            angle: Angle(0.0),
            axis: [0.0, 0.0, 1.0],
            pivot: None,
            around: Soft::default(),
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
        place(mesh, picked, &self.around, |p, center, part| {
            Matrix::rotation(pivot.unwrap_or(center), axis, self.angle.0 * part).point(&p)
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
    /// How the vertices around follow.
    #[serde(flatten)]
    pub around: Soft,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            factors: [1.0; 3],
            pivot: None,
            around: Soft::default(),
        }
    }
}

impl Operation for Scale {
    const NAME: &'static str = "scale";
    const TAKES: Takes = Takes::Vertices;
    const WHOLE: bool = true;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let more = Vector3::from(self.factors) - Vector3::repeat(1.0);
        let pivot = self.pivot.map(Point3::from);
        place(mesh, picked, &self.around, |p, center, part| {
            p + (p - pivot.unwrap_or(center)).component_mul(&more) * part
        })
    }
}

/// Puts each picked vertex, or every one when none is picked, and those that follow where `to`
/// says; `to` also gets the middle of the picked ones and how far the vertex follows, 1 entirely.
fn place(
    mesh: &PolyMesh,
    picked: &Selection,
    around: &Soft,
    to: impl Fn(Point3, Point3, f64) -> Point3,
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
    let weights = if every {
        Vec::new()
    } else {
        around.weights(mesh, &vertices)?
    };
    let mesh = mesh.moved(|v, p| {
        let part = if every {
            Some(&1.0)
        } else {
            weights.get(v as usize)
        };
        part.filter(|w| **w > 0.0).map_or(p, |w| to(p, center, *w))
    })?;
    Ok(Changed::new(mesh, picked.clone()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{LIMITS, assert_near, cube, facing, refused, run, volume};
    use super::*;
    use crate::identity::ComponentId;
    use crate::primitive::Primitive;

    #[test]
    fn a_face_is_moved_turned_and_scaled_about_its_middle() {
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let up = Move {
            translation: [0.0, 0.0, 1.0],
            ..Move::default()
        };
        assert_near(volume(&run(&up, &cube, &top).mesh), 12.0);
        let narrow = Scale {
            factors: [0.5, 0.5, 1.0],
            ..Scale::default()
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
            ..Move::default()
        };
        assert_eq!(refused(&far, &cube, &top), "mb.model.mesh_invalid");
    }

    #[test]
    fn vertices_near_the_picked_ones_follow_through_space_or_along_the_edges() {
        // Two strips of a grid of 1 m cells that lie 0.1 m apart and hang together at one end.
        let points: Vec<_> = [0.0, 0.1]
            .into_iter()
            .flat_map(|y| (0..5).map(move |x| (f64::from(x), y)))
            .flat_map(|(x, y)| [[x, y, 0.0], [x, y, 1.0]])
            .collect();
        let vertices = (0..).zip(&points);
        let vertices = vertices.map(|(i, p)| (ComponentId(i), Point3::from(*p)));
        let mut faces: Vec<Vec<u32>> = (0..4)
            .flat_map(|x| [2 * x, 10 + 2 * x])
            .map(|v| vec![v, v + 2, v + 3, v + 1])
            .collect();
        faces.push(vec![8, 18, 19, 9]);
        let faces = (100..).map(ComponentId).zip(faces).collect();
        let mesh = PolyMesh::new(vertices.collect(), faces, &LIMITS).unwrap();
        let picked = Selection::of_vertices([ComponentId(0), ComponentId(1)]);
        let mut up = Move {
            translation: [0.0, 0.0, 1.0],
            around: Soft {
                soft: true,
                soft_radius: Length(2.0),
                soft_falloff: Falloff::Linear,
                connected: true,
            },
        };
        let raised = |up: &Move| -> Vec<f64> {
            let mesh = run(up, &mesh, &picked).mesh;
            let moved = mesh.vertices().iter().zip(&points);
            moved.map(|((_, p), old)| p.z - old[2]).collect()
        };
        let along = raised(&up);
        for (v, wanted) in [(0, 1.0), (1, 1.0), (2, 0.5), (4, 0.0), (10, 0.0), (12, 0.0)] {
            assert_near(along[v], wanted);
        }
        up.around.connected = false;
        let through = raised(&up);
        assert_near(through[10], 0.95);
        assert_near(through[2], 0.5);
        up.around.soft = false;
        assert_near(raised(&up).iter().sum(), 2.0);
        for radius in [0.0, -1.0, f64::NAN] {
            up.around.soft = true;
            up.around.soft_radius = Length(radius);
            assert_eq!(refused(&up, &mesh, &picked), "mb.model.distance_invalid");
        }
        // The settings are on one level with the way, as the command and the panel give them.
        let read: Move = serde_json::from_str(r#"{"soft": true, "soft_radius": "2 m"}"#).unwrap();
        assert_eq!(
            (read.around.soft, read.around.soft_radius),
            (true, Length(2.0))
        );
    }

    #[test]
    fn a_soft_turn_and_a_soft_scale_leave_what_is_out_of_reach() {
        let ball = Primitive::Sphere {
            radius: 1.0,
            segments: 32,
            rings: 16,
        };
        let ball = ball.mesh(1, &LIMITS).unwrap();
        let top = |p: &Point3| p.z > 0.999;
        let top = ball.vertices().iter().filter(|(_, p)| top(p));
        let picked = Selection::of_vertices(top.map(|(id, _)| *id));
        let around = Soft {
            soft: true,
            soft_radius: Length(1.0),
            ..Soft::default()
        };
        let turned = Rotate {
            angle: Angle(1.0),
            around,
            ..Rotate::default()
        };
        let wide = Scale {
            factors: [2.0, 2.0, 1.0],
            around,
            ..Scale::default()
        };
        let results = [run(&turned, &ball, &picked), run(&wide, &ball, &picked)];
        for out in results {
            let pairs = ball.vertices().iter().zip(out.mesh.vertices());
            let (mut still, mut moved) = (0, 0);
            for ((_, a), (_, b)) in pairs {
                assert_near(a.z, b.z);
                if a == b {
                    still += 1
                } else {
                    moved += 1
                }
                assert!(a == b || (a - Point3::new(0.0, 0.0, 1.0)).norm() < 1.0);
            }
            assert!(still > 200 && moved > 60, "{still} {moved}");
            assert!(volume(&out.mesh) > 0.0);
        }
    }
}
