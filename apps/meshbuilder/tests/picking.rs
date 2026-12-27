//! Component modes in the window: a mode is chosen with its key, a click picks a face
//! and the extrude button acts on that face only.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_app::application::{AppConfig, Application};
use arc_app::recent::RecentFiles;
use arc_app::shell::{FrameInput, Request, Shell};
use arc_base::{IdGenerator, Limits};
use arc_command::{FixedClock, Invocation, Permission, Roots, Session, Surface};
use arc_doc::package::LockOwner;
use arc_gpu::{Gpu, GpuSettings};
use arc_ui::egui::{self, accesskit};
use meshbuilder_commands::mesh::{EXTRUDE, FACES};
use meshbuilder_commands::object::{CREATE, SCALE_OBJECTS};
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_ui::picture::{PICTURE, SEQUENCE};
use serde_json::json;

struct Window {
    app: Application,
    shell: Shell,
    ctx: egui::Context,
    /// What the shell asked the platform for.
    requests: Vec<Request>,
    /// The texts of the last frame and their middles.
    texts: Vec<(String, egui::Pos2)>,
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
            images: &BTreeMap::new(),
            menu_intents: Vec::new(),
            native_menu: true,
        };
        let output = self.shell.frame(&mut self.app, &self.ctx, input);
        self.requests.extend(output.requests);
        let mut full = output.full;
        let text = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.visual_bounding_rect().center(),
            )),
            _ => None,
        };
        self.texts = full.shapes.iter().filter_map(text).collect();
        full.textures_delta.clear();
        let nodes = full.platform_output.accesskit_update.unwrap().nodes;
        nodes.into_iter().map(|(_, node)| node).collect()
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        let button = egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![egui::Event::PointerMoved(pos), button]);
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.button(pos, true);
        self.button(pos, false);
        self.frame(Vec::new());
    }

    /// Where the viewport shows the text `text`.
    fn text(&mut self, text: &str) -> egui::Pos2 {
        self.frame(Vec::new());
        self.texts.iter().find(|(t, _)| t == text).unwrap().1
    }

    /// The middle of the control named `name`, else of the first whose name starts with it.
    fn place(&mut self, name: &str) -> egui::Pos2 {
        let nodes = self.frame(Vec::new());
        let unnamed = nodes
            .iter()
            .filter(|n| n.role() == accesskit::Role::Button && n.label().is_none_or(str::is_empty));
        assert_eq!(unnamed.count(), 0, "every button has a name");
        let node = nodes.iter().find(|n| n.label() == Some(name)).or_else(|| {
            let begins = |n: &&accesskit::Node| n.label().is_some_and(|l| l.starts_with(name));
            nodes.iter().find(begins)
        });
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

    fn tool(&mut self, tab: &str, name: &str) {
        self.press(tab);
        self.press(name);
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

    fn mesh(&self) -> std::sync::Arc<meshbuilder_model::PolyMesh> {
        let tab = self.app.active().unwrap();
        let snapshot = self.app.tab(tab).unwrap().document().snapshot();
        let mut objects = snapshot
            .iter_type(meshbuilder_model::scene::OBJECT)
            .unwrap();
        let id = objects.next().unwrap().1.id;
        let mesh = meshbuilder_model::scene::mesh_of(&snapshot, id, &Limits::DEFAULT);
        mesh.unwrap().unwrap()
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

/// A window with a new document that holds one box, and its data directory.
fn window(name: &str) -> (Window, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("meshbuilder-{name}-{}", std::process::id()));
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
    let window = Window {
        app,
        shell,
        ctx,
        requests: Vec::new(),
        texts: Vec::new(),
    };
    (window, dir)
}

#[test]
fn a_picked_face_is_extruded_alone() {
    let (mut window, dir) = window("pick");
    assert_eq!(window.faces(), 6);

    // Nothing is picked: the command does not fall back to the whole mesh.
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text("4".into())]);
    window.tool("Mesh", "Extrude");
    window.answer("0.5");
    assert_eq!(window.faces(), 6);

    // The camera looks at the middle of the box.
    window.tool("Display", "Zoom Extents");
    window.click(middle);
    window.tool("Mesh", "Extrude");
    window.answer("0.5");
    assert_eq!(window.faces(), 10, "one face moved, four sides are new");

    // The face keeps its identifier, so it is still picked. The digits of a started line stay in
    // the line: `4` alone would choose a mode and drop what is picked.
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text(EXTRUDE.into())]);
    for letter in " 0.4".chars() {
        window.frame(vec![egui::Event::Text(letter.into())]);
    }
    window.answer("");
    assert_eq!(window.faces(), 14);

    // An export without a file still asks for one in a dialog.
    window.answer(EXPORT_MESH);
    let dialog = |r: &Request| matches!(r, Request::PathDialog { .. });
    assert!(window.requests.iter().any(dialog));
    // With one it is written where the person says, and comes back as one more object.
    let file = dir.join("box.obj");
    window.answer(&format!("{EXPORT_MESH} path={}", file.display()));
    assert!(file.is_file());
    window.answer(&format!("{IMPORT_MESH} path={}", file.display()));
    let snapshot = {
        let tab = window.app.active().unwrap();
        window.app.tab(tab).unwrap().document().snapshot()
    };
    let objects = snapshot.iter_type(meshbuilder_model::scene::OBJECT);
    assert_eq!(objects.unwrap().count(), 2);
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_drag_of_an_arrow_moves_the_picked_face_by_one_command() {
    let (mut window, dir) = window("move");
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text("4".into())]);
    window.tool("Display", "Zoom Extents");
    window.click(middle);

    // A click on a handle moves and picks nothing, and Escape drops a drag.
    let before = window.mesh();
    let (dot, tip) = (window.text("\u{25cf}"), window.text("Z"));
    let grab = dot + (tip - dot) * 0.6;
    window.click(grab);
    window.click(dot);
    window.button(grab, true);
    window.frame(vec![egui::Event::PointerMoved(grab + (tip - dot))]);
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    window.frame(vec![key(true)]);
    window.frame(vec![key(false)]);
    window.button(grab + (tip - dot), false);
    window.frame(Vec::new());
    assert_eq!(window.mesh(), before);
    let revision = |w: &Window| {
        let tab = w.app.active().unwrap();
        w.app.tab(tab).unwrap().document().snapshot().revision()
    };
    let old = revision(&window);
    assert_eq!(window.text("\u{25cf}"), dot, "still picked");
    window.button(grab, true);
    for part in [0.3, 0.6, 1.0] {
        window.frame(vec![egui::Event::PointerMoved(grab + (tip - dot) * part)]);
    }
    window.button(grab + (tip - dot), false);
    window.frame(Vec::new());
    assert_eq!(revision(&window), old + 1, "one command for one drag");
    let after = window.mesh();
    assert_eq!(after.faces(), before.faces());
    let ways: Vec<_> = before
        .vertices()
        .iter()
        .zip(after.vertices())
        .map(|((_, from), (_, to))| to - from)
        .filter(|way| way.norm() > 0.0)
        .collect();
    assert_eq!(ways.len(), 4);
    for way in &ways {
        assert!(way.x.abs() < 1e-9 && way.y.abs() < 1e-9 && way.z > 0.05);
    }
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rectangle_picks_components_and_a_selected_object_is_dragged() {
    let (mut window, dir) = window("region");
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.tool("Display", "Zoom Extents");
    let drag = |window: &mut Window, from: egui::Pos2, to: egui::Pos2| {
        window.button(from, true);
        window.frame(vec![egui::Event::PointerMoved(from + (to - from) * 0.5)]);
        window.button(to, false);
        window.frame(Vec::new());
        window.frame(Vec::new());
    };
    // A picked face selects its object. The arrow along X moves that and leaves the mesh alone.
    window.press("Faces");
    window.click(middle);
    window.press("Objects");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    let places = |w: &Window| -> Vec<_> {
        let tab = w.app.active().unwrap();
        let snapshot = w.app.tab(tab).unwrap().document().snapshot();
        let objects = snapshot.iter_type(meshbuilder_model::scene::OBJECT);
        let object = |values: &[_]| meshbuilder_model::scene::SceneObject::read(values).unwrap();
        let places = objects.unwrap().map(|(_, o)| object(&o.values).placement);
        places.map(|p| p.translation).collect()
    };
    let before = window.mesh();
    let (dot, tip) = (window.text("\u{25cf}"), window.text("X"));
    let grab = dot + (tip - dot) * 0.6;
    drag(&mut window, grab, grab + (tip - dot));
    let moved = places(&window)[0];
    assert!(
        moved.x > 0.05 && moved.y == 0.0 && moved.z == 0.0,
        "{moved}"
    );
    assert_eq!(window.mesh(), before);

    // A copy is selected at once and follows the pointer until a click, held to X by its key.
    window.tool("Edit", "Duplicate");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text("x".into())]);
    window.click(middle + (tip - dot));
    let both = places(&window);
    assert_eq!(both.len(), 2);
    assert!(both.contains(&moved) && both.iter().any(|p| p.x > moved.x + 0.05));
    // An axis and a length typed in one go.
    window.frame(vec![egui::Event::Text("g".into())]);
    window.frame(vec![egui::Event::Text("y0.5".into())]);
    key(&mut window, egui::Key::Enter);
    let typed = places(&window);
    assert!(typed.iter().any(|p| (p.y - 0.5).abs() < 1e-9), "{typed:?}");
    window.tool("Edit", "Delete");
    assert_eq!(places(&window), [moved]);

    // A rectangle over everything picks the three faces in sight; Delete removes them.
    window.press("Faces");
    let half = egui::vec2(250.0, 200.0);
    drag(&mut window, middle - half, middle + half);
    window.tool("Edit", "Delete");
    assert_eq!(window.faces(), 3);
    // Nothing is picked any more: Delete does not fall back to the object.
    window.tool("Edit", "Delete");
    assert_eq!(window.faces(), 3);
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Presses and releases `key`.
fn key(window: &mut Window, key: egui::Key) {
    for pressed in [true, false] {
        window.frame(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    window.frame(Vec::new());
}

#[test]
fn a_knife_and_a_slice_are_drawn_in_the_view() {
    let (mut window, dir) = window("cut");
    // The first view shows many meters.
    let tab = window.app.active().unwrap();
    let snapshot = window.app.tab(tab).unwrap().document().snapshot();
    let mut objects = snapshot
        .iter_type(meshbuilder_model::scene::OBJECT)
        .unwrap();
    let id = objects.next().unwrap().1.id.to_string();
    let grow = json!({"objects": [id], "factors": [12, 14, 10]});
    let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
    let grow = Invocation::new(SCALE_OBJECTS, grow);
    window.app.invoke(tab, &session, grow).unwrap();
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.tool("Display", "Zoom Extents");
    let at = |x: f32, y: f32| middle + egui::vec2(x, y);
    // A picked face selects its object.
    window.press("Faces");
    window.click(middle);
    window.press("Objects");

    // Backspace takes the last click back, Enter without a click leaves the mesh alone.
    window.answer("meshbuilder.mesh.knife");
    window.click(middle);
    window.click(at(30.0, 0.0));
    let count = |w: &mut Window| {
        w.frame(Vec::new());
        w.texts.iter().filter(|(t, _)| t == "\u{25cf}").count()
    };
    // Both clicks and the pointer.
    assert_eq!(count(&mut window), 3);
    key(&mut window, egui::Key::Backspace);
    assert_eq!(count(&mut window), 2);
    key(&mut window, egui::Key::Backspace);
    key(&mut window, egui::Key::Enter);
    assert_eq!(window.faces(), 6);

    // Three points in one face are a cut; Escape would drop it, Enter takes it.
    for end in [egui::Key::Escape, egui::Key::Enter] {
        window.answer("meshbuilder.mesh.knife");
        for to in [
            at(-20.0, 0.0),
            at(20.0, 10.0),
            at(0.0, -20.0),
            at(-20.0, 0.0),
        ] {
            window.click(to);
        }
        assert_eq!(window.faces(), 6);
        key(&mut window, end);
    }
    let cut = window.faces();
    assert!(cut > 6);

    // The slice shows while it is drawn, and its second click takes it.
    window.answer("meshbuilder.mesh.slice");
    window.click(at(-300.0, 5.0));
    window.frame(vec![egui::Event::PointerMoved(at(300.0, 15.0))]);
    window.frame(Vec::new());
    assert_eq!(window.faces(), cut);
    window.click(at(300.0, 15.0));
    let sliced = window.faces();
    assert!(sliced > cut);
    // Its settings can still be changed: only one side stays.
    let whole = window.mesh().vertices().len();
    let list = window.text("Both sides");
    window.click(list);
    window.frame(Vec::new());
    let front = window.texts.iter().rfind(|(t, _)| t == "Front");
    let front = front.unwrap().1;
    window.click(front);
    assert!(window.mesh().vertices().len() < whole);
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_material_made_in_the_panel_is_assigned_to_the_picked_face() {
    let (mut window, dir) = window("material");
    let middle = window.place("\u{2068}\u{2069} viewport");
    window.frame(vec![egui::Event::PointerMoved(middle)]);
    window.frame(vec![egui::Event::Text("4".into())]);
    window.tool("Display", "Zoom Extents");
    window.click(middle);
    window.press("Materials");
    window.press("New material");
    window.press("Assign");
    let tab = window.app.active().unwrap();
    let snapshot = window.app.tab(tab).unwrap().document().snapshot();
    let all = meshbuilder_model::material::materials(&snapshot).unwrap();
    assert_eq!(all.len(), 1);
    let id = *all.keys().next().unwrap();
    let mesh = window.mesh();
    let given = mesh.attributes().faces.values();
    assert_eq!(given.filter(|f| f.material == Some(id)).count(), 1);
    // The face is still picked.
    window.tool("Mesh", "Extrude");
    window.answer("0.5");
    assert_eq!(window.faces(), 10);
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Needs a graphics adapter (on Linux `mesa-vulkan-drivers`) from the first picture on.
#[test]
fn a_picture_of_what_the_window_shows_is_saved() {
    let (mut window, dir) = window("picture");
    window.tool("Display", "Zoom Extents");
    window.answer(PICTURE);
    let dialog = |r: &Request| matches!(r, Request::PathDialog { .. });
    assert!(window.requests.iter().any(dialog));
    if Gpu::new(&GpuSettings::default()).is_err() {
        return;
    }
    let drawn = |name: &str| {
        let picture = image::open(dir.join(name)).unwrap().to_rgba8();
        let (width, height) = picture.dimensions();
        let middle = picture.get_pixel(width / 2, height / 2) != picture.get_pixel(0, 0);
        (picture.dimensions(), middle)
    };
    let file = dir.join("seen.png");
    // The view of a window without a device is 100 m high: the box is a few pixels of 480.
    let line = format!("{PICTURE} path={} width=640 height=480", file.display());
    window.answer(&line);
    assert_eq!(drawn("seen.png"), ((640, 480), true));

    // A sequence takes one picture with every frame of the window.
    let line = format!(
        "{SEQUENCE} path={} start=3 end=5 width=64 height=48",
        dir.join("walk.png").display()
    );
    window.answer(&line);
    for _ in 0..4 {
        window.frame(Vec::new());
    }
    for frame in 3..=5 {
        assert!(dir.join(format!("walk-000{frame}.png")).exists());
    }
    assert!(!dir.join("walk-0006.png").exists());

    // Without a window: a view that looks away from the box, and calls that write nothing.
    let mut session = Session::new(
        Surface::Automation,
        [Permission::Read, Permission::FileWrite],
    );
    session.roots = Roots::new([&dir], [&dir]).unwrap();
    let tab = window.app.active().unwrap();
    let call = |name: &str, more: serde_json::Value| {
        let mut params = json!({"path": dir.join(name), "width": 64, "height": 48});
        let more = more.as_object().unwrap().clone();
        params.as_object_mut().unwrap().extend(more);
        let invocation = Invocation::new(PICTURE, params);
        window.app.invoke(tab, &session, invocation).is_ok()
    };
    let away = json!({"eye": [5, 0, 0], "target": [9, 0, 0], "up": [0, 0, 1], "height": 2});
    assert!(call("away.png", json!({"view": away})));
    assert_eq!(drawn("away.png"), ((64, 48), false));
    assert!(call("all.png", json!({})));
    assert_eq!(drawn("all.png"), ((64, 48), true));
    let mut both = away;
    both["fov"] = json!(0.5);
    assert!(!call("none.png", json!({"view": both})));
    assert!(!call("none.png", json!({"width": 0})));
    assert!(!call("../none.png", json!({})));
    assert!(!dir.join("none.png").exists());
    drop(window);
    let _ = std::fs::remove_dir_all(&dir);
}
