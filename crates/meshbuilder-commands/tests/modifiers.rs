//! Modifiers on the objects of a document, and the commands that combine objects.

#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use std::sync::Arc;

use arc_base::math::Point3;
use arc_base::{Limits, ObjectId};
use common::{Env, id};
use meshbuilder_commands::combine::{BOOLEAN, JOIN, SEPARATE};
use meshbuilder_commands::mesh::FACES;
use meshbuilder_commands::modifier::{ADD, APPLY, COPY, ENABLE, REMOVE, REORDER, SET};
use meshbuilder_commands::object::{
    CREATE, DELETE, DUPLICATE, INSTANCE, MOVE_OBJECTS, PARENT, TRANSFORM,
};
use meshbuilder_io::EXPORT_MESH;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::modifier::Refers;
use meshbuilder_model::scene::{self, Evaluated, SceneObject};
use serde_json::{Value, json};

const LIMITS: Limits = Limits::DEFAULT;

fn drawn(env: &Env, object: &Value) -> Arc<Evaluated> {
    let drawn = scene::evaluated(&env.snapshot(), id(object), &LIMITS);
    drawn.unwrap().unwrap()
}

fn stored(env: &Env, object: &Value) -> Arc<PolyMesh> {
    let mesh = scene::mesh_of(&env.snapshot(), id(object), &LIMITS);
    mesh.unwrap().unwrap()
}

fn object(env: &Env, object: &Value) -> SceneObject {
    SceneObject::of(&env.snapshot(), id(object)).unwrap()
}

/// The volume of what `object` draws in the scene, which must be closed, and its box.
fn body(env: &Env, object: &Value) -> (f64, [Point3; 2]) {
    let drawn = drawn(env, object);
    assert!(drawn.problems.is_empty(), "{:?}", drawn.problems);
    assert_eq!(drawn.mesh.edges().border, 0);
    let matrix = scene::world_matrix(&env.snapshot(), id(object)).unwrap();
    let triangles = drawn.mesh.to_triangles(&matrix, &LIMITS).unwrap();
    let bounds = arc_mesh::measure::bounds(&triangles);
    let volume = arc_mesh::measure::volume(&triangles, &LIMITS).unwrap();
    (volume, [bounds.min(), bounds.max()])
}

#[track_caller]
fn assert_body(env: &Env, object: &Value, volume: f64, low: [f64; 3], high: [f64; 3]) {
    let (found, [min, max]) = body(env, object);
    assert!((found - volume).abs() < 1e-6, "volume {found}");
    assert!((min - Point3::from(low)).norm() < 1e-6, "low {min}");
    assert!((max - Point3::from(high)).norm() < 1e-6, "high {max}");
}

fn make(env: &mut Env, x: f64, y: f64, z: f64) -> Value {
    let made = env.run(CREATE, json!({"shape": "box", "position": [x, y, z]}));
    made["id"].clone()
}

#[test]
fn modifiers_change_what_is_drawn_and_not_the_mesh() {
    let mut env = Env::new();
    let a = make(&mut env, 0.0, 0.0, 0.0);
    let before = stored(&env, &a);
    let made = env.run(ADD, json!({"id": a, "kind": "array"}));
    assert_eq!(
        made,
        json!({"id": a, "modifiers": 1, "vertices": 24, "faces": 18, "problems": []})
    );
    assert_body(&env, &a, 3.0, [-0.5; 3], [2.5, 0.5, 0.5]);
    // Settings that are not named stay.
    let settings = json!({"count": 2, "relative": [2, 0, 0]});
    env.run(SET, json!({"id": a, "index": 0, "settings": settings}));
    let gap = json!({"offset": [0, 0, "10 cm"]});
    env.run(SET, json!({"id": a, "index": 0, "settings": gap}));
    assert_body(&env, &a, 2.0, [-0.5; 3], [2.5, 0.5, 0.6]);
    // The order counts: the mirror image of the row, or a row of two halves.
    env.run(ADD, json!({"id": a, "kind": "mirror", "index": 0}));
    assert_body(&env, &a, 2.0, [-0.5; 3], [2.5, 0.5, 0.6]);
    env.run(REORDER, json!({"id": a, "index": 0, "to": 1}));
    assert_body(&env, &a, 3.0, [-2.5, -0.5, -0.5], [2.5, 0.5, 0.6]);
    env.run(ENABLE, json!({"id": a, "index": 1, "enabled": false}));
    assert_body(&env, &a, 2.0, [-0.5; 3], [2.5, 0.5, 0.6]);
    env.run(REMOVE, json!({"id": a, "index": 0}));
    assert_eq!(*drawn(&env, &a).mesh, *before);
    assert_eq!(stored(&env, &a), before);

    for (command, params, code) in [
        (ADD, json!({"kind": "bevelled"}), "cmd.params.invalid"),
        (
            ADD,
            json!({"kind": "array", "settings": {"counts": 1}}),
            "cmd.params.invalid",
        ),
        (
            ADD,
            json!({"kind": "array", "settings": {"count": 0}}),
            "mb.model.setting_range",
        ),
        (
            ADD,
            json!({"kind": "wave", "index": 2}),
            "mb.cmd.no_modifier",
        ),
        (
            SET,
            json!({"index": 1, "settings": {}}),
            "mb.cmd.no_modifier",
        ),
        (REMOVE, json!({"index": 1}), "mb.cmd.no_modifier"),
        (REORDER, json!({"index": 0, "to": 1}), "mb.cmd.no_modifier"),
        (ENABLE, json!({"index": 1}), "mb.cmd.no_modifier"),
        // The only one is turned off.
        (APPLY, json!({}), "mb.cmd.no_modifier"),
    ] {
        let mut params = params;
        params["id"] = a.clone();
        assert_eq!(
            env.code(command, params.clone()),
            code,
            "{command} {params}"
        );
    }
    for _ in 1..64 {
        env.run(ADD, json!({"id": a, "kind": "triangulate"}));
    }
    let more = json!({"id": a, "kind": "triangulate"});
    assert_eq!(env.code(ADD, more), "mb.model.limit_exceeded");
}

#[test]
fn applying_makes_the_result_the_mesh_of_this_object_only() {
    let mut env = Env::new();
    let a = make(&mut env, 0.0, 0.0, 0.0);
    let twin = env.run(INSTANCE, json!({"id": a, "offset": [0, 5, 0]}))["id"].clone();
    for kind in ["array", "wave", "solidify", "array"] {
        env.run(ADD, json!({"id": a, "kind": kind}));
    }
    env.run(ENABLE, json!({"id": a, "index": 1, "enabled": false}));
    env.run(REMOVE, json!({"id": a, "index": 2}));
    let before = drawn(&env, &a);
    let made = env.run(APPLY, json!({"id": a, "index": 0}));
    assert_eq!(made["modifiers"], 2);
    // The rest works on; the shared mesh is still a box.
    assert_eq!(
        drawn(&env, &a).mesh.faces().len(),
        before.mesh.faces().len()
    );
    assert_eq!(stored(&env, &a).faces().len(), 18);
    assert_eq!(stored(&env, &twin).faces().len(), 6);
    assert_ne!(object(&env, &a).mesh, object(&env, &twin).mesh);
    // Everything that is turned on; one that is turned off stays, unless it is named.
    env.run(APPLY, json!({"id": a}));
    assert_eq!(stored(&env, &a).faces().len(), 54);
    assert_eq!(object(&env, &a).modifiers.len(), 1);
    env.run(APPLY, json!({"id": a, "index": 0}));
    assert!(object(&env, &a).modifiers.is_empty());
    // One that has no effect says why.
    env.run(ADD, json!({"id": a, "kind": "boolean"}));
    let code = env.code(APPLY, json!({"id": a}));
    assert_eq!(code, "mb.model.modifier_target");
}

#[test]
fn a_cutter_works_from_where_it_stands_and_may_go_away() {
    let mut env = Env::new();
    let a = make(&mut env, 10.0, 0.0, 0.0);
    let cutter = make(&mut env, 10.5, 0.5, 0.5);
    // Turned and scaled, the box still loses what the cutter covers in the scene.
    let turned = json!({"id": a, "rotation": [0, 0, "90 deg"], "scale": [2, 2, 2]});
    env.run(TRANSFORM, turned);
    let settings = json!({"object": cutter});
    let boolean = json!({"id": a, "kind": "boolean", "settings": settings});
    let made = env.run(ADD, boolean);
    assert_eq!(made["problems"], json!([]));
    assert_body(&env, &a, 7.0, [9.0, -1.0, -1.0], [11.0, 1.0, 1.0]);
    let first = drawn(&env, &a);
    assert!(Arc::ptr_eq(&first, &drawn(&env, &a)), "from the cache");
    // Both move: nothing is computed again. Only the cutter moves: the cut follows.
    let up = |objects: Value| json!({"objects": objects, "translation": [0, 0, 0.5]});
    env.run(MOVE_OBJECTS, up(json!([a, cutter])));
    assert!(Arc::ptr_eq(&first, &drawn(&env, &a)), "both moved");
    env.run(MOVE_OBJECTS, up(json!([cutter])));
    assert_body(&env, &a, 7.5, [9.0, -1.0, -0.5], [11.0, 1.0, 1.5]);
    // The modifiers of the cutter count.
    let raise = json!({"count": 2, "relative": [0, 0, -1], "merge": true});
    env.run(
        ADD,
        json!({"id": cutter, "kind": "array", "settings": raise}),
    );
    assert_body(&env, &a, 6.5, [9.0, -1.0, -0.5], [11.0, 1.0, 1.5]);

    // A circle of objects: both stay as they are and say so.
    let back = json!({"id": cutter, "kind": "boolean", "settings": {"object": a}});
    let made = env.run(ADD, back);
    let circle = |index| json!([{"index": index, "code": "mb.model.modifier_cycle"}]);
    assert_eq!(made["problems"], circle(1));
    assert_eq!(drawn(&env, &a).mesh.faces().len(), 6);
    env.run(REMOVE, json!({"id": cutter, "index": 1}));
    assert!(drawn(&env, &a).problems.is_empty());
    let itself = json!({"id": a, "index": 0, "settings": {"object": a}});
    assert_eq!(env.run(SET, itself)["problems"], circle(0));
    env.run(SET, json!({"id": a, "index": 0, "settings": settings}));

    env.run(DELETE, json!({"objects": [cutter]}));
    let left = drawn(&env, &a);
    assert_eq!(left.mesh.faces().len(), 6);
    assert_eq!(left.problems[0].0, 0);
    assert_eq!(
        left.problems[0].1.code(),
        "mb.model.modifier_target_missing"
    );
    let file = env.dir.join("a.obj");
    let out = env.run(EXPORT_MESH, json!({"path": file}));
    let items = out["report"]["items"].as_array().unwrap();
    let skipped = |i: &&Value| i["reason"] == "mb.io.modifier_skipped";
    assert_eq!(items.iter().filter(skipped).count(), 1);
}

#[test]
fn copies_refer_to_what_was_copied_with_them_and_files_hold_what_is_drawn() {
    let mut env = Env::new();
    let a = make(&mut env, 0.0, 0.0, 0.0);
    let b = make(&mut env, 0.5, 0.5, 0.5);
    let c = make(&mut env, 5.0, 0.0, 0.0);
    let settings = json!({"operation": "union", "object": b});
    env.run(
        ADD,
        json!({"id": a, "kind": "boolean", "settings": settings}),
    );
    env.run(ADD, json!({"id": a, "kind": "triangulate"}));
    let target = |env: &Env, of: &Value| {
        let modifier = object(env, of).modifiers[0].clone();
        modifier.kind.settings().refers()
    };
    let copies = env.run(DUPLICATE, json!({"objects": [a, b]}))["objects"].clone();
    let [mut one, mut two] = [&copies[0], &copies[1]];
    if object(&env, one).modifiers.is_empty() {
        (one, two) = (two, one);
    }
    assert_eq!(target(&env, one), Refers::Shape(id(two)));
    assert_eq!(target(&env, &a), Refers::Shape(id(&b)));
    let alone = env.run(DUPLICATE, json!({"objects": [a]}))["objects"][0].clone();
    assert_eq!(target(&env, &alone), Refers::Shape(id(&b)));

    env.run(ADD, json!({"id": c, "kind": "wave"}));
    env.run(COPY, json!({"id": a, "objects": [c]}));
    assert_eq!(object(&env, &c).modifiers, object(&env, &a).modifiers);
    env.run(COPY, json!({"id": a, "objects": [c], "replace": false}));
    assert_eq!(object(&env, &c).modifiers.len(), 4);
    let itself = json!({"id": a, "objects": [a]});
    assert_eq!(env.code(COPY, itself), "mb.cmd.no_other_object");

    let file = env.dir.join("a.obj");
    let out = env.run(EXPORT_MESH, json!({"path": file, "objects": [a]}));
    assert_eq!(out["triangles"], drawn(&env, &a).mesh.faces().len());
}

#[test]
fn objects_combine_into_the_one_that_stays() {
    for (operation, volume, low, high) in [
        ("difference", 0.875, [-0.5; 3], [0.5; 3]),
        ("union", 1.875, [-0.5; 3], [1.0; 3]),
        ("intersection", 0.125, [0.0; 3], [0.5; 3]),
    ] {
        let mut env = Env::new();
        let a = make(&mut env, 0.0, 0.0, 0.0);
        let b = make(&mut env, 0.5, 0.5, 0.5);
        let below = make(&mut env, 7.0, 0.0, 0.0);
        env.run(PARENT, json!({"id": below, "parent": b}));
        // The last one named stays.
        let params = json!({"operation": operation, "objects": [b, a], "keep": true});
        env.run(BOOLEAN, params);
        assert_body(&env, &a, volume, low, high);
        assert_eq!(scene::objects(&env.snapshot()).unwrap().len(), 3);
        assert!(env.document.undo().wait().unwrap().value);
        env.run(
            BOOLEAN,
            json!({"operation": operation, "id": a, "objects": [b]}),
        );
        assert_body(&env, &a, volume, low, high);
        // What stood below the other one stays in its place.
        assert_eq!(scene::objects(&env.snapshot()).unwrap().len(), 2);
        assert_body(&env, &below, 1.0, [6.5, -0.5, -0.5], [7.5, 0.5, 0.5]);
    }
    let mut env = Env::new();
    let a = make(&mut env, 0.0, 0.0, 0.0);
    let far = make(&mut env, 5.0, 0.0, 0.0);
    let open = env.run(CREATE, json!({"shape": "plane"}))["id"].clone();
    for (other, code) in [
        (&open, "mb.model.boolean_open"),
        (&far, "mb.model.mesh_empty"),
        (&a, "mb.cmd.no_other_object"),
    ] {
        let params = json!({"operation": "intersection", "id": a, "objects": [other]});
        assert_eq!(env.code(BOOLEAN, params), code);
    }
}

#[test]
fn joined_objects_keep_their_places_and_come_apart_again() {
    let mut env = Env::new();
    let a = make(&mut env, 1.0, 0.0, 0.0);
    let turned = json!({"id": a, "rotation": [0, 0, "90 deg"], "scale": [2, 2, 2]});
    env.run(TRANSFORM, turned);
    let b = make(&mut env, 5.0, 0.0, 0.0);
    env.run(ADD, json!({"id": b, "kind": "array"}));
    let c = env.run(INSTANCE, json!({"id": b, "offset": [0, 3, 0]}))["id"].clone();
    let whole = ([0.0, -1.0, -1.0], [7.5, 3.5, 1.0]);
    let joined = env.run(JOIN, json!({"id": a, "objects": [b, c]}));
    assert_eq!(
        (&joined["faces"], &joined["modifiers"]),
        (&json!(42), &json!(0))
    );
    assert_body(&env, &a, 8.0 + 6.0, whole.0, whole.1);
    assert_eq!(scene::objects(&env.snapshot()).unwrap().len(), 1);

    let parts = env.run(SEPARATE, json!({"id": a}))["objects"].clone();
    let parts: Vec<Value> = parts.as_array().unwrap().clone();
    assert_eq!(parts.len(), 7);
    assert_body(&env, &a, 8.0, [0.0, -1.0, -1.0], [2.0, 1.0, 1.0]);
    let sum: f64 = parts.iter().map(|p| body(&env, p).0).sum();
    assert!((sum - 14.0).abs() < 1e-6);
    let meshes: std::collections::BTreeSet<Option<ObjectId>> =
        parts.iter().map(|p| object(&env, p).mesh).collect();
    assert_eq!(meshes.len(), 7);
    assert_eq!(env.code(SEPARATE, json!({"id": a})), "mb.cmd.one_part");

    // A face of a box goes into an object of its own, with the modifiers.
    env.run(ADD, json!({"id": a, "kind": "solidify"}));
    let faces = env.run(FACES, json!({"id": a}))["faces"].clone();
    let face = &faces[0]["id"];
    let made = env.run(SEPARATE, json!({"id": a, "faces": [face]}))["objects"].clone();
    let sizes = [&made[0], &made[1]].map(|o| stored(&env, o).faces().len());
    assert_eq!(sizes, [5, 1]);
    assert_eq!(object(&env, &made[1]).modifiers.len(), 1);
    let every: Vec<&Value> = faces.as_array().unwrap().iter().map(|f| &f["id"]).collect();
    env.document.undo().wait().unwrap();
    let every = json!({"id": a, "faces": every});
    assert_eq!(env.code(SEPARATE, every), "mb.cmd.one_part");
}
