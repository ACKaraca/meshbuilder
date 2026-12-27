//! Closing holes.

use std::collections::BTreeSet;

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::outline::{check_room, check_shared, direction, fans, loops};
use super::subdivide::center;
use crate::edit::{Edit, Links};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// The longest hole whose corners a grid looks for in every place.
const MAX_SEARCH: usize = 1024;

/// How a hole is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum FillKind {
    /// One face.
    #[default]
    Face,
    /// Triangles around a new vertex in the middle.
    Fan,
    /// Rows of quadrilaterals between four sides. A hole with an odd number of edges cannot have
    /// them and gets triangles, one with three edges a face.
    Grid,
}

/// Closes the holes at the picked components, or every hole when nothing is picked. Three or
/// more picked vertices of a larger hole get a face of their own, and the rest stays open. The
/// outer border of a flat sheet is no hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Fill {
    /// How a hole is closed.
    pub kind: FillKind,
}

impl Operation for Fill {
    const NAME: &'static str = "fill";
    const TAKES: Takes = Takes::Any;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let links = Links::of(mesh);
        let named = Selection {
            faces: BTreeSet::new(),
            ..picked.clone()
        }
        .vertex_indices(mesh);
        // A picked face stands for the holes beside it, not for its corners.
        let faces = picked.face_indices(mesh);
        let beside = |side: [u32; 2]| links.at_edge(side).first().copied();
        let mut edit = Edit::new(mesh, operation);
        let mut made = Vec::new();
        for ring in holes(mesh, &links) {
            let some: Vec<u32> = ring.iter().copied().filter(|v| named.contains(v)).collect();
            let touched = || {
                let mut faces_beside = sides(&ring).filter_map(beside);
                faces_beside.any(|f| faces.contains(&f))
            };
            if !(picked.is_empty() || !some.is_empty() || touched()) || lies_on(mesh, &links, &ring)
            {
                continue;
            }
            let parent = sides(&ring).find_map(beside);
            let ring = if some.len() < 3 { ring } else { some };
            made.extend(self.close(&mut edit, &ring, parent, limits)?);
        }
        if made.is_empty() {
            return Err(Error::new(codes::NO_HOLE));
        }
        let out = Changed::new(edit.finish(limits)?, Selection::of_faces(made));
        check_shared(mesh, &out.mesh)?;
        Ok(out)
    }
}

/// The loops of border sides, in the direction a face that closes them runs.
fn holes(mesh: &PolyMesh, links: &Links) -> Vec<Vec<u32>> {
    let border: BTreeSet<u32> = links
        .edges
        .iter()
        .filter(|(_, faces)| faces.len() == 1)
        .flat_map(|(edge, _)| *edge)
        .collect();
    // Two holes that share a vertex are two fans there. A vertex at an edge of more than two
    // faces has no such order, and the loops through it stay open.
    let fans = border
        .iter()
        .filter_map(|v| Some((*v, fans(mesh, links, *v).ok()?)));
    let steps = fans.flat_map(|(v, fans)| {
        let open = fans.into_iter().filter(|fan| !fan.closed);
        open.filter_map(move |fan| Some([v, *fan.ends.last()?]))
    });
    loops(steps)
}

/// Whether a face over `ring` would lie on the faces around it, as over the outer border of a
/// flat sheet.
fn lies_on(mesh: &PolyMesh, links: &Links, ring: &[u32]) -> bool {
    let Some(normal) = newell(&mesh.corner_positions(ring)) else {
        return true;
    };
    let faces = sides(ring).flat_map(|side| links.at_edge(side));
    faces.filter_map(|f| mesh.faces().get(*f)).all(|(_, c)| {
        newell(&mesh.corner_positions(c)).is_none_or(|n| n.dot(&normal) < 1.0e-9 - 1.0)
    })
}

impl Fill {
    fn close(
        self,
        edit: &mut Edit<'_>,
        ring: &[u32],
        parent: Option<usize>,
        limits: &Limits,
    ) -> Result<Vec<ComponentId>> {
        let ids: Vec<ComponentId> = ring.iter().map(|v| edit.vertex_id(*v)).collect();
        let points: Vec<Point3> = ring.iter().map(|v| edit.position(*v)).collect();
        let kind = match self.kind {
            FillKind::Grid if ring.len() == 3 => FillKind::Face,
            FillKind::Grid if ring.len() % 2 == 1 => FillKind::Fan,
            kind => kind,
        };
        let rings = match (kind, center(edit.source(), ring)) {
            (FillKind::Grid, _) => grid(edit, ring, &ids, &points, limits)?,
            (FillKind::Fan, Some(center)) => {
                let center = edit.vertex(Inputs::Set(&ids), 0, center)?;
                sides(ring).map(|[a, b]| vec![a, b, center]).collect()
            }
            // From no point inside could a fan reach every side of this hole.
            (FillKind::Fan | FillKind::Face, _) => vec![ring.to_vec()],
        };
        (0..)
            .zip(rings)
            .map(|(ordinal, ring)| edit.face(parent, Inputs::Set(&ids), ordinal, ring))
            .collect()
    }
}

/// The quadrilaterals of a grid over `ring`, which has an even number of vertices: opposite sides have as many edges, and every
/// point inside follows from the four sides (a Coons patch).
fn grid(
    edit: &mut Edit<'_>,
    ring: &[u32],
    ids: &[ComponentId],
    points: &[Point3],
    limits: &Limits,
) -> Result<Vec<Vec<u32>>> {
    let n = ring.len();
    let (start, wide) = corners(points);
    let high = n / 2 - wide;
    check_room((wide * high) as u64, limits)?;
    // The place in the ring of the border point in the column `i` and the row `j`.
    let border = |i: usize, j: usize| {
        let along = if j == 0 {
            i
        } else if i == wide {
            wide + j
        } else if j == high {
            wide + high + (wide - i)
        } else {
            2 * wide + high + (high - j)
        };
        (start + along) % n
    };
    let at = |i: usize, j: usize| {
        let point = points.get(border(i, j)).copied();
        point.unwrap_or_else(Point3::origin)
    };
    let mut rows: Vec<Vec<u32>> = Vec::with_capacity(high + 1);
    let mut ordinal = 0;
    for j in 0..=high {
        let mut row = Vec::with_capacity(wide + 1);
        for i in 0..=wide {
            if i % wide == 0 || j % high == 0 {
                row.extend(ring.get(border(i, j)));
                continue;
            }
            #[allow(clippy::cast_precision_loss, reason = "sides of a hole")]
            let (x, y) = (i as f64 / wide as f64, j as f64 / high as f64);
            let across = at(0, j).lerp(&at(wide, j), x);
            let up = at(i, 0).lerp(&at(i, high), y);
            let flat = at(0, 0).lerp(&at(wide, 0), x);
            let flat = flat.lerp(&at(0, high).lerp(&at(wide, high), x), y);
            ordinal += 1;
            row.push(edit.vertex(Inputs::Set(ids), ordinal, across + (up - flat))?);
        }
        rows.push(row);
    }
    let bands = rows.windows(2).flat_map(|pair| {
        let [low, high] = [pair.first(), pair.last()].map(|r| r.map_or(&[][..], Vec::as_slice));
        low.windows(2).zip(high.windows(2))
    });
    let faces = bands.filter_map(|(low, high)| match (low, high) {
        (&[a, b], &[d, c]) => Some(vec![a, b, c, d]),
        _ => None,
    });
    Ok(faces.collect())
}

/// Where the first side of a grid over the loop `points` starts and how many edges it has: the
/// four corners are where the loop turns most, and the grid is as square as that leaves free.
fn corners(points: &[Point3]) -> (usize, usize) {
    let n = points.len();
    let point = |i: usize| points.get(i % n).copied().unwrap_or_else(Point3::origin);
    let way = |i: usize| -> Vector3 { direction(point(i), point(i + 1)).unwrap_or_default() };
    let turns: Vec<f64> = (0..n)
        .map(|i| way(i + n - 1).dot(&way(i)).clamp(-1.0, 1.0).acos())
        .collect();
    let turn = |i: usize| turns.get(i % n).copied().unwrap_or_default();
    // shortcut: in a longer hole only sides of equal length are tried; search from the sharpest
    // corners when long narrow holes of that size turn up.
    let widths = if n > MAX_SEARCH {
        n / 4..=n / 4
    } else {
        1..=n / 2 - 1
    };
    let mut best = (f64::MIN, 0, 1);
    for wide in widths {
        #[allow(clippy::cast_precision_loss, reason = "sides of a hole")]
        let long = wide.abs_diff(n / 2 - wide) as f64 / n as f64;
        for start in 0..n / 2 {
            let sum =
                turn(start) + turn(start + wide) + turn(start + n / 2) + turn(start + n / 2 + wide);
            let score = sum - 0.1 * long;
            if score > best.0 + 1.0e-9 {
                best = (score, start, wide);
            }
        }
    }
    (best.1, best.2)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{
        LIMITS, area, assert_near, counts, cube, facing, refused, run, sheet, sphere, volume,
    };
    use super::*;
    use crate::primitive::Primitive;

    fn with(kind: FillKind) -> Fill {
        Fill { kind }
    }

    #[test]
    fn every_hole_or_the_picked_one_is_closed() {
        let cube = cube();
        let ends = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]].map(|d| facing(&cube, d));
        let tube = run(&Delete {}, &cube, &Selection::of_faces(ends)).mesh;
        assert_eq!(counts(&tube), (8, 4, 8));
        for (kind, faces) in [
            (FillKind::Face, 6),
            (FillKind::Fan, 12),
            (FillKind::Grid, 6),
        ] {
            let out = run(&with(kind), &tube, &Selection::default());
            assert_eq!(out.mesh.faces().len(), faces);
            assert_eq!(out.picked.faces.len(), faces - 4);
            assert_near(volume(&out.mesh), 8.0);
        }
        let top = tube.vertices().iter().find(|(_, p)| p.z > 0.0).unwrap().0;
        let one = run(&Fill::default(), &tube, &Selection::of_vertices([top])).mesh;
        assert_eq!(counts(&one), (8, 5, 4));
        // Three corners of the opening: a triangle, and a smaller opening.
        let three = tube.vertices().iter().filter(|(_, p)| p.z > 0.0).take(3);
        let three = Selection::of_vertices(three.map(|(id, _)| *id));
        let part = run(&Fill::default(), &tube, &three).mesh;
        assert_eq!(counts(&part), (8, 5, 7));
        let closed = refused(&Fill::default(), &cube, &Selection::default());
        assert_eq!(closed, "mb.model.no_hole");
    }

    #[test]
    fn a_round_opening_gets_a_square_grid() {
        let cylinder = Primitive::Cylinder {
            radius: 1.0,
            height: 2.0,
            segments: 32,
        };
        let cylinder = cylinder.mesh(1, &LIMITS).unwrap();
        let ends = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]].map(|d| facing(&cylinder, d));
        let tube = run(&Delete {}, &cylinder, &Selection::of_faces(ends)).mesh;
        let out = run(&with(FillKind::Grid), &tube, &Selection::default()).mesh;
        assert_eq!(counts(&out), (64 + 2 * 49, 32 + 2 * 64, 0));
        assert_near(volume(&out), volume(&cylinder));
        assert_near(area(&out), area(&cylinder));
        // Around the pole of a sphere, cut off at a ring of 16.
        let sphere = sphere();
        let pole = Selection::of_vertices([sphere.vertices()[0].0]);
        let open = run(&Delete {}, &sphere, &pole).mesh;
        let out = run(&with(FillKind::Grid), &open, &Selection::default()).mesh;
        assert_eq!(counts(&out).2, 0);
    }

    #[test]
    fn the_outside_of_a_sheet_is_no_hole_but_an_opening_in_it_is() {
        let sheet = sheet(3);
        let code = refused(&Fill::default(), &sheet, &Selection::default());
        assert_eq!(code, "mb.model.no_hole");
        let middle = Selection::of_faces([sheet.faces()[4].0]);
        let open = run(&Delete {}, &sheet, &middle).mesh;
        let out = run(&Fill::default(), &open, &Selection::default()).mesh;
        assert_eq!(counts(&out), counts(&sheet));
        assert_near(area(&out), 9.0);
        // Two openings that share a vertex.
        let two = Selection::of_faces([0, 4].map(|n| sheet.faces()[n].0));
        let open = run(&Delete {}, &sheet, &two).mesh;
        let out = run(&Fill::default(), &open, &Selection::default()).mesh;
        assert!(area(&out) > 7.9);
        let three = Primitive::Cylinder {
            radius: 1.0,
            height: 1.0,
            segments: 5,
        };
        let odd = three.mesh(1, &LIMITS).unwrap();
        let end = Selection::of_faces([facing(&odd, [0.0, 0.0, 1.0])]);
        let odd = run(&Delete {}, &odd, &end).mesh;
        let out = run(&with(FillKind::Grid), &odd, &Selection::default());
        assert_eq!(counts(&out.mesh), (11, 6 + 5, 0));
        // A corner of a box cut open: a triangle.
        let cube = cube();
        let cut = crate::tools::bevel::BevelVertices::default();
        let corner = Selection::of_vertices([cube.vertices()[0].0]);
        let cut = run(&cut, &cube, &corner);
        let open = run(&Delete {}, &cut.mesh, &cut.picked).mesh;
        let out = run(&with(FillKind::Grid), &open, &Selection::default());
        assert_eq!(out.picked.faces.len(), 1);
        assert_near(volume(&out.mesh), volume(&cut.mesh));
    }
}
