//! Copies within a mesh: mirrored, moved, and as the inner side of a shell.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{check_length, degenerate, faces_or_all, groups, keep_uv, normal, some_change};
use crate::edit::{Edit, Links, key};
use crate::error::codes;
use crate::identity::{ComponentId, Inputs};
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Axis, Changed, Drag, Length, Operation, Selection, Takes};

/// Copies of faces being added to an edit.
#[derive(Default)]
struct Copies {
    vertices: BTreeMap<u32, u32>,
    twins: HashMap<ComponentId, ComponentId>,
    faces: Vec<ComponentId>,
    uv: Vec<(ComponentId, Vec<ComponentId>)>,
}

impl Copies {
    /// The copy of the vertex `v`, at `at` when it is new.
    fn vertex(&mut self, edit: &mut Edit<'_>, v: u32, at: Point3) -> Result<u32> {
        if let Some(copy) = self.vertices.get(&v) {
            return Ok(*copy);
        }
        let id = edit.vertex_id(v);
        let copy = edit.vertex(Inputs::Ordered(&[id]), 0, at)?;
        self.twins.insert(edit.vertex_id(copy), id);
        self.vertices.insert(v, copy);
        Ok(copy)
    }

    /// The copy of the vertex `v`; `v` itself when it is shared with the original.
    fn of(&self, v: u32) -> u32 {
        self.vertices.get(&v).copied().unwrap_or(v)
    }

    /// Adds the copy of the face `index` with the corners `ring`, given as those of the original,
    /// the other way round when `reverse` is set.
    fn face(
        &mut self,
        edit: &mut Edit<'_>,
        index: usize,
        ring: &[u32],
        reverse: bool,
    ) -> Result<()> {
        let Some((id, _)) = edit.source().faces().get(index) else {
            return Ok(());
        };
        for side in sides(ring) {
            edit.mark(side, side.map(|v| self.of(v)));
        }
        let mut new: Vec<u32> = ring.iter().map(|v| self.of(*v)).collect();
        if reverse {
            new.reverse();
        }
        let made = edit.face(Some(index), Inputs::Ordered(&[*id]), 0, new)?;
        self.faces.push(made);
        self.uv.push((made, vec![*id]));
        Ok(())
    }

    fn finish(self, edit: Edit<'_>, limits: &Limits) -> Result<Changed> {
        // A copy takes its coordinates from the original as it is now, cuts included.
        let out = edit.finish(limits)?;
        let out = keep_uv(&out, out.clone(), &self.uv, &self.twins);
        Ok(Changed::new(out, Selection::of_faces(self.faces)))
    }
}

fn reflected(mut p: Point3, axis: Axis, position: f64) -> Point3 {
    let i = axis.index();
    p[i] = 2.0 * position - p[i];
    p
}

/// Mirrors faces across a plane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Mirror {
    /// The axis the mirror plane lies across.
    pub axis: Axis,
    /// Where the plane cuts the axis.
    pub position: Length,
    /// The original stays.
    pub copy: bool,
    /// A copy shares the vertices that lie on the plane, and faces in the plane go.
    pub weld: bool,
}

impl Default for Mirror {
    fn default() -> Self {
        Self {
            axis: Axis::X,
            position: Length(0.5),
            copy: true,
            weld: true,
        }
    }
}

impl Operation for Mirror {
    const NAME: &'static str = "mirror";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Along("position"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let position = self.position.0;
        let chosen = faces_or_all(mesh, picked);
        let mut edit = Edit::new(mesh, operation);
        if !self.copy {
            let moved: BTreeSet<u32> = chosen
                .iter()
                .filter_map(|f| mesh.faces().get(*f))
                .flat_map(|(_, c)| c.iter().copied())
                .collect();
            for v in &moved {
                let at = reflected(edit.position(*v), self.axis, position);
                edit.set_position(*v, at);
            }
            // A face whose corners all moved is a mirror image and has to be turned around.
            for (index, (_, corners)) in mesh.faces().iter().enumerate() {
                if corners.iter().all(|v| moved.contains(v)) {
                    edit.set_corners(index, corners.iter().rev().copied().collect());
                }
            }
            return Ok(Changed::new(edit.finish(limits)?, picked.clone()));
        }
        let on_plane = |p: Point3| {
            self.weld && (p[self.axis.index()] - position).abs() <= Tolerance::DEFAULT.linear
        };
        let mut copies = Copies::default();
        let mut changed = false;
        for index in chosen {
            let Some((_, corners)) = mesh.faces().get(index) else {
                continue;
            };
            if corners.iter().all(|v| on_plane(edit.position(*v))) {
                edit.remove(index);
                continue;
            }
            for v in corners {
                let p = edit.position(*v);
                if !on_plane(p) {
                    copies.vertex(&mut edit, *v, reflected(p, self.axis, position))?;
                }
            }
            copies.face(&mut edit, index, corners, true)?;
            changed = true;
        }
        some_change(changed)?;
        copies.finish(edit, limits)
    }
}

/// The side of the plane that stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Direction {
    /// The positive side replaces the negative one.
    #[default]
    PositiveToNegative,
    /// The negative side replaces the positive one.
    NegativeToPositive,
}

/// Replaces one side of the mesh by the mirror image of the other one, across the plane through
/// the origin. Faces that cross the plane are cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Symmetrize {
    /// The axis the plane lies across.
    pub axis: Axis,
    /// Which side stays.
    pub direction: Direction,
}

impl Default for Symmetrize {
    fn default() -> Self {
        Self {
            axis: Axis::X,
            direction: Direction::default(),
        }
    }
}

impl Operation for Symmetrize {
    const NAME: &'static str = "symmetrize";
    const TAKES: Takes = Takes::Any;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        _: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let axis = self.axis.index();
        let keep = match self.direction {
            Direction::PositiveToNegative => 1.0,
            Direction::NegativeToPositive => -1.0,
        };
        let mut edit = Edit::new(mesh, operation);
        // How far each vertex is on the side that stays; 0 on the plane.
        let height: Vec<f64> = mesh
            .vertices()
            .iter()
            .map(|(_, p)| {
                let h = keep * p[axis];
                if h.abs() <= Tolerance::DEFAULT.linear {
                    0.0
                } else {
                    h
                }
            })
            .collect();
        let height_of = |v: u32| height.get(v as usize).copied().unwrap_or_default();
        for (v, h) in (0..).zip(&height) {
            if *h == 0.0 {
                let mut p = edit.position(v);
                p[axis] = 0.0;
                edit.set_position(v, p);
            }
        }
        let mut cuts: BTreeMap<[u32; 2], u32> = BTreeMap::new();
        let mut copies = Copies::default();
        // shortcut: a concave face that crosses the plane more than twice is cut into one
        // outline; triangulate it first when such faces are common.
        for (index, (_, corners)) in mesh.faces().iter().enumerate() {
            let mut ring = Vec::new();
            for [a, b] in sides(corners) {
                let (from, to) = (height_of(a), height_of(b));
                if from >= 0.0 {
                    ring.push(a);
                }
                if from * to < 0.0 {
                    let cut = match cuts.get(&key([a, b])) {
                        Some(cut) => *cut,
                        None => {
                            let part = from / (from - to);
                            let mut at = Point3::from(
                                edit.position(a).coords * (1.0 - part)
                                    + edit.position(b).coords * part,
                            );
                            at[axis] = 0.0;
                            let ends = [edit.vertex_id(a), edit.vertex_id(b)];
                            let cut = edit.vertex(Inputs::Set(&ends), 0, at)?;
                            edit.mark([a, b], [if from > 0.0 { a } else { b }, cut]);
                            cuts.insert(key([a, b]), cut);
                            cut
                        }
                    };
                    ring.push(cut);
                }
            }
            if !corners.iter().any(|v| height_of(*v) > 0.0) {
                edit.remove(index);
                continue;
            }
            edit.set_corners(index, ring.clone());
            for v in &ring {
                if height_of(*v) > 0.0 {
                    let mut p = edit.position(*v);
                    p[axis] = -p[axis];
                    copies.vertex(&mut edit, *v, p)?;
                }
            }
            copies.face(&mut edit, index, &ring, true)?;
        }
        if copies.faces.is_empty() {
            return Err(Error::new(codes::MESH_EMPTY));
        }
        let mut out = copies.finish(edit, limits)?;
        out.picked = Selection::default();
        Ok(out)
    }
}

/// Copies faces and moves the copies.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct DuplicateFaces {
    /// The way of the copies along X, Y and Z of the object, in meters.
    pub offset: [f64; 3],
}

impl Default for DuplicateFaces {
    fn default() -> Self {
        Self {
            offset: [0.0, 0.0, 0.5],
        }
    }
}

impl Operation for DuplicateFaces {
    const NAME: &'static str = "duplicate_faces";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Way("offset"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let offset = Vector3::from(self.offset);
        let mut edit = Edit::new(mesh, operation);
        let mut copies = Copies::default();
        for index in faces_or_all(mesh, picked) {
            let Some((_, corners)) = mesh.faces().get(index) else {
                continue;
            };
            for v in corners {
                let at = edit.position(*v) + offset;
                copies.vertex(&mut edit, *v, at)?;
            }
            copies.face(&mut edit, index, corners, false)?;
        }
        copies.finish(edit, limits)
    }
}

/// Gives a surface thickness: a second side behind it, joined to it along the open borders.
/// Every connected part with a picked face is thickened as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Solidify {
    /// How thick the shell is; a negative value grows it outward.
    pub thickness: Length,
}

impl Default for Solidify {
    fn default() -> Self {
        Self {
            thickness: Length(0.1),
        }
    }
}

impl Operation for Solidify {
    const NAME: &'static str = "solidify";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Width("thickness"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed> {
        let thickness = self.thickness.0;
        check_length(thickness)?;
        let links = Links::of(mesh);
        let joined = links
            .edges
            .values()
            .flat_map(|at| at.windows(2))
            .filter_map(|pair| <[usize; 2]>::try_from(pair).ok());
        let group = groups(mesh.faces().len(), joined);
        let parts: BTreeSet<usize> = faces_or_all(mesh, picked)
            .iter()
            .filter_map(|f| group.get(*f).copied())
            .collect();
        let chosen: Vec<usize> = (0..mesh.faces().len())
            .filter(|f| group.get(*f).is_some_and(|g| parts.contains(g)))
            .collect();
        // Per vertex: the sum of its face normals, their number and one of the faces.
        let mut around: BTreeMap<u32, (Vector3, f64, ComponentId)> = BTreeMap::new();
        for index in &chosen {
            let Some(face) = mesh.faces().get(*index) else {
                continue;
            };
            let direction = normal(mesh, face)?;
            for v in &face.1 {
                let entry = around.entry(*v).or_insert((Vector3::zeros(), 0.0, face.0));
                entry.0 += direction;
                entry.1 += 1.0;
            }
        }
        let mut edit = Edit::new(mesh, operation);
        let mut copies = Copies::default();
        for (v, (sum, count, face)) in around {
            // With unit normals n, this offset o has o · n = thickness on average.
            let square = sum.norm_squared();
            if square <= Tolerance::DEFAULT.linear {
                return Err(degenerate(face));
            }
            let at = edit.position(v) - sum * (thickness * count / square);
            copies.vertex(&mut edit, v, at)?;
        }
        for index in &chosen {
            let Some((id, corners)) = mesh.faces().get(*index) else {
                continue;
            };
            // A shell grown outward keeps the original as its inner side.
            if thickness < 0.0 {
                edit.set_corners(*index, corners.iter().rev().copied().collect());
            }
            copies.face(&mut edit, *index, corners, thickness > 0.0)?;
            for [a, b] in sides(corners) {
                if links.at_edge([a, b]).len() != 1 {
                    continue;
                }
                let mut wall = vec![b, a, copies.of(a), copies.of(b)];
                if thickness < 0.0 {
                    wall.reverse();
                }
                let from = [*id, edit.vertex_id(a), edit.vertex_id(b)];
                edit.face(Some(*index), Inputs::Ordered(&from), 0, wall)?;
            }
        }
        copies.finish(edit, limits)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::remove::Delete;
    use super::super::testing::{assert_near, counts, cube, facing, refused, run, volume};
    use super::*;
    use crate::primitive::Primitive;

    fn all() -> Selection {
        Selection::default()
    }

    fn plane() -> PolyMesh {
        let plane = Primitive::Plane {
            width: 1.0,
            depth: 1.0,
        };
        plane.mesh(1, &Limits::DEFAULT).unwrap()
    }

    #[test]
    fn mirroring_joins_at_the_plane() {
        let cube = cube();
        let side = Mirror {
            position: Length(1.0),
            ..Mirror::default()
        };
        let long = run(&side, &cube, &all()).mesh;
        assert_eq!(counts(&long), (12, 10, 0));
        assert_near(volume(&long), 16.0);
        let apart = Mirror {
            position: Length(2.0),
            ..Mirror::default()
        };
        let two = run(&apart, &cube, &all());
        assert_eq!(counts(&two.mesh), (16, 12, 0));
        assert_near(volume(&two.mesh), 16.0);
        assert_eq!(two.picked.faces.len(), 6);
        let over = Mirror {
            copy: false,
            ..apart
        };
        let moved = run(&over, &cube, &all()).mesh;
        assert_near(volume(&moved), 8.0);
        assert!(moved.vertices().iter().all(|(_, p)| p.x > 2.9));
    }

    #[test]
    fn symmetrizing_cuts_and_mirrors() {
        let lopsided = cube()
            .moved(|_, p| p + Vector3::new(0.5, 0.0, 0.0))
            .unwrap();
        let out = run(&Symmetrize::default(), &lopsided, &all()).mesh;
        assert_eq!(counts(&out), (12, 10, 0));
        assert_near(volume(&out), 12.0);
        let other = Symmetrize {
            direction: Direction::NegativeToPositive,
            ..Symmetrize::default()
        };
        assert_near(volume(&run(&other, &lopsided, &all()).mesh), 4.0);
        let gone = cube()
            .moved(|_, p| p - Vector3::new(5.0, 0.0, 0.0))
            .unwrap();
        assert_eq!(
            refused(&Symmetrize::default(), &gone, &all()),
            "mb.model.mesh_empty"
        );
    }

    #[test]
    fn copies_keep_the_texture_coordinates_of_their_vertices() {
        let square = plane();
        let mut attributes = square.attributes().clone();
        let (face, corners) = &square.faces()[0];
        let mut own = attributes.face(*face);
        own.uv = corners
            .iter()
            .map(|v| {
                let (id, p) = square.vertices()[*v as usize];
                (id, [p.x + 0.5, p.y + 0.5])
            })
            .collect();
        attributes.set_face(*face, own);
        let square = square.with_attributes(attributes);
        let out = run(&Symmetrize::default(), &square, &all()).mesh;
        assert_eq!(out.faces().len(), 2);
        for (face, corners) in out.faces() {
            let uv = out.attributes().face(*face).uv;
            assert_eq!(uv.len(), corners.len());
            for (id, [u, _]) in uv {
                let (_, p) = out.vertices().iter().find(|v| v.0 == id).unwrap();
                // Both halves show the right half of the picture.
                assert_near(u, p.x.abs() + 0.5);
            }
        }
    }

    #[test]
    fn copies_and_shells_are_closed() {
        let cube = cube();
        let top = Selection::of_faces([facing(&cube, [0.0, 0.0, 1.0])]);
        let lid = run(&DuplicateFaces::default(), &cube, &top);
        assert_eq!(counts(&lid.mesh), (12, 7, 4));
        assert_eq!(lid.picked.faces.len(), 1);

        let slab = run(&Solidify::default(), &plane(), &all()).mesh;
        assert_near(volume(&slab), 0.1);
        let outward = Solidify {
            thickness: Length(-0.1),
        };
        assert_near(volume(&run(&outward, &plane(), &all()).mesh), 0.1);
        let hollow = run(&Solidify::default(), &cube, &all()).mesh;
        assert_near(volume(&hollow), 8.0 - 1.8_f64.powi(3));
        let open = run(&Delete {}, &cube, &top).mesh;
        let cup = run(&Solidify::default(), &open, &all()).mesh;
        assert_eq!(cup.faces().len(), 14);
        assert!(volume(&cup) > 0.0 && volume(&cup) < 3.0);
    }
}
