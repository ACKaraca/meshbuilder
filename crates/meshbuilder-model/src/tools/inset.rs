//! Insetting faces.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::outline::{Parts, crosses, direction, flat, offset};
use super::{degenerate, faces_or_all, normal};
use crate::edit::{Edit, key};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Drag, Length, Operation, Selection, Takes};

/// How much of the widest inset that fits the clamp allows, so that no side shrinks to a point.
const FULL: f64 = 0.999;
/// How often a clamped distance is halved for outlines that would cross themselves.
const MAX_HALVINGS: usize = 10;

/// Moves the outline of the picked faces inward, every side by the same distance, and fills the
/// border with one quadrilateral per side. Neighboring faces shrink as one region; on a closed
/// surface, which has no outline, each face shrinks on its own.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct InsetFaces {
    /// How far every side moves in.
    pub distance: Length,
    /// How far the shrunk faces move along their normals.
    pub depth: Length,
    /// Every face shrinks on its own instead of with its neighbors.
    pub individual: bool,
    /// Limits the distance so that no face vanishes.
    pub clamp: bool,
}

impl Default for InsetFaces {
    fn default() -> Self {
        Self {
            distance: Length(0.1),
            depth: Length(0.0),
            individual: false,
            clamp: true,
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
        let joined = Parts::of(mesh, &selected, |_| self.individual);
        let rings = || {
            let faces = selected.iter();
            faces.filter_map(|f| Some((*f, mesh.faces().get(*f)?)))
        };
        let outlined: BTreeSet<usize> = rings()
            .filter(|(_, (_, c))| sides(c).any(|side| !joined.inner.contains(&side)))
            .filter_map(|(f, _)| joined.region.get(&f).copied())
            .collect();
        let region = |f: usize| joined.region.get(&f);
        let parts = Parts::of(mesh, &selected, |f| {
            self.individual || !region(f).is_some_and(|r| outlined.contains(r))
        });
        let mut edit = Edit::new(mesh, operation);
        let after = place(&mut edit, &selected, &parts, self)?;
        for (index, (id, corners)) in rings() {
            let part = |v: u32| parts.corner.get(&(index, v)).copied().unwrap_or(index);
            let after = |v: u32| after.get(&(v, part(v))).copied().unwrap_or(v);
            for (ordinal, [a, b]) in (1..).zip(sides(corners)) {
                if parts.inner.contains(&[a, b]) {
                    edit.mark([a, b], [after(a), after(b)]);
                } else {
                    let ring = vec![a, b, after(b), after(a)];
                    edit.face(Some(index), Inputs::Ordered(&[*id]), ordinal, ring)?;
                }
            }
            edit.set_corners(index, corners.iter().map(|v| after(*v)).collect());
        }
        let picked = Selection::of_faces(rings().map(|(_, (id, _))| *id));
        Ok(Changed::new(edit.finish(limits)?, picked))
    }
}

/// What one part of the faces around a vertex knows about it.
#[derive(Default)]
struct Corner {
    /// The normals of the faces.
    normals: Vec<Vector3>,
    /// Per side of the outline at the vertex the direction that leads inward, and the normal
    /// of its face.
    inward: Vec<(Vector3, Vector3)>,
    /// The edges at the vertex between two faces of the part.
    inner: BTreeSet<[u32; 2]>,
}

/// Where the vertices of the `selected` faces go, by the vertex and the part of the faces
/// around it. Vertices inside a region only move by `depth`, and in place.
fn place(
    edit: &mut Edit<'_>,
    selected: &BTreeSet<usize>,
    parts: &Parts,
    settings: &InsetFaces,
) -> Result<HashMap<(u32, usize), u32>> {
    let (mut distance, depth) = (settings.distance.0, settings.depth.0);
    let mesh = edit.source();
    let faces = || {
        let faces = selected.iter();
        faces.filter_map(|f| Some((*f, mesh.faces().get(*f)?)))
    };
    let mut corners: BTreeMap<(u32, usize), Corner> = BTreeMap::new();
    for (index, face) in faces() {
        let up = normal(mesh, face)?;
        let part = |v: u32| (v, parts.corner.get(&(index, v)).copied().unwrap_or(index));
        for v in &face.1 {
            corners.entry(part(*v)).or_default().normals.push(up);
        }
        for [a, b] in sides(&face.1) {
            let along = direction(edit.position(a), edit.position(b));
            let along = along.ok_or_else(|| degenerate(face.0))?;
            for v in [a, b] {
                let corner = corners.entry(part(v)).or_default();
                if parts.inner.contains(&[a, b]) {
                    corner.inner.insert(key([a, b]));
                } else {
                    corner.inward.push((up.cross(&along), up));
                }
            }
        }
    }
    let mut ways: BTreeMap<(u32, usize), Vector3> = BTreeMap::new();
    for ((v, part), corner) in &corners {
        if !corner.inward.is_empty() {
            let way = corner.way(*v, &|v| edit.position(v));
            ways.insert((*v, *part), way);
        }
    }
    if settings.clamp {
        distance = distance.min(widest(mesh, faces(), parts, &ways) * FULL);
        for _ in 0..MAX_HALVINGS {
            if check(mesh, faces(), parts, &ways, distance).is_ok() {
                break;
            }
            distance /= 2.0;
        }
    }
    check(mesh, faces(), parts, &ways, distance)?;
    let held: HashSet<u32> = {
        let others = mesh.faces().iter().enumerate();
        let others = others.filter(|(index, _)| !selected.contains(index));
        let several = corners.keys().zip(corners.keys().skip(1));
        others
            .flat_map(|(_, (_, corners))| corners.iter().copied())
            .chain(several.filter(|(a, b)| a.0 == b.0).map(|(a, _)| a.0))
            .collect()
    };
    let mut after = HashMap::new();
    for (at, corner) in &corners {
        let (v, part) = *at;
        let lift = if depth == 0.0 {
            Vector3::zeros()
        } else {
            offset(&corner.normals) * depth
        };
        let way = ways.get(at);
        let target = edit.position(v) + way.copied().unwrap_or_default() * distance + lift;
        if way.is_some() || depth != 0.0 && held.contains(&v) {
            let face = mesh.faces().get(part).map_or(ComponentId(0), |(id, _)| *id);
            let from = [face, edit.vertex_id(v)];
            let made = edit.vertex(Inputs::Ordered(&from), 0, target)?;
            after.insert(*at, made);
        } else {
            edit.set_position(v, target);
        }
    }
    Ok(after)
}

impl Corner {
    /// The way of the vertex for a distance of 1.
    fn way(&self, v: u32, position: &impl Fn(u32) -> Point3) -> Vector3 {
        let inward: Vec<Vector3> = self.inward.iter().map(|(way, _)| *way).collect();
        // Where the outline crosses the edge between two faces that are not in one plane, the
        // vertex slides along that edge and so stays on both.
        if let ([(m, up), (n, other)], Some([a, b]), 1) =
            (&self.inward[..], self.inner.first(), self.inner.len())
            && up.dot(other) < 1.0 - Tolerance::DEFAULT.angular
        {
            let end = if *a == v { *b } else { *a };
            let along = direction(position(v), position(end)).unwrap_or_default();
            let (m, n) = (along.dot(m), along.dot(n));
            if m.min(n) > 0.1 {
                return along * f64::midpoint(1.0 / m, 1.0 / n);
            }
        }
        offset(&inward)
    }
}

/// The greatest distance at which no side of a face turns around, for the `ways` of a distance of
/// 1.
fn widest<'a>(
    mesh: &PolyMesh,
    faces: impl Iterator<Item = (usize, &'a (ComponentId, Vec<u32>))>,
    parts: &Parts,
    ways: &BTreeMap<(u32, usize), Vector3>,
) -> f64 {
    let mut widest = f64::INFINITY;
    for (index, (_, corners)) in faces {
        for side in sides(corners) {
            let way = |v: u32| {
                let part = parts.corner.get(&(index, v))?;
                ways.get(&(v, *part)).copied()
            };
            let [from, to] = side.map(|v| way(v).unwrap_or_default());
            if let [a, b] = mesh.corner_positions(&side)[..] {
                let (side, shorter) = (b - a, (from - to).dot(&(b - a)));
                if shorter > 0.0 {
                    let room = side.norm_squared() - Tolerance::DEFAULT.linear * side.norm();
                    widest = widest.min(room / shorter);
                }
            }
        }
    }
    widest
}

/// Refuses an outline that would run over itself: a side of a face that vanishes or turns
/// around, or sides of a concave face that cross.
fn check<'a>(
    mesh: &PolyMesh,
    faces: impl Iterator<Item = (usize, &'a (ComponentId, Vec<u32>))>,
    parts: &Parts,
    ways: &BTreeMap<(u32, usize), Vector3>,
    distance: f64,
) -> Result<()> {
    for (index, (id, corners)) in faces {
        let old = mesh.corner_positions(corners);
        let way = |v: &u32| {
            let part = parts.corner.get(&(index, *v))?;
            ways.get(&(*v, *part)).copied()
        };
        let new: Vec<Point3> = old
            .iter()
            .zip(corners)
            .map(|(p, v)| p + way(v).unwrap_or_default() * distance)
            .collect();
        let old_lines = old.iter().zip(old.iter().cycle().skip(1));
        let new_lines = new.iter().zip(new.iter().cycle().skip(1));
        let mut lines = old_lines
            .zip(new_lines)
            .map(|((a, b), (c, d))| (b - a, d - c));
        let vanishes =
            lines.any(|(old, new)| old.dot(&new) <= Tolerance::DEFAULT.linear * old.norm());
        let folds = || {
            let up = crate::mesh::newell(&old).unwrap_or_default();
            corners.len() > 4 && crosses(&flat(&new, &up))
        };
        if vanishes || folds() {
            return Err(Error::new(codes::INSET_TOO_LARGE).with_arg("face", id.to_string()));
        }
    }
    Ok(())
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

    use super::super::testing::{
        area, assert_near, counts, cube, facing, polygons, refused, run, sheet, sphere, volume,
    };
    use super::*;
    use crate::tools::extrude::ExtrudeFaces;

    fn exact(distance: f64) -> InsetFaces {
        InsetFaces {
            clamp: false,
            ..by(distance)
        }
    }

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
    fn neighbors_shrink_as_one_region_or_each_on_its_own() {
        let sheet = sheet(3);
        let face = |n: usize| sheet.faces()[n].0;
        // An L of three faces: six sides, area 3 - outline 8 * 0.1 + corners.
        let ell = Selection::of_faces([0, 1, 3].map(face));
        let out = run(&by(0.1), &sheet, &ell);
        assert_eq!(out.mesh.faces().len(), 9 + 8);
        assert_near(area(&out.mesh), 9.0);
        let inner = |mesh: &PolyMesh| {
            let faces = mesh.faces().iter().filter(|(id, _)| ell.faces.contains(id));
            let faces: Vec<Vec<u32>> = faces.map(|(_, c)| c.clone()).collect();
            let points: Vec<[f64; 3]> = mesh.vertices().iter().map(|(_, p)| (*p).into()).collect();
            area(&polygons(&points, &faces))
        };
        assert_near(inner(&out.mesh), 1.8 * 1.8 - 1.0 * 1.0);
        let alone = InsetFaces {
            individual: true,
            ..by(0.1)
        };
        let out = run(&alone, &sheet, &ell).mesh;
        assert_eq!(out.faces().len(), 9 + 12);
        assert_near(inner(&out), 3.0 * 0.64);
        // Around a face that is not picked, and with all faces.
        let ring = Selection::of_faces((0..9).filter(|n| *n != 4).map(face));
        let out = run(&by(0.1), &sheet, &ring).mesh;
        assert_eq!(out.faces().len(), 9 + 16);
        assert_near(area(&out), 9.0);
        assert_eq!(
            refused(&exact(0.5), &sheet, &ring),
            "mb.model.inset_too_large"
        );
        // Two faces that touch at a vertex.
        let across = Selection::of_faces([0, 4].map(face));
        let out = run(&by(0.1), &sheet, &across).mesh;
        assert_eq!(counts(&out).1, 9 + 8);
        assert_near(area(&out), 9.0);
    }

    #[test]
    fn a_region_around_an_edge_stays_on_the_surface() {
        let cube = cube();
        let two = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]].map(|d| facing(&cube, d));
        let out = run(&by(0.25), &cube, &Selection::of_faces(two)).mesh;
        assert_eq!(out.faces().len(), 6 + 6);
        assert_near(volume(&out), 8.0);
        // Sunk by 0.5: the two inner areas of 1.5 by 1.75 share the edge.
        let sunk = InsetFaces {
            depth: Length(-0.5),
            ..by(0.25)
        };
        let out = run(&sunk, &cube, &Selection::of_faces(two)).mesh;
        assert!(volume(&out) < 6.6);
        let sphere = sphere();
        let some = sphere.faces().iter().skip(20).take(40).map(|(id, _)| *id);
        let out = run(&by(0.02), &sphere, &Selection::of_faces(some)).mesh;
        assert!((volume(&out) - volume(&sphere)).abs() < 1e-3);
        // A closed surface has no outline: every face shrinks on its own.
        let all = run(&by(0.02), &sphere, &Selection::default()).mesh;
        let corners: usize = sphere.faces().iter().map(|(_, c)| c.len()).sum();
        assert_eq!(all.faces().len(), sphere.faces().len() + corners);
    }

    #[test]
    fn a_narrow_neck_is_refused() {
        // Two squares of 2 m joined by a neck 0.4 m wide.
        let outline = [
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 0.8],
            [3.0, 0.8],
            [3.0, 0.0],
            [5.0, 0.0],
            [5.0, 2.0],
            [3.0, 2.0],
            [3.0, 1.2],
            [2.0, 1.2],
            [2.0, 2.0],
            [0.0, 2.0],
        ];
        let shape = polygons(&outline.map(|[x, y]| [x, y, 0.0]), &[(0..12).collect()]);
        assert_near(
            area(&run(&by(0.1), &shape, &Selection::default()).mesh),
            8.4,
        );
        let code = refused(&exact(0.3), &shape, &Selection::default());
        assert_eq!(code, "mb.model.inset_too_large");
        // The clamp takes less.
        let out = run(&by(0.3), &shape, &Selection::default()).mesh;
        assert_near(area(&out), 8.4);
    }

    #[test]
    fn impossible_requests_are_refused() {
        let cube = cube();
        let code = |distance| refused(&by(distance), &cube, &Selection::default());
        assert_eq!(code(-0.1), "mb.model.distance_invalid");
        assert_eq!(
            refused(&exact(1.0), &cube, &Selection::default()),
            "mb.model.inset_too_large"
        );
        // Clamped, every face keeps a small square, and a face of a fine sphere works as well.
        let wide = run(&by(5.0), &cube, &Selection::default()).mesh;
        assert_eq!(counts(&wide), (8 + 24, 30, 0));
        assert_near(volume(&wide), 8.0);
        let sphere = sphere();
        let one = Selection::of_faces([sphere.faces()[0].0]);
        assert_eq!(counts(&run(&by(1.0), &sphere, &one).mesh).2, 0);
    }
}
