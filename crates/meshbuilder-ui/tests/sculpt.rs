//! A stroke from the pointer to the document, with the camera the viewport draws with.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::sync::Arc;

use arc_base::id::Identifier;
use arc_base::math::{Point3, Vector3};
use arc_base::{Limits, ObjectId};
use arc_command::{Invocation, Invoker, Permission, Registry, Session, Surface};
use arc_doc::graph::Evaluators;
use arc_doc::{Document, DocumentConfig, Snapshot};
use arc_geom::view::{Projection, ViewFrame};
use arc_ui::{ProductOverlay, ViewProjection};
use meshbuilder_commands::object::{CREATE, TRANSFORM};
use meshbuilder_commands::sculpt::SCULPT;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::operation::Length;
use meshbuilder_model::scene;
use meshbuilder_model::sculpt::{Brush, BrushKind};
use meshbuilder_ui::pick::Pointer;
use meshbuilder_ui::sculpt::{Held, Sculpting};
use serde_json::{Value, json};

struct Drawing {
    document: Document,
    commands: Registry,
    ball: ObjectId,
}

impl Drawing {
    /// A ball that is moved, turned and twice as large.
    fn new() -> Self {
        let config = DocumentConfig {
            workers: 0,
            ..DocumentConfig::default()
        };
        let types = Arc::new(meshbuilder_commands::types().unwrap());
        let evaluators = Arc::new(Evaluators::new());
        let mut out = Self {
            document: Document::open(Snapshot::empty(types), evaluators, config).unwrap(),
            commands: meshbuilder_commands::registry().unwrap(),
            ball: ObjectId::from_u128(0),
        };
        let shape = json!({"shape": "sphere", "radius": 0.5, "segments": 64, "rings": 32});
        out.ball = out.run(CREATE, shape)["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        out.run(
            TRANSFORM,
            json!({"id": out.ball.to_string(), "translation": [0.3, 0, 0], "rotation": [0.4, 0.2, 1], "scale": [2, 2, 2]}),
        );
        out
    }

    fn run(&self, command: &str, params: Value) -> Value {
        let invocation = Invocation {
            seed: self.document.snapshot().revision() + 1,
            ..Invocation::new(command, params)
        };
        let session = Session::new(Surface::Automation, [Permission::Edit, Permission::Read]);
        let invoker = Invoker::new(&self.commands);
        let outcome = invoker.invoke(&self.document, &session, invocation);
        outcome.unwrap().value
    }

    fn mesh(&self) -> std::sync::Arc<PolyMesh> {
        let mesh = scene::mesh_of(&self.document.snapshot(), self.ball, &Limits::DEFAULT);
        mesh.unwrap().unwrap()
    }
}

fn views() -> [ViewProjection; 2] {
    [
        Projection::Perspective { vertical_fov: 0.8 },
        Projection::Orthographic { height: 4.0 },
    ]
    .map(|projection| {
        let eye = Point3::new(3.0, -5.0, 2.0);
        let camera = ViewFrame::new(eye, Point3::origin(), Vector3::z(), projection, 0.1, 100.0);
        ViewProjection::new(camera.unwrap(), 1000, 700)
    })
}

fn pointer(view: &ViewProjection, pixel: [f64; 2]) -> Pointer {
    Pointer {
        through: false,
        camera: *view.frame(),
        at: view.pixel_to_model(pixel).unwrap(),
        pixels_per_unit: view.pixels_per_unit().unwrap(),
    }
}

fn brush(brush: BrushKind) -> Brush {
    Brush {
        brush,
        radius: Length(0.1),
        ..Brush::default()
    }
}

#[test]
fn a_stroke_shows_what_its_command_commits_and_the_next_one_goes_on_from_there() {
    for view in views() {
        let drawing = Drawing::new();
        let snapshot = drawing.document.snapshot();
        let before = drawing.mesh();
        let mut tool = Sculpting::new(&snapshot, drawing.ball, brush(BrushKind::Draw), 1).unwrap();
        assert!(!tool.hover(&pointer(&view, [5.0, 5.0])));
        assert!(tool.overlays().is_empty());
        assert!(
            !tool
                .press(&pointer(&view, [5.0, 5.0]), Held::default())
                .unwrap()
        );

        let middle = view.model_to_pixel(&Point3::new(0.3, 0.0, 0.0)).unwrap();
        let start = pointer(&view, middle);
        assert!(tool.hover(&start));
        // The circle is as large as the brush in the scene and lies around the pointer.
        let overlays = tool.overlays();
        let ProductOverlay::Styled { item, .. } = &overlays[0] else {
            panic!("no color");
        };
        let ProductOverlay::Path { points, .. } = item.as_ref() else {
            panic!("no circle");
        };
        let across = (points[0] - points[32]).norm();
        assert!((across - 0.4).abs() < 1e-9, "{across}");
        let center = view
            .model_to_pixel(&between(points[0], points[32]))
            .unwrap();
        assert!((center[0] - middle[0]).hypot(center[1] - middle[1]) < 0.5);

        assert!(tool.press(&start, Held::default()).unwrap());
        // One quick move of the pointer.
        tool.drag(&pointer(&view, [middle[0] + 80.0, middle[1]]));
        let (_, shown) = tool.preview().unwrap();
        assert!(tool.preview().is_none(), "nothing new");
        assert_ne!(shown, before);
        let params = tool.release().unwrap();
        let count = params["samples"].as_array().unwrap().len();
        assert!((8..40).contains(&count), "{count}");
        assert!(tool.release().is_none());
        drawing.run(SCULPT, Value::Object(params));
        assert_eq!(drawing.mesh(), shown);

        // The next stroke starts on the raised surface; undo goes back.
        tool.refresh(&drawing.document.snapshot()).unwrap();
        let held = Held {
            invert: true,
            ..Held::default()
        };
        assert!(tool.press(&start, held).unwrap());
        let params = tool.release().unwrap();
        assert_eq!(params["invert"], json!(true));
        let second = params["samples"][0]["at"].clone();
        let away = |at: &Value| {
            let sum: f64 = (0..3).map(|i| at[i].as_f64().unwrap().powi(2)).sum();
            sum.sqrt()
        };
        assert!(away(&second) > 0.505, "{second}");
        tool.cancel().unwrap();
        assert!(drawing.document.undo().wait().unwrap().value);
        tool.refresh(&drawing.document.snapshot()).unwrap();
        assert!(tool.press(&start, Held::default()).unwrap());
        let params = tool.release().unwrap();
        assert!(away(&params["samples"][0]["at"]) < 0.501);
    }
}

fn between(a: Point3, b: Point3) -> Point3 {
    a + (b - a) / 2.0
}

#[test]
fn a_grab_carries_the_surface_with_the_pointer() {
    for view in views() {
        let drawing = Drawing::new();
        let snapshot = drawing.document.snapshot();
        let mut tool = Sculpting::new(&snapshot, drawing.ball, brush(BrushKind::Grab), 1).unwrap();
        // The vertex nearest to the viewer is dragged to another pixel.
        let world = scene::world_matrix(&snapshot, drawing.ball).unwrap();
        let before = drawing.mesh();
        let eye = view.frame().eye();
        let distance = |p: &Point3| (world.point(p) - eye).norm();
        let all = before.vertices().iter().enumerate();
        let (index, (_, near)) = all
            .min_by(|a, b| distance(&a.1.1).total_cmp(&distance(&b.1.1)))
            .unwrap();
        let from = view.model_to_pixel(&world.point(near)).unwrap();
        assert!(tool.press(&pointer(&view, from), Held::default()).unwrap());
        for i in 1..=5 {
            let part = f64::from(i) / 5.0;
            tool.drag(&pointer(
                &view,
                [from[0] + 60.0 * part, from[1] - 40.0 * part],
            ));
        }
        drawing.run(SCULPT, Value::Object(tool.release().unwrap()));
        let after = world.point(&drawing.mesh().vertices()[index].1);
        let [x, y] = view.model_to_pixel(&after).unwrap();
        let miss = (x - from[0] - 60.0).hypot(y - from[1] + 40.0);
        assert!(miss < 0.5, "{miss}");
    }
}

#[test]
fn settings_change_in_their_ranges() {
    let drawing = Drawing::new();
    let snapshot = drawing.document.snapshot();
    let mut tool = Sculpting::new(&snapshot, drawing.ball, Brush::default(), 1).unwrap();
    tool.set("radius".into(), json!("25 cm")).unwrap();
    tool.set("brush".into(), json!("clay")).unwrap();
    assert!(tool.set("strength".into(), json!(3)).is_err());
    assert!(tool.set("brush".into(), json!("none")).is_err());
    tool.scale_radius(2.0);
    tool.change_strength(0.9);
    let wanted = Brush {
        brush: BrushKind::Clay,
        radius: Length(0.5),
        strength: 1.0,
        ..Brush::default()
    };
    assert_eq!(*tool.brush(), wanted);
    assert_eq!(tool.form().settings["radius"], json!(0.5));
}
