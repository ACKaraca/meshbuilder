//! Component modes in the window: a mode is chosen with its key, a click picks a face
//! and the extrude button acts on that face only.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_app::application::{AppConfig, Application};
use arc_app::recent::RecentFiles;
use arc_app::shell::{FrameInput, Request, Shell};
use arc_base::{IdGenerator, Limits};
use arc_command::{FixedClock, Invocation, Permission, Session, Surface};
use arc_doc::package::LockOwner;
use arc_ui::egui::{self, accesskit};
use meshbuilder_commands::mesh::{EXTRUDE, FACES};
use meshbuilder_commands::object::CREATE;
use meshbuilder_io::EXPORT_MESH;
use serde_json::json;

struct Window {
    app: Application,
    shell: Shell,
    ctx: egui::Context,
    /// What the shell asked the platform for.
    requests: Vec<Request>,
}

impl Window {
    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<accesskit::Node> {
        let size = egui::vec2(1200.0, 800.0);
        let localize = meshbuilder::localizer(&[]).unwrap();
        let input = FrameInput {
            raw: egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            time: 1.0,
            localize: &localize,
            language: "en",
            textures: &BTreeMap::new(),
            menu_intents: Vec::new(),
            native_menu: true,
        };
        let output = self.shell.frame(&mut self.app, &self.ctx, input);
        self.requests.extend(output.requests);
        let mut full = output.full;
        full.textures_delta.clear();
        let nodes = full.platform_output.accesskit_update.unwrap().nodes;
        nodes.into_iter().map(|(_, node)| node).collect()
    }

    fn click(&mut self, pos: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos), button(true)]);
        self.frame(vec![button(false)]);
        self.frame(Vec::new());
    }

    /// The middle of the first control whose name starts with `name`.
    fn place(&mut self, name: &str) -> egui::Pos2 {
        let nodes = self.frame(Vec::new());
        let unnamed = nodes
            .iter()
            .filter(|n| n.role() == accesskit::Role::Button && n.label().is_none_or(str::is_empty));
        assert_eq!(unnamed.count(), 0, "every button has a name");
        let node = nodes
            .iter()
            .find(|n| n.label().is_some_and(|l| l.starts_with(name)));
        let bounds = node.unwrap().bounds().unwrap();
        #[allow(clippy::cast_possible_truncation, reason = "a screen position")]
        egui::pos2(
            f64::midpoint(bounds.x0, bounds.x1) as f32,
            f64::midpoint(bounds.y0, bounds.y1) as f32,
        )
    }

    fn press(&mut self, name: &str) {
        let pos = self.place(name);
        self.click(pos);
    }

    fn answer(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.into())]);
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![key(true)]);
        self.frame(vec![key(false)]);
        self.frame(Vec::new());
    }

    /// The faces of the only object.
    fn faces(&self) -> usize {
        let session = Session::new(Surface::Automation, [Permission::Read]);
        let tab = self.app.active().unwrap();
        let snapshot = self.app.tab(tab).unwrap().document().snapshot();
        let mut objects = snapshot
            .iter_type(meshbuilder_model::scene::OBJECT)
            .unwrap();
        let id = objects.next().unwrap().1.id.to_string();
        let listed = self
            .app
            .invoke(tab, &session, Invocation::new(FACES, json!({"id": id})))
            .unwrap();
        listed.value["faces"].as_array().unwrap().len()
    }
}

#[test]
fn a_picked_face_is_extruded_alone() {
    let dir = std::env::temp_dir().join(format!("meshbuilder-pick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let owner = LockOwner {
        user: "test".into(),
        host: "test".into(),
        application: "meshbuilder tests".into(),
        time_unix_ms: 0,
    };
    let product = meshbuilder::product(Arc::new(FixedClock(0)), owner).unwrap();
    let mut seed = 0_u64;
    let config = AppConfig {
        data_dir: dir.clone(),
        limits: Limits::DEFAULT,
        id_generators: Box::new(move || {
            seed += 1;
            IdGenerator::seeded(seed)
        }),
        recent: RecentFiles::new(4),
    };
    let mut app = Application::new(product, config);
    let tab = app.new_document().unwrap();
    let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
    let make = Invocation::new(CREATE, json!({"shape": "box"}));
    app.invoke(tab, &session, make).unwrap();
    let shell = Shell::new(&app, meshbuilder::config(1).unwrap(), None);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut window = Window {
        app,
        shell,
        ctx,
        requests: Vec::new(),
    };
    assert_eq!(window.faces(), 6);

    // Nothing is picked: the command does not fall back to the whole mesh.
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text("4".into())]);
    window.press("Extrude");
    window.answer("0.5");
    assert_eq!(window.faces(), 6);

    // The camera looks at the middle of the box.
    window.press("Zoom Extents");
    window.click(middle);
    window.press("Extrude");
    window.answer("0.5");
    assert_eq!(window.faces(), 10, "one face moved, four sides are new");

    // The face keeps its identifier, so it is still picked. The digits of a line typed over the
    // viewport stay in the line: `4` alone would choose a mode and drop what is picked.
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    for letter in EXTRUDE.chars() {
        window.frame(vec![egui::Event::Text(letter.into())]);
    }
    window.answer(" 0.4");
    assert_eq!(window.faces(), 14);

    // An export without a file still asks for one in a dialog.
    window.answer(EXPORT_MESH);
    let dialog = |r: &Request| matches!(r, Request::PathDialog { .. });
    assert!(window.requests.iter().any(dialog));
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}
