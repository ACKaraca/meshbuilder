//! The controller of the viewport and the command line.
//!
//! The options strip and the keys `1` to `4` choose what a click picks: objects, vertices, edges
//! or faces. The picked components belong to one object, which is the selected one. A drag over
//! the picture picks a [region](crate::region).
//!
//! A tool of a button, a menu or a key starts on what is picked and shows its result at once
//! ([`session`](crate::session)): the pointer, typed numbers and the settings panel change it, a
//! click or Enter takes it, and Escape or the secondary button leaves everything as it was. The
//! handles in the middle of what is picked do the same for moving, turning and scaling.

use std::collections::{BTreeMap, BTreeSet};

use arc_app::commands::{SELECT_CLEAR, SELECT_SET};
use arc_app::shell::{
    ContextEntry, Interaction, InteractionContext, InteractionOutput, KeyInput, KeyReply,
    ViewRequest,
};
use arc_base::math::Point3;
use arc_base::{ObjectId, Result};
use arc_command::line::parse_line;
use arc_command::prompt::{Accept, Prompt};
use arc_command::{CommandLine, LineStep, Outcome, Registry, Submitted, Target};
use arc_doc::Snapshot;
use arc_geom::view::{Projection, ViewFrame};
use arc_gpu::{Light, Look};
use arc_ui::egui::{CursorIcon, PointerButton};
use arc_ui::hooks::OverlayColor;
use arc_ui::{
    DynamicEvent, Intent, LineAction, LineStatus, OptionControl, PointerEvent, PointerKind,
    ProductOverlay, PromptControls,
};
use meshbuilder_commands::tool::Tool;
use meshbuilder_commands::tools::tools;
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_model::animation::world_matrix_at;
use meshbuilder_model::operation::Selection;
use meshbuilder_model::scene::SceneObject;
use meshbuilder_model::sculpt::Brush;
use serde_json::{Map, Value};

use crate::brush;
use crate::cutting::{self, Cut};
use crate::focus::{self, Focus, WORLD, converted, mesh_of, of_components, of_objects};
use crate::gizmo::{AXES, Gizmo, Handle, Verb};
use crate::live::{Display, Edited, Live};
use crate::pick::{Component, Mode, Pointer, Scene, pick};
use crate::picture::{DAYLIGHT, PICTURE, SEQUENCE};
use crate::playing::{Following, Recording};
use crate::region::{Region, pick_region};
use crate::sculpt::Sculpting;
use crate::session::{Hold, Session, Snap, Subject};
use crate::shortcuts;
use crate::tooling::Last;

/// The commands on a file: the shell asks for it, and they run in its folder.
pub(crate) const FILES: [&str; 4] = [EXPORT_MESH, IMPORT_MESH, PICTURE, SEQUENCE];

/// A press that stays within this many pixels is a click and moves nothing.
const DRAG_THRESHOLD: f64 = 4.0;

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

/// What the handles do: the text that chooses it and its label.
const VERBS: [(Verb, &str, Message); 3] = [
    (
        Verb::Move,
        "handles.move",
        Message {
            message_id: "mb-ui-handles-move",
        },
    ),
    (
        Verb::Rotate,
        "handles.rotate",
        Message {
            message_id: "mb-ui-handles-rotate",
        },
    ),
    (
        Verb::Scale,
        "handles.scale",
        Message {
            message_id: "mb-ui-handles-scale",
        },
    ),
];

/// The texts that choose how the viewport draws the meshes.
pub const DISPLAYS: [(Display, &str); 5] = [
    (Display::Edges, "display.edges"),
    (Display::Surface, "display.surface"),
    (Display::Lit, "display.lit"),
    (Display::Wire, "display.wire"),
    (Display::XRay, "display.xray"),
];

/// The text of a message identifier in a language.
pub type Names = fn(&str, &str) -> String;

/// How a drag snaps: the text that switches it and its label.
const SNAPS: [(Snap, &str, Message); 2] = [
    (
        Snap::Step,
        "snap.step",
        Message {
            message_id: "mb-ui-snap-step",
        },
    ),
    (
        Snap::Vertex,
        "snap.vertex",
        Message {
            message_id: "mb-ui-snap-vertex",
        },
    ),
];

/// The option that carries what lies around along when components move.
const SOFT: (&str, char, Message) = (
    "edit.soft",
    'o',
    Message {
        message_id: "mb-ui-soft",
    },
);

/// The option that puts the handles along the axes of the object.
const OWN_AXES: (&str, Message) = (
    "axes.own",
    Message {
        message_id: "mb-ui-axes-own",
    },
);

/// The options that hold a running drag to an axis, and those that end it.
const HOLDS: [(&str, Message); 3] = [
    (
        "hold.x",
        Message {
            message_id: "mb-ui-hold-x",
        },
    ),
    (
        "hold.y",
        Message {
            message_id: "mb-ui-hold-y",
        },
    ),
    (
        "hold.z",
        Message {
            message_id: "mb-ui-hold-z",
        },
    ),
];
const TAKE: (&str, Message) = (
    "tool.take",
    Message {
        message_id: "mb-ui-take",
    },
);
const LEAVE: (&str, Message) = (
    "tool.leave",
    Message {
        message_id: "mb-ui-leave",
    },
);
const PROMPT: Message = Message {
    message_id: "mb-ui-prompt",
};

/// A rectangle being dragged in a component mode: the pixels and the places of its corners.
#[derive(Debug)]
struct Band {
    from: ([f64; 2], Point3),
    to: ([f64; 2], Point3),
    /// It went farther than a click.
    drawn: bool,
}

/// What a [`Focus`] was made from: the revision, the frame, the mode, the objects and the count of picks.
type Stamp = (u64, i32, Mode, Vec<ObjectId>, u64);

/// The controller of one tab.
#[derive(Debug)]
pub struct MeshInteraction {
    pub(crate) registry: Registry,
    pub(crate) tools: Vec<Tool>,
    pub(crate) live: Live,
    line: CommandLine,
    pub(crate) mode: Mode,
    /// The object whose components are picked; `None` in object mode.
    pub(crate) object: Option<ObjectId>,
    pub(crate) picked: Selection,
    /// Counts the changes of `picked`.
    picks: u64,
    /// The picks that were last drawn: the revision and `picks`.
    pub(crate) shown_picks: Option<(u64, u64)>,
    /// What is picked and where; the stamp says from what it was made.
    focus: Option<(Stamp, Option<Focus>)>,
    /// The meshes at a revision and a frame, for picking.
    scene: Option<((u64, i32, Mode), Scene)>,
    pub(crate) session: Option<Session>,
    pub(crate) last: Option<Last>,
    /// The running tool has to be shown again.
    pub(crate) dirty: bool,
    /// A click took the result; it is committed at the end of the frame.
    take: bool,
    /// The pointer moved over the view since the tool started.
    pub(crate) moved: bool,
    /// A handle was pressed: its drag starts at the end of the frame.
    pressed: Option<([f64; 2], Pointer, Handle)>,
    pub(crate) pointer: Option<Pointer>,
    hot: Option<Handle>,
    band: Option<Band>,
    /// The last press belonged to a tool, a handle or a rectangle, so the click that may follow
    /// is not a pick.
    grabbed: bool,
    /// The height of the viewport in pixels, known from the first pointer event on.
    height: Option<f64>,
    /// The next tool was started with a key over the viewport: the pointer has the value at once.
    over_view: bool,
    /// The command of the key, started at the end of the frame.
    next: Option<Intent>,
    handles: Verb,
    pub(crate) names: Names,
    pub(crate) snap: Snap,
    pub(crate) own_axes: bool,
    overlays: Vec<ProductOverlay>,
    /// The command line held text in the last frame, and in this one so far: keys belong to it.
    typing: [bool; 2],
    /// A text field had the keyboard in the frame before the last and in the last one.
    text_focus: [bool; 2],
    /// The pointer moved in the view since a text field got the keyboard.
    back_in_view: bool,
    pub(crate) view: Option<ViewRequest>,
    /// The brush, while one is taken up.
    pub(crate) sculpting: Option<Sculpting>,
    /// The brush as it was laid down.
    pub(crate) brush: Brush,
    /// The parameters of a stroke that ended, taken at the end of the frame.
    pub(crate) stroke: Option<Map<String, Value>>,
    /// Moving components carries what lies around along, as far as the last tool did.
    pub(crate) soft: bool,
    pub(crate) soft_radius: Option<Value>,
    /// The files read and written, shown above the command line.
    pub(crate) files: Vec<String>,
    /// The frame that was drawn last.
    pub(crate) frame: Option<i32>,
    /// The camera the viewport looks through.
    pub(crate) following: Option<Following>,
    /// The pictures of a sequence that are still to be taken.
    pub(crate) recording: Option<Recording>,
}

impl MeshInteraction {
    /// A controller in object mode that runs the commands of `registry` and shows what is not in
    /// the document through `live`. New objects get their names from `names`.
    #[must_use]
    pub fn new(registry: Registry, live: Live, names: Names) -> Self {
        Self {
            names,
            registry,
            tools: tools(),
            live,
            line: CommandLine::new(),
            mode: Mode::Object,
            object: None,
            picked: Selection::default(),
            picks: 0,
            shown_picks: None,
            focus: None,
            scene: None,
            session: None,
            last: None,
            dirty: false,
            take: false,
            moved: false,
            pressed: None,
            pointer: None,
            hot: None,
            band: None,
            grabbed: false,
            height: None,
            over_view: false,
            next: None,
            handles: Verb::Move,
            snap: Snap::Off,
            own_axes: false,
            overlays: Vec::new(),
            typing: [false; 2],
            text_focus: [true; 2],
            back_in_view: false,
            view: None,
            sculpting: None,
            brush: Brush::default(),
            stroke: None,
            soft: false,
            soft_radius: None,
            files: Vec::new(),
            frame: None,
            following: None,
            recording: None,
        }
    }

    pub(crate) fn set_picked(&mut self, object: Option<ObjectId>, picked: Selection) {
        self.object = object;
        self.picked = picked;
        self.picks = self.picks.wrapping_add(1);
    }

    /// Changes what a click picks; what is picked becomes the components of the new kind there.
    pub(crate) fn set_mode(&mut self, cx: &InteractionContext<'_>, mode: Mode) {
        self.cancel(cx);
        self.lay_down(cx);
        self.band = None;
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        let mesh = |object| Some((object, mesh_of(&cx.document().ok()?.snapshot(), object)?));
        let picked = match self.object.and_then(mesh) {
            Some((object, mesh)) if mode != Mode::Object => {
                (Some(object), converted(&mesh, &self.picked, mode))
            }
            _ => (None, Selection::default()),
        };
        self.set_picked(picked.0, picked.1);
    }

    /// Takes the pick of `hit`: it replaces what is picked, adds to it or toggles.
    fn take(&mut self, hit: Option<(ObjectId, Vec<Component>)>, add: bool, toggle: bool) {
        let extend = add || toggle;
        let Some((object, components)) = hit else {
            if !extend {
                self.set_picked(self.object, Selection::default());
            }
            return;
        };
        let mut picked = if extend && self.object == Some(object) {
            std::mem::take(&mut self.picked)
        } else {
            Selection::default()
        };
        fn put<T: Ord>(set: &mut BTreeSet<T>, item: T, toggle: bool) {
            if !(toggle && set.remove(&item)) {
                set.insert(item);
            }
        }
        for component in components {
            match component {
                Component::Vertex(id) => put(&mut picked.vertices, id, toggle),
                Component::Edge(ends) => put(&mut picked.edges, ends, toggle),
                Component::Face(id) => put(&mut picked.faces, id, toggle),
            }
        }
        self.set_picked(Some(object), picked);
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

    /// The meshes of the document, prepared for picking.
    // shortcut: one change prepares every mesh again, keep those that did not change when large
    // scenes make the first pick after an edit slow.
    fn scene(&mut self, snapshot: &Snapshot) -> &Scene {
        let stamp = (snapshot.revision(), self.live.frame(), self.mode);
        let old = self.scene.take().filter(|(of, _)| *of == stamp);
        let (_, scene) = self.scene.insert(
            // An object that cannot be read is not drawn either: there is nothing to pick.
            old.unwrap_or_else(|| {
                let scene = Scene::read(snapshot, self.mode, stamp.1);
                (stamp, scene.unwrap_or_default())
            }),
        );
        scene
    }

    /// Brings the picks up to the document and the selection, and finds their place.
    fn refresh(&mut self, cx: &InteractionContext<'_>) {
        let Ok(document) = cx.document() else {
            return;
        };
        let snapshot = document.snapshot();
        if self.mode != Mode::Object && self.session.is_none() {
            let one = match cx.selection() {
                [one] => Some(*one),
                _ => None,
            };
            let one = one.filter(|id| {
                SceneObject::of(&snapshot, *id).is_ok_and(|object| object.mesh.is_some())
            });
            if self.object != one {
                self.set_picked(one, Selection::default());
            }
        }
        let objects = match self.object {
            Some(object) => vec![object],
            None => cx.selection().to_vec(),
        };
        let frame = self.live.frame();
        let stamp = (snapshot.revision(), frame, self.mode, objects, self.picks);
        if self.focus.as_ref().is_some_and(|(of, _)| *of == stamp) {
            return;
        }
        if self.mode == Mode::Object {
            let focus = of_objects(&snapshot, &stamp.3, frame);
            self.focus = Some((stamp, focus));
            return;
        }
        let found = self.object.and_then(|object| {
            let mesh = mesh_of(&snapshot, object)?;
            let world = world_matrix_at(&snapshot, object, f64::from(frame)).ok()?;
            // Components an undo took away are no longer picked.
            let kept = self.picked.clone().kept(&mesh);
            let focus = of_components(&mesh, &world, &kept);
            Some((kept, focus))
        });
        let (kept, focus) = found.unwrap_or_default();
        self.picked = kept;
        self.focus = Some((stamp, focus));
    }

    /// Hands what is picked to the extractor, which draws it.
    fn show_picks(&mut self, cx: &InteractionContext<'_>, revision: u64) {
        let now = Some((revision, self.picks));
        if self.session.is_some() || self.shown_picks == now {
            return;
        }
        self.shown_picks = now;
        let edited = self.object.map(|object| Edited {
            object,
            mode: self.mode,
            picked: self.picked.clone(),
        });
        let before = self.live.edited().map(|e| e.object);
        if self.live.set_edited(edited) {
            let mut objects: Vec<ObjectId> = before.into_iter().chain(self.object).collect();
            objects.dedup();
            cx.ask_extraction(&objects);
        }
    }

    /// Shows the running tool with the settings it has now.
    fn show_session(&mut self, cx: &InteractionContext<'_>) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let Ok(document) = cx.document() else {
            return;
        };
        let pointer = self.current_pointer(cx);
        let snapshot = document.snapshot();
        let target = (self.snap == Snap::Vertex)
            .then(|| self.snap_target(&snapshot, &pointer))
            .flatten();
        let snap = self.snap;
        let Some(session) = &mut self.session else {
            return;
        };
        // A tool started from a button follows from where the pointer comes into the view.
        if self.moved {
            session.follow(&pointer, snap, target);
        }
        let shown = session.preview(&snapshot, &self.live);
        session.problem = shown.as_ref().err().map(Into::into);
        let objects = match &session.subject {
            Subject::Mesh { mesh, .. } => {
                if shown.is_err() {
                    self.live.set_mesh(*mesh, None);
                }
                focus::users(&snapshot, *mesh)
            }
            Subject::Objects { ids, .. } => {
                meshbuilder_model::scene::with_descendants(&snapshot, ids.iter().copied())
                    .unwrap_or_default()
            }
        };
        cx.ask_extraction(&objects);
    }

    /// The vertex under the pointer that the running tool does not move.
    fn snap_target(&mut self, snapshot: &Snapshot, pointer: &Pointer) -> Option<Point3> {
        let (moving, ids) = match &self.session.as_ref()?.subject {
            Subject::Mesh {
                object,
                base,
                picked,
                ..
            } => {
                let vertices = picked.vertex_indices(base).into_iter();
                let ids: BTreeSet<_> = vertices
                    .filter_map(|v| base.vertices().get(v as usize))
                    .map(|(id, _)| *id)
                    .collect();
                (vec![*object], Some(ids))
            }
            Subject::Objects { ids, .. } => {
                let below =
                    meshbuilder_model::scene::with_descendants(snapshot, ids.iter().copied());
                (below.unwrap_or_default(), None)
            }
        };
        self.scene(snapshot).vertex_near(pointer, |object, vertex| {
            moving.contains(&object) && ids.as_ref().is_none_or(|ids| ids.contains(&vertex))
        })
    }

    /// The pointer, or the middle of the view before the first event over it.
    fn current_pointer(&self, cx: &InteractionContext<'_>) -> Pointer {
        let camera = *cx.camera();
        // Before the pointer was over the view its height is unknown; typed values do not need it.
        let height = self.height.unwrap_or(600.0);
        Pointer {
            camera,
            at: self.pointer.map_or(camera.target(), |p| p.at),
            pixels_per_unit: height / view_height(&camera),
            through: self.live.display().shows_behind(),
        }
    }

    /// The handles where they stand; none while a tool runs.
    fn gizmo(&self, read_only: bool) -> Option<Gizmo> {
        let busy = self.session.is_some() || self.sculpting.is_some();
        if busy || self.band.as_ref().is_some_and(|b| b.drawn) || read_only {
            return None;
        }
        let focus = self.focus.as_ref()?.1.as_ref()?;
        let own = self.own_axes || self.handles == Verb::Scale;
        Some(Gizmo {
            verb: self.handles,
            center: focus.center,
            axes: if own { focus.own_axes } else { WORLD },
        })
    }

    /// Follows the pointer while a tool runs: whether `event` belongs to the tool.
    fn steer(&mut self, cx: &InteractionContext<'_>, event: &PointerEvent) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        if let Some(done) = self.pointer.and_then(|p| session.draw(event, &p)) {
            (self.moved, self.dirty) = (true, true);
            self.take |= done;
            self.grabbed |= event.kind == PointerKind::Press;
            return event.kind != PointerKind::Move;
        }
        self.moved |= event.kind == PointerKind::Move;
        self.dirty |= event.kind == PointerKind::Move && !session.fixed;
        match (event.kind, event.button) {
            (PointerKind::Move, _) => session.held,
            (PointerKind::Press, Some(PointerButton::Primary)) => {
                self.grabbed = true;
                true
            }
            (PointerKind::Release, Some(PointerButton::Primary)) => {
                self.take |= session.held || self.grabbed;
                true
            }
            (PointerKind::Press, Some(PointerButton::Secondary)) => {
                self.cancel(cx);
                self.grabbed = true;
                true
            }
            _ => false,
        }
    }

    /// Follows a press on a handle: whether `event` belongs to one.
    fn handle(
        &mut self,
        cx: &InteractionContext<'_>,
        pointer: &Pointer,
        event: &PointerEvent,
    ) -> bool {
        match event.kind {
            PointerKind::Press if event.button == Some(PointerButton::Primary) => {
                let gizmo = self.gizmo(cx.read_only());
                self.pressed = gizmo
                    .and_then(|g| g.at(pointer))
                    .map(|handle| (event.pixel, *pointer, handle));
                self.grabbed = self.pressed.is_some();
                self.grabbed
            }
            PointerKind::Move => {
                let Some((from, start, handle)) = self.pressed else {
                    let gizmo = self.gizmo(cx.read_only());
                    self.hot = gizmo.and_then(|g| g.at(pointer));
                    return false;
                };
                let [x, y] = [0, 1].map(|i| event.pixel[i] - from[i]);
                if x.hypot(y) > DRAG_THRESHOLD {
                    self.pressed = None;
                    // Nothing to report: the handles stand only where a tool can start.
                    let _ = self.grab(cx, handle, &start);
                }
                true
            }
            PointerKind::Release => self.pressed.take().is_some(),
            _ => false,
        }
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
        let (from, drawn) = (band.from.1, band.drawn);
        self.band = None;
        if !drawn {
            return true;
        }
        self.grabbed = true;
        let (add, toggle) = (event.modifiers.shift, event.modifiers.command);
        // More components come from the object that has some.
        let only = (add || toggle) && !self.picked.is_empty();
        let (first, mode) = (self.object, self.mode);
        let corners = pointer.on_screen(&from).zip(pointer.on_screen(&pointer.at));
        let hit = corners.and_then(|(from, to)| {
            let snapshot = cx.document().ok()?.snapshot();
            let region = Region::new(from, to);
            pick_region(self.scene(&snapshot), pointer, &region, mode, first, only)
        });
        self.pick(cx, hit, add, toggle);
        true
    }

    /// The rectangle being dragged.
    fn show_band(&self, camera: &ViewFrame) -> Vec<ProductOverlay> {
        let Some(band) = self.band.as_ref().filter(|b| b.drawn) else {
            return Vec::new();
        };
        let (from, to) = (band.from.1, band.to.1);
        let across = camera.right() * (to - from).dot(&camera.right());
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

    /// The axis a running drag is held to and its value.
    fn show_value(&self, cx: &InteractionContext<'_>) -> Vec<ProductOverlay> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        let pointer = self.current_pointer(cx);
        let mut out = session.cut.as_ref().map_or_else(Vec::new, Cut::overlays);
        let held = session.hold.map(|h| (h.axis, h.plane));
        for (index, (axis, (_, color))) in session.axes.iter().zip(AXES).enumerate() {
            let shown = held.is_some_and(|(axis, plane)| (axis == index) != plane);
            if let (true, Some(pixel)) = (shown, pointer.pixel_at(&session.center)) {
                let way = axis * (pixel * 2000.0);
                let points = vec![session.center - way, session.center + way];
                let path = ProductOverlay::Path {
                    points,
                    dashed: true,
                };
                out.push(path.colored(OverlayColor::Rgba(color)));
            }
        }
        if !session.shown.is_empty() {
            let number = |(value, unit): &(f64, &str)| {
                let text = format!("{value:.3}");
                let text = text.replace('.', &cx.decimal_separator().to_string());
                format!("{text} {unit}").trim_end().to_owned()
            };
            let texts: Vec<String> = session.shown.iter().map(number).collect();
            out.push(ProductOverlay::Label {
                at: if self.pointer.is_some() {
                    pointer.at
                } else {
                    session.center
                },
                text: texts.join("; "),
            });
        }
        out
    }

    /// Runs a typed command that is no tool on the command line, which asks for what is missing.
    fn step(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        let localized = BTreeMap::new();
        let mut intent = None;
        let step = match &action {
            LineAction::Submit(text) if self.line.active().is_none() => {
                match parse_line(&self.registry, &localized, text)? {
                    Some(parsed) => start(intent.insert(Intent {
                        command: parsed.invoke_as,
                        params: parsed.params,
                    })),
                    None => return Ok(()),
                }
            }
            LineAction::Submit(text) => LineStep::Submit(text),
            LineAction::Invoke(intent) | LineAction::CancelThen(intent) => start(intent),
            LineAction::Repeat => LineStep::Repeat,
            LineAction::Back => LineStep::Back,
            LineAction::Cancel => {
                self.line.cancel();
                return Ok(());
            }
            LineAction::ClearInput => return Ok(()),
        };
        if let LineStep::Start { command, preset } = &step {
            // The shell asks for the file of an import, export or picture.
            if FILES.contains(command) && !preset.contains_key("path") {
                self.line.cancel();
                cx.ask(Intent {
                    command: (*command).to_owned(),
                    params: preset.clone(),
                });
                return Ok(());
            }
            let (command, preset) = ((*command).to_owned(), preset.clone());
            if !self.asks(&command, &preset) {
                self.line.cancel();
                let over_view = std::mem::take(&mut self.over_view);
                return self.start(cx, &command, preset, over_view);
            }
        }
        let document = cx.document()?;
        let registry = self.registry.clone();
        let target = Target {
            registry: &registry,
            document,
            session: cx.session(),
            selection: cx.selection(),
            localized: &localized,
            // Every run gets a seed of its own.
            seed: 0,
        };
        let mut line = std::mem::take(&mut self.line);
        let submitted = line.drive(&target, step, &mut |invocation| -> Result<Outcome> {
            let params = match invocation.params {
                Value::Object(params) => params,
                _ => Map::new(),
            };
            self.run(cx, &invocation.command, params)
        });
        self.line = line;
        match submitted? {
            Submitted::Rejected { error, .. } => Err(error),
            _ => Ok(()),
        }
    }

    /// Whether the command line has to ask for a parameter of `command`: one that is required and
    /// neither given nor known from what is picked.
    fn asks(&self, command: &str, params: &Map<String, Value>) -> bool {
        if crate::session::verb_of(command).is_some() {
            return false;
        }
        let Some(spec) = self.registry.get(command) else {
            return true;
        };
        let required = spec.params_schema().get("required");
        let required = required.and_then(Value::as_array);
        required
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|name| !params.contains_key(name))
    }

    /// Carries out an option of the strip: whether `text` is one.
    fn option(&mut self, cx: &InteractionContext<'_>, text: &str) -> Result<bool> {
        if let Some((mode, ..)) = MODES.iter().find(|(_, id, ..)| *id == text) {
            self.set_mode(cx, *mode);
        } else if let Some((verb, ..)) = VERBS.iter().find(|(_, id, _)| *id == text) {
            self.handles = *verb;
        } else if let Some((snap, ..)) = SNAPS.iter().find(|(_, id, _)| *id == text) {
            let on = self.snap == *snap;
            self.snap = if on { Snap::Off } else { *snap };
            self.dirty = true;
        } else if let Some((display, _)) = DISPLAYS.iter().find(|(_, id)| *id == text) {
            self.live.set_display(*display);
            let objects = meshbuilder_model::scene::objects(&cx.document()?.snapshot())?;
            cx.ask_extraction(&objects.into_keys().collect::<Vec<_>>());
        } else if text == OWN_AXES.0 {
            self.own_axes = !self.own_axes;
        } else if let Some(axis) = HOLDS.iter().position(|(id, _)| *id == text) {
            self.hold(Hold { axis, plane: false });
        } else if text == SOFT.0 {
            self.soft = !self.soft;
        } else if let Some(brush) = brush::brush_of(text) {
            self.take_up(cx, brush)?;
        } else if text == brush::DONE.0 {
            self.lay_down(cx);
        } else if self.scene_option(cx, text)? {
            return Ok(true);
        } else if let Some(done) = self.view_option(cx, text)? {
            return Ok(done);
        } else if text == TAKE.0 {
            self.commit(cx)?;
        } else if text == LEAVE.0 {
            self.cancel(cx);
        } else if text == cutting::BACK {
            self.draw_back();
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// Takes back the last click of a drawn line.
    pub(crate) fn draw_back(&mut self) {
        if let Some(session) = self.session.as_mut().filter(|_| !self.typing[0]) {
            session.draw_back();
            self.dirty = true;
        }
    }

    fn hold(&mut self, hold: Hold) {
        if let Some(session) = &mut self.session {
            session.toggle_hold(hold);
            self.dirty = true;
        }
    }

    /// What the only letter in the command line stands for.
    fn lone_key(&mut self, text: &str) -> Option<LineAction> {
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return None;
        };
        if self.session.is_some() {
            return self.hold_key(letter).then_some(LineAction::ClearInput);
        }
        if self.line.active().is_some() {
            return None;
        }
        if self.brush_key(letter) {
            return Some(LineAction::ClearInput);
        }
        if letter == SOFT.1 && self.mode != Mode::Object {
            return Some(LineAction::Submit(SOFT.0.to_owned()));
        }
        if let Some((_, id, ..)) = MODES.iter().find(|(_, _, key, _)| *key == letter) {
            return Some(LineAction::Submit((*id).to_owned()));
        }
        shortcuts::command(letter, self.mode).map(LineAction::Invoke)
    }

    /// Holds the running tool to the axis of `letter`: whether it names one.
    fn hold_key(&mut self, letter: char) -> bool {
        let axes = ['x', 'y', 'z'];
        let axis = axes.iter().position(|a| letter.eq_ignore_ascii_case(a));
        let plane = letter.is_ascii_uppercase();
        axis.map(|axis| self.hold(Hold { axis, plane })).is_some()
    }

    /// The options of the strip: of the running tool, else the modes, the handles and snapping.
    fn options(&self) -> Vec<OptionControl> {
        let option = |id: &str, label: &Message, shortcut, selected| OptionControl {
            id: id.into(),
            label: label.message_id.into(),
            shortcut,
            tooltip: None,
            selected,
        };
        let snaps = SNAPS
            .iter()
            .map(|(snap, id, label)| option(id, label, None, *snap == self.snap));
        if let Some(session) = &self.session {
            let held = |axis| session.hold.is_some_and(|h| h.axis == axis && !h.plane);
            let holds = HOLDS.iter().zip(['x', 'y', 'z']).enumerate();
            let holds = holds.map(|(i, ((id, label), key))| option(id, label, Some(key), held(i)));
            let mut out: Vec<OptionControl> = Vec::new();
            if session.verb.is_some() {
                out.extend(holds);
            }
            match &session.cut {
                Some(cut) => out.extend(cut.options()),
                None => out.extend(snaps),
            }
            out.push(option(TAKE.0, &TAKE.1, None, false));
            out.push(option(LEAVE.0, &LEAVE.1, None, false));
            return out;
        }
        let modes = MODES
            .iter()
            .map(|(mode, id, key, label)| option(id, label, Some(*key), *mode == self.mode));
        let verbs = VERBS
            .iter()
            .map(|(verb, id, label)| option(id, label, None, *verb == self.handles));
        if let Some(sculpting) = &self.sculpting {
            return brush::options(sculpting);
        }
        let own = option(OWN_AXES.0, &OWN_AXES.1, None, self.own_axes);
        let soft =
            (self.mode != Mode::Object).then(|| option(SOFT.0, &SOFT.2, Some(SOFT.1), self.soft));
        let strip = modes.chain(verbs).chain([own]).chain(soft).chain(snaps);
        strip.collect()
    }
}

fn start(intent: &Intent) -> LineStep<'_> {
    LineStep::Start {
        command: &intent.command,
        preset: intent.params.clone(),
    }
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
            through: self.live.display().shows_behind(),
        };
        self.height = Some(pixels_per_unit * view_height(cx.camera()));
        self.pointer = Some(pointer);
        self.back_in_view = true;
        if event.kind == PointerKind::Press {
            self.grabbed = false;
        }
        if self.brush_pointer(cx, &pointer, event)
            || self.steer(cx, event)
            || (self.session.is_none()
                && (self.handle(cx, &pointer, event) || self.band(cx, &pointer, event)))
            || (self.grabbed && event.kind != PointerKind::Move)
        {
            return true;
        }
        if event.kind == PointerKind::DoubleClick && self.mode != Mode::Object {
            // The first click picked one component: an edge goes on to its loop, anything else to
            // the whole connected part. Nothing to report: without a pick nothing happens.
            let kind = if self.mode == Mode::Edge {
                "edge_loop"
            } else {
                "linked"
            };
            let _ = self.select(cx, &Map::from_iter([("kind".into(), kind.into())]));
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
        let extends = (add || toggle) && !self.picked.is_empty();
        let only = self.object.filter(|_| extends);
        let mode = self.mode;
        let scene = self.scene(&document.snapshot());
        let hit = pick(scene, &pointer, mode, only).unwrap_or_default();
        let hit = hit.map(|(object, component)| (object, vec![component]));
        self.pick(cx, hit, add, toggle);
        true
    }

    fn frame(&mut self, cx: &InteractionContext<'_>) {
        self.typing = [self.typing[1], false];
        let [writes, pressed] = self.live.take_text_focus().unwrap_or([true, false]);
        self.text_focus = [self.text_focus[1], writes];
        // A press in the view is followed by its release there, which sets this again.
        if pressed || self.text_focus == [false, true] {
            self.back_in_view = false;
        }
        if let Some(session) = &mut self.session
            && session.typed
            && !self.typing[0]
        {
            // The typed number was deleted: the pointer has the value again.
            session.typed = false;
            session.fixed = false;
            self.dirty = true;
        }
        self.show_frame(cx);
        self.refresh(cx);
        self.show_session(cx);
        let revision = cx.document().map_or(0, |d| d.snapshot().revision());
        self.show_picks(cx, revision);
        self.brush_frame(cx);
        let brush = self.sculpting.as_ref().map(Sculpting::form);
        self.live.set_form(brush.or_else(|| self.form(revision)));
        self.overlays = self.show_band(cx.camera());
        self.overlays.extend(self.show_value(cx));
        if let Some(gizmo) = self.gizmo(cx.read_only()) {
            let pointer = self.current_pointer(cx);
            self.overlays.extend(gizmo.overlays(&pointer, self.hot));
        }
        if let Some(sculpting) = &self.sculpting {
            self.overlays.extend(sculpting.overlays());
        }
    }

    fn advance(&mut self, cx: &InteractionContext<'_>) -> Result<bool> {
        let mut more = false;
        for request in self.live.take_requests() {
            more = true;
            self.answer(cx, request)?;
        }
        if let Some(intent) = self.next.take() {
            self.line(cx, LineAction::Invoke(intent))?;
            more = true;
        }
        more |= self.take_stroke(cx)?;
        more |= self.record(cx)?;
        if std::mem::take(&mut self.take) {
            // The last move of the pointer may have come with the release.
            self.show_session(cx);
            self.commit(cx)?;
            more = true;
        }
        Ok(more)
    }

    fn dynamic(&mut self, _: &InteractionContext<'_>, _: &DynamicEvent) {}

    fn handles(&self, command: &str) -> bool {
        // Escape first drops the picked components, then the shell clears the selection.
        let own = !self.picked.is_empty()
            || self.band.is_some()
            || self.sculpting.is_some()
            || self.recording.is_some();
        command == SELECT_CLEAR && own
    }

    fn line(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        let command = match &action {
            LineAction::Submit(text) => text.trim().to_owned(),
            LineAction::Invoke(intent) => intent.command.clone(),
            _ => String::new(),
        };
        if command == SELECT_CLEAR {
            if self.recording.take().is_some() {
                return Ok(());
            }
            if self.sculpting.is_some() {
                self.stop_brush(cx);
                return Ok(());
            }
            // Escape during a drag ends the drag only.
            if self.band.take().is_none_or(|b| !b.drawn) {
                self.set_picked(self.object, Selection::default());
            }
            return Ok(());
        }
        if self.line.active().is_none() && self.option(cx, &command)? {
            return Ok(());
        }
        let pointer = self.current_pointer(cx);
        if let Some(session) = &mut self.session {
            match &action {
                LineAction::Submit(text) => {
                    self.live.release_keys();
                    if !text.trim().is_empty() {
                        session.type_in(text, &pointer)?;
                    }
                    return self.commit(cx);
                }
                LineAction::Cancel => {
                    self.live.release_keys();
                    self.cancel(cx);
                    return Ok(());
                }
                LineAction::Back => {
                    self.draw_back();
                    return Ok(());
                }
                _ => {}
            }
        }
        self.refresh(cx);
        self.step(cx, action)
    }

    fn input_changed(&mut self, cx: &InteractionContext<'_>, text: &str) -> Option<LineAction> {
        // A key pressed beside the view lands in the line: it means the same as over the view,
        // unless the person went to the line to type and did not come back to the view: the line
        // keeps the keyboard after a command.
        if (!self.text_focus[0] || self.back_in_view)
            && let Some(action) = self.lone_key(text)
        {
            return Some(action);
        }
        self.typing[1] = true;
        let pointer = self.current_pointer(cx);
        if let Some(session) = &mut self.session
            && session.type_in(text, &pointer).is_ok()
        {
            session.fixed = true;
            session.typed = true;
            self.dirty = true;
        }
        None
    }

    fn key(&mut self, cx: &InteractionContext<'_>, input: &KeyInput) -> KeyReply {
        if self.typing.contains(&true) {
            return KeyReply::Pass;
        }
        let Some(text) = input.text.as_deref() else {
            let tab = input.key == Some(arc_ui::egui::Key::Tab) && self.session.is_none();
            if tab && self.line.active().is_none() {
                let mode = if self.mode == Mode::Object {
                    Mode::Face
                } else {
                    Mode::Object
                };
                self.set_mode(cx, mode);
                return KeyReply::Consumed;
            }
            return KeyReply::Pass;
        };
        let mut letters = text.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return KeyReply::Pass;
        };
        if self.session.is_some() {
            if self.hold_key(letter) {
                return KeyReply::Consumed;
            }
        } else if self.line.active().is_none() {
            if self.brush_key(letter) {
                return KeyReply::Consumed;
            }
            if letter == SOFT.1 && self.mode != Mode::Object {
                self.soft = !self.soft;
                return KeyReply::Consumed;
            }
            if let Some((mode, ..)) = MODES.iter().find(|(_, _, key, _)| *key == letter) {
                self.set_mode(cx, *mode);
                return KeyReply::Consumed;
            }
            if let Some(command) = shortcuts::command(letter, self.mode) {
                self.over_view = true;
                self.next = Some(command);
                return KeyReply::Consumed;
            }
        }
        self.typing[1] = true;
        KeyReply::Pass
    }

    fn context_menu(&self, cx: &InteractionContext<'_>) -> Vec<ContextEntry> {
        if self.grabbed || self.session.is_some() || self.sculpting.is_some() || cx.read_only() {
            return Vec::new();
        }
        shortcuts::menu(self.mode, &self.registry)
    }

    fn output(&self) -> InteractionOutput {
        let active = self.line.active();
        let mut status = LineStatus::of(&self.line, false);
        status.active |= self.session.is_some();
        // Enter without a text does nothing between tools.
        status.has_last = false;
        let session = self.session.as_ref();
        let cut = session.and_then(|s| s.cut.as_ref());
        // Undo takes back a click while there is one.
        status.answers += cut.map_or(0, Cut::clicks);
        let prompt = cut.map_or(PROMPT.message_id, Cut::prompt);
        let hot = self.hot.is_some() || self.pressed.is_some();
        InteractionOutput {
            status,
            prompt: match session {
                Some(_) => Some(Prompt::new("value", prompt, Accept::Expression)),
                None => active.and_then(|s| s.prompt()).cloned(),
            },
            options: PromptControls {
                options: if active.is_none() {
                    self.options()
                } else {
                    Vec::new()
                },
                parameters: Vec::new(),
            },
            overlays: self.overlays.clone(),
            inline_arguments: true,
            // The picked parts have their own color, which a tint of the object would hide.
            plain: self.mode != Mode::Object || self.sculpting.is_some(),
            // The outline says what is selected; the material stays to be seen.
            look: Look {
                tint: 0.25,
                light: if self.live.display() == Display::Lit {
                    DAYLIGHT
                } else {
                    Light::DEFAULT
                },
                ..Look::DEFAULT
            },
            history: self.files.clone(),
            pointer_icon: (hot && session.is_none()).then_some(CursorIcon::Grab),
            ..InteractionOutput::default()
        }
    }

    fn take_view(&mut self) -> Option<ViewRequest> {
        self.view.take()
    }

    fn closing(&mut self, cx: &InteractionContext<'_>) {
        self.cancel(cx);
        self.lay_down(cx);
        self.live.set_edited(None);
        self.live.set_form(None);
    }
}
