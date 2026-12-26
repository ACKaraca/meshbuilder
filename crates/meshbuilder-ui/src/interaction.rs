//! The controller of the viewport and the command line.
//!
//! The options strip and the keys `1` to `4` choose what a click picks: objects, vertices, edges
//! or faces. The picked components belong to one object, which is the selected one, and a face
//! command that names neither an object nor components acts on them. A drag over the picture picks
//! a [region](crate::region). Handles in the middle of what is picked, or of the selected objects,
//! move it: the drag shows the edges where they will be, and its release runs one move command.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, absolute};
use std::time::{SystemTime, UNIX_EPOCH};

use arc_app::commands::{SELECT_CLEAR, SELECT_SET};
use arc_app::shell::{Interaction, InteractionContext, InteractionOutput, KeyInput, KeyReply};
use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::error::codes::PATH_IO;
use arc_command::line::parse_line;
use arc_command::{
    CommandLine, Invocation, Invoker, LineStep, Outcome, Registry, Roots, Submitted, Target,
};
use arc_doc::{Document, Snapshot};
use arc_geom::view::{Projection, ViewFrame};
use arc_ui::egui::PointerButton;
use arc_ui::hooks::OverlayColor;
use arc_ui::{
    DynamicEvent, Intent, LineAction, LineStatus, OptionControl, PointerEvent, PointerKind,
    ProductOverlay, PromptControls,
};
use meshbuilder_commands::mesh::{DELETE_COMPONENTS, EXTRUDE, INSET, LOOP, MERGE, MOVE, SUBDIVIDE};
use meshbuilder_commands::object::{DELETE, MOVE_OBJECTS};
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_model::{ComponentId, scene};
use serde_json::{Map, Value};

use crate::error::codes;
use crate::gizmo::{self, Handle, mark};
use crate::pick::{Component, Mode, Pointer, pick};
use crate::region::{Region, pick_region};

/// A press that stays within this many pixels is a click and moves nothing.
const DRAG_THRESHOLD: f64 = 4.0;

/// The most edges a drag shows; the rest moves without being shown.
const MAX_DRAGGED_EDGES: usize = 20_000;

/// The mark of a picked vertex and its size in points.
const VERTEX_MARK: (&str, f32) = ("\u{25cf}", 14.0);

struct Message {
    message_id: &'static str,
}

/// The modes: the text that chooses one, its key and its label.
const MODES: [(Mode, &str, char, Message); 4] = [
    (
        Mode::Object,
        "object",
        '1',
        Message {
            message_id: "mb-ui-mode-object",
        },
    ),
    (
        Mode::Vertex,
        "vertex",
        '2',
        Message {
            message_id: "mb-ui-mode-vertex",
        },
    ),
    (
        Mode::Edge,
        "edge",
        '3',
        Message {
            message_id: "mb-ui-mode-edge",
        },
    ),
    (
        Mode::Face,
        "face",
        '4',
        Message {
            message_id: "mb-ui-mode-face",
        },
    ),
];

/// The components picked on one object; never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    object: ObjectId,
    components: BTreeSet<Component>,
}

/// What is shown of the picked components or, in object mode, of the selected objects.
#[derive(Debug)]
struct Shown {
    /// The revision it was made from.
    revision: u64,
    /// The object of the components, or the selected ones.
    objects: Vec<ObjectId>,
    highlight: Vec<ProductOverlay>,
    /// The picked vertices and those of the picked edges and faces, where they stand.
    vertices: BTreeMap<ComponentId, Point3>,
    /// Where the origins of the selected objects stand; empty in the component modes.
    origins: Vec<Point3>,
}

impl Shown {
    /// The middle of the vertices or of the origins.
    fn center(&self) -> Point3 {
        let points = self.vertices.values().chain(&self.origins);
        let sum: Vector3 = points.map(|p| p.coords).sum();
        #[allow(clippy::cast_precision_loss, reason = "a count of points")]
        let count = (self.vertices.len() + self.origins.len()).max(1) as f64;
        Point3::from(sum / count)
    }
}

/// A rectangle being dragged in a component mode: the pixels and the places of its corners.
#[derive(Debug)]
struct Band {
    from: ([f64; 2], Point3),
    to: ([f64; 2], Point3),
    /// It went farther than a click.
    drawn: bool,
}

/// A drag of a handle.
#[derive(Debug)]
struct Drag {
    handle: Handle,
    /// The pixel of the press; `None` once the pointer went farther than a click.
    press: Option<[f64; 2]>,
    /// Where the pointer took the handle and where it is now, both from the middle.
    from: Vector3,
    to: Vector3,
    /// The edges at the moving vertices: their ends and which of them move.
    edges: Vec<[(Point3, bool); 2]>,
}

/// The controller of one tab.
#[derive(Debug)]
pub struct MeshInteraction {
    registry: Registry,
    line: CommandLine,
    mode: Mode,
    picked: Option<Picked>,
    /// What is shown of `picked`; `None` when `picked` changed.
    shown: Option<Shown>,
    drag: Option<Drag>,
    band: Option<Band>,
    /// The last press was on a handle or drew a rectangle, so the click that may follow is not a pick.
    grabbed: bool,
    /// The height of the viewport in pixels, known from the first pointer event on.
    height: Option<f64>,
    /// The handles, or what a drag shows.
    handles: Vec<ProductOverlay>,
    /// The command line held text in the last frame, and in this one so far: digits belong to it.
    typing: [bool; 2],
    /// The files read and written, shown above the command line.
    files: Vec<String>,
}

impl MeshInteraction {
    /// A controller in object mode that runs the commands of `registry`.
    #[must_use]
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            line: CommandLine::new(),
            mode: Mode::Object,
            picked: None,
            shown: None,
            drag: None,
            band: None,
            grabbed: false,
            height: None,
            handles: Vec::new(),
            typing: [false; 2],
            files: Vec::new(),
        }
    }

    fn set_picked(&mut self, picked: Option<Picked>) {
        self.picked = picked.filter(|p| !p.components.is_empty());
        self.shown = None;
        self.drag = None;
    }

    /// Ends a drag or a rectangle without a result: whether there was one.
    fn abandon(&mut self) -> bool {
        let band = self.band.take().is_some_and(|b| b.drawn);
        self.drag.take().is_some() || band
    }

    /// Takes the pick of `hit`: it replaces what is picked, adds to it or toggles.
    fn take(&mut self, hit: Option<(ObjectId, Vec<Component>)>, add: bool, toggle: bool) {
        let extend = add || toggle;
        let Some((object, picked)) = hit else {
            if !extend {
                self.set_picked(None);
            }
            return;
        };
        let mut components = self
            .picked
            .take()
            .filter(|p| extend && p.object == object)
            .map(|p| p.components)
            .unwrap_or_default();
        for component in picked {
            if !components.insert(component) && toggle {
                components.remove(&component);
            }
        }
        self.set_picked(Some(Picked { object, components }));
    }

    /// Brings what is shown up to the document and the selection.
    fn refresh(&mut self, cx: &InteractionContext<'_>) {
        let Ok(document) = cx.document() else {
            return;
        };
        let snapshot = document.snapshot();
        if self.mode == Mode::Object {
            let current = |s: &Shown| {
                s.revision == snapshot.revision() && s.objects.as_slice() == cx.selection()
            };
            if !self.shown.as_ref().is_some_and(current) {
                self.drag = None;
                // Something selected that has no place, such as a mesh, gets no handles.
                self.shown = origins(&snapshot, cx.selection()).ok().flatten();
            }
            return;
        }
        let Some(picked) = &self.picked else {
            return;
        };
        if cx.selection() != [picked.object] {
            self.set_picked(None);
        } else if self
            .shown
            .as_ref()
            .is_none_or(|s| s.revision != snapshot.revision())
        {
            match highlight(&snapshot, picked) {
                Ok((kept, shown)) => {
                    self.set_picked(Some(kept));
                    self.shown = self.picked.is_some().then_some(shown);
                }
                Err(_) => self.set_picked(None),
            }
        }
    }

    /// Follows a drag of a handle: whether `event` belongs to one.
    fn drag(
        &mut self,
        cx: &InteractionContext<'_>,
        pointer: &Pointer,
        event: &PointerEvent,
    ) -> bool {
        let Some(shown) = &self.shown else {
            return false;
        };
        let center = shown.center();
        if event.kind == PointerKind::Press {
            if event.button != Some(PointerButton::Primary) || cx.read_only() {
                return false;
            }
            let Some(handle) = Handle::at(pointer, &center) else {
                return false;
            };
            // An axis seen from its end cannot be dragged, but the press is still on the handle.
            self.drag = handle.way(pointer, &center).map(|from| Drag {
                handle,
                press: Some(event.pixel),
                from,
                to: from,
                edges: cx
                    .document()
                    .and_then(|d| moving_edges(&d.snapshot(), shown))
                    .unwrap_or_default(),
            });
            self.grabbed = true;
            return true;
        }
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let [x, y] = event.pixel;
        if drag
            .press
            .is_some_and(|p| (x - p[0]).hypot(y - p[1]) > DRAG_THRESHOLD)
        {
            drag.press = None;
        }
        if drag.press.is_none()
            && let Some(to) = drag.handle.way(pointer, &center)
        {
            drag.to = to;
        }
        if event.kind == PointerKind::Release {
            let way = drag.to - drag.from;
            let intent = cx
                .document()
                .and_then(|d| move_intent(&d.snapshot(), shown, way));
            self.drag = None;
            if let Ok(intent) = intent
                && way != Vector3::zeros()
            {
                cx.ask(intent);
            }
        }
        true
    }

    /// Follows a rectangle dragged in a component mode: whether `event` belongs to one.
    fn band(
        &mut self,
        cx: &InteractionContext<'_>,
        pointer: &Pointer,
        event: &PointerEvent,
    ) -> bool {
        let here = (event.pixel, pointer.at);
        if event.kind == PointerKind::Press {
            let starts = self.mode != Mode::Object && event.button == Some(PointerButton::Primary);
            self.band = starts.then_some(Band {
                from: here,
                to: here,
                drawn: false,
            });
            return starts;
        }
        let Some(band) = &mut self.band else {
            return false;
        };
        band.to = here;
        let [x, y] = [0, 1].map(|i| band.to.0[i] - band.from.0[i]);
        band.drawn |= x.hypot(y) > DRAG_THRESHOLD;
        if event.kind != PointerKind::Release {
            return true;
        }
        let from = band.from.1;
        if !band.drawn {
            self.band = None;
            return true;
        }
        self.band = None;
        self.grabbed = true;
        let (add, toggle) = (event.modifiers.shift, event.modifiers.command);
        let first = match (&self.picked, cx.selection()) {
            (Some(picked), _) => Some(picked.object),
            (None, [one]) => Some(*one),
            _ => None,
        };
        // More components come from the object that has some.
        let only = (add || toggle) && self.picked.is_some();
        let corners = pointer.on_screen(&from).zip(pointer.on_screen(&pointer.at));
        let hit = corners.and_then(|(from, to)| {
            let snapshot = cx.document().ok()?.snapshot();
            let region = Region::new(from, to);
            // An object that cannot be read is not drawn either: there is nothing to pick.
            pick_region(&snapshot, pointer, &region, self.mode, first, only).ok()?
        });
        self.pick(cx, hit, add, toggle);
        true
    }

    /// Takes the pick of `hit` and selects its object.
    fn pick(
        &mut self,
        cx: &InteractionContext<'_>,
        hit: Option<(ObjectId, Vec<Component>)>,
        add: bool,
        toggle: bool,
    ) {
        let object = hit.as_ref().map(|(object, _)| *object);
        self.take(hit, add, toggle);
        if let Some(object) = object
            && cx.selection() != [object]
        {
            let objects = vec![object.to_string()];
            cx.ask(Intent::new(SELECT_SET).with("objects", objects));
        }
    }

    /// The rectangle being dragged.
    fn show_band(&self, cx: &InteractionContext<'_>) -> Vec<ProductOverlay> {
        let Some(band) = self.band.as_ref().filter(|b| b.drawn) else {
            return Vec::new();
        };
        let (from, to) = (band.from.1, band.to.1);
        let across = cx.camera().right() * (to - from).dot(&cx.camera().right());
        let ring = [from, from + across, to, to - across];
        let color = if band.to.0[0] < band.from.0[0] {
            OverlayColor::Warning
        } else {
            OverlayColor::Selection
        };
        let sides = ring.iter().zip(ring.iter().cycle().skip(1));
        let mut out: Vec<ProductOverlay> = sides
            .map(|(from, to)| ProductOverlay::Line {
                from: *from,
                to: *to,
            })
            .collect();
        out.push(ProductOverlay::Fill {
            rings: vec![ring.to_vec()],
        });
        out.into_iter().map(|o| o.colored(color)).collect()
    }

    /// The handles where the picked components or the selected objects are, or what the drag shows.
    fn show_handles(&self, cx: &InteractionContext<'_>) -> Vec<ProductOverlay> {
        let (Some(shown), Some(height), false) = (&self.shown, self.height, cx.read_only()) else {
            return Vec::new();
        };
        let camera = *cx.camera();
        let pointer = Pointer {
            camera,
            at: camera.target(),
            pixels_per_unit: height / view_height(&camera),
        };
        let center = shown.center();
        let Some(drag) = &self.drag else {
            return gizmo::overlays(&pointer, &center, None);
        };
        let way = drag.to - drag.from;
        let center = center + way;
        let mut out: Vec<ProductOverlay> = drag
            .edges
            .iter()
            .map(|ends| {
                let [from, to] = ends.map(|(p, moves)| if moves { p + way } else { p });
                ProductOverlay::Line { from, to }.colored(OverlayColor::Warning)
            })
            .collect();
        out.extend(gizmo::overlays(&pointer, &center, Some(drag.handle)));
        let number = |value: f64| {
            let text = format!("{value:.3}");
            text.replace('.', &cx.decimal_separator().to_string())
        };
        let text = match drag.handle {
            Handle::X => number(way.x),
            Handle::Y => number(way.y),
            Handle::Z => number(way.z),
            Handle::View => [way.x, way.y, way.z].map(number).join("; "),
        };
        out.push(ProductOverlay::Label {
            at: center,
            text: format!("{text} m"),
        });
        out
    }

    /// Runs `action` on the command line; a complete command goes to the shell, which runs it.
    fn step(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        let localized = BTreeMap::new();
        let mut intent = None;
        let step = match &action {
            LineAction::Submit(text) if self.line.active().is_none() => {
                match parse_line(&self.registry, &localized, text)? {
                    Some(parsed) => {
                        let intent = intent.insert(Intent {
                            command: parsed.invoke_as,
                            params: parsed.params,
                        });
                        start(intent)
                    }
                    None if self.line.last().is_some() => LineStep::Repeat,
                    None => return Ok(()),
                }
            }
            LineAction::Submit(text) => LineStep::Submit(text),
            LineAction::Invoke(intent) | LineAction::CancelThen(intent) => start(intent),
            LineAction::Repeat => LineStep::Repeat,
            LineAction::Back => LineStep::Back,
            LineAction::Cancel => {
                self.abandon();
                self.line.cancel();
                return Ok(());
            }
            LineAction::ClearInput => return Ok(()),
        };
        // The shell asks for the file of an import or export.
        if let LineStep::Start { command, preset } = &step
            && [EXPORT_MESH, IMPORT_MESH].contains(command)
            && !preset.contains_key("path")
        {
            self.line.cancel();
            cx.ask(Intent {
                command: (*command).to_owned(),
                params: preset.clone(),
            });
            return Ok(());
        }
        let document = cx.document()?;
        let target = Target {
            registry: &self.registry,
            document,
            session: cx.session(),
            selection: cx.selection(),
            localized: &localized,
            // The shell seeds the run.
            seed: 0,
        };
        let mode = self.mode;
        let picked = self.picked.as_ref().zip(self.shown.as_ref());
        let (registry, files) = (&self.registry, &mut self.files);
        let submitted = self.line.drive(&target, step, &mut |invocation| {
            if [EXPORT_MESH, IMPORT_MESH].contains(&invocation.command.as_str()) {
                let (path, outcome) = run_on_file(cx, registry, document, invocation)?;
                files.push(path);
                return Ok(outcome);
            }
            cx.ask(on_picked(mode, picked, invocation)?);
            Ok(Outcome {
                command: String::new(),
                value: Value::Null,
                revision: document.snapshot().revision(),
                txn_id: None,
                coalesce: None,
                diagnostics: Vec::new(),
                selection: None,
            })
        })?;
        match submitted {
            Submitted::Rejected { error, .. } => Err(error),
            _ => Ok(()),
        }
    }
}

/// Runs an import or export in the folder of its file and returns the file with the outcome. The
/// person who typed the path or chose it in a dialog means that folder, and the session of the
/// window has none. A relative path starts at the folder of the document.
fn run_on_file(
    cx: &InteractionContext<'_>,
    registry: &Registry,
    document: &Document,
    mut invocation: Invocation,
) -> Result<(String, Outcome)> {
    let typed = invocation.params.get("path").and_then(Value::as_str);
    let base = cx.document_path().and_then(Path::parent);
    let path = base.unwrap_or(Path::new("")).join(typed.unwrap_or("."));
    let path = absolute(path).map_err(|e| Error::new(PATH_IO).with_source(e))?;
    let folder = path.parent().unwrap_or(&path);
    let mut session = cx.session().clone();
    session.roots = Roots::new([folder], [folder])?;
    let shown = path.display().to_string();
    if let Value::Object(params) = &mut invocation.params {
        params.insert("path".into(), shown.as_str().into());
    }
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    invocation.seed = since.map_or(0, |t| u64::from(t.subsec_nanos()) ^ (t.as_secs() << 30));
    let outcome = Invoker::new(registry).invoke(document, &session, invocation)?;
    if let Some(objects) = &outcome.selection {
        let objects: Vec<String> = objects.iter().map(ToString::to_string).collect();
        cx.ask(Intent::new(SELECT_SET).with("objects", objects));
    }
    Ok((shown, outcome))
}

fn start(intent: &Intent) -> LineStep<'_> {
    LineStep::Start {
        command: &intent.command,
        preset: intent.params.clone(),
    }
}

/// The intent of `invocation`; a mesh command that names neither an object nor components gets
/// the picked ones.
fn on_picked(
    mode: Mode,
    picked: Option<(&Picked, &Shown)>,
    invocation: Invocation,
) -> Result<Intent> {
    let mut params = match invocation.params {
        Value::Object(params) => params,
        _ => Map::new(),
    };
    let mut command = invocation.command;
    let named = ["id", "objects", "vertices", "edges", "edge", "faces"];
    if mode == Mode::Object || named.iter().any(|name| params.contains_key(*name)) {
        return Ok(Intent { command, params });
    }
    let of_mesh = [
        EXTRUDE,
        INSET,
        SUBDIVIDE,
        MOVE,
        MERGE,
        LOOP,
        DELETE,
        DELETE_COMPONENTS,
    ];
    if !of_mesh.contains(&command.as_str()) {
        return Ok(Intent { command, params });
    }
    let mut faces: Vec<String> = Vec::new();
    let mut edges: Vec<[String; 2]> = Vec::new();
    let mut vertices: Vec<String> = Vec::new();
    for component in picked.iter().flat_map(|(p, _)| &p.components) {
        match component {
            Component::Face(id) => faces.push(id.to_string()),
            Component::Edge(ends) => edges.push(ends.map(|id| id.to_string())),
            Component::Vertex(id) => vertices.push(id.to_string()),
        }
    }
    // Without components the command would act on the whole mesh, or on the object.
    let missing = |code| Error::new(code);
    match command.as_str() {
        EXTRUDE | INSET | SUBDIVIDE => {
            if faces.is_empty() {
                return Err(missing(codes::NO_FACES));
            }
            params.insert("faces".into(), faces.into());
        }
        LOOP => match <[_; 1]>::try_from(edges) {
            Ok([edge]) => {
                params.insert("edge".into(), edge.to_vec().into());
            }
            Err(_) => return Err(missing(codes::NOT_ONE_EDGE)),
        },
        DELETE | DELETE_COMPONENTS => {
            command = DELETE_COMPONENTS.to_owned();
            let edges: Vec<Vec<String>> = edges.into_iter().map(Vec::from).collect();
            params.insert("vertices".into(), vertices.into());
            params.insert("edges".into(), edges.into());
            params.insert("faces".into(), faces.into());
        }
        // The vertices of every picked component.
        _ => {
            let every = picked.iter().flat_map(|(_, shown)| shown.vertices.keys());
            let every: Vec<String> = every.map(ToString::to_string).collect();
            params.insert("vertices".into(), every.into());
        }
    }
    let (picked, _) = picked.ok_or_else(|| missing(codes::NO_COMPONENTS))?;
    params.insert("id".into(), picked.object.to_string().into());
    Ok(Intent { command, params })
}

/// `picked` without the components the mesh no longer has, and what is shown of the rest.
// shortcut: the highlight shows through what is in front of it, draw it with the mesh when the
// viewport can color single faces.
fn highlight(snapshot: &Snapshot, picked: &Picked) -> Result<(Picked, Shown)> {
    let mut kept = Picked {
        object: picked.object,
        components: BTreeSet::new(),
    };
    let mut shown = Shown {
        revision: snapshot.revision(),
        objects: vec![picked.object],
        highlight: Vec::new(),
        vertices: BTreeMap::new(),
        origins: Vec::new(),
    };
    let Some(mesh) = scene::mesh_of(snapshot, picked.object, &Limits::DEFAULT)? else {
        return Ok((kept, shown));
    };
    let matrix = scene::world_matrix(snapshot, picked.object)?;
    let vertex = |v: u32| mesh.vertices().get(v as usize);
    let mut show =
        |component: Component, corners: &[(ComponentId, Point3)], overlay: ProductOverlay| {
            shown.vertices.extend(corners.iter().copied());
            kept.components.insert(component);
            shown.highlight.push(overlay.colored(OverlayColor::Warning));
        };
    let wanted = |component: &Component| picked.components.contains(component);
    for (id, position) in mesh.vertices() {
        let component = Component::Vertex(*id);
        if wanted(&component) {
            let at = matrix.point(position);
            let dot = mark(at, VERTEX_MARK.0, VERTEX_MARK.1);
            show(component, &[(*id, at)], dot);
        }
    }
    let edges = picked
        .components
        .iter()
        .any(|c| matches!(c, Component::Edge(_)))
        .then(|| mesh.edges().all);
    for [a, b] in edges.into_iter().flatten() {
        if let (Some((a, from)), Some((b, to))) = (vertex(a), vertex(b)) {
            let component = Component::Edge([*a.min(b), *a.max(b)]);
            if wanted(&component) {
                let (from, to) = (matrix.point(from), matrix.point(to));
                show(
                    component,
                    &[(*a, from), (*b, to)],
                    ProductOverlay::Line { from, to },
                );
            }
        }
    }
    for (id, corners) in mesh.faces() {
        let component = Component::Face(*id);
        if wanted(&component) {
            let corners: Vec<(ComponentId, Point3)> = corners
                .iter()
                .filter_map(|v| vertex(*v))
                .map(|(id, p)| (*id, matrix.point(p)))
                .collect();
            let ring = corners.iter().map(|(_, p)| *p).collect();
            show(
                component,
                &corners,
                ProductOverlay::Fill { rings: vec![ring] },
            );
        }
    }
    Ok((kept, shown))
}

/// What is shown of the selected `objects`; `None` without any.
fn origins(snapshot: &Snapshot, objects: &[ObjectId]) -> Result<Option<Shown>> {
    let origins = objects
        .iter()
        .map(|id| Ok(scene::world_matrix(snapshot, *id)?.point(&Point3::origin())))
        .collect::<Result<Vec<Point3>>>()?;
    Ok((!origins.is_empty()).then(|| Shown {
        revision: snapshot.revision(),
        objects: objects.to_vec(),
        highlight: Vec::new(),
        vertices: BTreeMap::new(),
        origins,
    }))
}

/// The command that moves what is `shown` by `way` in the scene.
fn move_intent(snapshot: &Snapshot, shown: &Shown, way: Vector3) -> Result<Intent> {
    let names = |ids: Vec<String>, name: &str, command: &str, way: Vector3| {
        Intent::new(command)
            .with(name, ids)
            .with("translation", vec![way.x, way.y, way.z])
    };
    if !shown.origins.is_empty() {
        let ids = shown.objects.iter().map(ToString::to_string).collect();
        return Ok(names(ids, "objects", MOVE_OBJECTS, way));
    }
    let object = shown.objects.first().copied();
    let object = object.ok_or_else(|| Error::new(codes::NO_COMPONENTS))?;
    let ids = shown.vertices.keys().map(ToString::to_string).collect();
    // The command takes the way in the coordinates of the object.
    let way = scene::world_matrix(snapshot, object)?
        .inverse()?
        .vector(&way);
    Ok(names(ids, "vertices", MOVE, way).with("id", object.to_string()))
}

/// The edges that a drag moves: those at the vertices of `shown`, or every one of its objects
/// and of what is below them.
// shortcut: a drag shows edges and the faces follow on release, draw the moved mesh when the
// viewport can show an object that is not in the document yet.
fn moving_edges(snapshot: &Snapshot, shown: &Shown) -> Result<Vec<[(Point3, bool); 2]>> {
    let whole = !shown.origins.is_empty();
    let objects = if whole {
        scene::with_descendants(snapshot, shown.objects.iter().copied())?
    } else {
        shown.objects.clone()
    };
    let mut out = Vec::new();
    for object in objects {
        let Some(mesh) = scene::mesh_of(snapshot, object, &Limits::DEFAULT)? else {
            continue;
        };
        let matrix = scene::world_matrix(snapshot, object)?;
        let end = |v: u32| {
            let (id, p) = mesh.vertices().get(v as usize)?;
            Some((matrix.point(p), whole || shown.vertices.contains_key(id)))
        };
        let edges = mesh.edges().all.into_iter();
        out.extend(
            edges
                .filter_map(|[a, b]| Some([end(a)?, end(b)?]))
                .filter(|[(_, a), (_, b)]| *a || *b)
                .take(MAX_DRAGGED_EDGES.saturating_sub(out.len())),
        );
    }
    Ok(out)
}

/// The height of the part of the plane through the target that `camera` sees.
fn view_height(camera: &ViewFrame) -> f64 {
    match camera.projection() {
        Projection::Perspective { vertical_fov } => {
            2.0 * (vertical_fov / 2.0).tan() * (camera.target() - camera.eye()).norm()
        }
        Projection::Orthographic { height } => height,
    }
}

impl Interaction for MeshInteraction {
    fn pointer(&mut self, cx: &InteractionContext<'_>, event: &PointerEvent) -> bool {
        let (Some(at), Some(pixels_per_unit)) = (event.model, event.pixels_per_unit) else {
            return false;
        };
        let pointer = Pointer {
            camera: *cx.camera(),
            at,
            pixels_per_unit,
        };
        self.height = Some(pixels_per_unit * view_height(cx.camera()));
        if event.kind == PointerKind::Press {
            self.grabbed = false;
        }
        if self.drag(cx, &pointer, event)
            || self.band(cx, &pointer, event)
            || (self.grabbed && event.kind != PointerKind::Move)
        {
            return true;
        }
        if self.mode == Mode::Object
            || event.kind != PointerKind::Click
            || event.button != Some(PointerButton::Primary)
        {
            return false;
        }
        let Ok(document) = cx.document() else {
            return false;
        };
        let (add, toggle) = (event.modifiers.shift, event.modifiers.command);
        // More components come from the object that has some.
        let only = self
            .picked
            .as_ref()
            .filter(|_| add || toggle)
            .map(|p| p.object);
        // An object that cannot be read is not drawn either: there is nothing to pick.
        let hit = pick(&document.snapshot(), &pointer, self.mode, only).unwrap_or_default();
        let hit = hit.map(|(object, component)| (object, vec![component]));
        self.pick(cx, hit, add, toggle);
        true
    }

    fn frame(&mut self, cx: &InteractionContext<'_>) {
        self.typing = [self.typing[1], false];
        self.refresh(cx);
        self.handles = self.show_handles(cx);
        self.handles.extend(self.show_band(cx));
    }

    fn dynamic(&mut self, _: &InteractionContext<'_>, _: &DynamicEvent) {}

    fn handles(&self, command: &str) -> bool {
        // Escape first drops the picked components, then the shell clears the selection.
        command == SELECT_CLEAR
            && (self.picked.is_some() || self.drag.is_some() || self.band.is_some())
    }

    fn line(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        let command = match &action {
            LineAction::Submit(text) => text.trim(),
            LineAction::Invoke(intent) => &intent.command,
            _ => "",
        };
        if command == SELECT_CLEAR {
            // Escape during a drag ends the drag only.
            if !self.abandon() {
                self.set_picked(None);
            }
            return Ok(());
        }
        if self.line.active().is_none()
            && let Some((mode, ..)) = MODES.iter().find(|(_, id, ..)| *id == command)
        {
            self.mode = *mode;
            self.set_picked(None);
            return Ok(());
        }
        self.refresh(cx);
        self.step(cx, action)
    }

    fn input_changed(&mut self, _: &InteractionContext<'_>, _: &str) -> Option<LineAction> {
        self.typing[1] = true;
        None
    }

    fn key(&mut self, _: &InteractionContext<'_>, input: &KeyInput) -> KeyReply {
        let Some(text) = &input.text else {
            return KeyReply::Pass;
        };
        // At a prompt a digit is the start of an answer.
        if self.line.active().is_none()
            && !self.typing.contains(&true)
            && let Some((mode, ..)) = MODES.iter().find(|(_, _, key, _)| text.chars().eq([*key]))
        {
            self.mode = *mode;
            self.set_picked(None);
            return KeyReply::Consumed;
        }
        self.typing[1] = true;
        KeyReply::Pass
    }

    fn output(&self) -> InteractionOutput {
        let active = self.line.active();
        let options = MODES
            .iter()
            .filter(|_| active.is_none())
            .map(|(mode, id, key, label)| OptionControl {
                id: (*id).into(),
                label: label.message_id.into(),
                shortcut: Some(*key),
                tooltip: None,
                selected: *mode == self.mode,
            })
            .collect();
        InteractionOutput {
            status: LineStatus::of(&self.line, false),
            prompt: active.and_then(|s| s.prompt()).cloned(),
            options: PromptControls {
                options,
                parameters: Vec::new(),
            },
            overlays: self
                .shown
                .as_ref()
                .filter(|_| self.drag.is_none())
                .into_iter()
                .flat_map(|s| &s.highlight)
                .chain(&self.handles)
                .cloned()
                .collect(),
            inline_arguments: true,
            history: self.files.clone(),
            ..InteractionOutput::default()
        }
    }
}
