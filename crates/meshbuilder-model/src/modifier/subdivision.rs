//! Subdivision surfaces: every face becomes one quadrilateral per corner, and the vertices move
//! so that repeating it approaches a smooth surface (the rules of Catmull and Clark, with the
//! rules for creases and corners of `DeRose`, Kass and Truong).

use std::collections::HashMap;

use arc_base::math::Point3;
use arc_base::{Limits, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::build::{Build, between, corner_uv};
use super::{Modify, Other, check_corners, corner_count, within};
use crate::edit::{Links, key, middle};
use crate::identity::Inputs;
use crate::mesh::{PolyMesh, sides};

/// Splits every face and rounds the surface. Creases of edges stay sharp as far as they are set,
/// and an open border stays a curve of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CatmullClark {
    /// How often the faces are split; each level has four times as many faces.
    #[schemars(range(min = 1, max = 6))]
    pub levels: u32,
    /// Whether the faces are only split and the shape stays.
    pub simple: bool,
}

impl Default for CatmullClark {
    fn default() -> Self {
        Self {
            levels: 2,
            simple: false,
        }
    }
}

impl Modify for CatmullClark {
    fn check(&self) -> Result<()> {
        within("levels", self.levels.into(), 1.0, 6.0)
    }

    fn run(
        &self,
        mesh: &PolyMesh,
        _: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh> {
        check_corners(corner_count(mesh).saturating_mul(4_u64.saturating_pow(self.levels)))?;
        let mut out = split(mesh, self.simple, operation, limits)?;
        for level in 1..self.levels {
            out = split(&out, self.simple, operation + u128::from(level), limits)?;
        }
        Ok(out)
    }
}

/// What the edges at a vertex say about its place.
#[derive(Debug, Clone, Default)]
struct Around {
    edges: f64,
    /// The sum of the middles of the edges.
    middles: arc_base::math::Vector3,
    /// The three sharpest edges with their other ends, the sharpest first.
    sharp: [(f64, Point3); 3],
}

impl Around {
    fn add(&mut self, sharp: f64, middle: Point3, end: Point3) {
        self.edges += 1.0;
        self.middles += middle.coords;
        let mut new = (sharp, end);
        for slot in &mut self.sharp {
            if new.0 > slot.0 {
                std::mem::swap(slot, &mut new);
            }
        }
    }

    /// The new place of a vertex at `p` whose faces have the average middle `faces`.
    fn place(&self, p: Point3, faces: Point3) -> Point3 {
        if self.edges < 1.0 {
            return p;
        }
        let n = self.edges;
        let smooth = (faces.coords + self.middles * (2.0 / n) + p.coords * (n - 3.0)) / n;
        // Two sharp edges make a curve through the vertex, a third one a corner. The second and
        // the third sharpest edge say how far, so a crease fades without a jump.
        let [(_, a), (curve, b), (corner, _)] = self.sharp;
        let along = (a.coords + b.coords + p.coords * 6.0) / 8.0;
        let bent = smooth.lerp(&along, curve);
        Point3::from(bent.lerp(&p.coords, corner))
    }
}

fn split(mesh: &PolyMesh, simple: bool, operation: u128, limits: &Limits) -> Result<PolyMesh> {
    let links = Links::of(mesh);
    let mut build = Build::new(mesh, operation);
    let mut centers = Vec::with_capacity(mesh.faces().len());
    for (id, corners) in mesh.faces() {
        let at = middle(&mesh.corner_positions(corners));
        centers.push((build.vertex(Inputs::Ordered(&[*id]), 0, at)?, at));
    }
    let center = |face: &usize| centers.get(*face).map(|c| c.1);
    let mut around = vec![Around::default(); mesh.vertices().len()];
    let mut on: HashMap<[u32; 2], u32> = HashMap::with_capacity(links.edges.len());
    for (edge, faces) in &links.edges {
        let [a, b] = *edge;
        let (pa, pb) = (build.position(a), build.position(b));
        let half = middle(&[pa, pb]);
        let ends = [build.id(a), build.id(b)];
        let marks = mesh.attributes().edge(ends);
        let mut at = half;
        if let ([f, g], false) = (faces.as_slice(), simple) {
            let smooth: Vec<Point3> = [center(f), center(g), Some(pa), Some(pb)]
                .into_iter()
                .flatten()
                .collect();
            at = middle(&smooth);
            at = Point3::from(at.coords.lerp(&half.coords, marks.crease));
        }
        // An edge of one face or of more than two stays a curve of its own.
        let sharp = if faces.len() == 2 { marks.crease } else { 1.0 };
        for (v, end) in [(a, pb), (b, pa)] {
            if let Some(around) = around.get_mut(v as usize) {
                around.add(sharp, half, end);
            }
        }
        let new = build.vertex(Inputs::Set(&ends), 0, at)?;
        on.insert(*edge, new);
        build.mark([a, new], marks);
        build.mark([new, b], marks);
    }
    if !simple {
        for ((v, around), (_, p)) in (0..).zip(&around).zip(mesh.vertices()) {
            let faces: Vec<Point3> = links.at_vertex(v).iter().filter_map(center).collect();
            build.set_position(v, around.place(*p, middle(&faces)));
        }
    }
    for ((id, corners), (center, _)) in mesh.faces().iter().zip(&centers) {
        let attributes = mesh.attributes().face(*id);
        let uv = corner_uv(&attributes);
        let mut uv_center = [0.0; 2];
        for [u, v] in &uv {
            uv_center[0] += u / uv.len() as f64;
            uv_center[1] += v / uv.len() as f64;
        }
        let middles: Vec<u32> = sides(corners)
            .filter_map(|s| on.get(&key(s)).copied())
            .collect();
        let count = corners.len();
        for (ordinal, (i, corner)) in (1..).zip(corners.iter().enumerate()) {
            let (after, before) = ((i + 1) % count, (i + count - 1) % count);
            let (Some(next), Some(last)) = (middles.get(i), middles.get(before)) else {
                continue;
            };
            let at = |i: usize| uv.get(i).copied();
            let uv = match (at(i), at(after), at(before)) {
                (Some(own), Some(after), Some(before)) => vec![
                    own,
                    between(own, after, 0.5),
                    uv_center,
                    between(own, before, 0.5),
                ],
                _ => Vec::new(),
            };
            let part = build.derive(Inputs::Ordered(&[*id]), ordinal)?;
            build.add(part, vec![*corner, *next, *center, *last], &attributes, uv);
        }
    }
    build.finish(limits)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::super::testing::{refused, run};
    use super::*;
    use crate::attributes::EdgeAttributes;
    use crate::primitive::Primitive;
    use crate::tools::testing::{LIMITS, assert_near, counts, cube, edges, volume};

    fn once() -> CatmullClark {
        CatmullClark {
            levels: 1,
            simple: false,
        }
    }

    #[test]
    fn a_cube_gets_the_places_of_the_rules() {
        let out = run(&once(), &cube());
        assert_eq!(counts(&out), (26, 24, 0));
        // Corners: (F + 2R + 0 P) / 3 with F = 1/3 and R = 2/3 of the corner, edges: 3/4.
        let corner = out.vertices()[0].1;
        for c in corner.iter() {
            assert_near(c.abs(), 5.0 / 9.0);
        }
        let near = |wanted: [f64; 3]| {
            let wanted = Point3::from(wanted);
            out.vertices()
                .iter()
                .any(|(_, p)| (p - wanted).norm() < 1e-12)
        };
        assert!(near([0.75, 0.75, 0.0]) && near([1.0, 0.0, 0.0]));
        let smooth = run(
            &CatmullClark {
                levels: 4,
                ..once()
            },
            &cube(),
        );
        assert_eq!(counts(&smooth), (1538, 1536, 0));
        assert!((2.0..4.0).contains(&volume(&smooth)));
    }

    #[test]
    fn creases_and_the_simple_option_keep_the_shape() {
        let mut attributes = crate::attributes::Attributes::default();
        for edge in edges(&cube()) {
            let crease = EdgeAttributes {
                crease: 1.0,
                ..EdgeAttributes::default()
            };
            attributes.set_edge(edge, crease);
        }
        let sharp = cube().with_attributes(attributes);
        let out = run(&CatmullClark::default(), &sharp);
        assert_near(volume(&out), 8.0);
        // Every edge became four pieces that are still creases.
        assert_eq!(out.attributes().edges.len(), 48);
        let simple = CatmullClark {
            levels: 2,
            simple: true,
        };
        let out = run(&simple, &cube());
        assert_eq!(counts(&out), (98, 96, 0));
        assert_near(volume(&out), 8.0);
    }

    #[test]
    fn a_plane_stays_flat_with_a_round_border() {
        let plane = Primitive::Plane {
            width: 2.0,
            depth: 2.0,
        };
        let plane = plane.mesh(1, &LIMITS).unwrap();
        let out = run(&once(), &plane);
        assert_eq!(counts(&out), (9, 4, 8));
        assert!(out.vertices().iter().all(|(_, p)| p.z == 0.0));
        // The corner of the border curve: (6 P + A + B) / 8.
        assert_near(out.vertices()[0].1.x, -0.75);
        // The middle of a side stays on the side.
        let sides = out.vertices().iter().filter(|(_, p)| p.x == 1.0);
        assert_eq!(sides.count(), 1);
    }

    #[test]
    fn too_many_faces_are_refused_before_they_are_made() {
        let sphere = Primitive::Sphere {
            radius: 1.0,
            segments: 256,
            rings: 128,
        };
        let sphere = sphere.mesh(1, &LIMITS).unwrap();
        let most = CatmullClark {
            levels: 6,
            ..once()
        };
        assert_eq!(refused(&most, &sphere), "mb.model.limit_exceeded");
        let none = CatmullClark {
            levels: 0,
            ..once()
        };
        assert_eq!(refused(&none, &cube()), "mb.model.setting_range");
    }
}
