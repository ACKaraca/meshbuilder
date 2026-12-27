//! What a click picks: the pixels come from the projection the viewport draws overlays with.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeSet;
use std::sync::Arc;

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, ObjectId};
use arc_command::{Invocation, Invoker, Permission, Registry, Session, Surface};
use arc_doc::graph::Evaluators;
use arc_doc::{Document, DocumentConfig, Snapshot};
use arc_geom::view::{Projection, ViewFrame};
use arc_ui::ViewProjection;
use meshbuilder_commands::object::CREATE;
use meshbuilder_model::mesh::newell;
use meshbuilder_model::scene;
use meshbuilder_ui::pick::{Component, Mode, Pointer, Scene, pick};
use meshbuilder_ui::region::{Region, pick_region};
use serde_json::{Value, json};

struct Drawing {
    document: Document,
    commands: Registry,
    seed: u64,
}

impl Drawing {
    fn new() -> Self {
        let config = DocumentConfig {
            workers: 0,
            ..DocumentConfig::default()
        };
        let types = Arc::new(meshbuilder_commands::types().unwrap());
        let evaluators = Arc::new(Evaluators::new());
        Self {
            document: Document::open(Snapshot::empty(types), evaluators, config).unwrap(),
            commands: meshbuilder_commands::registry().unwrap(),
            seed: 0,
        }
    }

    fn create(&mut self, params: Value) -> ObjectId {
        self.seed += 1;
        let invocation = Invocation {
            seed: self.seed,
            ..Invocation::new(CREATE, params)
        };
        let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
        let made = Invoker::new(&self.commands)
            .invoke(&self.document, &session, invocation)
            .unwrap()
            .value;
        made["id"].as_str().unwrap().parse().unwrap()
    }
}

/// A perspective and a parallel view of the origin from the front, right and top.
fn views() -> [ViewProjection; 2] {
    [
        Projection::Perspective { vertical_fov: 0.8 },
        Projection::Orthographic { height: 6.0 },
    ]
    .map(|projection| {
        let eye = Point3::new(3.0, -5.0, 4.0);
        let camera = ViewFrame::new(eye, Point3::origin(), Vector3::z(), projection, 0.1, 100.0);
        ViewProjection::new(camera.unwrap(), 1000, 700)
    })
}

/// The pointer `right` pixels beside the place where `p` shows.
fn beside(view: &ViewProjection, p: &Point3, right: f64) -> Pointer {
    let [x, y] = view.model_to_pixel(p).unwrap();
    Pointer {
        camera: *view.frame(),
        at: view.pixel_to_model([x + right, y]).unwrap(),
        pixels_per_unit: view.pixels_per_unit().unwrap(),
        through: false,
    }
}

/// The line of sight to `p` meets the face with `normal` from outside.
fn faces_eye(view: &ViewProjection, p: &Point3, normal: &Vector3) -> bool {
    let sight = match view.frame().projection() {
        Projection::Perspective { .. } => p - view.frame().eye(),
        Projection::Orthographic { .. } => view.frame().forward(),
    };
    sight.dot(normal) < 0.0
}

#[test]
fn every_visible_component_is_picked_and_a_hidden_one_is_not() {
    let mut scene = Drawing::new();
    let object = scene.create(json!({"shape": "box"}));
    let snapshot = scene.document.snapshot();
    let shown = Scene::read(&snapshot, Mode::Face, 1).unwrap();
    let mesh = scene::mesh_of(&snapshot, object, &Limits::DEFAULT)
        .unwrap()
        .unwrap();
    let matrix = scene::world_matrix(&snapshot, object).unwrap();
    for view in views() {
        let at =
            |p: &Point3, mode, right| pick(&shown, &beside(&view, p, right), mode, None).unwrap();
        let mut visible = BTreeSet::new();
        for (id, corners) in mesh.faces() {
            let ring: Vec<Point3> = mesh
                .corner_positions(corners)
                .iter()
                .map(|p| matrix.point(p))
                .collect();
            let middle = Point3::from(
                ring.iter()
                    .map(|p| p.coords)
                    .sum::<Vector3>()
                    .unscale(ring.len() as f64),
            );
            let expected = Some((object, Component::Face(*id)));
            let seen = faces_eye(&view, &middle, &newell(&ring).unwrap());
            assert_eq!(at(&middle, Mode::Face, 0.0) == expected, seen);
            if seen {
                visible.extend(corners.iter().copied());
                let sides = corners.iter().zip(corners.iter().cycle().skip(1));
                for ((a, b), (from, to)) in sides.zip(ring.iter().zip(ring.iter().cycle().skip(1)))
                {
                    let ids = [a, b].map(|v| mesh.vertices()[*v as usize].0);
                    let edge = Component::Edge([ids[0].min(ids[1]), ids[0].max(ids[1])]);
                    let place = from + (to - from) * 0.3;
                    assert_eq!(at(&place, Mode::Edge, 1.0), Some((object, edge)));
                }
            }
        }
        assert_eq!(visible.len(), 7, "one corner of a box is always hidden");
        for (index, (id, p)) in (0..).zip(mesh.vertices()) {
            let expected = Some((object, Component::Vertex(*id)));
            let p = matrix.point(p);
            assert_eq!(
                at(&p, Mode::Vertex, 5.0) == expected,
                visible.contains(&index)
            );
            assert_ne!(at(&p, Mode::Vertex, 10.0), expected, "too far away");
            assert_eq!(at(&p, Mode::Object, 0.0), None);
        }
    }
}

#[test]
fn another_object_hides_components_and_a_click_can_be_kept_to_one_object() {
    let mut scene = Drawing::new();
    let back = scene.create(json!({"shape": "box"}));
    // On the way from the eye to the box at the origin.
    let front = scene.create(json!({"shape": "box", "position": [1.5, -2.5, 2]}));
    let snapshot = scene.document.snapshot();
    let shown = Scene::read(&snapshot, Mode::Face, 1).unwrap();
    let corner = {
        let mesh = scene::mesh_of(&snapshot, back, &Limits::DEFAULT);
        let mesh = mesh.unwrap().unwrap();
        let matrix = scene::world_matrix(&snapshot, back).unwrap();
        let mut points = mesh.vertices().iter().map(|(_, p)| matrix.point(p));
        points
            .find(|p| p.x > 0.0 && p.y < 0.0 && p.z > 0.1)
            .unwrap()
    };
    for view in views() {
        let pointer = beside(&view, &corner, 0.0);
        let face = |only| pick(&shown, &pointer, Mode::Face, only).unwrap();
        assert_eq!(face(None).unwrap().0, front);
        assert_eq!(face(Some(back)), None);
        let vertex = pick(&shown, &pointer, Mode::Vertex, Some(back)).unwrap();
        assert_eq!(vertex, None);
    }
}

#[test]
fn a_region_takes_what_lies_inside_and_to_the_left_what_it_touches() {
    let mut scene = Drawing::new();
    let object = scene.create(json!({"shape": "box"}));
    let other = scene.create(json!({"shape": "plane", "position": [0, 0, 40]}));
    let snapshot = scene.document.snapshot();
    let shown = Scene::read(&snapshot, Mode::Face, 1).unwrap();
    for view in views() {
        let pointer = beside(&view, &Point3::origin(), 0.0);
        let picked = |start, end, mode, first, only| {
            let region = Region::new(start, end);
            let hit = pick_region(&shown, &pointer, &region, mode, first, only);
            hit.map(|(object, components)| (object, components.len()))
        };
        // The whole box, and only the parts of it that look at the viewer.
        let (low, high) = ([-300.0, -300.0], [300.0, 300.0]);
        for (mode, count) in [(Mode::Vertex, 7), (Mode::Edge, 9), (Mode::Face, 3)] {
            for (start, end) in [(low, high), (high, low)] {
                let hit = picked(start, end, mode, None, false);
                assert_eq!(hit, Some((object, count)), "{mode:?}");
            }
            assert_eq!(picked(low, high, mode, Some(other), true), None);
        }
        assert_eq!(picked(low, high, Mode::Object, None, false), None);
        // A small region on one face holds nothing and touches that face only.
        let (low, high) = ([-5.0, -20.0], [5.0, -10.0]);
        assert_eq!(picked(low, high, Mode::Face, None, false), None);
        assert_eq!(
            picked(high, low, Mode::Face, None, false),
            Some((object, 1))
        );
        assert_eq!(picked(high, low, Mode::Vertex, None, false), None);
    }
}
