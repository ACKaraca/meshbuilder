//! Removing what a mesh is better without.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::{Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::topology::{outline, weld};
use super::{groups, some_change};
use crate::edit::{Edit, key};
use crate::identity::ComponentId;
use crate::mesh::{PolyMesh, newell, sides};
use crate::operation::{Changed, Operation, Selection, Takes};

/// Removes faces without area, faces that double another one and vertices no face uses. The faces
/// beside close over what goes, so a closed body stays closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Clean {}

impl Operation for Clean {
    const NAME: &'static str = "clean";
    const TAKES: Takes = Takes::Any;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let short = join_short_sides(mesh, operation, limits)?;
        let mesh_now = short.as_ref().unwrap_or(mesh);
        let mut rings = Rings::of(mesh_now);
        rings.close_flat(mesh_now);
        rings.drop_doubles(|_| true);
        let mut edit = Edit::new(mesh_now, operation);
        for (index, ring) in rings.rings.into_iter().enumerate() {
            match ring {
                Some(ring) => edit.set_corners(index, ring),
                None => edit.remove(index),
            }
        }
        let out = without_loose(&edit.finish(limits)?, limits)?;
        some_change(out != *mesh)?;
        Ok(Changed::new(out, picked.clone()))
    }
}

/// `mesh` with the ends of the sides without length joined, where they belong to a face without
/// area; `None` when there are none.
fn join_short_sides(mesh: &PolyMesh, operation: u128, limits: &Limits) -> Result<Option<PolyMesh>> {
    let mut edit = Edit::new(mesh, operation);
    let flat = mesh.faces().iter().filter(|(_, c)| is_flat(mesh, c));
    let short: Vec<[usize; 2]> = flat
        .flat_map(|(_, corners)| sides(corners))
        .filter(|[a, b]| {
            (edit.position(*a) - edit.position(*b)).norm() <= Tolerance::DEFAULT.linear
        })
        .map(|side| side.map(|v| v as usize))
        .collect();
    if short.is_empty() {
        return Ok(None);
    }
    let first = groups(mesh.vertices().len(), short);
    weld(&mut edit, |v| {
        let first = first.get(v as usize).and_then(|f| u32::try_from(*f).ok());
        first.unwrap_or(v)
    })?;
    edit.finish(limits).map(Some)
}

fn is_flat(mesh: &PolyMesh, corners: &[u32]) -> bool {
    newell(&mesh.corner_positions(corners)).is_none()
}

/// `mesh`, made from `before` by joining vertices, without the faces that thereby came to lie
/// on each other or back to back.
pub(crate) fn without_folds(
    mesh: PolyMesh,
    before: &PolyMesh,
    limits: &Limits,
) -> Result<PolyMesh> {
    let old: HashMap<ComponentId, &Vec<u32>> =
        before.faces().iter().map(|(id, c)| (*id, c)).collect();
    let same = |face: usize| {
        let id = |mesh: &PolyMesh, v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
        mesh.faces().get(face).is_some_and(|(face, corners)| {
            let now = corners.iter().map(|v| id(&mesh, *v));
            old.get(face)
                .is_some_and(|old| now.eq(old.iter().map(|v| id(before, *v))))
        })
    };
    let mut rings = Rings::of(&mesh);
    rings.drop_doubles(|face| !same(face));
    if rings.rings.iter().all(Option::is_some) {
        return Ok(mesh);
    }
    let mut edit = Edit::new(&mesh, 0);
    for (index, ring) in rings.rings.iter().enumerate() {
        if ring.is_none() {
            edit.remove(index);
        }
    }
    let out = edit.finish(limits)?;
    // A body that is pressed flat keeps both its sides.
    let open = out.edges().border > mesh.edges().border;
    Ok(if open { mesh } else { out })
}

/// `mesh` without the vertices no face uses.
fn without_loose(mesh: &PolyMesh, limits: &Limits) -> Result<PolyMesh> {
    let mut faces = mesh.faces().to_vec();
    let used: HashSet<u32> = faces.iter().flat_map(|(_, c)| c.iter().copied()).collect();
    let mut after = vec![0; mesh.vertices().len()];
    let mut vertices = Vec::with_capacity(used.len());
    for (index, vertex) in (0_u32..).zip(mesh.vertices()) {
        if used.contains(&index)
            && let Some(slot) = after.get_mut(index as usize)
        {
            *slot = u32::try_from(vertices.len()).unwrap_or(u32::MAX);
            vertices.push(*vertex);
        }
    }
    for corner in faces.iter_mut().flat_map(|(_, c)| c) {
        *corner = after.get(*corner as usize).copied().unwrap_or(u32::MAX);
    }
    Ok(PolyMesh::new(vertices, faces, limits)?.with_attributes(mesh.attributes().clone()))
}

/// The corners of the faces while some of them go, and which faces are at each edge.
struct Rings {
    rings: Vec<Option<Vec<u32>>>,
    beside: HashMap<[u32; 2], Vec<usize>>,
}

impl Rings {
    fn of(mesh: &PolyMesh) -> Self {
        let mut out = Self {
            rings: vec![None; mesh.faces().len()],
            beside: HashMap::new(),
        };
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            out.set(index, Some(corners.clone()));
        }
        out
    }

    fn at(&self, index: usize) -> &[u32] {
        let ring = self.rings.get(index).and_then(Option::as_ref);
        ring.map_or(&[], Vec::as_slice)
    }

    fn at_edge(&self, side: [u32; 2]) -> &[usize] {
        self.beside.get(&key(side)).map_or(&[], Vec::as_slice)
    }

    fn set(&mut self, index: usize, ring: Option<Vec<u32>>) {
        let old = self.at(index).to_vec();
        for side in sides(&old) {
            if let Some(faces) = self.beside.get_mut(&key(side)) {
                faces.retain(|f| *f != index);
            }
        }
        for side in sides(ring.as_deref().unwrap_or_default()) {
            self.beside.entry(key(side)).or_default().push(index);
        }
        if let Some(slot) = self.rings.get_mut(index) {
            *slot = ring;
        }
    }

    /// Takes the faces without area away. Where that would open edges, the face beside the
    /// longest side takes the other sides into its outline.
    fn close_flat(&mut self, mesh: &PolyMesh) {
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            if !is_flat(mesh, corners) || self.at(index).is_empty() {
                continue;
            }
            let ring = self.at(index).to_vec();
            let others = |side| self.at_edge(side).iter().filter(move |f| **f != index);
            let with = |count| sides(&ring).filter(|s| others(*s).count() == count).count();
            if with(1) <= with(0) {
                self.set(index, None);
                continue;
            }
            let length = |side: &[u32; 2]| match mesh.corner_positions(side)[..] {
                [a, b] => (b - a).norm(),
                _ => 0.0,
            };
            let mut open: Vec<[u32; 2]> = sides(&ring).collect();
            open.sort_by(|a, b| length(b).total_cmp(&length(a)));
            let grown = open
                .iter()
                .flat_map(|side| others(*side))
                .find_map(|other| Some((*other, outline(&[self.at(*other), &ring])?)));
            // A face that nothing can close over stays.
            if let Some((other, grown)) = grown {
                self.set(index, None);
                self.set(other, Some(grown));
            }
        }
    }

    /// Takes the faces away that have the same corners as another one, where one of them is
    /// `picked`. Two that lie back to back
    /// become one or none, whatever leaves the surface around them in better order.
    fn drop_doubles(&mut self, picked: impl Fn(usize) -> bool) {
        let mut same: BTreeMap<Vec<u32>, Vec<usize>> = BTreeMap::new();
        for index in 0..self.rings.len() {
            let mut set = self.at(index).to_vec();
            if !set.is_empty() {
                set.sort_unstable();
                same.entry(set).or_default().push(index);
            }
        }
        let mut pairs: Vec<[usize; 2]> = Vec::new();
        for faces in same.into_values() {
            if !faces.iter().any(|f| picked(*f)) {
                continue;
            }
            let Some((first, rest)) = faces.split_first() else {
                continue;
            };
            let along: HashSet<[u32; 2]> = sides(self.at(*first)).collect();
            let mut back = None;
            for face in rest {
                if back.is_some() || sides(self.at(*face)).any(|side| along.contains(&side)) {
                    self.set(*face, None);
                } else {
                    back = Some(*face);
                }
            }
            pairs.extend(back.map(|back| [*first, back]));
        }
        let place: HashMap<usize, usize> = pairs.iter().map(|p| p[0]).zip(0..).collect();
        let joined = pairs.iter().enumerate().flat_map(|(n, [face, _])| {
            let beside = sides(self.at(*face)).flat_map(|side| self.at_edge(side));
            beside.filter_map(|f| place.get(f)).map(move |m| [n, *m])
        });
        let group = groups(pairs.len(), joined.collect::<Vec<_>>());
        let mut parts: BTreeMap<usize, Vec<[usize; 2]>> = BTreeMap::new();
        for (part, pair) in group.iter().zip(&pairs) {
            parts.entry(*part).or_default().push(*pair);
        }
        for pairs in parts.into_values() {
            self.drop_pairs(&pairs);
        }
    }

    /// Decides over `pairs` of faces back to back that hang together.
    fn drop_pairs(&mut self, pairs: &[[usize; 2]]) {
        let own: BTreeSet<usize> = pairs.iter().flatten().copied().collect();
        let mut edges: BTreeMap<[u32; 2], usize> = BTreeMap::new();
        for [face, _] in pairs {
            for side in sides(self.at(*face)) {
                *edges.entry(key(side)).or_default() += 1;
            }
        }
        let around = |side: [u32; 2]| {
            let faces = self.at_edge(side).iter();
            faces.copied().filter(|f| !own.contains(f))
        };
        let faults = |keep: usize| {
            let faces = edges.iter().map(|(e, n)| around(*e).count() + keep * n);
            let faces: Vec<usize> = faces.collect();
            let count = |wrong: fn(usize) -> bool| faces.iter().filter(|n| wrong(**n)).count();
            (count(|n| n == 1), count(|n| n > 2))
        };
        // A sheet with two sides that touches nothing else keeps one of them.
        let alone = edges.keys().all(|e| around(*e).next().is_none());
        let keep = [1, 0, 2].into_iter().min_by_key(|keep| faults(*keep));
        let keep = keep.filter(|_| !alone).unwrap_or(1);
        // The side that stays runs against the faces around it.
        let fits = |face: usize| {
            let against = sides(self.at(face)).filter(|[a, b]| {
                around([*a, *b]).any(|f| sides(self.at(f)).any(|side| side == [*b, *a]))
            });
            against.count()
        };
        let gone: Vec<usize> = pairs
            .iter()
            .flat_map(|[one, two]| match keep {
                0 => vec![*one, *two],
                1 if fits(*two) > fits(*one) => vec![*one],
                1 => vec![*two],
                _ => Vec::new(),
            })
            .collect();
        for face in gone {
            self.set(face, None);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use arc_base::math::Point3;

    use super::super::testing::{assert_near, counts, cube, polygons, refused, run, volume};
    use super::*;

    #[test]
    fn doubles_slivers_and_loose_vertices_go() {
        let cube = cube();
        let mut vertices = cube.vertices().to_vec();
        vertices.push((ComponentId(1), Point3::new(5.0, 0.0, 0.0)));
        vertices.push((ComponentId(2), Point3::new(1.0, 1.0, 0.0)));
        let mut faces = cube.faces().to_vec();
        let mut twice = faces[0].1.clone();
        twice.reverse();
        faces.push((ComponentId(3), twice));
        // Corners 2 and 6 and the point between them lie on one line.
        faces.push((ComponentId(4), vec![2, 6, 9]));
        let dirty = PolyMesh::new(vertices, faces, &Limits::DEFAULT).unwrap();
        let out = run(&Clean {}, &dirty, &Selection::default()).mesh;
        assert_eq!(counts(&out), (8, 6, 0));
        assert_eq!(out, cube);
        let code = refused(&Clean {}, &cube, &Selection::default());
        assert_eq!(code, "mb.model.nothing_to_change");
    }

    /// The points and faces of the box of 2 m.
    fn parts() -> (Vec<[f64; 3]>, Vec<Vec<u32>>) {
        let cube = cube();
        let points = cube.vertices().iter().map(|(_, p)| [p.x, p.y, p.z]);
        let faces = cube.faces().iter().map(|(_, c)| c.clone());
        (points.collect(), faces.collect())
    }

    #[test]
    fn a_closed_body_stays_closed() {
        let clean = |points: &[[f64; 3]], faces: &[Vec<u32>]| {
            let mesh = polygons(points, faces);
            assert_eq!(mesh.edges().border, 0);
            run(&Clean {}, &mesh, &Selection::default()).mesh
        };
        // A sliver between the top and the front, whose middle corner only the front has, and a
        // second one between the first and the top.
        let (mut points, mut faces) = parts();
        points.extend([[0.0, -1.0, 1.0], [0.5, -1.0, 1.0]]);
        faces[2] = vec![0, 1, 5, 8, 4];
        faces.push(vec![4, 8, 5]);
        let out = clean(&points[..9], &faces);
        assert_eq!(counts(&out), (9, 6, 0));
        assert_near(volume(&out), 8.0);
        faces[2] = vec![0, 1, 5, 9, 8, 4];
        faces.push(vec![8, 9, 5]);
        let out = clean(&points, &faces);
        assert_eq!(counts(&out), (10, 6, 0));
        assert_near(volume(&out), 8.0);
        // An edge without length between two of the sides: its ends become one again.
        let (mut points, mut faces) = parts();
        points.push(points[4]);
        faces[1] = vec![4, 5, 6, 7, 8];
        faces[5] = vec![3, 0, 8, 7];
        faces.push(vec![0, 4, 8]);
        let out = clean(&points, &faces);
        assert_eq!(counts(&out), (8, 6, 0));
        // Two boxes that both have the wall between them.
        let (mut points, mut faces) = parts();
        points.extend([
            [3.0, -1.0, -1.0],
            [3.0, 1.0, -1.0],
            [3.0, 1.0, 1.0],
            [3.0, -1.0, 1.0],
        ]);
        faces.extend([
            vec![1, 5, 6, 2],
            vec![8, 9, 10, 11],
            vec![1, 8, 11, 5],
            vec![8, 1, 2, 9],
            vec![9, 2, 6, 10],
            vec![11, 10, 6, 5],
        ]);
        let out = clean(&points, &faces);
        assert_eq!(counts(&out), (12, 10, 0));
        assert_near(volume(&out), 16.0);
        // A fin of two faces back to back on an edge of the box.
        let (mut points, mut faces) = parts();
        points.extend([[2.0, 2.0, 1.0], [2.0, 2.0, -1.0]]);
        faces.extend([vec![2, 6, 8, 9], vec![9, 8, 6, 2]]);
        assert_eq!(clean(&points, &faces).faces().len(), 6);
        // A sheet with two sides keeps one.
        let two = polygons(
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[vec![0, 1, 2], vec![2, 1, 0]],
        );
        assert_eq!(
            counts(&run(&Clean {}, &two, &Selection::default()).mesh),
            (3, 1, 3)
        );
    }
}
