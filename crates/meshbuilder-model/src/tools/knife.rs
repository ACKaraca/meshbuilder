//! Cutting along a drawn path.

use std::collections::{BTreeMap, BTreeSet};

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::outline::{check_shared, flat, partition};
use crate::edit::{Edit, Links, face_normals, key};
use crate::error::codes;
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Changed, Length, Operation, Selection, Takes};

/// The most points of a path.
const MAX_POINTS: usize = 1024;

/// Cuts faces along a path, whose lines become edges.
///
/// The points are places on the surface rather than names of components: a place needs no
/// identifiers from an earlier state of the mesh, so the same path can be drawn, previewed and
/// repeated after other edits, and the operation itself decides what a place means. A place
/// nearer than `snap` to a vertex is that vertex, one nearer than that to an edge lies on the
/// edge, and any other must lie on a face.
///
/// Two points in a row must lie on one face, its border included, so a path over several faces
/// needs a point on each edge it passes. A path that comes back to its first point is closed.
/// Where a path ends inside a face, or closes inside it, further edges join it to the border of
/// the face, because a face can have no hole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Knife {
    /// The points of the path in the coordinates of the object.
    #[schemars(length(max = 1024))]
    pub points: Vec<[f64; 3]>,
    /// How near a point must be to a vertex or an edge to snap to it, and to a face to lie on
    /// it.
    pub snap: Length,
}

impl Default for Knife {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            snap: Length(0.001),
        }
    }
}

/// What a point of the path lies on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    Vertex(u32),
    /// An edge and the part of the way along it.
    Edge([u32; 2], f64),
    Face(usize, Point3),
}

impl Operation for Knife {
    const NAME: &'static str = "knife";
    const TAKES: Takes = Takes::Any;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        _: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let snap = self.snap.0.max(Tolerance::DEFAULT.linear);
        let count = 2..=MAX_POINTS;
        if !count.contains(&self.points.len()) {
            let max = i64::try_from(MAX_POINTS).unwrap_or(i64::MAX);
            return Err(Error::new(codes::KNIFE_POINTS).with_arg("max", max));
        }
        let links = Links::of(mesh);
        let search = Search::of(mesh);
        let spots = self
            .points
            .iter()
            .enumerate()
            .map(|(n, p)| {
                let found = search.near(Point3::from(*p), snap);
                if found.is_empty() {
                    return Err(numbered(codes::KNIFE_OFF_MESH, n));
                }
                Ok(found)
            })
            .collect::<Result<Vec<_>>>()?;
        let spots = choose(mesh, &links, &spots)?;
        let mut edit = Edit::new(mesh, operation);
        let path = nodes(&mut edit, &spots, snap)?;

        // The lines within each face; the ones along an edge need no cut.
        let mut lines: BTreeMap<usize, Vec<([u32; 2], usize)>> = BTreeMap::new();
        for (n, (pair, spots)) in path.windows(2).zip(spots.windows(2)).enumerate() {
            let (&[a, b], &[from, to]) = (pair, spots) else {
                continue;
            };
            let shared = common(mesh, &links, from, to);
            let along = |f: &usize| on_one_side(mesh, *f, from, to);
            if a != b && !shared.iter().any(along) {
                let line = lines
                    .entry(face_between(mesh, &shared, [a, b], &edit))
                    .or_default();
                if !line.iter().any(|(other, _)| key(*other) == key([a, b])) {
                    line.push(([a, b], n));
                }
            }
        }
        let normals = face_normals(mesh);
        for (index, lines) in lines {
            let Some((id, _)) = mesh.faces().get(index) else {
                continue;
            };
            let ring = edit.corners(index).to_vec();
            let mut used = ring.clone();
            let ends: BTreeSet<u32> = lines.iter().flat_map(|(line, _)| *line).collect();
            used.extend(ends.into_iter().filter(|v| !ring.contains(v)));
            let points: Vec<Point3> = used.iter().map(|v| edit.position(*v)).collect();
            let up = normals.get(index).copied().unwrap_or_default();
            let place = |v: &u32| used.iter().position(|x| x == v);
            let place = |v: &u32| place(v).and_then(|i| u32::try_from(i).ok()).unwrap_or(0);
            let outline: Vec<u32> = ring.iter().map(place).collect();
            let split = |count: usize| {
                let lines = lines.iter().take(count);
                let edges: Vec<[u32; 2]> = lines.map(|(line, _)| line.map(|v| place(&v))).collect();
                partition(&flat(&points, &up), std::slice::from_ref(&outline), &edges)
            };
            let Some(parts) = split(lines.len()) else {
                // The first line that cannot be cut is the one to report.
                let wrong = (1..=lines.len()).find(|count| split(*count).is_none());
                let line = lines.get(wrong.unwrap_or(1) - 1);
                return Err(numbered(codes::KNIFE_BLOCKED, line.map_or(0, |(_, n)| *n)));
            };
            edit.remove(index);
            for (ordinal, part) in (0..).zip(parts) {
                let part = part.iter().filter_map(|i| used.get(*i as usize).copied());
                edit.face(
                    Some(index),
                    Inputs::Ordered(&[*id]),
                    ordinal,
                    part.collect(),
                )?;
            }
        }
        let edges = path.windows(2).filter_map(|pair| match *pair {
            [a, b] if a != b => Some([edit.vertex_id(a), edit.vertex_id(b)]),
            _ => None,
        });
        let picked = Selection::of_edges(edges.collect::<Vec<_>>());
        let out = Changed::new(edit.finish(limits)?, picked);
        check_shared(mesh, &out.mesh)?;
        Ok(out)
    }
}

/// The error `code` for the point with the index `n`, which people count from 1.
fn numbered(code: arc_base::ErrorCode, n: usize) -> Error {
    Error::new(code).with_arg("point", i64::try_from(n + 1).unwrap_or(i64::MAX))
}

/// The mesh as the points of a path are looked up in it.
struct Search<'a> {
    mesh: &'a PolyMesh,
    edges: Vec<[u32; 2]>,
    /// The triangles of the faces, with the face.
    triangles: Vec<(usize, [Point3; 3])>,
}

impl<'a> Search<'a> {
    fn of(mesh: &'a PolyMesh) -> Self {
        let faces = mesh.faces().iter().enumerate();
        let triangles = faces.flat_map(|(index, (_, corners))| {
            let triangles = mesh.triangulate_face(corners).into_iter();
            triangles.filter_map(move |t| {
                let points = mesh.corner_positions(&t);
                Some((index, points.try_into().ok()?))
            })
        });
        Self {
            mesh,
            edges: mesh.edges().all,
            triangles: triangles.collect(),
        }
    }

    /// What lies within `snap` of `p`: vertices, or edges when there is none, or faces when
    /// there is neither; the nearest first.
    // shortcut: every component is looked at for every point; use a tree of boxes when paths of
    // many points on meshes of millions of faces become slow.
    fn near(&self, p: Point3, snap: f64) -> Vec<Spot> {
        let mut found: Vec<(f64, Spot)> = (0..)
            .zip(self.mesh.vertices())
            .map(|(v, (_, at))| ((at - p).norm(), Spot::Vertex(v)))
            .filter(|(far, _)| *far <= snap)
            .collect();
        if found.is_empty() {
            let point = |v: u32| self.mesh.vertices().get(v as usize).map(|(_, p)| *p);
            let edges = self.edges.iter().filter_map(|[a, b]| {
                let (from, to) = (point(*a)?, point(*b)?);
                let way = to - from;
                let part = (p - from).dot(&way) / way.norm_squared();
                let part = Some(part).filter(|t| *t > 0.0 && *t < 1.0)?;
                Some(((from + way * part - p).norm(), Spot::Edge([*a, *b], part)))
            });
            found.extend(edges.filter(|(far, _)| *far <= snap));
        }
        if found.is_empty() {
            let faces = self.triangles.iter().filter_map(|(face, [a, b, c])| {
                let up = (b - a).cross(&(c - a)).try_normalize(0.0)?;
                let far = (p - a).dot(&up);
                let at = p - up * far;
                // On the line between two triangles of a face either will do.
                let within = [(a, b), (b, c), (c, a)].into_iter().all(|(a, b)| {
                    let way = b - a;
                    let side = way.cross(&(at - a)).dot(&up);
                    side >= -Tolerance::DEFAULT.linear * way.norm()
                });
                within.then_some((far.abs(), Spot::Face(*face, at)))
            });
            found.extend(faces.filter(|(far, _)| *far <= snap));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.truncate(16);
        found.into_iter().map(|(_, spot)| spot).collect()
    }
}

/// The faces a spot lies on.
fn faces_at(links: &Links, spot: Spot) -> Vec<usize> {
    match spot {
        Spot::Vertex(v) => links.at_vertex(v).to_vec(),
        Spot::Edge(edge, _) => links.at_edge(edge).to_vec(),
        Spot::Face(face, _) => vec![face],
    }
}

fn common(mesh: &PolyMesh, links: &Links, a: Spot, b: Spot) -> Vec<usize> {
    let mut faces = faces_at(links, a);
    let other = faces_at(links, b);
    faces.retain(|f| *f < mesh.faces().len() && other.contains(f));
    faces
}

/// Picks one spot per point so that every two in a row lie on one face; where surfaces touch, a
/// point can be on several.
fn choose(mesh: &PolyMesh, links: &Links, spots: &[Vec<Spot>]) -> Result<Vec<Spot>> {
    // Per point its spots that the path can reach, with the place of the one before.
    let mut reached: Vec<Vec<(Spot, usize)>> = Vec::with_capacity(spots.len());
    for (n, here) in spots.iter().enumerate() {
        let from = |spot: &Spot| match reached.last() {
            None => Some(0),
            Some(before) => before
                .iter()
                .position(|(other, _)| !common(mesh, links, *other, *spot).is_empty()),
        };
        let here: Vec<_> = here
            .iter()
            .filter_map(|spot| Some((*spot, from(spot)?)))
            .collect();
        if here.is_empty() {
            return Err(numbered(codes::KNIFE_BLOCKED, n.saturating_sub(1)));
        }
        reached.push(here);
    }
    let mut out = Vec::with_capacity(reached.len());
    let mut at = 0;
    for here in reached.iter().rev() {
        if let Some((spot, before)) = here.get(at) {
            out.push(*spot);
            at = *before;
        }
    }
    out.reverse();
    Ok(out)
}

/// The vertices of the path: those of the mesh, and new ones on edges and in faces. A place
/// the path visits again is the same vertex.
fn nodes(edit: &mut Edit<'_>, spots: &[Spot], snap: f64) -> Result<Vec<u32>> {
    let mut out: Vec<u32> = Vec::with_capacity(spots.len());
    // The new vertices of each edge with their part of the way.
    let mut on: BTreeMap<[u32; 2], Vec<(f64, u32)>> = BTreeMap::new();
    let mut within: Vec<(usize, u32)> = Vec::new();
    for spot in spots {
        let same = |edit: &Edit<'_>, v: &u32, p: Point3| (edit.position(*v) - p).norm() <= snap;
        let node = match *spot {
            Spot::Vertex(v) => v,
            Spot::Edge(edge, part) => {
                let [a, b] = edge.map(|v| edit.position(v));
                let at = a.lerp(&b, part);
                let known = on.entry(edge).or_default();
                if let Some((_, v)) = known.iter().find(|(_, v)| same(edit, v, at)) {
                    *v
                } else {
                    let ids = edge.map(|v| edit.vertex_id(v));
                    let ordinal = u32::try_from(known.len()).unwrap_or(u32::MAX);
                    let made = edit.vertex(Inputs::Set(&ids), ordinal, at)?;
                    known.push((part, made));
                    made
                }
            }
            Spot::Face(face, at) => {
                let known = within.iter().filter(|(f, _)| *f == face);
                if let Some((_, v)) = known.clone().find(|(_, v)| same(edit, v, at)) {
                    *v
                } else {
                    let ordinal = u32::try_from(known.count()).unwrap_or(u32::MAX);
                    let id = edit.source().faces().get(face).map(|(id, _)| *id);
                    let from = [id.unwrap_or(crate::identity::ComponentId(0))];
                    let made = edit.vertex(Inputs::Ordered(&from), ordinal, at)?;
                    within.push((face, made));
                    made
                }
            }
        };
        out.push(node);
    }
    for ([a, b], mut made) in on {
        made.sort_by(|x, y| x.0.total_cmp(&y.0));
        let chain: Vec<u32> = made.iter().map(|(_, v)| *v).collect();
        for (index, (_, corners)) in edit.source().faces().iter().enumerate() {
            let Some(side) = sides(corners).find(|side| key(*side) == [a, b]) else {
                continue;
            };
            let mut ring = edit.corners(index).to_vec();
            if let Some(at) = ring.iter().position(|v| *v == side[0]) {
                let mut chain = chain.clone();
                if side[0] == b {
                    chain.reverse();
                }
                ring.splice(at + 1..=at, chain);
            }
            edit.set_corners(index, ring);
        }
        let whole = [vec![a], chain, vec![b]].concat();
        for pair in whole.windows(2) {
            if let &[from, to] = pair {
                edit.mark([a, b], [from, to]);
            }
        }
    }
    Ok(out)
}

/// Whether both spots lie on one side of `face`.
fn on_one_side(mesh: &PolyMesh, face: usize, a: Spot, b: Spot) -> bool {
    let on = |spot: Spot, side: [u32; 2]| match spot {
        Spot::Vertex(v) => side.contains(&v),
        Spot::Edge(edge, _) => edge == key(side),
        Spot::Face(..) => false,
    };
    let corners = mesh.faces().get(face).map_or(&[][..], |(_, c)| c);
    sides(corners).any(|side| on(a, side) && on(b, side))
}

/// The one of the `shared` faces the line `a`-`b` runs over: with several, the one whose plane
/// it lies in.
fn face_between(mesh: &PolyMesh, shared: &[usize], [a, b]: [u32; 2], edit: &Edit<'_>) -> usize {
    let off = |face: &usize| -> f64 {
        let Some((_, corners)) = mesh.faces().get(*face) else {
            return f64::INFINITY;
        };
        let points = mesh.corner_positions(corners);
        let up = crate::mesh::newell(&points).unwrap_or_default();
        let middle = crate::edit::middle(&points);
        let far = |v: u32| (edit.position(v) - middle).dot(&up).abs();
        far(a) + far(b)
    };
    let nearest = shared.iter().min_by(|x, y| off(x).total_cmp(&off(y)));
    nearest.copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{
        area, assert_near, counts, cube, polygons, refused, run, sheet, sphere, volume,
    };
    use super::*;
    use crate::attributes::EdgeAttributes;
    use crate::edit::middle;

    fn along(points: &[[f64; 3]]) -> Knife {
        Knife {
            points: points.to_vec(),
            ..Knife::default()
        }
    }

    fn cut(mesh: &PolyMesh, points: &[[f64; 3]]) -> Changed {
        run(&along(points), mesh, &Selection::default())
    }

    #[test]
    fn a_path_from_edge_to_edge_splits_the_face_and_its_neighbors_follow() {
        let cube = cube();
        let out = cut(&cube, &[[-1.0, 0.0, 1.0], [1.0, 0.5, 1.0]]);
        assert_eq!(counts(&out.mesh), (10, 7, 0));
        assert_eq!(out.picked.edges.len(), 1);
        assert_near(volume(&out.mesh), 8.0);
        // Around the box and back to the start, over a corner and with a bend on the top.
        let around = [
            [-1.0, 0.0, 1.0],
            [0.0, 0.3, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 0.0, -1.0],
            [-1.0, 0.0, -1.0],
            [-1.0, 0.0, 1.0],
        ];
        let out = cut(&cube, &around);
        assert_eq!(counts(&out.mesh), (8 + 4, 6 + 4, 0));
        assert_eq!(out.picked.edges.len(), 5);
        assert_near(volume(&out.mesh), 8.0);
        // Along an edge there is nothing to cut, but the edge is split.
        let out = cut(&cube, &[[-0.5, 1.0, 1.0], [0.5, 1.0, 1.0]]);
        assert_eq!(counts(&out.mesh), (10, 6, 0));
    }

    #[test]
    fn a_path_inside_a_face_is_joined_to_its_border() {
        let cube = cube();
        let window = [
            [-0.5, -0.5, 1.0],
            [0.5, -0.5, 1.0],
            [0.5, 0.5, 1.0],
            [-0.5, 0.5, 1.0],
            [-0.5, -0.5, 1.0],
        ];
        let out = cut(&cube, &window);
        // The window and two faces around it.
        assert_eq!(counts(&out.mesh), (12, 8, 0));
        assert_eq!(out.picked.edges.len(), 4);
        assert_near(volume(&out.mesh), 8.0);
        let out = cut(&cube, &[[-1.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.2, 0.3, 1.0]]);
        assert_eq!(counts(&out.mesh), (11, 7, 0));
        assert_eq!(out.picked.edges.len(), 2);
        assert_near(volume(&out.mesh), 8.0);
    }

    #[test]
    fn a_path_over_a_sphere_and_a_sheet_snaps_and_keeps_marks() {
        let sphere = sphere();
        let (_, face) = &sphere.faces()[40];
        let p = sphere.corner_positions(face);
        let mid = |a: usize, b: usize| -> [f64; 3] { middle(&[p[a], p[b]]).into() };
        let near = [p[0].x + 1e-4, p[0].y, p[0].z];
        let out = cut(&sphere, &[near, mid(1, 2)]).mesh;
        assert_eq!(out.vertices().len(), sphere.vertices().len() + 1);
        assert_eq!(out.faces().len(), sphere.faces().len() + 1);
        assert_eq!(out.edges().border, 0);
        let sheet = sheet(2);
        let ids = [1, 4].map(|v: usize| sheet.vertices()[v].0);
        let mut marks = sheet.attributes().clone();
        let seam = EdgeAttributes {
            seam: true,
            ..EdgeAttributes::default()
        };
        marks.set_edge(ids, seam);
        let sheet = sheet.with_attributes(marks);
        let out = cut(&sheet, &[[0.0, 0.5, 0.0], [1.0, 0.5, 0.0], [2.0, 0.5, 0.0]]).mesh;
        assert_eq!(out.faces().len(), 6);
        assert_near(area(&out), 4.0);
        assert_eq!(out.attributes().edges.len(), 2);
    }

    #[test]
    fn paths_that_leave_the_surface_are_refused_with_the_point() {
        let cube = cube();
        let code = |points: &[[f64; 3]]| refused(&along(points), &cube, &Selection::default());
        assert_eq!(code(&[]), "mb.model.knife_points");
        let start = [-1.0, 0.0, 1.0];
        assert_eq!(code(&[start, [0.0, 0.0, 2.0]]), "mb.model.knife_off_mesh");
        assert_eq!(code(&[start, [0.0, 0.0, -1.0]]), "mb.model.knife_blocked");
        let crossing = [start, [1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0]];
        assert_eq!(code(&crossing), "mb.model.knife_blocked");
        // Over the gap of a concave face.
        let arrow = [
            [0.0, 0.0, 0.0],
            [2.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
        ];
        let arrow = polygons(&arrow, &[vec![0, 1, 2, 3]]);
        let over = along(&[[2.0, -1.0, 0.0], [2.0, 1.0, 0.0]]);
        let code = refused(&over, &arrow, &Selection::default());
        assert_eq!(code, "mb.model.knife_blocked");
    }
}
