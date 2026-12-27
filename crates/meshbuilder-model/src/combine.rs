//! Meshes put together and taken apart: another mesh placed beside one, the parts that hang
//! together and a mesh of some of the faces.

use std::collections::HashMap;

use arc_base::{Limits, Result};

use crate::identity::Inputs;
use crate::mesh::PolyMesh;
use crate::modifier::build::{Build, corner_uv};
use crate::modifier::{Other, check_corners, corner_count};
use crate::transform::Matrix;

/// `mesh` placed by `matrix`; a mirroring one turns the faces around, so they keep facing out.
/// The identifiers stay.
///
/// # Errors
/// `mb.model.mesh_invalid` for a position beyond the range of numbers.
pub fn placed(mesh: &PolyMesh, matrix: &Matrix, limits: &Limits) -> Result<PolyMesh> {
    let moved = mesh.moved(|_, p| matrix.point(&p))?;
    if !matrix.is_mirrored() {
        return Ok(moved);
    }
    let faces = moved.faces().iter();
    let faces = faces.map(|(id, c)| (*id, c.iter().rev().copied().collect()));
    let turned = PolyMesh::new(moved.vertices().to_vec(), faces.collect(), limits)?;
    Ok(turned.with_attributes(mesh.attributes().clone()))
}

/// `mesh` and `others` as one mesh, without joining anything. Faces of another one without a
/// material take that of its object. The components of `mesh` keep their identifiers; those of
/// the others derive theirs from `operation`.
///
/// # Errors
/// `mb.model.limit_exceeded` for more corners than a modifier may make.
pub fn append(
    mesh: &PolyMesh,
    others: &[Other],
    operation: u128,
    limits: &Limits,
) -> Result<PolyMesh> {
    let corners = others.iter().map(|other| corner_count(&other.mesh));
    check_corners(corners.fold(corner_count(mesh), u64::saturating_add))?;
    let mut build = Build::new(mesh, operation);
    build.keep_all();
    for (ordinal, other) in (0..).zip(others) {
        let added = placed(&other.mesh, &other.matrix, limits)?;
        let mut index = HashMap::with_capacity(added.vertices().len());
        let mut after = Vec::with_capacity(added.vertices().len());
        for (id, p) in added.vertices() {
            let v = build.vertex(Inputs::Ordered(&[*id]), ordinal, *p)?;
            index.insert(*id, v);
            after.push(v);
        }
        for (id, corners) in added.faces() {
            let mut attributes = added.attributes().face(*id);
            attributes.material = attributes.material.or(other.material);
            let ring = corners.iter().filter_map(|v| after.get(*v as usize));
            let ring = ring.copied().collect();
            let id = build.derive(Inputs::Ordered(&[*id]), ordinal)?;
            build.add(id, ring, &attributes, corner_uv(&attributes));
        }
        for ([a, b], marks) in &added.attributes().edges {
            if let (Some(a), Some(b)) = (index.get(a), index.get(b)) {
                build.mark([*a, *b], *marks);
            }
        }
    }
    build.finish(limits)
}

/// The number of the part each face belongs to: faces that share a vertex are of one part. The
/// parts are numbered in the order of their first faces.
#[must_use]
pub fn parts(mesh: &PolyMesh) -> Vec<usize> {
    let mut root: Vec<u32> = (0..).take(mesh.vertices().len()).collect();
    for (_, corners) in mesh.faces() {
        for pair in corners.windows(2) {
            if let [a, b] = *pair {
                let (a, b) = (find(&mut root, a), find(&mut root, b));
                if let Some(slot) = root.get_mut(a.max(b) as usize) {
                    *slot = a.min(b);
                }
            }
        }
    }
    let mut numbers = HashMap::new();
    let first = mesh.faces().iter().filter_map(|(_, c)| c.first());
    first
        .map(|v| {
            let next = numbers.len();
            *numbers.entry(find(&mut root, *v)).or_insert(next)
        })
        .collect()
}

/// The representative of `v`, shortening the way there.
pub(crate) fn find(root: &mut [u32], mut v: u32) -> u32 {
    loop {
        let up = root.get(v as usize).copied().unwrap_or(v);
        if up == v {
            return v;
        }
        let above = root.get(up as usize).copied().unwrap_or(up);
        if let Some(slot) = root.get_mut(v as usize) {
            *slot = above;
        }
        v = above;
    }
}

/// The faces of `mesh` whose index `keep` accepts, with their vertices; everything keeps its
/// identifier and attributes.
///
/// # Errors
/// `mb.model.mesh_empty` when no face stays.
pub fn only(mesh: &PolyMesh, keep: impl Fn(usize) -> bool, limits: &Limits) -> Result<PolyMesh> {
    let mut build = Build::new(mesh, 0);
    for (index, (id, corners)) in mesh.faces().iter().enumerate() {
        if keep(index) {
            let attributes = mesh.attributes().face(*id);
            build.add(*id, corners.clone(), &attributes, corner_uv(&attributes));
        }
    }
    build.finish(limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::sync::Arc;

    use arc_base::ObjectId;
    use arc_base::id::Identifier;
    use arc_base::math::Vector3;

    use super::*;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, volume};
    use crate::transform::Placement;

    #[test]
    fn joined_bodies_come_apart_again() {
        let place = Placement {
            translation: [5.0, 0.0, 0.0].into(),
            scale: Vector3::new(-1.0, 1.0, 2.0),
            ..Placement::default()
        };
        let other = Other {
            mesh: Arc::new(cube()),
            matrix: place.matrix(),
            material: Some(ObjectId::from_u128(5)),
        };
        let both = append(&cube(), &[other], 9, &LIMITS).unwrap();
        assert_eq!(counts(&both), (16, 12, 0));
        // The mirrored one still faces out.
        assert_near(volume(&both), 8.0 + 16.0);
        let numbers = parts(&both);
        assert_eq!(numbers, [[0; 6], [1; 6]].concat());
        let first = only(&both, |f| numbers[f] == 0, &LIMITS).unwrap();
        assert_eq!(first, cube());
        let second = only(&both, |f| numbers[f] == 1, &LIMITS).unwrap();
        assert_eq!(second.attributes().faces.len(), 6);
        assert_near(volume(&second), 16.0);
        let none = only(&both, |_| false, &LIMITS).unwrap_err();
        assert_eq!(none.code(), "mb.model.mesh_empty");
    }
}
