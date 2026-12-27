//! PB-16: every registered command runs with adversarial parameters. No call faults and the
//! document stays valid.

#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use arc_base::{Category, ObjectId, id::Identifier};
use arc_doc::{WorkingSet, check_references};
use common::Env;
use meshbuilder_commands::mesh::EXTRUDE;
use meshbuilder_commands::object::{CREATE, DELETE};
use meshbuilder_model::scene;
use serde_json::{Map, Value, json};

#[test]
#[allow(clippy::too_many_lines, reason = "one table of values")]
fn every_command_survives_adversarial_parameters() {
    let mut env = Env::new();
    let made = env.run(CREATE, json!({"shape": "box"}));
    let edited = env.run(CREATE, json!({"shape": "cylinder", "segments": 5}));
    env.run(EXTRUDE, json!({"id": edited["id"], "distance": 1}));
    let deleted = env.run(CREATE, json!({"shape": "plane"}));
    env.run(DELETE, json!({"objects": [deleted["id"]]}));
    let mut deep = json!(1);
    for _ in 0..60 {
        deep = json!([deep]);
    }
    let live = [
        &made["id"],
        &made["mesh"],
        &edited["id"],
        &edited["mesh"],
        &deleted["id"],
    ];
    let mut values = vec![
        Value::Null,
        json!(true),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(1e300),
        json!(-1e300),
        json!(5e-324),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
        json!("x".repeat(1 << 20)),
        json!("NaN"),
        json!("inf"),
        json!("1e999 mm"),
        json!("0000000000000000"),
        json!(["ffffffffffffffff"]),
        json!([1e300, 1e300, 1e300]),
        json!([1e-300, 1, 1]),
        json!([0, 0, 0]),
        json!(ObjectId::from_u128(42).to_string()),
        json!([]),
        json!({}),
        deep,
    ];
    values.extend(live.into_iter().flat_map(|id| [id.clone(), json!([id])]));
    let bases: Vec<(String, Vec<String>, Map<String, Value>)> = env
        .commands
        .iter()
        .map(|spec| {
            let example = spec.examples().first().and_then(Value::as_object);
            let names = spec.params_schema()["properties"].as_object();
            (
                spec.id().to_owned(),
                names
                    .map(|p| p.keys().cloned().collect())
                    .unwrap_or_default(),
                example.cloned().unwrap_or_default(),
            )
        })
        .collect();
    let mut calls = 0;
    for (command, names, example) in bases {
        let mut sets = values.clone();
        for target in [&made["id"], &edited["id"]] {
            let mut base = example.clone();
            for (name, value) in [("id", target.clone()), ("objects", json!([target]))] {
                if names.iter().any(|n| n == name) && !(name == "objects" && command == DELETE) {
                    base.insert(name.to_owned(), value);
                }
            }
            if names.iter().any(|n| n == "field") {
                for field in scene::OBJECT_FIELDS.iter().chain(&scene::MESH_FIELDS) {
                    base.insert("field".to_owned(), json!(field));
                    for value in &values {
                        base.insert("value".to_owned(), value.clone());
                        sets.push(Value::Object(base.clone()));
                    }
                }
            }
            for name in &names {
                for value in &values {
                    let mut params = base.clone();
                    params.insert(name.clone(), value.clone());
                    sets.push(Value::Object(params));
                }
            }
        }
        for params in sets {
            match env.invoke(&command, params) {
                Err(error) => {
                    assert_ne!(error.category(), Category::Internal, "{command}: {error:?}");
                }
                // Commands that copy would double a mesh call after call: take those back.
                Ok(out) if out["faces"].as_u64() > Some(1000) => {
                    assert!(env.document.undo().wait().unwrap().value);
                }
                Ok(_) => {}
            }
            calls += 1;
        }
    }
    assert!(calls > 1000);
    let snapshot = env.snapshot();
    check_references(&WorkingSet::new(&snapshot)).unwrap();
    // The hierarchy walks end for every object, and a mesh that was stored can be read.
    for id in scene::objects(&snapshot).unwrap().into_keys() {
        scene::ancestors(&snapshot, id).unwrap();
        scene::evaluated(&snapshot, id, &arc_base::Limits::DEFAULT).unwrap();
    }
}
