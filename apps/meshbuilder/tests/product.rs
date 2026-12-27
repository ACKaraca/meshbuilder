//! The application product, headless: a scene is modeled in a tab, drawn, saved and reopened with
//! the same content.

#![allow(clippy::unwrap_used, reason = "test code")]

use std::path::Path;
use std::sync::Arc;

use arc_app::application::{AppConfig, Application};
use arc_app::recent::RecentFiles;
use arc_base::{Cancel, IdGenerator, Limits, ObjectId};
use arc_command::{FixedClock, Invocation, Invoker, Permission, Session, Surface};
use arc_doc::events::Event;
use arc_doc::package::LockOwner;
use arc_doc::{Snapshot, compare};
use arc_gpu::RenderItem;
use meshbuilder::extract::{dependents, extract};
use meshbuilder_commands::mesh::{EXTRUDE, MOVE};
use meshbuilder_commands::object::{CREATE, INSTANCE, PARENT, TRANSFORM};
use meshbuilder_model::scene::{OBJECT, mesh_of};
use meshbuilder_ui::live::Live;
use serde_json::{Value, json};

fn application(dir: &Path) -> Application {
    let owner = LockOwner {
        user: "test".into(),
        host: "test".into(),
        application: "meshbuilder tests".into(),
        time_unix_ms: 0,
    };
    let mut seed = 0_u64;
    let config = AppConfig {
        data_dir: dir.to_owned(),
        limits: Limits::DEFAULT,
        id_generators: Box::new(move || {
            seed += 1;
            IdGenerator::seeded(seed)
        }),
        recent: RecentFiles::new(4),
    };
    Application::new(
        meshbuilder::product(Arc::new(FixedClock(0)), owner).unwrap(),
        config,
    )
}

/// The number of mesh and line items of every scene object.
fn drawn(snapshot: &Snapshot) -> Vec<(usize, usize)> {
    snapshot
        .iter_type(OBJECT)
        .unwrap()
        .map(|(_, object)| {
            let items = extract(&Live::default(), snapshot, object, &Cancel::new())
                .unwrap()
                .items;
            let meshes = items.iter().filter(|i| matches!(i, RenderItem::Mesh(_)));
            let lines = items.iter().filter(|i| matches!(i, RenderItem::Lines(_)));
            (meshes.count(), lines.count())
        })
        .collect()
}

#[test]
fn a_scene_is_drawn_saved_and_reopened_with_the_same_content() {
    let dir = std::env::temp_dir().join(format!("meshbuilder-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("scene.meshb");

    let mut app = application(&dir);
    let tab = app.new_document().unwrap();
    let commands = meshbuilder_commands::registry().unwrap();
    let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
    let document = app.tab(tab).unwrap().document();
    let mut seed = 0;
    let mut run = |command: &str, params: Value| {
        seed += 1;
        let invocation = Invocation {
            seed,
            ..Invocation::new(command, params)
        };
        Invoker::new(&commands)
            .invoke(document, &session, invocation)
            .unwrap()
            .value
    };
    let first = run(CREATE, json!({"shape": "box"}));
    let child = run(CREATE, json!({"shape": "sphere", "position": [0, 0, 2]}));
    run(PARENT, json!({"id": child["id"], "parent": first["id"]}));
    run(INSTANCE, json!({"id": first["id"], "offset": [3, 0, 0]}));

    // An edit of a shared mesh redraws both objects, a move of a parent the child as well.
    let id = |v: &Value| v.as_str().unwrap().parse::<ObjectId>().unwrap();
    for (command, params) in [
        (EXTRUDE, json!({"id": first["id"], "distance": 0.1})),
        (
            TRANSFORM,
            json!({"id": first["id"], "translation": [1, 0, 0]}),
        ),
    ] {
        let events = document.subscribe();
        run(command, params);
        let changes = std::iter::from_fn(|| events.recv())
            .find_map(|event| match event {
                Event::Committed(committed) => Some(committed.changes),
                _ => None,
            })
            .unwrap();
        let again = dependents(&document.snapshot(), &changes);
        assert!(again.contains(&id(&first["id"])), "{command}");
        assert_eq!(again.len(), 2, "{command}");
    }

    // The top of a box on its bottom: four faces without an area, corners on one place.
    let flat = run(CREATE, json!({"shape": "box", "position": [0, 3, 0]}));
    let mesh = mesh_of(&document.snapshot(), id(&flat["id"]), &Limits::DEFAULT);
    let mesh = mesh.unwrap().unwrap();
    let z = |f: fn(f64, f64) -> f64| mesh.vertices().iter().map(|(_, p)| p.z).reduce(f).unwrap();
    let (low, high) = (z(f64::min), z(f64::max));
    let top: Vec<String> = mesh
        .vertices()
        .iter()
        .filter(|(_, p)| p.z == high)
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(top.len(), 4);
    let down = json!({"id": flat["id"], "vertices": top, "translation": [0, 0, low - high]});
    run(MOVE, down);

    let modeled = document.snapshot();
    assert_eq!(drawn(&modeled), [(1, 1); 4]);
    app.save_as(tab, &path).unwrap();
    drop(app);

    let mut app = application(&dir);
    let tab = app.open(&path).unwrap();
    let reopened = app.tab(tab).unwrap().document().snapshot();
    assert!(compare(&modeled, &reopened).is_empty());
    assert_eq!(drawn(&reopened), [(1, 1); 4]);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_window_configuration_and_the_messages_are_complete() {
    meshbuilder::config(1).unwrap();
    for language in ["en-US", "tr-TR"] {
        let localizer = meshbuilder::localizer(&[language.to_owned()]).unwrap();
        assert_eq!(meshbuilder::title(&localizer), "MeshBuilder");
        for id in ["mb-cmd-mesh-extrude", "app-command-undo"] {
            assert_ne!(localizer.format(id, &[]).text, id, "{language}");
        }
    }
}
