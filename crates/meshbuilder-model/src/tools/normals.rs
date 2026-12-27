//! Which way faces look, how they are shaded and how edges are marked.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{faces_or_all, out_of_range, some_change};
use crate::attributes::Shading;
use crate::edit::{Edit, Links};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// `mesh` with the faces of `faces` running the other way round.
fn reversed(
    mesh: &PolyMesh,
    faces: &BTreeSet<usize>,
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let mut edit = Edit::new(mesh, operation);
    for index in faces {
        let ring = edit.corners(*index).iter().rev().copied().collect();
        edit.set_corners(*index, ring);
    }
    edit.finish(limits)
}

/// Turns faces around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Flip {}

impl Operation for Flip {
    const NAME: &'static str = "flip";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let out = reversed(mesh, &faces_or_all(mesh, picked), operation, limits)?;
        Ok(Changed::new(out, picked.clone()))
    }
}

/// The most steps that finding out which part lies inside which other one takes.
const MAX_STEPS: usize = 20_000_000;
/// How many of those steps a corner of a part around a point counts for.
const CORNER_STEPS: usize = 8;

/// The faces that hang together over edges.
struct Part {
    faces: Vec<usize>,
    closed: bool,
    /// The box around it.
    bounds: [Point3; 2],
}

/// How often the faces of `part` go around `at`: 1 or -1 inside a closed one, 0 outside. `turned`
/// tells which faces count the other way round.
fn winding(mesh: &PolyMesh, part: &Part, turned: &BTreeMap<usize, bool>, at: Point3) -> f64 {
    let faces = part.faces.iter();
    let faces = faces.filter_map(|f| Some((turned.get(f)?, &mesh.faces().get(*f)?.1)));
    let sum: f64 = faces
        .flat_map(|(turn, corners)| {
            let sign = if *turn { -1.0 } else { 1.0 };
            let triangles = mesh.triangulate_face(corners).into_iter();
            triangles.map(move |t| (sign, mesh.corner_positions(&t)))
        })
        .filter_map(|(sign, p)| {
            let [a, b, c] = [p.first()? - at, p.get(1)? - at, p.get(2)? - at];
            let [x, y, z] = [a.norm(), b.norm(), c.norm()];
            // The solid angle under which the triangle is seen.
            let below = x * y * z + a.dot(&b) * z + b.dot(&c) * x + c.dot(&a) * y;
            Some(sign * 2.0 * a.dot(&b.cross(&c)).atan2(below))
        })
        .sum();
    sum / (4.0 * std::f64::consts::PI)
}

/// Turns the faces of each connected part the same way: outward for a closed part, inward for
/// one that lines a hollow inside another, and as most of its faces already are for an open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MakeConsistent {}

impl Operation for MakeConsistent {
    const NAME: &'static str = "make_consistent";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let links = Links::of(mesh);
        let chosen = faces_or_all(mesh, picked);
        let mut turned: BTreeMap<usize, bool> = BTreeMap::new();
        let mut parts = Vec::new();
        for start in 0..mesh.faces().len() {
            if !turned.contains_key(&start) {
                parts.push(part(mesh, &links, start, &mut turned));
            }
        }
        let is = |face: &usize| turned.get(face).copied().unwrap_or_default();
        let mut wrong = BTreeSet::new();
        let mut steps = 0_usize;
        for (n, part) in parts.iter().enumerate() {
            if !part.faces.iter().any(|f| chosen.contains(f)) {
                continue;
            }
            let invert = if part.closed {
                let corner = part.faces.first().and_then(|f| mesh.faces().get(*f));
                let corner = corner.and_then(|(_, c)| mesh.corner_positions(c).first().copied());
                let at = corner.unwrap_or_else(Point3::origin);
                let mut inside = false;
                for (_, other) in parts
                    .iter()
                    .enumerate()
                    .filter(|(m, o)| *m != n && o.closed)
                {
                    // shortcut: beyond this many steps a part counts as lying outside; sort the
                    // parts by their boxes when meshes of thousands of nested shells turn up.
                    if steps > MAX_STEPS {
                        break;
                    }
                    steps += 1;
                    let [low, high] = other.bounds;
                    if low.inf(&at) == low && high.sup(&at) == high {
                        let corners = other.faces.iter().filter_map(|f| mesh.faces().get(*f));
                        steps += CORNER_STEPS * corners.map(|(_, c)| c.len()).sum::<usize>();
                        inside ^= winding(mesh, other, &turned, at).abs() > 0.5;
                    }
                }
                (volume(mesh, part, &turned) < 0.0) != inside
            } else {
                part.faces.iter().filter(|f| is(f)).count() * 2 > part.faces.len()
            };
            wrong.extend(part.faces.iter().filter(|f| is(f) != invert));
        }
        some_change(!wrong.is_empty())?;
        let out = reversed(mesh, &wrong, operation, limits)?;
        Ok(Changed::new(out, picked.clone()))
    }
}

/// The part of the face `start`, with an entry in `turned` for each of its faces: whether it runs
/// against that one.
fn part(mesh: &PolyMesh, links: &Links, start: usize, turned: &mut BTreeMap<usize, bool>) -> Part {
    turned.insert(start, false);
    let mut faces = vec![start];
    let mut queue = VecDeque::from([start]);
    let mut closed = true;
    while let Some(face) = queue.pop_front() {
        let Some((_, corners)) = mesh.faces().get(face) else {
            continue;
        };
        let own = turned.get(&face).copied().unwrap_or_default();
        for [a, b] in sides(corners) {
            let &[one, two] = links.at_edge([a, b]) else {
                closed = false;
                continue;
            };
            let next = if one == face { two } else { one };
            if turned.contains_key(&next) {
                continue;
            }
            let same = mesh
                .faces()
                .get(next)
                .is_some_and(|(_, c)| sides(c).any(|s| s == [a, b]));
            turned.insert(next, own != same);
            faces.push(next);
            queue.push_back(next);
        }
    }
    let corners = faces.iter().filter_map(|f| mesh.faces().get(*f));
    let points = corners.flat_map(|(_, c)| mesh.corner_positions(c));
    let bounds = points.fold(None, |around: Option<[Point3; 2]>, p| {
        Some(around.map_or([p, p], |[low, high]| [low.inf(&p), high.sup(&p)]))
    });
    Part {
        faces,
        closed,
        bounds: bounds.unwrap_or([Point3::origin(); 2]),
    }
}

/// Six times the volume of `part`, with the faces `turned` says the other way round.
fn volume(mesh: &PolyMesh, part: &Part, turned: &BTreeMap<usize, bool>) -> f64 {
    let origin = mesh.vertices().first().map_or_else(Point3::origin, |v| v.1);
    let faces = part.faces.iter();
    let faces = faces.filter_map(|f| Some((turned.get(f)?, mesh.faces().get(*f)?)));
    faces
        .map(|(turn, (_, corners))| {
            let sum: f64 = mesh
                .triangulate_face(corners)
                .iter()
                .filter_map(|t| {
                    let p = mesh.corner_positions(t);
                    let [a, b, c]: [Vector3; 3] =
                        [p.first()? - origin, p.get(1)? - origin, p.get(2)? - origin];
                    Some(a.dot(&b.cross(&c)))
                })
                .sum();
            if *turn { -sum } else { sum }
        })
        .sum()
}

/// How faces are shaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum ShadeMode {
    /// Smooth where neighbors turn by a small angle.
    Auto,
    /// Every face flat.
    Flat,
    /// Smooth over every edge that is not marked sharp.
    #[default]
    Smooth,
}

/// Sets how faces are shaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Shade {
    /// The shading.
    pub mode: ShadeMode,
}

impl Operation for Shade {
    const NAME: &'static str = "shade";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        let shading = match self.mode {
            ShadeMode::Auto => Shading::Auto,
            ShadeMode::Flat => Shading::Flat,
            ShadeMode::Smooth => Shading::Smooth,
        };
        let mut attributes = mesh.attributes().clone();
        for index in faces_or_all(mesh, picked) {
            if let Some((id, _)) = mesh.faces().get(index) {
                let mut own = attributes.face(*id);
                own.shading = shading;
                attributes.set_face(*id, own);
            }
        }
        let out = mesh.clone().with_attributes(attributes);
        Ok(Changed::new(out, picked.clone()))
    }
}

/// Marks edges. What is left out keeps its value; with nothing set the edges become sharp.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MarkEdges {
    /// Shading breaks at the edge.
    pub sharp: Option<bool>,
    /// Unwrapping cuts the surface at the edge.
    pub seam: Option<bool>,
    /// How far subdivision keeps the edge in place, from 0 to 1.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub crease: Option<f64>,
}

impl Operation for MarkEdges {
    const NAME: &'static str = "mark_edges";
    const TAKES: Takes = Takes::Edges;

    fn apply(&self, mesh: &PolyMesh, picked: &Selection, _: u128, _: &Limits) -> Result<Changed> {
        if self.crease.is_some_and(|c| !(0.0..=1.0).contains(&c)) {
            return Err(out_of_range("crease"));
        }
        let nothing = self.sharp.is_none() && self.seam.is_none() && self.crease.is_none();
        let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        let mut attributes = mesh.attributes().clone();
        for [a, b] in picked.edge_indices(mesh) {
            let (Some(a), Some(b)) = (id(a), id(b)) else {
                continue;
            };
            let mut marks = attributes.edge([a, b]);
            marks.sharp = self.sharp.unwrap_or(marks.sharp || nothing);
            marks.seam = self.seam.unwrap_or(marks.seam);
            marks.crease = self.crease.unwrap_or(marks.crease);
            attributes.set_edge([a, b], marks);
        }
        some_change(attributes != *mesh.attributes())?;
        let out = mesh.clone().with_attributes(attributes);
        Ok(Changed::new(out, picked.clone()))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{assert_near, cube, edges, facing, polygons, refused, run, volume};
    use super::*;

    #[test]
    fn parts_end_up_facing_one_way() {
        let cube = cube();
        let all = Selection::default();
        let inside = run(&Flip {}, &cube, &all).mesh;
        assert!(volume(&inside) < 0.0);
        let fixed = run(&MakeConsistent {}, &inside, &all).mesh;
        assert_near(volume(&fixed), 8.0);
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let one = run(&Flip {}, &cube, &top).mesh;
        let fixed = run(&MakeConsistent {}, &one, &all).mesh;
        assert_near(volume(&fixed), 8.0);
        // An open box with one face turned: the others are the majority.
        let open = run(&Delete {}, &cube, &top).mesh;
        let side = Selection::of_faces([open.faces()[0].0]);
        let bent = run(&Flip {}, &open, &side).mesh;
        assert_eq!(run(&MakeConsistent {}, &bent, &all).mesh, open);
        assert_eq!(
            refused(&MakeConsistent {}, &cube, &all),
            "mb.model.nothing_to_change"
        );
    }

    #[test]
    fn the_lining_of_a_hollow_faces_inward() {
        let all = Selection::default();
        let shell = |mesh: &PolyMesh, thickness| {
            let solidify = super::super::copy::Solidify {
                thickness: crate::operation::Length(thickness),
            };
            run(&solidify, mesh, &all).mesh
        };
        let hollow = shell(&cube(), 0.25);
        // A second hollow body around it, with a gap between them.
        let nested = [2.0, 1.0].map(|s| hollow.moved(|_, p| p * s).unwrap());
        let mut points = Vec::new();
        let mut faces = Vec::new();
        for body in &nested {
            let first = u32::try_from(points.len()).unwrap();
            points.extend(body.vertices().iter().map(|(_, p)| [p.x, p.y, p.z]));
            let rings = body.faces().iter();
            faces.extend(rings.map(|(_, c)| c.iter().map(|v| v + first).collect::<Vec<_>>()));
        }
        let nested = polygons(&points, &faces);
        let code = refused(&MakeConsistent {}, &nested, &all);
        assert_eq!(code, "mb.model.nothing_to_change");
        // Whatever way every third face looks before.
        let some = nested.faces().iter().step_by(3).map(|(id, _)| *id);
        let mixed = run(&Flip {}, &nested, &Selection::of_faces(some)).mesh;
        assert_eq!(run(&MakeConsistent {}, &mixed, &all).mesh, nested);
        // Only the lining is picked.
        let lining = Selection::of_faces(hollow.faces()[6..].iter().map(|(id, _)| *id));
        let out = run(&Flip {}, &hollow, &lining).mesh;
        let one = Selection::of_faces(lining.faces.iter().copied().take(1));
        assert_eq!(run(&MakeConsistent {}, &out, &one).mesh, hollow);
    }

    #[test]
    fn shading_and_marks_are_stored() {
        let cube = cube();
        let smooth = run(&Shade::default(), &cube, &Selection::default()).mesh;
        for (id, _) in smooth.faces() {
            assert_eq!(smooth.attributes().face(*id).shading, Shading::Smooth);
        }
        let edge = edges(&cube)[0];
        let picked = Selection::of_edges([edge]);
        let sharp = run(&MarkEdges::default(), &cube, &picked).mesh;
        assert!(sharp.attributes().edge(edge).sharp);
        let seam = MarkEdges {
            seam: Some(true),
            crease: Some(0.5),
            ..MarkEdges::default()
        };
        let both = run(&seam, &sharp, &picked).mesh.attributes().edge(edge);
        assert!(both.sharp && both.seam);
        assert_near(both.crease, 0.5);
        let wild = MarkEdges {
            crease: Some(2.0),
            ..MarkEdges::default()
        };
        assert_eq!(refused(&wild, &cube, &picked), "mb.model.setting_range");
    }
}
