//! The commands on a document: what they change, what they refuse and that undo brings back
//! exactly what was there.

#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use arc_base::math::Point3;
use arc_base::{Limits, ObjectId};
use arc_command::UndoBehavior;
use arc_doc::compare;
use common::{Env, id};
use meshbuilder_commands::animation;
use meshbuilder_commands::combine::{BOOLEAN, JOIN, SEPARATE};
use meshbuilder_commands::material as material_commands;
use meshbuilder_commands::mesh::{
    DELETE_COMPONENTS, EXTRUDE, FACES, INSET, LOOP, MERGE, MOVE, ROTATE, SCALE, SUBDIVIDE,
};
use meshbuilder_commands::modifier::{
    ADD, APPLY, COPY, ENABLE, REMOVE, REORDER, SET as SET_MODIFIER,
};
use meshbuilder_commands::object::{
    CREATE, DELETE, DUPLICATE, INSTANCE, MOVE_OBJECTS, PARENT, ROTATE_OBJECTS, SCALE_OBJECTS, SET,
    SET_FIELD, TRANSFORM,
};
use meshbuilder_commands::scene as scene_commands;
use meshbuilder_commands::sculpt::SCULPT;
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_model::material;
use meshbuilder_model::operation::Length;
use meshbuilder_model::scene::{self, MATERIAL, MESH, OBJECT, SceneObject};
use meshbuilder_model::sculpt::{Brush, Sample, Stroke};
use serde_json::{Value, json};

/// The identifier of the face of `object` whose normal points up.
fn top(env: &mut Env, object: &Value) -> Value {
    let faces = env.run(FACES, json!({"id": object}));
    let found = faces["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["normal"][2].as_f64().unwrap() > 0.999)
        .unwrap();
    found["id"].clone()
}

fn count(env: &Env, key: &str) -> usize {
    env.snapshot().iter_type(key).unwrap().count()
}

/// PB-05: every undoable command has a case here, and undo and redo give identical documents.
#[test]
#[allow(clippy::too_many_lines, reason = "a list")]
fn undo_and_redo_restore_every_command_exactly() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}));
    let b = env.run(CREATE, json!({"shape": "sphere", "position": [3, 0, 0]}));
    let face = top(&mut env, &a["id"]);
    env.run(PARENT, json!({"id": b["id"], "parent": a["id"]}));
    let mesh = scene::mesh_of(&env.snapshot(), id(&a["id"]), &Limits::DEFAULT);
    let mesh = mesh.unwrap().unwrap();
    let edge = mesh.edges().all[0].map(|v| mesh.vertices()[v as usize].0.to_string());
    let file = env.dir.join("scene.obj");
    env.run(EXPORT_MESH, json!({"path": file}));
    // A mesh with texture coordinates to move and pack.
    let d = env.run(CREATE, json!({"shape": "box", "position": [9, 0, 0]}));
    env.run(
        "meshbuilder.mesh.project_uv",
        json!({"id": d["id"], "scale": 0.5}),
    );
    // A shared mesh with modifiers, and a body that overlaps it.
    let c = env.run(CREATE, json!({"shape": "box", "position": [0.5, 0.5, 0.5]}));
    env.run(INSTANCE, json!({"id": c["id"], "offset": [9, 0, 0]}));
    env.run(ADD, json!({"id": c["id"], "kind": "twist"}));
    env.run(ADD, json!({"id": c["id"], "kind": "triangulate"}));
    let listed = env.run(FACES, json!({"id": b["id"]}));
    let apart = [100, 200].map(|n| listed["faces"][n]["id"].clone());
    let open = env.run(CREATE, json!({"shape": "box", "position": [6, 0, 0]}));
    let lid = top(&mut env, &open["id"]);
    env.run(DELETE_COMPONENTS, json!({"id": open["id"], "faces": [lid]}));
    // A material in use, a camera, and an object with keys.
    let red = env.run(material_commands::CREATE, json!({"name": "Red"}));
    env.run(
        material_commands::ASSIGN,
        json!({"material": red["id"], "objects": [d["id"]]}),
    );
    let camera = env.run(scene_commands::CREATE_CAMERA, json!({}));
    for frame in [1, 20] {
        env.run(
            animation::SET_KEY,
            json!({"objects": [d["id"]], "frame": frame}),
        );
    }
    let cases = [
        ("meshbuilder.mesh.project_uv", json!({"id": d["id"]})),
        ("meshbuilder.mesh.unwrap", json!({"id": d["id"]})),
        ("meshbuilder.mesh.transform_uv", json!({"id": d["id"]})),
        ("meshbuilder.mesh.pack_uv", json!({"id": d["id"]})),
        (
            material_commands::CREATE,
            json!({"settings": {"opacity": 0.5}}),
        ),
        (
            material_commands::SET,
            json!({"id": red["id"], "settings": {"color": [1, 0, 0]}}),
        ),
        (
            material_commands::RENAME,
            json!({"id": red["id"], "name": "Blue"}),
        ),
        (material_commands::DUPLICATE, json!({"id": red["id"]})),
        (material_commands::DELETE, json!({"id": red["id"]})),
        (
            material_commands::ASSIGN,
            json!({"material": red["id"], "id": a["id"], "faces": [face]}),
        ),
        (
            scene_commands::CREATE_CAMERA,
            json!({"target": [1, 1, 1], "settings": {"kind": "parallel"}}),
        ),
        (
            scene_commands::SET_CAMERA,
            json!({"id": camera["id"], "settings": {"fov": "20 deg"}, "target": [1, 0, 0]}),
        ),
        (
            scene_commands::SET_SCENE,
            json!({"settings": {"end": 50, "width": 640}}),
        ),
        (scene_commands::CREATE_EMPTY, json!({"position": [1, 0, 0]})),
        (
            scene_commands::GROUP,
            json!({"objects": [a["id"], c["id"]]}),
        ),
        (
            animation::SET_KEY,
            json!({"objects": [a["id"], d["id"]], "frame": 10}),
        ),
        (
            animation::KEY_VALUE,
            json!({"id": d["id"], "channel": "rotation_z", "frame": 20, "value": "720 deg"}),
        ),
        (
            animation::MOVE_KEYS,
            json!({"objects": [d["id"]], "frames": [20], "by": 5, "copy": true}),
        ),
        (
            animation::DELETE_KEYS,
            json!({"objects": [d["id"]], "channels": ["scale"]}),
        ),
        (animation::CLEAR, json!({"objects": [d["id"]]})),
        (
            animation::SET_INTERPOLATION,
            json!({"objects": [d["id"]], "interpolation": "linear", "extrapolation": "repeat"}),
        ),
        (
            animation::ORBIT,
            json!({"id": camera["id"], "start": 1, "end": 5}),
        ),
        (
            animation::FOLLOW_PATH,
            json!({"id": d["id"], "path": [[0, 0, 0], [1, 0, 0]], "start": 1, "end": 5}),
        ),
        (IMPORT_MESH, json!({"path": file})),
        (CREATE, json!({"shape": "cylinder"})),
        (SET, json!({"id": a["id"], "settings": {"width": "3 m"}})),
        (INSTANCE, json!({"id": a["id"], "offset": [2, 0, 0]})),
        (
            TRANSFORM,
            json!({"id": a["id"], "translation": [1, 2, 3], "rotation": ["30 deg", 0, 1], "scale": [1, 2, -1]}),
        ),
        (PARENT, json!({"id": b["id"]})),
        (
            SET_FIELD,
            json!({"objects": [a["mesh"]], "field": "width", "value": "3 m"}),
        ),
        (
            EXTRUDE,
            json!({"id": a["id"], "faces": [face], "distance": 1}),
        ),
        (
            INSET,
            json!({"id": a["id"], "faces": [face], "distance": "10 cm"}),
        ),
        (
            MOVE,
            json!({"id": a["id"], "faces": [face], "translation": [0, 0, 1], "soft": true, "soft_radius": "2 m"}),
        ),
        (SUBDIVIDE, json!({"id": a["id"], "faces": [face]})),
        (LOOP, json!({"id": a["id"], "edges": [edge], "factor": 0.3})),
        (MERGE, json!({"id": a["id"], "vertices": edge})),
        (DELETE_COMPONENTS, json!({"id": a["id"], "edges": [edge]})),
        (
            MOVE_OBJECTS,
            json!({"objects": [a["id"], b["id"]], "translation": [1, 0, 0]}),
        ),
        (
            ROTATE_OBJECTS,
            json!({"objects": [a["id"], b["id"]], "angle": "30 deg"}),
        ),
        (
            SCALE_OBJECTS,
            json!({"objects": [a["id"]], "factors": [1, 2, 1]}),
        ),
        (
            ROTATE,
            json!({"id": a["id"], "faces": [face], "angle": "30 deg"}),
        ),
        (
            SCALE,
            json!({"id": a["id"], "faces": [face], "factors": [2, 2, 2]}),
        ),
        (
            SCULPT,
            json!({"id": b["id"], "radius": "40 cm", "samples": [{"at": [0, 0, 0.5]}]}),
        ),
        (DUPLICATE, json!({"objects": [a["id"], b["id"]]})),
        (DELETE, json!({"objects": [a["id"]]})),
        (ADD, json!({"id": a["id"], "kind": "array"})),
        (
            SET_MODIFIER,
            json!({"id": c["id"], "index": 0, "settings": {"angle": 1}}),
        ),
        (REMOVE, json!({"id": c["id"], "index": 0})),
        (REORDER, json!({"id": c["id"], "index": 0, "to": 1})),
        (ENABLE, json!({"id": c["id"], "index": 0, "enabled": false})),
        (APPLY, json!({"id": c["id"], "index": 0})),
        (COPY, json!({"id": c["id"], "objects": [a["id"], b["id"]]})),
        (BOOLEAN, json!({"id": c["id"], "objects": [a["id"]]})),
        (JOIN, json!({"id": c["id"], "objects": [a["id"]]})),
        (SEPARATE, json!({"id": a["id"], "faces": [face]})),
        (
            "meshbuilder.mesh.bevel",
            json!({"id": a["id"], "edges": [edge], "width": "10 cm", "segments": 3}),
        ),
        (
            "meshbuilder.mesh.bevel_vertices",
            json!({"id": a["id"], "vertices": edge}),
        ),
        (
            "meshbuilder.mesh.bridge",
            json!({"id": b["id"], "faces": apart, "segments": 2}),
        ),
        ("meshbuilder.mesh.fill", json!({"id": open["id"]})),
        ("meshbuilder.mesh.slice", json!({"id": a["id"]})),
        (
            "meshbuilder.mesh.knife",
            json!({"id": a["id"], "points": [[-0.5, 0, 0.5], [0.5, 0, 0.5]]}),
        ),
    ];
    let cases: Vec<_> = cases.into_iter().chain(mesh_cases(&mut env)).collect();
    let undoable: Vec<String> = env
        .commands
        .iter()
        .filter(|spec| spec.undo() == UndoBehavior::Undoable)
        .map(|spec| spec.id().to_owned())
        .collect();
    for command in &undoable {
        assert!(
            cases.iter().any(|(c, _)| c == command),
            "{command} has no case"
        );
    }
    for (command, params) in cases {
        let before = env.snapshot();
        env.run(command, params);
        let after = env.snapshot();
        assert!(!compare(&before, &after).is_empty(), "{command}");
        assert!(env.document.undo().wait().unwrap().value);
        assert!(compare(&before, &env.snapshot()).is_empty(), "{command}");
        assert!(env.document.redo().wait().unwrap().value);
        assert!(compare(&after, &env.snapshot()).is_empty(), "{command}");
        assert!(env.document.undo().wait().unwrap().value);
    }
}

#[test]
fn an_edit_keeps_the_identifiers_of_the_primitive_and_shows_on_every_instance() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box", "height": "2 m"}));
    let b = env.run(INSTANCE, json!({"id": a["id"], "offset": [5, 0, 0]}));
    assert_eq!((count(&env, OBJECT), count(&env, MESH)), (2, 1));
    let before = env.run(FACES, json!({"id": a["id"]}));
    let face = top(&mut env, &a["id"]);
    env.run(
        INSET,
        json!({"id": a["id"], "faces": [face], "distance": 0.2}),
    );
    env.run(
        EXTRUDE,
        json!({"id": b["id"], "faces": [face], "distance": 1}),
    );
    let after = env.run(FACES, json!({"id": a["id"]}));
    assert_eq!(after, env.run(FACES, json!({"id": b["id"]})));
    assert_eq!(
        (after["total"].as_u64(), after["border_edges"].as_u64()),
        (Some(14), Some(0))
    );
    for face in before["faces"].as_array().unwrap() {
        let same = after["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == face["id"]);
        assert_eq!(
            same.unwrap() == face,
            face["normal"][2].as_f64().unwrap() < 0.999
        );
    }
    assert_eq!(top(&mut env, &a["id"]), face);
    // The parameters are gone with the first edit.
    let width = json!({"objects": [a["mesh"]], "field": "width", "value": "2"});
    assert_eq!(env.code(SET_FIELD, width), "mb.model.shape_fields");
    // The mesh goes with its last user.
    env.run(DELETE, json!({"objects": [a["id"]]}));
    assert_eq!((count(&env, OBJECT), count(&env, MESH)), (1, 1));
    env.run(DELETE, json!({"objects": [b["id"]]}));
    assert!(env.snapshot().is_empty());
}

#[test]
fn moved_faces_and_vertices_take_their_neighbors_along_and_nothing_else() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box", "height": 2}));
    let object = id(&a["id"]);
    let read = |env: &Env| {
        let mesh = scene::mesh_of(&env.snapshot(), object, &Limits::DEFAULT);
        mesh.unwrap().unwrap()
    };
    let before = read(&env);
    let face = top(&mut env, &a["id"]);
    env.run(
        MOVE,
        json!({"id": a["id"], "faces": [face], "translation": [0.5, 0, 1]}),
    );
    let lifted = read(&env);
    let (corner, _) = lifted.vertices()[0];
    env.run(
        MOVE,
        json!({"id": a["id"], "vertices": [corner.to_string()], "translation": [0, -1, 0]}),
    );
    let after = read(&env);
    assert_eq!(before.faces(), after.faces());
    let high = before
        .vertices()
        .iter()
        .map(|(_, p)| p.z)
        .fold(f64::MIN, f64::max);
    for (index, (id, p)) in before.vertices().iter().enumerate() {
        let up = if p.z == high { 1.0 } else { 0.0 };
        let mut expected = Point3::new(p.x + 0.5 * up, p.y, p.z + up);
        assert_eq!(lifted.vertices()[index], (*id, expected));
        if *id == corner {
            expected.y -= 1.0;
        }
        assert_eq!(after.vertices()[index], (*id, expected));
    }
    let unknown = json!({"id": a["id"], "vertices": [face], "translation": [1, 0, 0]});
    assert_eq!(env.code(MOVE, unknown), "mb.model.vertex_not_found");
}

#[test]
fn objects_move_in_the_scene_and_copies_stand_on_their_own() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}));
    let b = env.run(CREATE, json!({"shape": "box", "position": [3, 0, 0]}));
    let turn = json!({"id": a["id"], "rotation": [0, 0, "90 deg"], "scale": [2, 2, 2]});
    env.run(TRANSFORM, turn);
    env.run(PARENT, json!({"id": b["id"], "parent": a["id"]}));
    let place = |env: &Env, object: &Value| {
        let matrix = scene::world_matrix(&env.snapshot(), id(object)).unwrap();
        matrix.point(&Point3::origin())
    };
    // The child has a turned and scaled parent; with its parent it moves once, not twice.
    env.run(
        MOVE_OBJECTS,
        json!({"objects": [b["id"]], "translation": [1, 0, 0]}),
    );
    assert!((place(&env, &b["id"]) - Point3::new(4.0, 0.0, 0.0)).norm() < 1e-9);
    env.run(
        MOVE_OBJECTS,
        json!({"objects": [a["id"], b["id"]], "translation": [0, 1, 0]}),
    );
    assert!((place(&env, &a["id"]) - Point3::new(0.0, 1.0, 0.0)).norm() < 1e-9);
    assert!((place(&env, &b["id"]) - Point3::new(4.0, 1.0, 0.0)).norm() < 1e-9);

    let copies = env.run(DUPLICATE, json!({"objects": [b["id"], a["id"]]}));
    let copies = copies["objects"].as_array().unwrap();
    assert_eq!(copies.len(), 1, "the child comes with its parent");
    let snapshot = env.snapshot();
    let below = scene::with_descendants(&snapshot, [id(&copies[0])]).unwrap();
    assert_eq!(below.len(), 2);
    let mesh = |object| SceneObject::of(&snapshot, object).unwrap().mesh;
    assert_ne!(mesh(below[0]), mesh(id(&a["id"])));
    assert_eq!(scene::objects(&snapshot).unwrap().len(), 4);
    let nothing = json!({"id": a["id"]});
    assert_eq!(
        env.code(DELETE_COMPONENTS, nothing.clone()),
        "mb.cmd.nothing_named"
    );
    assert_eq!(env.code(LOOP, nothing), "mb.cmd.no_edges");
}

#[test]
fn objects_turn_and_scale_about_their_middle_a_point_or_their_own_origin() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}));
    let b = env.run(CREATE, json!({"shape": "box", "position": [2, 0, 0]}));
    let both = json!([a["id"], b["id"]]);
    let near = |env: &Env, object: &Value, point: [f64; 3], place: [f64; 3]| {
        let matrix = scene::world_matrix(&env.snapshot(), id(object)).unwrap();
        let found = matrix.point(&Point3::from(point));
        assert!((found - Point3::from(place)).norm() < 1e-9, "{found:?}");
    };
    env.run(ROTATE_OBJECTS, json!({"objects": both, "angle": "90 deg"}));
    near(&env, &a["id"], [0.0; 3], [1.0, -1.0, 0.0]);
    near(&env, &b["id"], [1.0, 0.0, 0.0], [1.0, 2.0, 0.0]);
    // Along their own axes: X of the turned box is Y of the scene.
    env.run(
        SCALE_OBJECTS,
        json!({"objects": both, "factors": [3, 1, 1], "individual": true}),
    );
    near(&env, &b["id"], [1.0, 0.0, 0.0], [1.0, 4.0, 0.0]);
    env.run(
        SCALE_OBJECTS,
        json!({"objects": [b["id"]], "factors": [2, 2, 2], "pivot": [0, 0, 0]}),
    );
    near(&env, &b["id"], [0.0; 3], [2.0, 2.0, 0.0]);
}

#[test]
fn parenting_keeps_the_place_in_the_scene_and_refuses_cycles() {
    let mut env = Env::new();
    let ids: Vec<Value> = (0..3)
        .map(|n| {
            let made = env.run(CREATE, json!({"shape": "box", "position": [n, 0, 0]}));
            made["id"].clone()
        })
        .collect();
    let turned = json!({"id": ids[0], "rotation": [0, 0, "90 deg"], "scale": [2, 2, 2]});
    env.run(TRANSFORM, turned);
    let world = |env: &Env, n: usize| {
        let matrix = scene::world_matrix(&env.snapshot(), id(&ids[n])).unwrap();
        matrix.point(&Point3::new(1.0, 2.0, 3.0))
    };
    let before = world(&env, 1);
    env.run(PARENT, json!({"id": ids[1], "parent": ids[0]}));
    assert!((world(&env, 1) - before).norm() < 1e-9);
    env.run(
        PARENT,
        json!({"id": ids[2], "parent": ids[1], "keep_world": false}),
    );
    assert!((world(&env, 2) - Point3::new(1.0, 2.0, 3.0)).norm() > 1.0);
    for child in [&ids[0], &ids[1]] {
        let cycle = json!({"id": child, "parent": ids[2]});
        assert_eq!(env.code(PARENT, cycle), "mb.model.hierarchy_cycle");
    }
    let itself = json!({"id": ids[0], "parent": ids[0]});
    assert_eq!(env.code(PARENT, itself), "mb.model.hierarchy_cycle");
    // Deleting the top takes everything below along, meshes included.
    env.run(DELETE, json!({"objects": [ids[0]]}));
    assert!(env.snapshot().is_empty());
}

#[test]
fn the_hierarchy_has_a_greatest_depth() {
    let mut env = Env::new();
    let mut parent = Value::Null;
    let mut last = Ok(Value::Null);
    for _ in 0..=scene::MAX_DEPTH + 1 {
        let object = env.run(CREATE, json!({"shape": "plane"}))["id"].clone();
        last = env.invoke(PARENT, json!({"id": object, "parent": parent}));
        parent = object;
    }
    assert_eq!(last.unwrap_err().code(), "mb.model.hierarchy_too_deep");
}

#[test]
fn siblings_have_different_names() {
    let mut env = Env::new();
    let made: Vec<Value> = (0..3)
        .map(|_| env.run(CREATE, json!({"shape": "box"})))
        .collect();
    let name = |env: &Env, n: usize| {
        let object = SceneObject::of(&env.snapshot(), id(&made[n]["id"])).unwrap();
        object.name
    };
    assert_eq!([0, 1, 2].map(|n| name(&env, n)), ["Box", "Box 2", "Box 3"]);
    let set =
        |n: usize, to: &str| json!({"objects": [made[n]["id"]], "field": "name", "value": to});
    env.run(SET_FIELD, set(1, "Box"));
    assert_eq!(name(&env, 1), "Box 2");
    // Below another parent the name is free, and taken again on the way back.
    env.run(
        PARENT,
        json!({"id": made[1]["id"], "parent": made[0]["id"]}),
    );
    env.run(SET_FIELD, set(1, "Box"));
    assert_eq!(name(&env, 1), "Box");
    env.run(PARENT, json!({"id": made[1]["id"]}));
    assert_eq!(name(&env, 1), "Box 2");
}

#[test]
fn values_that_do_not_fit_are_refused() {
    let mut env = Env::new();
    let made = env.run(CREATE, json!({"shape": "box"}));
    let (object, mesh) = (&made["id"], &made["mesh"]);
    let set = |target: &Value, field: &str, value: Value| json!({"objects": [target], "field": field, "value": value});
    for (command, params, code) in [
        (
            CREATE,
            json!({"shape": "box", "radius": 1}),
            "mb.model.shape_fields",
        ),
        (
            CREATE,
            json!({"shape": "box", "width": 0}),
            "doc.value.out_of_range",
        ),
        (
            CREATE,
            json!({"shape": "sphere", "segments": 2}),
            "doc.value.out_of_range",
        ),
        (
            TRANSFORM,
            json!({"id": object, "scale": [1, 0, 1]}),
            "mb.model.scale_zero",
        ),
        (TRANSFORM, json!({"id": mesh}), "mb.model.wrong_type"),
        (
            SET_FIELD,
            set(object, "mesh", json!("x")),
            "mb.cmd.field_not_editable",
        ),
        (
            SET_FIELD,
            set(mesh, "geometry", json!("00")),
            "mb.cmd.field_not_editable",
        ),
        (
            SET_FIELD,
            set(mesh, "shape", json!(2)),
            "mb.cmd.field_not_editable",
        ),
        (
            SET_FIELD,
            set(object, "translation", json!([1, 2])),
            "mb.cmd.field_value",
        ),
        (
            SET_FIELD,
            set(object, "modifiers", json!("[]")),
            "mb.cmd.field_not_editable",
        ),
        (
            SET_FIELD,
            set(mesh, "radius", json!(1)),
            "mb.model.shape_fields",
        ),
        (DELETE, json!({"objects": [mesh]}), "mb.model.wrong_type"),
        (DELETE, json!({}), "mb.cmd.no_objects"),
        (
            INSET,
            json!({"id": object, "distance": "1 kg"}),
            "cmd.params.invalid",
        ),
        (
            INSET,
            json!({"id": object, "distance": 1, "clamp": false}),
            "mb.model.inset_too_large",
        ),
        (
            EXPORT_MESH,
            json!({"path": env.dir.join("a.xyz")}),
            "mb.io.format_unknown",
        ),
    ] {
        let before = env.snapshot();
        let found = env.code(command, params.clone());
        assert_eq!(found, code, "{command} {params}");
        assert!(compare(&before, &env.snapshot()).is_empty());
    }
}

#[test]
fn exported_files_hold_the_placed_triangles() {
    let mut env = Env::new();
    let obj = env.dir.join("scene.obj");
    let stl = env.dir.join("scene.stl");
    let empty = env.code(EXPORT_MESH, json!({"path": obj}));
    assert_eq!(empty, "mb.io.nothing_to_export");
    let a = env.run(CREATE, json!({"shape": "box", "position": [10, 0, 0]}));
    let b = env.run(INSTANCE, json!({"id": a["id"], "offset": [5, 0, 0]}));
    // Mirrored: the triangles still have to face out.
    env.run(TRANSFORM, json!({"id": b["id"], "scale": [-1, 1, 1]}));
    for path in [&obj, &stl] {
        std::fs::write(path, "an older file").unwrap();
        let out = env.run(EXPORT_MESH, json!({"path": path}));
        assert_eq!(
            (out["objects"].as_u64(), out["triangles"].as_u64()),
            (Some(2), Some(24))
        );
        assert_eq!(
            out["bytes"].as_u64(),
            Some(std::fs::metadata(path).unwrap().len())
        );
        // Two boxes of six quadrilaterals each, which only STL splits.
        let split = if path == &obj { 0 } else { 12 };
        assert_eq!(
            out["report"]["summary"]["approximated"].as_u64(),
            Some(split)
        );
    }
    let bytes = std::fs::read(&obj).unwrap();
    let read =
        arc_io_mesh::obj::read(&bytes, None, &mut arc_io_mesh::ReadOptions::default()).unwrap();
    assert_eq!(read.scene.meshes.len(), 2);
    for (name, center) in [("Box", 10.0), ("Box 2", 15.0)] {
        let part = read.scene.meshes.iter().find(|m| m.name == name).unwrap();
        let bounds = arc_mesh::measure::bounds(&part.mesh);
        assert!((bounds.min().x + bounds.max().x - 2.0 * center).abs() < 1e-9);
        let volume = arc_mesh::measure::volume(&part.mesh, &Limits::STRICT).unwrap();
        assert!((volume - 1.0).abs() < 1e-9, "{name}: {volume}");
    }
    // Nothing is left beside the files.
    assert_eq!(std::fs::read_dir(&env.dir).unwrap().count(), 2);
}

/// The size of the mesh of `object`, its volume and its box.
fn measured(env: &Env, object: ObjectId) -> ((usize, usize, usize), f64, [Point3; 2]) {
    let mesh = scene::mesh_of(&env.snapshot(), object, &Limits::DEFAULT);
    let mesh = mesh.unwrap().unwrap();
    let matrix = scene::world_matrix(&env.snapshot(), object).unwrap();
    let triangles = mesh.to_triangles(&matrix, &Limits::DEFAULT).unwrap();
    let bounds = arc_mesh::measure::bounds(&triangles);
    let volume = arc_mesh::measure::volume(&triangles, &Limits::STRICT).unwrap();
    let edges = mesh.edges();
    assert_eq!((edges.border, edges.non_manifold), (0, 0));
    let size = (mesh.vertices().len(), edges.all.len(), mesh.faces().len());
    (size, volume, [bounds.min(), bounds.max()])
}

#[test]
fn exported_files_come_back_with_the_faces_they_had() {
    let mut env = Env::new();
    let a = env.run(
        CREATE,
        json!({"shape": "box", "position": [10, 0, 0], "height": 3}),
    );
    let face = top(&mut env, &a["id"]);
    env.run(
        INSET,
        json!({"id": a["id"], "faces": [face], "distance": 0.2}),
    );
    env.run(
        EXTRUDE,
        json!({"id": a["id"], "faces": [face], "distance": -0.5}),
    );
    let original = measured(&env, id(&a["id"]));
    for (name, unit) in [("a.obj", 1.0_f64), ("a.stl", 1.0), ("a.obj", 0.001)] {
        let path = env.dir.join(name);
        env.run(EXPORT_MESH, json!({"path": path, "objects": [a["id"]]}));
        let read = env.run(IMPORT_MESH, json!({"path": path, "unit": unit}));
        let objects = read["objects"].as_array().unwrap();
        assert_eq!(objects.len(), 1, "{name}");
        let (size, volume, [low, _]) = measured(&env, id(&objects[0]));
        assert_eq!(size, original.0, "{name}");
        // STL holds seven digits.
        let expected = original.1 * unit.powi(3);
        assert!(
            (volume - expected).abs() < 1e-5 * expected,
            "{name}: {volume}"
        );
        assert!(
            (low - original.2[0] * unit).norm() < 1e-5 * unit,
            "{name}: {low}"
        );
        let kept = env.run(IMPORT_MESH, json!({"path": path, "join_triangles": false}));
        assert_eq!(kept["faces"].as_u64(), Some(2 * original.0.2 as u64));
    }
    let empty = env.dir.join("empty.obj");
    std::fs::write(&empty, "v 0 0 0").unwrap();
    assert_eq!(
        env.code(IMPORT_MESH, json!({"path": empty})),
        "mb.io.nothing_to_import"
    );
    let other = env.dir.join("a.step");
    assert_eq!(
        env.code(IMPORT_MESH, json!({"path": other})),
        "mb.io.import_format_unknown"
    );
    let zero = json!({"path": empty, "unit": 0});
    assert_eq!(env.code(IMPORT_MESH, zero), "mb.io.unit_invalid");
    let outside = json!({"path": "/etc/passwd", "format": "obj"});
    assert!(env.invoke(IMPORT_MESH, outside).is_err());
}

#[test]
fn a_gltf_scene_is_placed_by_its_nodes_and_stands_upright() {
    use arc_io_mesh::{Encoding, MeshGroup, MeshPart, MeshScene, Node, Transform, WriteOptions};
    let mut env = Env::new();
    let a = env.run(
        CREATE,
        json!({"shape": "box", "width": 1, "depth": 2, "height": 3}),
    );
    let object = id(&a["id"]);
    let mesh = scene::mesh_of(&env.snapshot(), object, &Limits::DEFAULT);
    let identity = scene::world_matrix(&env.snapshot(), object).unwrap();
    let mesh = mesh
        .unwrap()
        .unwrap()
        .to_triangles(&identity, &Limits::DEFAULT);
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let node = |name: &str, transform, mesh, children| Node {
        name: name.into(),
        transform,
        mesh,
        children,
        ..Node::default()
    };
    // The parent turns by 90 degrees about Y and moves; the child mirrors X and moves.
    let parent = Transform::Trs {
        translation: [0.0, 10.0, 0.0],
        rotation: [0.0, half, 0.0, half],
        scale: [1.0; 3],
    };
    let mut child = [0.0; 16];
    (child[0], child[5], child[10], child[15]) = (-1.0, 1.0, 1.0, 1.0);
    child[12] = 5.0;
    let file = MeshScene {
        meshes: vec![MeshPart {
            name: String::new(),
            mesh: mesh.unwrap(),
            material: None,
            preserved: arc_io_mesh::Preserved::default(),
        }],
        mesh_groups: vec![MeshGroup {
            primitives: vec![0],
            ..MeshGroup::default()
        }],
        nodes: vec![
            node("Frame", parent, None, vec![1]),
            node("Part", Transform::Matrix(child), Some(0), vec![]),
        ],
        roots: vec![0],
        ..MeshScene::default()
    };
    let mut options = WriteOptions::with_encoding(Encoding::BinaryLittleEndian);
    let written = arc_io_mesh::gltf::write(&file, &mut options).unwrap();
    let path = env.dir.join("scene.glb");
    std::fs::write(&path, written.bytes).unwrap();
    let read = env.run(IMPORT_MESH, json!({"path": path}));
    let part = id(&read["objects"][0]);
    let name = SceneObject::of(&env.snapshot(), part).unwrap().name;
    assert_eq!(name, "Part");
    let (size, volume, [low, high]) = measured(&env, part);
    assert_eq!(size, (8, 12, 6));
    // Mirrored, and the faces still look out.
    assert!((volume - 6.0).abs() < 1e-5, "{volume}");
    // In the file: 5 along the X axis of the parent, which points to -Z, and 10 up along Y.
    // There Z points to the viewer, which is -Y here.
    let middle = Point3::from((low.coords + high.coords) / 2.0);
    assert!(
        (middle - Point3::new(0.0, 5.0, 10.0)).norm() < 1e-5,
        "{middle}"
    );
    let size = high - low;
    assert!(
        (size - arc_base::math::Vector3::new(3.0, 1.0, 2.0)).norm() < 1e-5,
        "{size}"
    );
}

#[test]
fn a_shape_takes_new_settings_until_it_is_edited() {
    let mut env = Env::new();
    let torus = env.run(
        CREATE,
        json!({"shape": "torus", "settings": {"major_radius": "2 m"}, "segments": 12}),
    );
    let faces = env.run(FACES, json!({"id": torus["id"]}));
    assert_eq!(faces["total"], 12 * 16);
    env.run(SET, json!({"id": torus["id"], "settings": {"sides": 4}}));
    let faces = env.run(FACES, json!({"id": torus["id"]}));
    // The segments and the radius stay.
    assert_eq!(faces["total"], 12 * 4);
    let (_, _, [low, high]) = measured(&env, id(&torus["id"]));
    assert!((high.x - low.x - 4.25).abs() < 1e-9, "{low} {high}");
    let ball = env.run(CREATE, json!({"shape": "sphere"}));
    env.run(SET, json!({"id": ball["id"], "settings": {"rings": 4}}));
    assert_eq!(env.run(FACES, json!({"id": ball["id"]}))["total"], 32 * 4);
    for (settings, code) in [
        (json!({"radius": 1}), "mb.model.shape_fields"),
        (json!({"sides": 2}), "mb.model.setting_range"),
        (json!({"sides": "many"}), "cmd.params.invalid"),
    ] {
        let params = json!({"id": torus["id"], "settings": settings});
        assert_eq!(env.code(SET, params), code);
    }
    let params = json!({"id": ball["id"], "settings": {"segments": 2}});
    assert_eq!(env.code(SET, params), "doc.value.out_of_range");
    let unknown = json!({"shape": "teapot"});
    assert_eq!(env.code(CREATE, unknown), "cmd.params.invalid");
    env.run(EXTRUDE, json!({"id": torus["id"], "distance": 0.1}));
    let params = json!({"id": torus["id"], "settings": {"sides": 8}});
    assert_eq!(env.code(SET, params), "mb.cmd.shape_edited");
}

/// Per face: its corner positions with their texture coordinates, and the name and look of its
/// material. Sorted, so that the order of faces and corners does not matter.
fn looks(env: &Env, object: ObjectId) -> Vec<String> {
    let snapshot = env.snapshot();
    let mesh = scene::mesh_of(&snapshot, object, &Limits::DEFAULT);
    let mesh = mesh.unwrap().unwrap();
    let materials = material::materials(&snapshot).unwrap();
    let shared = SceneObject::of(&snapshot, object).unwrap().material;
    let matrix = scene::world_matrix(&snapshot, object).unwrap();
    let mut out: Vec<String> = mesh
        .faces()
        .iter()
        .map(|(id, corners)| {
            let face = mesh.attributes().face(*id);
            let mut at: Vec<String> = corners
                .iter()
                .map(|v| {
                    let (vertex, p) = mesh.vertices()[*v as usize];
                    let p = matrix.point(&p);
                    let uv = face.uv.iter().find(|(id, _)| *id == vertex);
                    let uv = uv.map(|(_, uv)| uv.map(|c| format!("{c:.4}")));
                    format!("{:.4} {:.4} {:.4} {uv:?}", p.x + 0.0, p.y + 0.0, p.z + 0.0)
                })
                .collect();
            at.sort();
            let m = &materials[&face.material.or(shared).unwrap()];
            let s = &m.surface;
            let [r, g, b] = s.color;
            format!(
                "{at:?} {} {r:.3} {g:.3} {b:.3} {:.3} {:.3} {:.3} {:.3}",
                m.name, s.opacity, s.metallic, s.roughness, s.emission
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn materials_and_texture_coordinates_survive_obj_and_glb() {
    let mut env = Env::new();
    // Two four-sided faces of two materials, one of them metal that glows.
    let obj = "mtllib looks.mtl\no Panel\n\
        v 0 0 0\nv 1 0 0\nv 2 0 0\nv 0 1 0\nv 1 1 0\nv 2 1 0\n\
        vt 0 0\nvt 0.5 0\nvt 1 0\nvt 0 0.25\nvt 0.5 0.25\nvt 1 0.25\n\
        usemtl red paint\nf 1/1 2/2 5/5 4/4\nusemtl lamp\nf 2/2 3/3 6/6 5/5\n";
    let mtl = "newmtl red paint\nKd 0.8 0.1 0.1\nPr 0.3\nPm 0\n\
        newmtl lamp\nKd 1 0.5 0.2\nd 0.5\nPm 1\nPr 0.7\nKe 3 1.5 0.6\n";
    let path = env.dir.join("panel.obj");
    std::fs::write(&path, obj).unwrap();
    std::fs::write(env.dir.join("looks.mtl"), mtl).unwrap();
    let read = env.run(IMPORT_MESH, json!({"path": path}));
    assert_eq!(
        (
            read["objects"].as_array().unwrap().len(),
            read["faces"].as_u64()
        ),
        (1, Some(2))
    );
    let panel = id(&read["objects"][0]);
    let original = looks(&env, panel);
    assert_eq!(count(&env, MATERIAL), 2);
    assert!(
        original[1].contains("lamp 1.000 0.500 0.200 0.500 1.000 0.700 3.000"),
        "{original:?}"
    );

    for name in ["out file.obj", "out.glb"] {
        let path = env.dir.join(name);
        env.run(
            EXPORT_MESH,
            json!({"path": path, "objects": [read["objects"][0]]}),
        );
        let back = env.run(IMPORT_MESH, json!({"path": path}));
        assert_eq!(back["faces"].as_u64(), Some(2), "{name}");
        assert_eq!(looks(&env, id(&back["objects"][0])), original, "{name}");
        // The materials of the document are used again.
        assert_eq!(count(&env, MATERIAL), 2, "{name}");
    }
    assert!(env.dir.join("out_file.mtl").exists());
}

#[test]
fn glb_keeps_the_hierarchy_and_ply_holds_the_triangles() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box", "position": [1, 2, 3]}));
    let b = env.run(CREATE, json!({"shape": "torus", "position": [4, 0, 0]}));
    env.run(PARENT, json!({"id": b["id"], "parent": a["id"]}));
    env.run(
        TRANSFORM,
        json!({"id": a["id"], "rotation": ["30 deg", 0, "90 deg"], "scale": [1, -1, 1]}),
    );
    let expected: Vec<_> = [&a, &b].map(|o| measured(&env, id(&o["id"]))).into();
    let glb = env.dir.join("tree.glb");
    let out = env.run(EXPORT_MESH, json!({"path": glb}));
    // Both shapes lose their settings and nothing else of them is left out.
    assert_eq!(out["report"]["summary"]["dropped"], 2);
    let bytes = std::fs::read(&glb).unwrap();
    let mut options = arc_io_mesh::ReadOptions::default();
    let file = arc_io_mesh::gltf::read(&bytes, |_| None, &mut options).unwrap();
    assert_eq!(file.scene.roots.len(), 1);
    assert_eq!(file.scene.nodes[file.scene.roots[0]].children.len(), 1);
    let back = env.run(IMPORT_MESH, json!({"path": glb}));
    let objects = back["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 2);
    for (object, expected) in objects.iter().zip(&expected) {
        let (_, volume, [low, high]) = measured(&env, id(object));
        assert!((volume - expected.1).abs() < 1e-5, "{volume}");
        assert!((low - expected.2[0]).norm() < 1e-5, "{low}");
        assert!((high - expected.2[1]).norm() < 1e-5, "{high}");
    }

    let ply = env.dir.join("tree.ply");
    let out = env.run(EXPORT_MESH, json!({"path": ply, "objects": [a["id"]]}));
    assert_eq!(out["triangles"], 12);
    let back = env.run(IMPORT_MESH, json!({"path": ply}));
    assert_eq!(
        (back["vertices"].as_u64(), back["faces"].as_u64()),
        (Some(8), Some(6))
    );
}

#[test]
fn a_gltf_file_reads_its_buffer_from_its_own_folder_only() {
    use arc_io_mesh::{Encoding, WriteOptions};
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}));
    let glb = env.dir.join("box.glb");
    env.run(EXPORT_MESH, json!({"path": glb, "objects": [a["id"]]}));
    let bytes = std::fs::read(&glb).unwrap();
    let mut options = arc_io_mesh::ReadOptions::default();
    let scene = arc_io_mesh::gltf::read(&bytes, |_| None, &mut options)
        .unwrap()
        .scene;
    std::fs::create_dir(env.dir.join("parts")).unwrap();
    for (uri, file, found) in [
        ("box%20data.bin", "box data.bin", true),
        ("../box.bin", "box.bin", false),
    ] {
        let mut options = WriteOptions::with_encoding(Encoding::Ascii);
        options.buffer_name = Some(uri.to_owned());
        let written = arc_io_mesh::gltf::write(&scene, &mut options).unwrap();
        // The second file stands in a folder of its own and points out of it.
        let folder = if found {
            env.dir.clone()
        } else {
            env.dir.join("parts")
        };
        let path = folder.join("box.gltf");
        std::fs::write(&path, written.bytes).unwrap();
        std::fs::write(env.dir.join(file), written.buffer.unwrap()).unwrap();
        let result = env.invoke(IMPORT_MESH, json!({"path": path}));
        match result {
            Ok(read) => assert!(found && read["faces"] == 6, "{read}"),
            Err(error) => assert_eq!(
                (found, error.code()),
                (false, "io.mesh.resource_unavailable")
            ),
        }
    }
}

/// The mesh operations that need no more than a box, and two that need a damaged one.
fn mesh_cases(env: &mut Env) -> Vec<(&'static str, Value)> {
    let mut boxed = |x: i32| {
        let made = env.run(CREATE, json!({"shape": "box", "position": [x, 0, 0]}));
        let mesh = scene::mesh_of(&env.snapshot(), id(&made["id"]), &Limits::DEFAULT);
        (made["id"].clone(), mesh.unwrap().unwrap())
    };
    let (a, mesh) = boxed(6);
    let (turned, other) = boxed(9);
    let (pressed, third) = boxed(12);
    let name = |v: &u32| mesh.vertices()[*v as usize].0.to_string();
    // The corners of one side face, and the face.
    let side: Vec<String> = mesh.faces()[2].1.iter().map(name).collect();
    let face = mesh.faces()[2].0.to_string();
    let edge = [side[0].clone(), side[1].clone()];
    let next = [side[1].clone(), side[2].clone()];
    let mut five = side.clone();
    five.push(name(&mesh.faces()[0].1[0]));
    five.push(name(&mesh.faces()[0].1[1]));
    env.run(
        "meshbuilder.mesh.flip",
        json!({"id": turned, "faces": [other.faces()[0].0.to_string()]}),
    );
    env.run("meshbuilder.mesh.triangulate", json!({"id": turned}));
    let flat = third.faces()[2].1.iter();
    let flat: Vec<String> = flat
        .map(|v| third.vertices()[*v as usize].0.to_string())
        .collect();
    env.run(
        "meshbuilder.mesh.flatten",
        json!({"id": pressed, "vertices": flat, "plane": "z"}),
    );
    let on = |command: &'static str, mut params: Value| {
        if params.get("id").is_none() {
            params["id"] = a.clone();
        }
        (command, params)
    };
    vec![
        on("meshbuilder.mesh.dissolve", json!({"edges": [edge]})),
        on("meshbuilder.mesh.collapse", json!({"edges": [edge]})),
        on(
            "meshbuilder.mesh.connect",
            json!({"vertices": [side[0], side[2]]}),
        ),
        on("meshbuilder.mesh.split_edges", json!({"edges": [edge]})),
        on("meshbuilder.mesh.poke", json!({"faces": [face]})),
        on("meshbuilder.mesh.triangulate", json!({})),
        on(
            "meshbuilder.mesh.quadrangulate",
            json!({"id": turned.clone()}),
        ),
        on(
            "meshbuilder.mesh.merge_near",
            json!({"vertices": edge, "distance": 100}),
        ),
        on("meshbuilder.mesh.separate", json!({"faces": [face]})),
        on("meshbuilder.mesh.rip", json!({"edges": [edge, next]})),
        on("meshbuilder.mesh.spin_edge", json!({"edges": [edge]})),
        on("meshbuilder.mesh.extrude_edges", json!({"edges": [edge]})),
        on("meshbuilder.mesh.relax", json!({})),
        on(
            "meshbuilder.mesh.flatten",
            json!({"vertices": side, "plane": "z"}),
        ),
        on("meshbuilder.mesh.to_sphere", json!({"vertices": five})),
        on("meshbuilder.mesh.shrink_fatten", json!({})),
        on("meshbuilder.mesh.slide", json!({"edges": [edge]})),
        on("meshbuilder.mesh.randomize", json!({"seed": 3})),
        on("meshbuilder.mesh.align", json!({"vertices": side})),
        on("meshbuilder.mesh.flip", json!({})),
        on(
            "meshbuilder.mesh.make_consistent",
            json!({"id": turned.clone()}),
        ),
        on("meshbuilder.mesh.shade", json!({})),
        on("meshbuilder.mesh.mark_edges", json!({"edges": [edge]})),
        on("meshbuilder.mesh.mirror", json!({})),
        on("meshbuilder.mesh.symmetrize", json!({})),
        on("meshbuilder.mesh.duplicate_faces", json!({"faces": [face]})),
        on("meshbuilder.mesh.solidify", json!({})),
        on("meshbuilder.mesh.clean", json!({"id": pressed.clone()})),
    ]
}

#[test]
fn selecting_names_components_and_changes_nothing() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}));
    let face = top(&mut env, &a["id"]);
    let before = env.snapshot();
    let edges = env.run(
        "meshbuilder.mesh.select",
        json!({"id": a["id"], "faces": [face], "kind": "boundary"}),
    );
    assert_eq!(edges["edges"].as_array().unwrap().len(), 4);
    let others = env.run(
        "meshbuilder.mesh.select",
        json!({"id": a["id"], "faces": [face], "kind": "similar_normal", "angle": "100 deg"}),
    );
    assert_eq!(others["faces"].as_array().unwrap().len(), 5);
    assert!(compare(&before, &env.snapshot()).is_empty());
}

#[test]
fn a_stroke_replays_its_samples_and_refuses_what_is_no_stroke() {
    let mut env = Env::new();
    let ball = env.run(
        CREATE,
        json!({"shape": "sphere", "segments": 32, "rings": 16}),
    );
    let mesh = |env: &Env| {
        let mesh = scene::mesh_of(&env.snapshot(), id(&ball["id"]), &Limits::DEFAULT);
        mesh.unwrap().unwrap()
    };
    let before = mesh(&env);
    let brush = Brush {
        radius: Length(0.2),
        symmetry_x: true,
        auto_smooth: 0.3,
        ..Brush::default()
    };
    // Numbers that a shorter text would round.
    let samples: Vec<Sample> = (0..20)
        .map(|i| Sample::new([0.1 / 3.0 * f64::from(i), 0.1, 0.5].into()))
        .collect();
    let mut stroke = Stroke::new(before.clone(), brush).unwrap();
    for sample in &samples {
        stroke.add(sample).unwrap();
    }
    let mut params = serde_json::to_value(brush).unwrap();
    params["id"] = ball["id"].clone();
    params["samples"] = serde_json::to_value(&samples).unwrap();
    let out = env.run(SCULPT, params.clone());
    assert!(out["moved"].as_u64().unwrap() > 20);
    assert_eq!(*mesh(&env), stroke.mesh().unwrap());
    assert!(env.document.undo().wait().unwrap().value);
    assert_eq!(mesh(&env), before);

    params["strength"] = json!(2);
    assert_eq!(env.code(SCULPT, params.clone()), "cmd.params.invalid");
    params["strength"] = json!(1);
    params["radius"] = json!(0);
    assert_eq!(env.code(SCULPT, params.clone()), "mb.model.brush_invalid");
    params["radius"] = json!(1);
    for samples in [json!([]), json!(vec![json!({"at": [0, 0, 0]}); 10_001])] {
        params["samples"] = samples;
        assert_eq!(env.code(SCULPT, params.clone()), "cmd.params.invalid");
    }
}
