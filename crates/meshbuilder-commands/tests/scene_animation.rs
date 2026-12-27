//! Materials, cameras, groups and animation through their commands, against exact values.

#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, ObjectId};
use arc_geom::view::Projection;
use common::{Env, id};
use meshbuilder_commands::animation::{
    CLEAR, DELETE_KEYS, FOLLOW_PATH, KEY_VALUE, MOVE_KEYS, ORBIT, SET_INTERPOLATION, SET_KEY,
};
use meshbuilder_commands::mesh::FACES;
use meshbuilder_commands::object::{
    CREATE, MOVE_OBJECTS, PARENT, ROTATE_OBJECTS, SET_FIELD, TRANSFORM,
};
use meshbuilder_commands::scene::{CREATE_CAMERA, CREATE_EMPTY, GROUP, SET_CAMERA, SET_SCENE};
use meshbuilder_commands::{error, material};
use meshbuilder_io::EXPORT_MESH;
use meshbuilder_model::animation::{key_frames, placement_at, world_matrix_at};
use meshbuilder_model::camera::{camera_of, scene_camera};
use meshbuilder_model::error::codes as model;
use meshbuilder_model::material::{SceneSettings, materials};
use meshbuilder_model::scene::{self, SceneObject};
use serde_json::{Value, json};

const HALF: f64 = std::f64::consts::FRAC_PI_2;

fn close(a: Point3, b: [f64; 3]) {
    assert!((a - Point3::from(b)).norm() < 1e-9, "{a} is not {b:?}");
}

/// Where the point `p` of an object is at `frame`.
fn at(env: &Env, object: &Value, frame: f64, p: [f64; 3]) -> Point3 {
    let matrix = world_matrix_at(&env.snapshot(), id(object), frame).unwrap();
    matrix.point(&Point3::from(p))
}

fn object(env: &Env, object: &Value) -> SceneObject {
    SceneObject::of(&env.snapshot(), id(object)).unwrap()
}

fn face_materials(env: &Env, object: &Value) -> Vec<ObjectId> {
    let mesh = scene::mesh_of(&env.snapshot(), id(object), &Limits::DEFAULT);
    let mesh = mesh.unwrap().unwrap();
    let faces = mesh.attributes().faces.values();
    faces.filter_map(|f| f.material).collect()
}

#[test]
fn materials_go_to_objects_and_faces_and_leave_with_the_material() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    let red = env.run(
        material::CREATE,
        json!({"name": "Red", "settings": {"color": [1, 0, 0]}}),
    )["id"]
        .clone();
    let blue = env.run(material::DUPLICATE, json!({"id": red}))["id"].clone();
    env.run(
        material::SET,
        json!({"id": blue, "settings": {"color": [0, 0, 1], "roughness": 0.2}}),
    );
    env.run(
        material::SET,
        json!({"id": blue, "settings": {"opacity": 0.5}}),
    );
    let all = materials(&env.snapshot()).unwrap();
    let surface = &all[&id(&blue)].surface;
    // What a change leaves out stays, and the original is another material.
    assert_eq!(
        (surface.color, surface.roughness, surface.opacity),
        ([0.0, 0.0, 1.0], 0.2, 0.5)
    );
    assert_eq!(all[&id(&red)].surface.color, [1.0, 0.0, 0.0]);
    assert_eq!(all[&id(&blue)].name, "Red 2");
    env.run(material::RENAME, json!({"id": blue, "name": "Red"}));
    assert_eq!(
        materials(&env.snapshot()).unwrap()[&id(&blue)].name,
        "Red 2"
    );

    let face = env.run(FACES, json!({"id": a}))["faces"][0]["id"].clone();
    env.run(material::ASSIGN, json!({"material": red, "objects": [a]}));
    env.run(
        material::ASSIGN,
        json!({"material": blue, "id": a, "faces": [face]}),
    );
    assert_eq!(object(&env, &a).material, Some(id(&red)));
    assert_eq!(face_materials(&env, &a), [id(&blue)]);

    env.run(material::DELETE, json!({"id": blue}));
    assert!(face_materials(&env, &a).is_empty());
    assert_eq!(object(&env, &a).material, Some(id(&red)));
    env.run(material::DELETE, json!({"id": red}));
    assert_eq!(object(&env, &a).material, None);

    // Refused: a value outside its range, a setting that is not there, something that is no
    // material, and a face of another mesh.
    for settings in [json!({"opacity": 2}), json!({"shine": 1})] {
        env.invoke(material::CREATE, json!({"settings": settings}))
            .unwrap_err();
    }
    assert_eq!(
        env.code(material::ASSIGN, json!({"material": a, "objects": [a]})),
        model::WRONG_TYPE.code
    );
    let b = env.run(CREATE, json!({"shape": "sphere"}))["id"].clone();
    let red = env.run(material::CREATE, json!({}))["id"].clone();
    env.invoke(
        material::ASSIGN,
        json!({"material": red, "id": b, "faces": ["123456789"]}),
    )
    .unwrap_err();
}

#[test]
fn a_camera_sees_from_where_it_stands_at_the_frame() {
    let mut env = Env::new();
    let camera = env.run(
        CREATE_CAMERA,
        json!({"position": [0, -10, 0], "target": [0, 0, 0],
               "settings": {"fov": "60 deg", "near": 0.5, "far": 100}}),
    )["id"]
        .clone();
    let second = env.run(
        CREATE_CAMERA,
        json!({"settings": {"kind": "parallel", "height": 4}}),
    )["id"]
        .clone();
    // The first camera of the scene takes its pictures.
    assert_eq!(scene_camera(&env.snapshot()).unwrap(), Some(id(&camera)));
    let view = camera_of(&env.snapshot(), id(&camera), 1.0).unwrap();
    close(view.eye(), [0.0, -10.0, 0.0]);
    assert!((view.forward() - Vector3::y()).norm() < 1e-12);
    assert!((view.up() - Vector3::z()).norm() < 1e-12);
    let Projection::Perspective { vertical_fov } = view.projection() else {
        panic!("not in perspective");
    };
    assert!((vertical_fov - 60_f64.to_radians()).abs() < 1e-12);

    // Below a platform that makes a quarter turn from frame 0 to 10, with an animated angle.
    let platform = env.run(CREATE_EMPTY, json!({}))["id"].clone();
    env.run(PARENT, json!({"id": camera, "parent": platform}));
    for (frame, value) in [(0, "0 deg"), (10, "90 deg")] {
        env.run(
            KEY_VALUE,
            json!({"id": platform, "channel": "rotation_z", "frame": frame, "value": value,
                   "interpolation": "linear"}),
        );
        env.run(
            KEY_VALUE,
            json!({"id": camera, "channel": "fov", "frame": frame,
                   "value": 1.0 + f64::from(frame) / 10.0, "interpolation": "linear"}),
        );
    }
    let view = camera_of(&env.snapshot(), id(&camera), 10.0).unwrap();
    close(view.eye(), [10.0, 0.0, 0.0]);
    assert!((view.forward() + Vector3::x()).norm() < 1e-9);
    let view = camera_of(&env.snapshot(), id(&camera), 5.0).unwrap();
    let d = 50_f64.sqrt();
    close(view.eye(), [d, -d, 0.0]);
    assert!(
        matches!(view.projection(), Projection::Perspective { vertical_fov } if (vertical_fov - 1.5).abs() < 1e-12)
    );

    env.run(SET_SCENE, json!({"settings": {"camera": second}}));
    assert_eq!(scene_camera(&env.snapshot()).unwrap(), Some(id(&second)));
    env.run(
        SET_CAMERA,
        json!({"id": second, "position": [0, 0, 5], "target": [0, 0, 0]}),
    );
    let view = camera_of(&env.snapshot(), id(&second), 1.0).unwrap();
    close(view.eye(), [0.0, 0.0, 5.0]);
    assert!((view.forward() + Vector3::z()).norm() < 1e-12);
    assert_eq!(view.projection(), Projection::Orthographic { height: 4.0 });

    // Refused: an object without a camera, a target where the camera stands, an angle and a range
    // that show nothing, and a text in place of the settings.
    assert_eq!(
        env.code(SET_SCENE, json!({"settings": {"camera": platform}})),
        model::NO_CAMERA.code
    );
    assert_eq!(
        env.code(SET_CAMERA, json!({"id": platform, "settings": {}})),
        model::NO_CAMERA.code
    );
    for bad in [
        json!({"id": second, "target": [0, 0, 5]}),
        json!({"id": second, "settings": {"fov": 0}}),
        json!({"id": second, "settings": {"near": 10, "far": 1}}),
    ] {
        assert_eq!(env.code(SET_CAMERA, bad), model::SETTING_RANGE.code);
    }
    env.invoke(
        SET_FIELD,
        json!({"objects": [second], "field": "camera", "value": "x"}),
    )
    .unwrap_err();
    assert_eq!(object(&env, &second).name, "Camera 2");
}

#[test]
fn scene_settings_change_one_by_one_and_stay_in_range() {
    let mut env = Env::new();
    env.run(SET_SCENE, json!({"settings": {"end": 48, "rate": 30}}));
    env.run(SET_SCENE, json!({"settings": {"transparent": true}}));
    let (_, settings) = SceneSettings::of(&env.snapshot()).unwrap();
    assert_eq!(
        (settings.end, settings.rate, settings.transparent),
        (48, 30, true)
    );
    for bad in [
        json!({"end": -5, "start": 0}),
        json!({"rate": 0}),
        json!({"width": 100_000}),
        json!({"background": [0, 0, 7]}),
    ] {
        env.invoke(SET_SCENE, json!({"settings": bad})).unwrap_err();
    }
    assert_eq!(SceneSettings::of(&env.snapshot()).unwrap().1, settings);
}

#[test]
fn grouping_moves_nothing() {
    let mut env = Env::new();
    let base = env.run(CREATE_EMPTY, json!({"position": [5, 0, 0]}))["id"].clone();
    env.run(TRANSFORM, json!({"id": base, "rotation": [0, 0, "90 deg"]}));
    let [a, b, c] = [[1, 0, 0], [3, 2, 0], [0, 0, 7]]
        .map(|p| env.run(CREATE, json!({"shape": "box", "position": p}))["id"].clone());
    for o in [&a, &b] {
        env.run(PARENT, json!({"id": o, "parent": base}));
    }
    // An animated member keeps its way.
    env.run(SET_KEY, json!({"objects": [a], "frame": 1}));
    env.run(
        KEY_VALUE,
        json!({"id": a, "channel": "translation_x", "frame": 9, "value": 4}),
    );
    let places = |env: &Env| -> Vec<Point3> {
        [(&a, 1.0), (&a, 5.0), (&a, 9.0), (&b, 1.0), (&c, 1.0)]
            .iter()
            .map(|(o, frame)| at(env, o, *frame, [0.5, 0.25, 1.0]))
            .collect()
    };
    let before = places(&env);
    let inner = env.run(GROUP, json!({"objects": [a, b], "name": "Pair"}))["id"].clone();
    let check = |env: &Env| {
        for (p, q) in before.iter().zip(places(env)) {
            assert!((p - q).norm() < 1e-9, "{p} {q}");
        }
    };
    check(&env);
    let above = scene::ancestors(&env.snapshot(), id(&a)).unwrap();
    assert_eq!(above, [id(&inner), id(&base)]);
    // Members of different parents: the group stands at the top.
    let outer = env.run(GROUP, json!({"objects": [inner, c]}))["id"].clone();
    check(&env);
    let above = scene::ancestors(&env.snapshot(), id(&inner)).unwrap();
    assert_eq!(above, [id(&outer)]);
}

#[test]
fn keys_take_the_shortest_turn_below_parents_that_turn() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    for (frame, angle) in [(1, "170 deg"), (11, "-170 deg")] {
        env.run(TRANSFORM, json!({"id": a, "rotation": [0, 0, angle]}));
        env.run(
            SET_KEY,
            json!({"objects": [a], "frame": frame, "channels": ["rotation"],
                   "interpolation": "linear"}),
        );
    }
    // Through 180 degrees, not back through 0.
    close(at(&env, &a, 6.0, [1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]);
    // A key with a typed value is what was typed.
    env.run(
        KEY_VALUE,
        json!({"id": a, "channel": "rotation_z", "frame": 11, "value": "-170 deg"}),
    );
    close(at(&env, &a, 6.0, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);

    // The child stands at (2, 0, 0) of a parent that turns a quarter and rises by 4.
    let b = env.run(CREATE, json!({"shape": "box", "position": [2, 0, 0]}))["id"].clone();
    let p = env.run(CREATE_EMPTY, json!({}))["id"].clone();
    env.run(PARENT, json!({"id": b, "parent": p}));
    env.run(
        SET_KEY,
        json!({"objects": [p], "frame": 0, "interpolation": "linear"}),
    );
    // The placement a window shows is keyed without a change of the document.
    env.run(
        SET_KEY,
        json!({"frame": 10, "placements": [
            {"id": p, "translation": [0, 0, 4], "rotation": [0, 0, HALF], "scale": [1, 1, 1]}
        ]}),
    );
    env.run(
        KEY_VALUE,
        json!({"id": b, "channel": "rotation_z", "frame": 10, "value": HALF}),
    );
    close(at(&env, &b, 10.0, [1.0, 0.0, 0.0]), [-1.0, 2.0, 4.0]);
    let s = 2_f64.sqrt();
    close(at(&env, &b, 5.0, [0.0; 3]), [s, s, 2.0]);
    assert_eq!(object(&env, &p).placement.translation, Point3::origin());
}

#[test]
fn keys_move_copy_change_their_way_and_go() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    for (frame, value) in [(0, 0), (10, 10)] {
        env.run(
            KEY_VALUE,
            json!({"id": a, "channel": "translation_x", "frame": frame, "value": value,
                   "interpolation": "linear"}),
        );
    }
    let x = |env: &Env, frame| placement_at(&object(env, &a), frame).unwrap().translation.x;
    let frames =
        |env: &Env| -> Vec<i32> { key_frames(&object(env, &a)).unwrap().into_iter().collect() };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} {b}");
    near(x(&env, 2.5), 2.5);
    env.run(
        MOVE_KEYS,
        json!({"objects": [a], "frames": [10], "by": 10, "copy": true}),
    );
    assert_eq!(frames(&env), [0, 10, 20]);
    env.run(
        MOVE_KEYS,
        json!({"objects": [a], "frames": [20], "by": -10}),
    );
    assert_eq!(frames(&env), [0, 10]);
    env.run(
        SET_INTERPOLATION,
        json!({"objects": [a], "interpolation": "constant", "extrapolation": "repeat"}),
    );
    near(x(&env, 9.0), 0.0);
    env.run(
        SET_INTERPOLATION,
        json!({"objects": [a], "interpolation": "linear"}),
    );
    near(x(&env, 13.0), 3.0);
    near(x(&env, -3.0), 7.0);

    assert_eq!(
        env.code(DELETE_KEYS, json!({"objects": [a], "frames": [3]})),
        error::codes::NO_KEYS.code
    );
    env.run(DELETE_KEYS, json!({"objects": [a], "frames": [0]}));
    assert_eq!(frames(&env), [10]);
    env.run(CLEAR, json!({"objects": [a]}));
    assert_eq!(object(&env, &a).animation, None);
    assert_eq!(
        env.code(CLEAR, json!({"objects": [a]})),
        error::codes::NO_KEYS.code
    );
    // Refused: a frame far outside, a scale of a text with a unit, a channel of a camera.
    for bad in [
        json!({"id": a, "channel": "scale_x", "frame": i32::MAX, "value": 1}),
        json!({"id": a, "channel": "scale_x", "frame": 1, "value": "1 m"}),
        json!({"id": a, "channel": "fov", "frame": 1, "value": 1}),
    ] {
        env.invoke(KEY_VALUE, bad).unwrap_err();
    }
}

#[test]
fn a_camera_goes_around_and_looks_at_the_center() {
    let mut env = Env::new();
    // Below a parent that stands elsewhere, turned.
    let base = env.run(CREATE_EMPTY, json!({"position": [1, 2, 3]}))["id"].clone();
    env.run(
        TRANSFORM,
        json!({"id": base, "rotation": ["20 deg", 0, "50 deg"]}),
    );
    let camera = env.run(CREATE_CAMERA, json!({"position": [4, 0, 1]}))["id"].clone();
    env.run(PARENT, json!({"id": camera, "parent": base}));
    env.run(
        ORBIT,
        json!({"id": camera, "center": [0, 0, 1], "turns": 1, "start": 0, "end": 8}),
    );
    for frame in 0..=8 {
        let angle = f64::from(frame) * std::f64::consts::FRAC_PI_4;
        let view = camera_of(&env.snapshot(), id(&camera), f64::from(frame)).unwrap();
        let (y, x) = angle.sin_cos();
        close(view.eye(), [4.0 * x, 4.0 * y, 1.0]);
        let ahead = Vector3::new(-x, -y, 0.0);
        assert!((view.forward() - ahead).norm() < 1e-9, "{frame}");
        assert!((view.up() - Vector3::z()).norm() < 1e-9, "{frame}");
    }
    // Between two frames of a camera without a parent there is no turn the wrong way.
    let camera = env.run(CREATE_CAMERA, json!({"position": [4, 0, 1]}))["id"].clone();
    env.run(
        ORBIT,
        json!({"id": camera, "center": [0, 0, 1], "turns": -2, "start": 0, "end": 40}),
    );
    for half in 0..80 {
        let frame = f64::from(half) / 2.0;
        let view = camera_of(&env.snapshot(), id(&camera), frame).unwrap();
        let ahead = (Point3::new(0.0, 0.0, 1.0) - view.eye()).normalize();
        assert!((view.forward() - ahead).norm() < 1e-6, "{frame}");
    }
    env.invoke(ORBIT, json!({"id": camera, "start": 5, "end": 5}))
        .unwrap_err();
    assert_eq!(
        env.code(ORBIT, json!({"id": camera, "start": 0, "end": 5000})),
        model::LIMIT_EXCEEDED.code
    );
}

#[test]
fn an_object_follows_a_path_at_an_even_speed() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    // 4 m along X and 2 m along Y in 6 frames.
    let path = json!([[0, 0, 0], [4, 0, 0], [4, 2, 0]]);
    env.run(
        FOLLOW_PATH,
        json!({"id": a, "path": path, "start": 0, "end": 6}),
    );
    for (frame, place) in [
        (0.0, [0.0; 3]),
        (3.0, [3.0, 0.0, 0.0]),
        (4.0, [4.0, 0.0, 0.0]),
        (5.0, [4.0, 1.0, 0.0]),
        (6.0, [4.0, 2.0, 0.0]),
    ] {
        close(at(&env, &a, frame, [0.0; 3]), place);
    }
    // Its X axis is ahead and its Z axis up.
    close(at(&env, &a, 2.0, [1.0, 0.0, 1.0]), [3.0, 0.0, 1.0]);
    close(at(&env, &a, 6.0, [1.0, 0.0, 1.0]), [4.0, 3.0, 1.0]);

    // A camera looks ahead, along the path of an object made along one.
    let camera = env.run(CREATE_CAMERA, json!({}))["id"].clone();
    let rail = env.run(
        CREATE,
        json!({"shape": "sweep", "position": [0, 0, 2],
               "settings": {"path": [[0, 0, 0], [0, 6, 0]]}}),
    )["id"]
        .clone();
    env.run(
        FOLLOW_PATH,
        json!({"id": camera, "curve": rail, "start": 0, "end": 6}),
    );
    let view = camera_of(&env.snapshot(), id(&camera), 3.0).unwrap();
    close(view.eye(), [0.0, 3.0, 2.0]);
    assert!((view.forward() - Vector3::y()).norm() < 1e-9);

    for bad in [
        json!({"id": a, "path": [[1, 1, 1]]}),
        json!({"id": a, "path": [[1, 1, 1], [1, 1, 1]]}),
        json!({"id": camera, "curve": a}),
    ] {
        assert_eq!(env.code(FOLLOW_PATH, bad), error::codes::NO_PATH.code);
    }
}

/// The values of an accessor of a GLB file.
fn numbers(file: &Value, bin: &[u8], accessor: &Value) -> Vec<Vec<f64>> {
    let accessor = &file["accessors"][usize::try_from(accessor.as_u64().unwrap()).unwrap()];
    assert_eq!(accessor["componentType"], 5126);
    let size = match accessor["type"].as_str().unwrap() {
        "SCALAR" => 1,
        "VEC3" => 3,
        _ => 4,
    };
    let index = |v: &Value| usize::try_from(v.as_u64().unwrap()).unwrap();
    let view = &file["bufferViews"][index(&accessor["bufferView"])];
    let start = index(&view["byteOffset"]);
    let bytes = &bin[start..start + index(&view["byteLength"])];
    assert_eq!(bytes.len(), index(&accessor["count"]) * size * 4);
    let values: Vec<f64> = bytes
        .chunks(4)
        .map(|b| f64::from(f32::from_le_bytes(b.try_into().unwrap())))
        .collect();
    values.chunks(size).map(<[f64]>::to_vec).collect()
}

/// From the coordinates of the document to those of the file, whose Y axis is up.
fn turn(v: Vector3) -> Vector3 {
    Vector3::new(v.x, v.z, -v.y)
}

/// `v` turned by the quaternion `[x, y, z, w]`, as a reader of the file does it.
fn turned(q: &[f64], v: Vector3) -> Vector3 {
    let axis = Vector3::new(q[0], q[1], q[2]);
    v + 2.0 * axis.cross(&(axis.cross(&v) + q[3] * v))
}

#[test]
fn a_glb_file_moves_as_the_scene_does() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    env.run(
        SET_SCENE,
        json!({"settings": {"start": 1, "end": 21, "rate": 10}}),
    );
    env.run(SET_KEY, json!({"objects": [a], "frame": 1}));
    // All three angles, more than a turn, and factors that differ.
    for (channel, value) in [
        ("translation_x", 1.0),
        ("translation_y", 2.0),
        ("translation_z", 3.0),
        ("rotation_x", 0.7),
        ("rotation_y", -1.1),
        ("rotation_z", 9.0),
        ("scale_x", 2.0),
        ("scale_y", 3.0),
        ("scale_z", 0.5),
    ] {
        env.run(
            KEY_VALUE,
            json!({"id": a, "channel": channel, "frame": 21, "value": value}),
        );
    }
    env.run(
        KEY_VALUE,
        json!({"id": a, "channel": "hidden", "frame": 1, "value": 0}),
    );
    let path = env.dir.join("moves.glb");
    let out = env.run(EXPORT_MESH, json!({"path": path}));
    let lost = |out: &Value| -> Vec<(Value, Value)> {
        let items = out["report"]["items"].as_array().unwrap();
        items
            .iter()
            .filter(|i| i["reason"] == "mb.io.animation_not_written")
            .map(|i| (i["reason"].clone(), i["count"].clone()))
            .collect()
    };
    // The hidden channel only.
    assert_eq!(lost(&out).len(), 1, "{}", out["report"]);

    let bytes = std::fs::read(&path).unwrap();
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(word(8), bytes.len());
    let json_end = 20 + word(12);
    let file: Value = serde_json::from_slice(&bytes[20..json_end]).unwrap();
    assert_eq!(&bytes[json_end + 4..json_end + 8], b"BIN\0");
    let bin = &bytes[json_end + 8..];
    assert_eq!(bin.len(), word(json_end));
    assert_eq!(
        file["buffers"][0]["byteLength"].as_u64(),
        Some(bin.len() as u64)
    );

    let node = file["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["mesh"].is_number())
        .unwrap();
    assert!(file["nodes"][node].get("matrix").is_none());
    let animation = &file["animations"][0];
    let mut parts = std::collections::BTreeMap::new();
    for channel in animation["channels"].as_array().unwrap() {
        assert_eq!(channel["target"]["node"], node);
        let sampler = usize::try_from(channel["sampler"].as_u64().unwrap()).unwrap();
        let sampler = &animation["samplers"][sampler];
        let times = numbers(&file, bin, &sampler["input"]);
        assert_eq!(times.len(), 21);
        assert!((times[20][0] - 2.0).abs() < 1e-6);
        let name = channel["target"]["path"].as_str().unwrap().to_owned();
        parts.insert(name, numbers(&file, bin, &sampler["output"]));
    }
    assert_eq!(parts.len(), 3);
    for i in 0..21_usize {
        let [t, q, s] = ["translation", "rotation", "scale"].map(|n| &parts[n][i]);
        let frame = f64::from(u32::try_from(i + 1).unwrap());
        // A corner of the scene, against the same corner of the file.
        let corner = Vector3::new(0.3, -0.7, 1.3);
        let expected = at(&env, &a, frame, corner.into());
        let c = turn(corner);
        let scaled = Vector3::new(c.x * s[0], c.y * s[1], c.z * s[2]);
        let found = turned(q, scaled) + Vector3::new(t[0], t[1], t[2]);
        assert!((found - turn(expected.coords)).norm() < 1e-5, "{frame}");
        if i > 0 {
            let before = &parts["rotation"][i - 1];
            let dot: f64 = q.iter().zip(before).map(|(a, b)| a * b).sum();
            assert!(dot > 0.0, "{frame}");
        }
    }

    let out = env.run(EXPORT_MESH, json!({"path": env.dir.join("still.obj")}));
    assert_eq!(lost(&out).len(), 1);
}

#[test]
fn a_glb_file_has_the_cameras_of_the_scene() {
    let mut env = Env::new();
    env.run(CREATE, json!({"shape": "box"}));
    let camera = env.run(
        CREATE_CAMERA,
        json!({"position": [0, -8, 3], "settings": {"fov": 0.8}}),
    )["id"]
        .clone();
    env.run(
        SET_SCENE,
        json!({"settings": {"width": 800, "height": 400}}),
    );
    let path = env.dir.join("camera.glb");
    env.run(EXPORT_MESH, json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    // The camera of the file looks along -Z of its node, with Y up.
    let mut options = arc_io_mesh::ReadOptions::default();
    let read = arc_io_mesh::gltf::read(&bytes, |_| None, &mut options)
        .unwrap()
        .scene;
    let arc_io_mesh::Projection::Perspective {
        yfov, aspect_ratio, ..
    } = read.cameras[0].projection
    else {
        panic!("not in perspective");
    };
    assert!((yfov - 0.8).abs() < 1e-6);
    assert_eq!(aspect_ratio, Some(2.0));
    let lens = read.nodes.iter().position(|n| n.camera.is_some()).unwrap();
    let holder = read.nodes.iter().find(|n| n.children.contains(&lens));
    let arc_io_mesh::Transform::Trs { rotation, .. } = read.nodes[lens].transform else {
        panic!("no rotation");
    };
    let arc_io_mesh::Transform::Matrix(m) = holder.unwrap().transform else {
        panic!("no matrix");
    };
    let q = rotation.map(f64::from);
    let view = camera_of(&env.snapshot(), id(&camera), 1.0).unwrap();
    for (own, expected) in [(-Vector3::z(), view.forward()), (Vector3::y(), view.up())] {
        let v = turned(&q, own);
        // Columns first.
        let m = m.map(f64::from);
        let row = |i: usize| m[i] * v.x + m[4 + i] * v.y + m[8 + i] * v.z;
        let found = Vector3::new(row(0), row(1), row(2));
        assert!((found - turn(expected)).norm() < 1e-6, "{found}");
    }
}

#[test]
fn moving_an_animated_object_makes_a_key_at_the_shown_frame() {
    let mut env = Env::new();
    let a = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    let still = env.run(CREATE, json!({"shape": "box"}))["id"].clone();
    env.run(SET_KEY, json!({"objects": [a], "frame": 1}));
    env.run(
        MOVE_OBJECTS,
        json!({"objects": [a, still], "translation": [2, 0, 0], "frame": 11}),
    );
    close(at(&env, &a, 1.0, [0.0; 3]), [0.0; 3]);
    close(at(&env, &a, 11.0, [0.0; 3]), [2.0, 0.0, 0.0]);
    assert_eq!(key_frames(&object(&env, &a)).unwrap(), [1, 11]);
    // Only what changed gets a key, and an object without keys just moves.
    env.run(
        ROTATE_OBJECTS,
        json!({"objects": [a, still], "angle": HALF, "individual": true, "frame": 21}),
    );
    close(at(&env, &a, 21.0, [1.0, 0.0, 0.0]), [2.0, 1.0, 0.0]);
    close(at(&env, &still, 1.0, [1.0, 0.0, 0.0]), [2.0, 1.0, 0.0]);
    assert!(object(&env, &still).animation.is_none());
}
