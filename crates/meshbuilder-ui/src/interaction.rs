//! The controller of the viewport and the command line.
//!
//! The options strip and the keys `1` to `4` choose what a click picks: objects, vertices, edges
//! or faces. The picked components belong to one object, which is the selected one, and a face
//! command that names neither an object nor faces acts on them.

use std::collections::{BTreeMap, BTreeSet};

use arc_app::commands::{SELECT_CLEAR, SELECT_SET};
use arc_app::shell::{Interaction, InteractionContext, InteractionOutput, KeyInput, KeyReply};
use arc_base::math::Point3;
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::line::parse_line;
use arc_command::{CommandLine, Invocation, LineStep, Outcome, Registry, Submitted, Target};
use arc_doc::Snapshot;
use arc_ui::egui::PointerButton;
use arc_ui::hooks::{HAlign, LabelSize, OverlayColor, VAlign};
use arc_ui::{
    DynamicEvent, Intent, LineAction, LineStatus, OptionControl, PointerEvent, PointerKind,
    ProductOverlay, PromptControls,
};
use meshbuilder_commands::mesh::{EXTRUDE, INSET};
use meshbuilder_io::EXPORT_MESH;
use meshbuilder_model::scene;
use serde_json::{Map, Value};

use crate::error::codes;
use crate::pick::{Component, Mode, Pointer, pick};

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

/// The controller of one tab.
#[derive(Debug)]
pub struct MeshInteraction {
    registry: Registry,
    line: CommandLine,
    mode: Mode,
    picked: Option<Picked>,
    /// The highlight of `picked` and the revision it was made from; `None` when `picked` changed.
    shown: Option<(u64, Vec<ProductOverlay>)>,
    /// The command line held text in the last frame, and in this one so far: digits belong to it.
    typing: [bool; 2],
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
            typing: [false; 2],
        }
    }

    fn set_picked(&mut self, picked: Option<Picked>) {
        self.picked = picked.filter(|p| !p.components.is_empty());
        self.shown = None;
    }

    /// Takes the click on `hit`: it replaces what is picked, adds to it or toggles.
    fn click(&mut self, hit: Option<(ObjectId, Component)>, add: bool, toggle: bool) {
        let extend = add || toggle;
        let Some((object, component)) = hit else {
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
        if !components.insert(component) && toggle {
            components.remove(&component);
        }
        self.set_picked(Some(Picked { object, components }));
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
                self.line.cancel();
                return Ok(());
            }
            LineAction::ClearInput => return Ok(()),
        };
        // The shell asks for the file of an export.
        if let LineStep::Start { command, preset } = &step
            && *command == EXPORT_MESH
            && !preset.contains_key("path")
        {
            self.line.cancel();
            cx.ask(Intent {
                command: EXPORT_MESH.into(),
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
        let (mode, picked) = (self.mode, self.picked.as_ref());
        let submitted = self.line.drive(&target, step, &mut |invocation| {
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

fn start(intent: &Intent) -> LineStep<'_> {
    LineStep::Start {
        command: &intent.command,
        preset: intent.params.clone(),
    }
}

/// The intent of `invocation`; a face command that names neither an object nor faces gets the
/// picked ones.
fn on_picked(mode: Mode, picked: Option<&Picked>, invocation: Invocation) -> Result<Intent> {
    let mut params = match invocation.params {
        Value::Object(params) => params,
        _ => Map::new(),
    };
    let command = invocation.command;
    if mode != Mode::Object
        && [EXTRUDE, INSET].contains(&command.as_str())
        && !params.contains_key("id")
        && !params.contains_key("faces")
    {
        let faces = |p: &Picked| -> Vec<Value> {
            let face = |c: &Component| match c {
                Component::Face(id) => Some(id.to_string().into()),
                _ => None,
            };
            p.components.iter().filter_map(face).collect()
        };
        // Without faces the command would act on the whole mesh.
        let (object, faces) = picked
            .map(|p| (p.object, faces(p)))
            .filter(|(_, faces)| !faces.is_empty())
            .ok_or_else(|| Error::new(codes::NO_FACES))?;
        params.insert("id".into(), object.to_string().into());
        params.insert("faces".into(), faces.into());
    }
    Ok(Intent { command, params })
}

/// `picked` without the components the mesh no longer has, and the highlight of the rest.
// shortcut: the highlight shows through what is in front of it, draw it with the mesh when the
// viewport can color single faces.
fn highlight(snapshot: &Snapshot, picked: &Picked) -> Result<(Picked, Vec<ProductOverlay>)> {
    let mut kept = Picked {
        object: picked.object,
        components: BTreeSet::new(),
    };
    let mut overlays = Vec::new();
    let Some(mesh) = scene::mesh_of(snapshot, picked.object, &Limits::DEFAULT)? else {
        return Ok((kept, overlays));
    };
    let matrix = scene::world_matrix(snapshot, picked.object)?;
    let vertex = |v: u32| mesh.vertices().get(v as usize);
    let mut show = |component: Component, overlay: ProductOverlay| {
        kept.components.insert(component);
        overlays.push(overlay.colored(OverlayColor::Warning));
    };
    let wanted = |component: &Component| picked.components.contains(component);
    for (id, position) in mesh.vertices() {
        let component = Component::Vertex(*id);
        if wanted(&component) {
            let mark = ProductOverlay::AnchoredLabel {
                at: matrix.point(position),
                text: VERTEX_MARK.0.into(),
                horizontal: HAlign::Center,
                vertical: VAlign::Middle,
                rotation: 0.0,
                size: LabelSize::Points(VERTEX_MARK.1),
                plate: false,
            };
            show(component, mark);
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
                show(component, ProductOverlay::Line { from, to });
            }
        }
    }
    for (id, corners) in mesh.faces() {
        let component = Component::Face(*id);
        if wanted(&component) {
            let ring: Vec<Point3> = mesh
                .corner_positions(corners)
                .iter()
                .map(|p| matrix.point(p))
                .collect();
            show(component, ProductOverlay::Fill { rings: vec![ring] });
        }
    }
    Ok((kept, overlays))
}

impl Interaction for MeshInteraction {
    fn pointer(&mut self, cx: &InteractionContext<'_>, event: &PointerEvent) -> bool {
        if self.mode == Mode::Object
            || event.kind != PointerKind::Click
            || event.button != Some(PointerButton::Primary)
        {
            return false;
        }
        let (Some(at), Some(pixels_per_unit), Ok(document)) =
            (event.model, event.pixels_per_unit, cx.document())
        else {
            return false;
        };
        let pointer = Pointer {
            camera: *cx.camera(),
            at,
            pixels_per_unit,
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
        self.click(hit, add, toggle);
        if let Some((object, _)) = hit
            && cx.selection() != [object]
        {
            let objects = vec![object.to_string()];
            cx.ask(Intent::new(SELECT_SET).with("objects", objects));
        }
        true
    }

    fn frame(&mut self, cx: &InteractionContext<'_>) {
        self.typing = [self.typing[1], false];
        let (Some(picked), Ok(document)) = (&self.picked, cx.document()) else {
            return;
        };
        let snapshot = document.snapshot();
        let revision = snapshot.revision();
        if cx.selection() != [picked.object] {
            self.set_picked(None);
        } else if self.shown.as_ref().is_none_or(|(at, _)| *at != revision) {
            match highlight(&snapshot, picked) {
                Ok((kept, overlays)) => {
                    self.set_picked(Some(kept));
                    self.shown = Some((revision, overlays));
                }
                Err(_) => self.set_picked(None),
            }
        }
    }

    fn dynamic(&mut self, _: &InteractionContext<'_>, _: &DynamicEvent) {}

    fn handles(&self, command: &str) -> bool {
        // Escape first drops the picked components, then the shell clears the selection.
        command == SELECT_CLEAR && self.picked.is_some()
    }

    fn line(&mut self, cx: &InteractionContext<'_>, action: LineAction) -> Result<()> {
        let command = match &action {
            LineAction::Submit(text) => text.trim(),
            LineAction::Invoke(intent) => &intent.command,
            _ => "",
        };
        if command == SELECT_CLEAR {
            self.set_picked(None);
            return Ok(());
        }
        if self.line.active().is_none()
            && let Some((mode, ..)) = MODES.iter().find(|(_, id, ..)| *id == command)
        {
            self.mode = *mode;
            self.set_picked(None);
            return Ok(());
        }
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
                .map(|(_, overlays)| overlays.clone())
                .unwrap_or_default(),
            inline_arguments: true,
            ..InteractionOutput::default()
        }
    }
}
