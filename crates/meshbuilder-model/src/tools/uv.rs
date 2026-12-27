//! Texture coordinates: projecting them onto faces, unwrapping the surface into flat pieces,
//! moving them and packing the pieces into the unit square.
//!
//! All of them work on the picked faces, or on every face when none is picked.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::faces_or_all;
use crate::attributes::edge_key;
use crate::edit::{Links, face_normals, key, middle};
use crate::error::codes;
use crate::identity::ComponentId;
use crate::mesh::{PolyMesh, sides};
use crate::operation::{Angle, Axis, Changed, Drag, Operation, Selection, Takes};

/// The texture coordinates of the corners of some faces, by face index.
type Corners = BTreeMap<usize, Vec<[f64; 2]>>;

/// The coordinates the faces of `mesh` have now.
fn current(mesh: &PolyMesh, faces: &BTreeSet<usize>) -> Corners {
    faces
        .iter()
        .filter_map(|&f| {
            let (id, corners) = mesh.faces().get(f)?;
            let uv = &mesh.attributes().faces.get(id)?.uv;
            let known: BTreeMap<ComponentId, [f64; 2]> = uv.iter().copied().collect();
            let uv = corners
                .iter()
                .map(|v| known.get(&mesh.vertices().get(*v as usize)?.0).copied())
                .collect::<Option<Vec<_>>>()?;
            Some((f, uv))
        })
        .collect()
}

/// `mesh` with the coordinates of `uv`; what is picked stays picked.
///
/// # Errors
/// `mb.model.setting_range` when a coordinate is not finite.
fn written(mesh: &PolyMesh, picked: &Selection, uv: Corners) -> Result<Changed> {
    let mut attributes = mesh.attributes().clone();
    for (f, uv) in uv {
        let Some((id, corners)) = mesh.faces().get(f) else {
            continue;
        };
        if !uv.iter().flatten().all(|c| c.is_finite()) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "scale"));
        }
        let mut face = attributes.face(*id);
        face.uv = corners
            .iter()
            .zip(uv)
            .filter_map(|(v, uv)| Some((mesh.vertices().get(*v as usize)?.0, uv)))
            .collect();
        attributes.set_face(*id, face);
    }
    Ok(Changed::new(
        mesh.clone().with_attributes(attributes),
        picked.clone(),
    ))
}

/// Two axes across `normal` as seen from its tip: right and up.
fn view(normal: Vector3) -> (Vector3, Vector3) {
    let up = if normal.z.abs() < 0.999 {
        Vector3::z()
    } else {
        Vector3::y()
    };
    let right = up.cross(&normal).normalize();
    (right, normal.cross(&right))
}

/// The smallest and the largest of the points.
fn bounds<const N: usize>(points: impl Iterator<Item = [f64; N]>) -> ([f64; N], [f64; N]) {
    points.fold(([f64::MAX; N], [f64::MIN; N]), |(mut low, mut high), p| {
        for ((low, high), c) in low.iter_mut().zip(&mut high).zip(p) {
            *low = low.min(c);
            *high = high.max(c);
        }
        (low, high)
    })
}

/// How the coordinates are projected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Projection {
    /// Flat onto one plane.
    Planar,
    /// Each face onto the side of a box it faces most.
    #[default]
    Box,
    /// Around an axis.
    Cylinder,
    /// Around an axis, from pole to pole.
    Sphere,
}

/// Projects texture coordinates onto faces.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectUv {
    /// The shape that is projected from.
    pub method: Projection,
    /// The direction of a planar projection, the axis of a cylinder or sphere.
    pub axis: Axis,
    /// The direction towards the eye of a planar projection, such as that of the view; all zero
    /// takes the axis.
    pub normal: [f64; 3],
    /// The part of the unit square that the largest size fills.
    pub scale: f64,
}

impl Default for ProjectUv {
    fn default() -> Self {
        Self {
            method: Projection::default(),
            axis: Axis::default(),
            normal: [0.0; 3],
            scale: 1.0,
        }
    }
}

impl ProjectUv {
    /// The coordinates around the axis through `center`.
    fn around(&self, mesh: &PolyMesh, faces: &BTreeSet<usize>, center: Point3) -> Corners {
        let axis = self.axis.unit();
        let (right, up) = view(axis);
        let along = |p: &Point3| (p - center).dot(&axis);
        let points = faces
            .iter()
            .filter_map(|f| mesh.faces().get(*f))
            .flat_map(|(_, c)| mesh.corner_positions(c));
        let ([low], [high]) = bounds(points.map(|p| [along(&p)]));
        let height = (high - low).max(Tolerance::DEFAULT.linear);
        // The turn about the axis as part of 1; none on the axis itself.
        let turn = |p: &Point3| {
            let (x, y) = ((p - center).dot(&right), (p - center).dot(&up));
            (x.hypot(y) > Tolerance::DEFAULT.linear).then(|| y.atan2(x) / TAU + 0.5)
        };
        let rise = |p: &Point3| {
            if self.method == Projection::Cylinder {
                (along(p) - low) / height
            } else {
                let length = (p - center).norm().max(Tolerance::DEFAULT.linear);
                (along(p) / length).clamp(-1.0, 1.0).asin() / PI + 0.5
            }
        };
        faces
            .iter()
            .filter_map(|&f| {
                let points = mesh.corner_positions(&mesh.faces().get(f)?.1);
                // No face spans the seam: each corner stays within half a turn of the middle.
                let middle = turn(&middle(&points));
                let near = |u: f64| middle.map_or(u, |m| u - (u - m).round());
                let turns: Vec<Option<f64>> = points.iter().map(|p| turn(p).map(near)).collect();
                let known: Vec<f64> = turns.iter().flatten().copied().collect();
                #[allow(clippy::cast_precision_loss, reason = "a count of corners")]
                let pole = known.iter().sum::<f64>() / known.len().max(1) as f64;
                let uv = points
                    .iter()
                    .zip(turns)
                    .map(|(p, u)| [u.unwrap_or(pole) * self.scale, rise(p) * self.scale])
                    .collect();
                Some((f, uv))
            })
            .collect()
    }
}

impl Operation for ProjectUv {
    const NAME: &'static str = "project_uv";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        _operation: u128,
        _limits: &Limits,
    ) -> Result<Changed> {
        if !(self.scale.is_finite() && self.scale > 0.0) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "scale"));
        }
        let faces = faces_or_all(mesh, picked);
        let points = faces
            .iter()
            .filter_map(|f| mesh.faces().get(*f))
            .flat_map(|(_, c)| mesh.corner_positions(c));
        let (low, high) = bounds(points.map(|p| [p.x, p.y, p.z]));
        let center = Point3::from((Vector3::from(low) + Vector3::from(high)) / 2.0);
        let extent = (Vector3::from(high) - Vector3::from(low))
            .max()
            .max(Tolerance::DEFAULT.linear);
        let flat = |towards: &dyn Fn(usize) -> Vector3| -> Corners {
            faces
                .iter()
                .filter_map(|&f| {
                    let (right, up) = view(towards(f));
                    let points = mesh.corner_positions(&mesh.faces().get(f)?.1);
                    let uv = points
                        .iter()
                        .map(|p| [(p - center).dot(&right), (p - center).dot(&up)])
                        .collect();
                    Some((f, uv))
                })
                .collect()
        };
        let uv = match self.method {
            Projection::Planar => {
                let towards = Vector3::from(self.normal)
                    .try_normalize(Tolerance::DEFAULT.angular)
                    .unwrap_or_else(|| self.axis.unit());
                let mut uv = flat(&|_| towards);
                let (low, high) = bounds(uv.values().flatten().copied());
                let extent = (high[0] - low[0])
                    .max(high[1] - low[1])
                    .max(Tolerance::DEFAULT.linear);
                for at in uv.values_mut().flatten() {
                    *at = [0, 1].map(|i| (at[i] - low[i]) / extent * self.scale);
                }
                uv
            }
            Projection::Box => {
                let normals = face_normals(mesh);
                let mut uv = flat(&|f| {
                    let n = normals.get(f).copied().unwrap_or_default();
                    let side = n.iamax();
                    let mut out = Vector3::zeros();
                    out[side] = if n[side] < 0.0 { -1.0 } else { 1.0 };
                    out
                });
                for at in uv.values_mut().flatten() {
                    *at = at.map(|c| (c / extent + 0.5) * self.scale);
                }
                uv
            }
            Projection::Cylinder | Projection::Sphere => self.around(mesh, &faces, center),
        };
        written(mesh, picked, uv)
    }
}

/// A piece of the surface in the plane: faces with the coordinates of their corners.
type Island = Vec<(usize, Vec<[f64; 2]>)>;

/// Where each set of `len` items ends up.
struct Sets(Vec<usize>);

impl Sets {
    fn new(len: usize) -> Self {
        Self((0..len).collect())
    }

    fn find(&mut self, mut at: usize) -> usize {
        while let Some(&up) = self.0.get(at) {
            if up == at {
                break;
            }
            let above = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(at) {
                *slot = above;
            }
            at = above;
        }
        at
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(a.max(b)) {
            *slot = a.min(b);
        }
    }
}

/// Puts the islands into the unit square in shelves, `margin` apart, the tallest first. They keep
/// their sizes relative to each other.
fn pack(islands: &mut [Island], margin: f64) {
    let boxes: Vec<([f64; 2], [f64; 2])> = islands
        .iter()
        .map(|i| bounds(i.iter().flat_map(|(_, uv)| uv.iter().copied())))
        .collect();
    let extent: Vec<[f64; 2]> = boxes
        .iter()
        .map(|(low, high)| [0, 1].map(|i| (high[i] - low[i]).max(0.0)))
        .collect();
    let mut order: Vec<usize> = (0..islands.len()).collect();
    let height = |i: usize| extent.get(i).map_or(0.0, |e| e[1]);
    order.sort_by(|&a, &b| height(b).total_cmp(&height(a)).then(a.cmp(&b)));
    // Gaps that would take most of the square are narrowed.
    #[allow(clippy::cast_precision_loss, reason = "a count of islands")]
    let margin = margin.min(0.25 / (islands.len().max(1) as f64).sqrt());
    let widest = extent.iter().map(|e| e[0]).fold(0.0, f64::max);
    let area: f64 = extent.iter().map(|e| e[0] * e[1]).sum();
    let mut side = area.sqrt().max(widest).max(f64::MIN_POSITIVE);
    let mut places = vec![[0.0; 2]; islands.len()];
    // The gap is a part of the final size, which depends on the gap: a few rounds settle it.
    for _ in 0..4 {
        let gap = margin * side;
        let room = (area.sqrt() * 1.1).max(widest) + 2.0 * gap;
        let (mut x, mut y, mut shelf, mut used) = (0.0, 0.0, 0.0_f64, 0.0_f64);
        for &i in &order {
            let [w, h] = extent.get(i).copied().unwrap_or_default();
            if x > 0.0 && x + w + gap > room {
                (x, y, shelf) = (0.0, y + shelf, 0.0);
            }
            if let Some(place) = places.get_mut(i) {
                *place = [x + gap / 2.0, y + gap / 2.0];
            }
            x += w + gap;
            shelf = shelf.max(h + gap);
            used = used.max(x);
        }
        side = used.max(y + shelf).max(f64::MIN_POSITIVE);
    }
    for ((island, (low, _)), place) in islands.iter_mut().zip(boxes).zip(places) {
        for at in island.iter_mut().flat_map(|(_, uv)| uv) {
            *at = [0, 1].map(|i| (at[i] - low[i] + place[i]) / side);
        }
    }
}

/// Twice the signed area of a triangle in the plane.
fn turn2([a, b, c]: [[f64; 2]; 3]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// A triangle of an island: its vertices there and, per vertex, the weight `(a, b)` of the
/// condition that the map keeps angles.
struct Triangle {
    vertices: [usize; 3],
    weights: [[f64; 2]; 3],
}

/// The flat map of a piece of surface that keeps angles best in the least squares sense
/// (least squares conformal map), solved by preconditioned conjugate gradients with two
/// vertices pinned.
// shortcut: plain conjugate gradients slow down on islands of some ten thousand vertices, where
// the cap on the steps ends them; a sparse factorization would be needed there.
fn conformal(points: &[Point3], triangles: &[[usize; 3]], pins: [usize; 2]) -> Vec<[f64; 2]> {
    let at = |v: usize| points.get(v).copied().unwrap_or_default();
    let rows: Vec<Triangle> = triangles
        .iter()
        .filter_map(|&vertices| {
            let [a, b, c] = vertices.map(at);
            let x1 = (b - a).norm();
            let x = (b - a).try_normalize(Tolerance::DEFAULT.linear)?;
            let x2 = (c - a).dot(&x);
            let y2 = (c - a - x * x2).norm();
            let size = (x1 * y2).sqrt();
            (size > Tolerance::DEFAULT.linear).then(|| Triangle {
                vertices,
                weights: [[x2 - x1, y2], [-x2, -y2], [x1, 0.0]].map(|w| w.map(|c| c / size)),
            })
        })
        .collect();
    let apply = |x: &[[f64; 2]]| -> Vec<[f64; 2]> {
        let row = |t: &Triangle| {
            t.vertices
                .iter()
                .zip(t.weights)
                .fold([0.0; 2], |sum, (&v, [a, b])| {
                    let [u, w] = x.get(v).copied().unwrap_or_default();
                    [sum[0] + a * u - b * w, sum[1] + b * u + a * w]
                })
        };
        rows.iter().map(row).collect()
    };
    let transposed = |r: &[[f64; 2]]| {
        let mut out = vec![[0.0; 2]; points.len()];
        for (t, [p, q]) in rows.iter().zip(r) {
            for (&v, [a, b]) in t.vertices.iter().zip(t.weights) {
                if let Some(slot) = out.get_mut(v).filter(|_| !pins.contains(&v)) {
                    slot[0] += a * p + b * q;
                    slot[1] += a * q - b * p;
                }
            }
        }
        out
    };
    let mut weight = vec![0.0; points.len()];
    for t in &rows {
        for (&v, [a, b]) in t.vertices.iter().zip(t.weights) {
            if let Some(slot) = weight.get_mut(v) {
                *slot += a * a + b * b;
            }
        }
    }
    let precondition = |s: &[[f64; 2]]| -> Vec<[f64; 2]> {
        s.iter()
            .zip(&weight)
            .map(|(s, &w)| if w > 0.0 { s.map(|c| c / w) } else { *s })
            .collect()
    };
    let dot = |a: &[[f64; 2]], b: &[[f64; 2]]| -> f64 {
        a.iter()
            .zip(b)
            .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
            .sum()
    };
    let mut x = vec![[0.0; 2]; points.len()];
    let [first, second] = pins;
    if let Some(slot) = x.get_mut(second) {
        *slot = [(at(second) - at(first)).norm(), 0.0];
    }
    let mut r: Vec<[f64; 2]> = apply(&x).into_iter().map(|v| v.map(|c| -c)).collect();
    let s = transposed(&r);
    let mut p = precondition(&s);
    let mut gamma = dot(&s, &p);
    let enough = gamma * 1.0e-24;
    for _ in 0..(4 * points.len() + 100).min(20_000) {
        if gamma <= enough {
            break;
        }
        let q = apply(&p);
        let step = gamma / dot(&q, &q).max(f64::MIN_POSITIVE);
        for (x, p) in x.iter_mut().zip(&p) {
            *x = [x[0] + step * p[0], x[1] + step * p[1]];
        }
        for (r, q) in r.iter_mut().zip(&q) {
            *r = [r[0] - step * q[0], r[1] - step * q[1]];
        }
        let s = transposed(&r);
        let z = precondition(&s);
        let next = dot(&s, &z);
        let carry = next / gamma;
        for (p, z) in p.iter_mut().zip(&z) {
            *p = [z[0] + carry * p[0], z[1] + carry * p[1]];
        }
        gamma = next;
    }
    x
}

/// What unwrapping knows about the mesh.
struct Surface<'a> {
    mesh: &'a PolyMesh,
    normals: Vec<Vector3>,
    /// Where the corners of each face start in the list of all corners.
    starts: Vec<usize>,
}

impl Surface<'_> {
    fn corners(&self, face: usize) -> &[u32] {
        self.mesh.faces().get(face).map_or(&[], |f| f.1.as_slice())
    }

    fn position(&self, v: u32) -> Point3 {
        let vertex = self.mesh.vertices().get(v as usize);
        vertex.map_or_else(Point3::origin, |v| v.1)
    }

    /// The area of the face.
    fn area(&self, face: usize) -> f64 {
        let normal = self.normals.get(face).copied().unwrap_or_default();
        let points = self.mesh.corner_positions(self.corners(face));
        let Some(first) = points.first() else {
            return 0.0;
        };
        let twice = points.windows(2).fold(Vector3::zeros(), |sum, p| match p {
            [a, b] => sum + (a - first).cross(&(b - first)),
            _ => sum,
        });
        twice.dot(&normal).abs() / 2.0
    }

    /// The least squares conformal map of the faces, whose corners `corners` joins; `None` when
    /// it folds over.
    fn flatten(&self, faces: &[usize], corners: &mut Sets) -> Option<Island> {
        let mut vertex_of: BTreeMap<usize, usize> = BTreeMap::new();
        let mut points = Vec::new();
        let mut rings: Vec<Vec<usize>> = Vec::new();
        for &f in faces {
            let start = self.starts.get(f).copied()?;
            let ring = (start..)
                .zip(self.corners(f))
                .map(|(c, &v)| {
                    *vertex_of.entry(corners.find(c)).or_insert_with(|| {
                        points.push(self.position(v));
                        points.len() - 1
                    })
                })
                .collect();
            rings.push(ring);
        }
        let mut triangles = Vec::new();
        for (&f, ring) in faces.iter().zip(&rings) {
            let face = self.corners(f);
            let local = |v: u32| ring.get(face.iter().position(|c| *c == v)?).copied();
            for [a, b, c] in self.mesh.triangulate_face(face) {
                triangles.push([local(a)?, local(b)?, local(c)?]);
            }
        }
        // Two vertices far apart hold the map in place.
        let farthest = |from: usize| {
            let origin = points.get(from).copied().unwrap_or_default();
            let distance = |p: &Point3| (p - origin).norm_squared();
            (0..)
                .zip(&points)
                .max_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
                .map(|(i, _)| i)
        };
        let first = farthest(0)?;
        let second = farthest(first)?;
        let flat = conformal(&points, &triangles, [first, second]);
        let uv = |v: usize| flat.get(v).copied().unwrap_or_default();
        let areas: Vec<f64> = triangles.iter().map(|t| turn2(t.map(uv)) / 2.0).collect();
        let total: f64 = areas.iter().sum();
        let surface: f64 = faces.iter().map(|&f| self.area(f)).sum();
        let sound = total > 0.0
            && total.is_finite()
            && areas.iter().all(|a| *a > -1.0e-9 * total.max(surface));
        sound.then(|| {
            // One size of the texture everywhere: the flat area is that of the surface.
            let scale = (surface / total).sqrt();
            faces
                .iter()
                .zip(&rings)
                .map(|(&f, ring)| (f, ring.iter().map(|&v| uv(v).map(|c| c * scale)).collect()))
                .collect()
        })
    }

    /// The faces cut into charts that look nearly one way, each projected flat.
    // shortcut: a chart of a surface that winds around like a screw can overlap itself; cutting
    // it needs an overlap test.
    fn charts(&self, faces: &BTreeSet<usize>, glued: &BTreeMap<usize, Vec<usize>>) -> Vec<Island> {
        let mut left = faces.clone();
        let mut out = Vec::new();
        while let Some(seed) = left.pop_first() {
            let towards = self.normals.get(seed).copied().unwrap_or_default();
            let towards = towards.try_normalize(0.5).unwrap_or_else(Vector3::z);
            let (right, up) = view(towards);
            let mut chart = Island::new();
            let mut pending = vec![seed];
            while let Some(f) = pending.pop() {
                let uv = self
                    .mesh
                    .corner_positions(self.corners(f))
                    .iter()
                    .map(|p| [p.coords.dot(&right), p.coords.dot(&up)])
                    .collect();
                chart.push((f, uv));
                for &next in glued.get(&f).map_or(&[][..], Vec::as_slice) {
                    let normal = self.normals.get(next).copied().unwrap_or_default();
                    if normal.dot(&towards) > 0.5 && left.remove(&next) {
                        pending.push(next);
                    }
                }
            }
            out.push(chart);
        }
        out
    }
}

/// Turns the island so that its longest border side lies flat and it is at least as wide as high.
fn straighten(island: &mut Island) {
    let mut longest = (0.0, 0.0);
    for (_, uv) in island.iter() {
        for (a, b) in uv.iter().zip(uv.iter().cycle().skip(1)) {
            let way = [b[0] - a[0], b[1] - a[1]];
            let length = way[0].hypot(way[1]);
            if length > longest.0 * (1.0 + 1.0e-9) {
                longest = (length, way[1].atan2(way[0]));
            }
        }
    }
    let spin = |island: &mut Island, angle: f64| {
        let (sin, cos) = angle.sin_cos();
        for at in island.iter_mut().flat_map(|(_, uv)| uv) {
            *at = [at[0] * cos - at[1] * sin, at[0] * sin + at[1] * cos];
        }
    };
    // Only the direction of the side matters, not which way along it.
    spin(
        island,
        -(longest.1 - (longest.1 / FRAC_PI_2).round() * FRAC_PI_2),
    );
    let (low, high) = bounds(island.iter().flat_map(|(_, uv)| uv.iter().copied()));
    if high[1] - low[1] > (high[0] - low[0]) * (1.0 + 1.0e-9) {
        spin(island, FRAC_PI_2);
    }
}

fn check_margin(margin: f64) -> Result<()> {
    if (0.0..=0.25).contains(&margin) {
        Ok(())
    } else {
        Err(Error::new(codes::SETTING_RANGE).with_arg("field", "margin"))
    }
}

/// Unwraps faces: cuts them at seams and sharp angles, flattens each piece and packs the pieces
/// into the unit square.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Unwrap {
    /// Edges whose faces turn by more than this are cut, as are seams.
    pub angle: Angle,
    /// The gap between the pieces, as a part of the unit square.
    #[schemars(range(min = 0.0, max = 0.25))]
    pub margin: f64,
}

impl Default for Unwrap {
    fn default() -> Self {
        Self {
            angle: Angle(66.0_f64.to_radians()),
            margin: 0.02,
        }
    }
}

impl Operation for Unwrap {
    const NAME: &'static str = "unwrap";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        _operation: u128,
        _limits: &Limits,
    ) -> Result<Changed> {
        check_margin(self.margin)?;
        if !(0.0..=PI).contains(&self.angle.0) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "angle"));
        }
        let faces = faces_or_all(mesh, picked);
        let mut starts = Vec::with_capacity(mesh.faces().len());
        let mut total = 0;
        for (_, corners) in mesh.faces() {
            starts.push(total);
            total += corners.len();
        }
        let surface = Surface {
            mesh,
            normals: face_normals(mesh),
            starts,
        };
        let links = Links::of(mesh);
        let id = |v: u32| mesh.vertices().get(v as usize).map(|v| v.0);
        let mut corners = Sets::new(total);
        let mut pieces = Sets::new(mesh.faces().len());
        let mut glued: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut closed: BTreeMap<usize, usize> = BTreeMap::new();
        for (&edge, at) in &links.edges {
            let &[a, b] = at.as_slice() else {
                continue;
            };
            let [from, to] = edge;
            let (Some(va), Some(vb)) = (id(from), id(to)) else {
                continue;
            };
            let normal = |f: usize| surface.normals.get(f).copied().unwrap_or_default();
            let bend = normal(a).angle(&normal(b));
            // The two faces run along the edge in opposite directions, or the surface flips.
            let forward = |f: usize| sides(surface.corners(f)).any(|s| s == [from, to]);
            if !faces.contains(&a)
                || !faces.contains(&b)
                || mesh.attributes().edge(edge_key([va, vb])).seam
                || bend > self.angle.0 + Tolerance::DEFAULT.angular
                || forward(a) == forward(b)
            {
                continue;
            }
            for v in key(edge) {
                let corner = |f: usize| {
                    let at = surface.corners(f).iter().position(|c| *c == v)?;
                    Some(surface.starts.get(f)? + at)
                };
                if let (Some(a), Some(b)) = (corner(a), corner(b)) {
                    corners.join(a, b);
                }
            }
            pieces.join(a, b);
            glued.entry(a).or_default().push(b);
            glued.entry(b).or_default().push(a);
            *closed.entry(a).or_default() += 1;
            *closed.entry(b).or_default() += 1;
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &f in &faces {
            groups.entry(pieces.find(f)).or_default().push(f);
        }
        let mut islands = Vec::new();
        for group in groups.values() {
            // A piece without a border cannot be laid flat.
            let open = group
                .iter()
                .any(|f| closed.get(f).copied().unwrap_or(0) < surface.corners(*f).len());
            match open.then(|| surface.flatten(group, &mut corners)).flatten() {
                Some(island) => islands.push(island),
                None => {
                    islands.extend(surface.charts(&group.iter().copied().collect(), &glued));
                }
            }
        }
        islands.iter_mut().for_each(straighten);
        pack(&mut islands, self.margin);
        written(mesh, picked, islands.into_iter().flatten().collect())
    }
}

/// The error for faces that have no texture coordinates yet.
fn without_uv() -> Error {
    Error::new(codes::UV_MISSING)
}

/// Moves, turns and scales the texture coordinates of faces about their middle.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TransformUv {
    /// The way in the texture, in parts of its size.
    pub offset: [f64; 2],
    /// The factor of the size.
    pub scale: f64,
    /// The turn, counterclockwise.
    pub angle: Angle,
}

impl Default for TransformUv {
    fn default() -> Self {
        Self {
            offset: [0.0; 2],
            scale: 1.0,
            angle: Angle(FRAC_PI_2),
        }
    }
}

impl Operation for TransformUv {
    const NAME: &'static str = "transform_uv";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;
    const DRAG: Option<Drag> = Some(Drag::Turn("angle"));

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        _operation: u128,
        _limits: &Limits,
    ) -> Result<Changed> {
        if !(self.scale.is_finite() && self.scale != 0.0) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "scale"));
        }
        let mut uv = current(mesh, &faces_or_all(mesh, picked));
        if uv.is_empty() {
            return Err(without_uv());
        }
        let (low, high) = bounds(uv.values().flatten().copied());
        let center = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
        let (sin, cos) = self.angle.0.sin_cos();
        for at in uv.values_mut().flatten() {
            let [x, y] = [0, 1].map(|i| (at[i] - center[i]) * self.scale);
            let turned = [x * cos - y * sin, x * sin + y * cos];
            *at = [0, 1].map(|i| turned[i] + center[i] + self.offset[i]);
        }
        written(mesh, picked, uv)
    }
}

/// Packs the pieces of the texture coordinates of faces into the unit square.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PackUv {
    /// The gap between the pieces, as a part of the unit square.
    #[schemars(range(min = 0.0, max = 0.25))]
    pub margin: f64,
}

impl Default for PackUv {
    fn default() -> Self {
        Self { margin: 0.02 }
    }
}

/// The faces in pieces: faces that share a side with the same coordinates stay together.
fn joined(mesh: &PolyMesh, uv: Corners) -> Vec<Island> {
    let mut pieces = Sets::new(mesh.faces().len());
    let mut seen: BTreeMap<[u32; 2], (usize, [[f64; 2]; 2])> = BTreeMap::new();
    for (&f, at) in &uv {
        let Some((_, corners)) = mesh.faces().get(f) else {
            continue;
        };
        let next = at.iter().cycle().skip(1);
        for (([a, b], &from), &to) in sides(corners).zip(at).zip(next) {
            let ends = if a < b { [from, to] } else { [to, from] };
            let (other, theirs) = *seen.entry(key([a, b])).or_insert((f, ends));
            let near = |i: usize| (0..2).all(|c| (ends[i][c] - theirs[i][c]).abs() < 1.0e-6);
            if other != f && near(0) && near(1) {
                pieces.join(f, other);
            }
        }
    }
    let mut groups: BTreeMap<usize, Island> = BTreeMap::new();
    for (f, at) in uv {
        groups.entry(pieces.find(f)).or_default().push((f, at));
    }
    groups.into_values().collect()
}

impl Operation for PackUv {
    const NAME: &'static str = "pack_uv";
    const TAKES: Takes = Takes::Faces;
    const WHOLE: bool = true;

    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        _operation: u128,
        _limits: &Limits,
    ) -> Result<Changed> {
        check_margin(self.margin)?;
        let uv = current(mesh, &faces_or_all(mesh, picked));
        if uv.is_empty() {
            return Err(without_uv());
        }
        let mut islands = joined(mesh, uv);
        pack(&mut islands, self.margin);
        written(mesh, picked, islands.into_iter().flatten().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{Cone, Generator, Icosphere};
    use crate::tools::testing::{LIMITS, assert_near, cube, facing, refused, run};

    /// The coordinates of every face, all within the unit square and none folded over.
    fn laid(mesh: &PolyMesh) -> Vec<Vec<[f64; 2]>> {
        let all = current(mesh, &(0..mesh.faces().len()).collect());
        assert_eq!(all.len(), mesh.faces().len(), "a face without coordinates");
        for uv in all.values() {
            for c in uv.iter().flatten() {
                assert!((-1e-9..=1.0 + 1e-9).contains(c), "{c}");
            }
        }
        all.into_values().collect()
    }

    fn area(uv: &[[f64; 2]]) -> f64 {
        uv.windows(2)
            .skip(1)
            .map(|p| turn2([uv[0], p[0], p[1]]) / 2.0)
            .sum()
    }

    /// The number of pieces.
    fn islands(mesh: &PolyMesh) -> usize {
        joined(mesh, current(mesh, &(0..mesh.faces().len()).collect())).len()
    }

    #[test]
    fn a_box_projection_gives_every_face_the_whole_square() {
        let out = run(&ProjectUv::default(), &cube(), &Selection::default());
        for uv in laid(&out.mesh) {
            assert_near(area(&uv), 1.0);
        }
        // Only the picked face gets coordinates.
        let top = facing(&cube(), [0.0, 0.0, 1.0]);
        let planar = ProjectUv {
            method: Projection::Planar,
            scale: 0.5,
            ..ProjectUv::default()
        };
        let out = run(&planar, &cube(), &Selection::of_faces([top]));
        assert_eq!(out.mesh.attributes().faces.len(), 1);
        let uv = current(&out.mesh, &(0..6).collect());
        assert_near(area(uv.values().next().unwrap()), 0.25);
        let zero = ProjectUv {
            scale: 0.0,
            ..ProjectUv::default()
        };
        assert_eq!(
            refused(&zero, &cube(), &Selection::default()),
            "mb.model.setting_range"
        );
    }

    fn ball() -> PolyMesh {
        Generator::Icosphere(Icosphere::default())
            .mesh(1, &LIMITS)
            .unwrap()
    }

    #[test]
    fn projections_around_an_axis_do_not_span_the_seam() {
        for method in [Projection::Cylinder, Projection::Sphere] {
            let project = ProjectUv {
                method,
                ..ProjectUv::default()
            };
            let out = run(&project, &ball(), &Selection::default());
            for uv in current(&out.mesh, &(0..out.mesh.faces().len()).collect()).values() {
                let ([low, _], [high, _]) = bounds(uv.iter().copied());
                assert!(high - low < 0.5, "{method:?}: {uv:?}");
            }
        }
    }

    #[test]
    fn a_cube_unwraps_into_six_squares_of_one_size() {
        let out = run(&Unwrap::default(), &cube(), &Selection::default());
        let faces = laid(&out.mesh);
        let first = area(&faces[0]);
        assert!(first > 0.08, "{first}");
        for uv in &faces {
            assert!((area(uv) - first).abs() < 1e-6, "{uv:?}");
        }
        assert_eq!(islands(&out.mesh), 6);
        // With no cut at the edges and no seam, the closed cube falls back to charts.
        let soft = Unwrap {
            angle: Angle(PI),
            ..Unwrap::default()
        };
        laid(&run(&soft, &cube(), &Selection::default()).mesh);
    }

    #[test]
    fn a_cylinder_with_a_seam_unrolls_without_distortion() {
        let can = Cone {
            top_radius: crate::operation::Length(0.5),
            segments: 16,
            ..Cone::default()
        };
        let mesh = Generator::Cone(can).mesh(1, &LIMITS).unwrap();
        // The seam runs up the side between the first vertices of both circles.
        let id = |v: usize| mesh.vertices()[v].0;
        let mut attributes = mesh.attributes().clone();
        let mut seam = attributes.edge([id(0), id(16)]);
        seam.seam = true;
        attributes.set_edge([id(0), id(16)], seam);
        let mesh = mesh.with_attributes(attributes);
        let out = run(&Unwrap::default(), &mesh, &Selection::default()).mesh;
        let faces = laid(&out);
        assert_eq!(islands(&out), 3);
        // The side is one strip: sixteen rectangles that together keep the proportion of the
        // circumference to the height.
        let strip: Vec<[f64; 2]> = faces.iter().skip(2).flatten().copied().collect();
        let (low, high) = bounds(strip.into_iter());
        let (wide, tall) = (high[0] - low[0], high[1] - low[1]);
        let around = 16.0 * (PI / 16.0).sin();
        assert!((wide / tall - around).abs() < 1e-6, "{wide} {tall}");
        let sum: f64 = faces.iter().skip(2).map(|uv| area(uv)).sum();
        assert!((sum - wide * tall).abs() < 1e-6);
    }

    #[test]
    fn a_sphere_and_a_single_face_unwrap() {
        let out = run(&Unwrap::default(), &ball(), &Selection::default());
        for uv in laid(&out.mesh) {
            assert!(area(&uv) > 0.0, "{uv:?}");
        }
        let top = facing(&cube(), [0.0, 0.0, 1.0]);
        let one = run(&Unwrap::default(), &cube(), &Selection::of_faces([top]));
        assert_eq!(one.mesh.attributes().faces.len(), 1);
    }

    #[test]
    fn coordinates_are_moved_and_packed() {
        let mesh = run(&ProjectUv::default(), &cube(), &Selection::default()).mesh;
        let moved = TransformUv {
            offset: [2.0, 0.0],
            scale: 0.5,
            ..TransformUv::default()
        };
        let out = run(&moved, &mesh, &Selection::default()).mesh;
        let all = current(&out, &(0..6).collect());
        let (low, high) = bounds(all.values().flatten().copied());
        assert_near(low[0], 2.25);
        assert_near(high[0], 2.75);
        // All six squares lie on each other and pack into six places.
        let top = facing(&mesh, [0.0, 0.0, 1.0]);
        let apart = run(&moved, &mesh, &Selection::of_faces([top])).mesh;
        let packed = run(&PackUv::default(), &apart, &Selection::default()).mesh;
        laid(&packed);
        for operation in [refused(&moved, &cube(), &Selection::default()), {
            refused(&PackUv::default(), &cube(), &Selection::default())
        }] {
            assert_eq!(operation, "mb.model.uv_missing");
        }
    }
}
