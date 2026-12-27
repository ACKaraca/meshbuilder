//! The panels of the window: the tree of the scene and the properties of what is selected.

use std::collections::BTreeMap;

use arc_app::application::TabId;
use arc_app::commands::SELECT_SET;
use arc_app::shell::{Action, Panel, PanelContext};
use arc_base::ObjectId;
use arc_base::math::{Point3, Vector3};
use arc_doc::Snapshot;
use arc_ui::controls::{empty_state, primary_button, section_header};
use arc_ui::egui::{self, Key, ScrollArea, Ui};
use arc_ui::{Intent, LineAction, TreeCommands, TreeItem, TreeSource, TreeView};
use arc_ui::{matches_filter, resolve};
use meshbuilder_commands::animation::SET_KEY;
use meshbuilder_commands::modifier::{Kind, modifier_kinds};
use meshbuilder_commands::object::{PARENT, SET, SET_FIELD};
use meshbuilder_commands::scene::{SET_CAMERA, SET_SCENE, camera_schema, scene_schema};
use meshbuilder_commands::shapes::shape_of;
use meshbuilder_model::animation::{is_animated, placement_at};
use meshbuilder_model::camera::Camera;
use meshbuilder_model::material::SceneSettings;
use meshbuilder_model::scene::{self, SceneObject};
use meshbuilder_model::transform::Placement;
use serde_json::{Map, Value, json};

use crate::form::{Fields, Number, Unit, label, row, vector};
use crate::live::{Live, Request};
use crate::modifiers;
use crate::playing::shown_at;

struct Message {
    message_id: &'static str,
}

const TAKE: Message = Message {
    message_id: "mb-ui-take",
};
const LEAVE: Message = Message {
    message_id: "mb-ui-leave",
};
const OBJECT_SECTION: Message = Message {
    message_id: "mb-ui-section-object",
};
const CAMERA_SECTION: Message = Message {
    message_id: "mb-ui-section-camera",
};
const SCENE_SECTION: Message = Message {
    message_id: "mb-ui-section-scene",
};
const NOTHING: Message = Message {
    message_id: "mb-ui-nothing-selected",
};
const NOTHING_HINT: Message = Message {
    message_id: "mb-ui-nothing-selected-hint",
};

/// The commands the tree names; [`carried_out`] turns all but the first into ours.
const RENAME: &str = "tree.rename";
const VISIBLE: &str = "tree.visible";
const LOCKED: &str = "tree.locked";
const MOVE_TO: &str = "tree.move";

/// The scene objects below each object, by name.
struct Tree<'a> {
    children: BTreeMap<Option<ObjectId>, Vec<(ObjectId, SceneObject)>>,
    selection: &'a [ObjectId],
    language: &'a str,
}

impl<'a> Tree<'a> {
    // shortcut: read again for every frame, keep it by revision when scenes with thousands of
    // objects slow the window down.
    fn new(snapshot: &Snapshot, selection: &'a [ObjectId], language: &'a str) -> Self {
        let mut children: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (id, parent) in scene::objects(snapshot).unwrap_or_default() {
            if let Ok(object) = SceneObject::of(snapshot, id) {
                children.entry(parent).or_default().push((id, object));
            }
        }
        for list in children.values_mut() {
            list.sort_by_cached_key(|(_, object)| arc_ui::fold_case(&object.name, language));
        }
        Self {
            children,
            selection,
            language,
        }
    }

    /// Whether `id` or something below it matches.
    fn matches(&self, id: ObjectId, name: &str, filter: &str, depth: usize) -> bool {
        matches_filter(name, filter, self.language)
            || depth < scene::MAX_DEPTH
                && self
                    .children
                    .get(&Some(id))
                    .into_iter()
                    .flatten()
                    .any(|(id, object)| self.matches(*id, &object.name, filter, depth + 1))
    }

    fn shown<'s>(
        &'s self,
        parent: Option<ObjectId>,
        filter: &'s str,
    ) -> impl Iterator<Item = &'s (ObjectId, SceneObject)> {
        let list = self.children.get(&parent).into_iter().flatten();
        list.filter(move |(id, object)| self.matches(*id, &object.name, filter, 0))
    }
}

impl TreeSource for Tree<'_> {
    fn child_count(&self, parent: Option<ObjectId>, filter: &str) -> usize {
        self.shown(parent, filter).count()
    }

    fn child(&self, parent: Option<ObjectId>, index: usize, filter: &str) -> Option<TreeItem> {
        let (id, object) = self.shown(parent, filter).nth(index)?;
        Some(TreeItem {
            id: *id,
            label: object.name.clone(),
            has_children: self.children.contains_key(&Some(*id)),
            selected: self.selection.contains(id),
            visible: Some(!object.hidden),
            locked: Some(object.locked),
        })
    }

    fn index_of(&self, parent: Option<ObjectId>, id: ObjectId, filter: &str) -> Option<usize> {
        self.shown(parent, filter).position(|(i, _)| *i == id)
    }
}

/// The intents of the tree as commands of the document.
fn carried_out(intent: Intent) -> Vec<Action> {
    let get = |name: &str| intent.params.get(name).cloned().unwrap_or_default();
    let set = |objects: Value, field: &str, value: Value| {
        let intent = Intent::new(SET_FIELD)
            .with("objects", objects)
            .with("field", field)
            .with("value", value);
        vec![Action::Start(intent)]
    };
    let on = |name: &str| get(name).as_bool().unwrap_or_default();
    match intent.command.as_str() {
        RENAME => set(json!([get("object")]), "name", get("name")),
        VISIBLE => set(get("objects"), "hidden", (!on("visible")).into()),
        LOCKED => set(get("objects"), "locked", on("locked").into()),
        MOVE_TO => {
            let objects = get("objects");
            let objects = objects.as_array().cloned().unwrap_or_default();
            let each = objects.into_iter().map(|id| {
                let intent = Intent::new(PARENT).with("id", id);
                Action::Start(intent.with("parent", get("parent")))
            });
            each.collect()
        }
        _ => vec![Action::Intent(intent)],
    }
}

/// The tree of the scene.
pub struct OutlinerPanel {
    trees: BTreeMap<TabId, TreeView>,
    commands: TreeCommands,
}

impl Default for OutlinerPanel {
    fn default() -> Self {
        Self {
            trees: BTreeMap::new(),
            commands: TreeCommands {
                select: SELECT_SET.into(),
                rename: RENAME.into(),
                set_visible: VISIBLE.into(),
                set_locked: LOCKED.into(),
                move_to: MOVE_TO.into(),
            },
        }
    }
}

impl Panel for OutlinerPanel {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        let (Some(view), Some(id)) = (cx.view.as_deref(), cx.tab) else {
            return;
        };
        let Ok(tab) = cx.app.tab(id) else {
            return;
        };
        let snapshot = tab.document().snapshot();
        let source = Tree::new(&snapshot, view.selection(), cx.language);
        let tree = self.trees.entry(id).or_default();
        if let Some(intent) = tree.show(ui, &source, &self.commands, cx.localize) {
            cx.actions.extend(carried_out(intent));
        }
    }
}

/// The properties of the selected object and the settings of the tool.
pub struct PropertiesPanel {
    live: Live,
    /// The name being typed and the object it is for.
    name: Option<(ObjectId, String)>,
    kinds: Vec<Kind>,
}

/// An edit of a field of `object`.
fn set(object: ObjectId, field: &str, value: Value) -> Action {
    let intent = Intent::new(SET_FIELD)
        .with("objects", vec![object.to_string()])
        .with("field", field)
        .with("value", value);
    Action::Line(LineAction::Invoke(intent))
}

impl PropertiesPanel {
    /// The panel that shows the form of `live`.
    #[must_use]
    pub fn new(live: Live) -> Self {
        Self {
            live,
            name: None,
            kinds: modifier_kinds(),
        }
    }

    /// The settings of the running tool, or of the last one.
    fn tool(&self, ui: &mut Ui, cx: &PanelContext<'_>) {
        let Some(form) = self.live.form() else {
            return;
        };
        section_header(ui, &resolve(cx.localize, &form.title, &[]), None);
        ui.push_id("tool", |ui| {
            let fields = Fields::of(cx, true);
            if let Some((name, value)) = fields.show(ui, &form.schema, &form.settings) {
                self.live.ask(Request::Set(name, value));
            }
            if let Some(problem) = &form.problem {
                let args = problem.args.iter();
                let args: Vec<_> = args.map(|(k, v)| (k.as_str(), v.clone())).collect();
                let text = resolve(cx.localize, problem.message, &args);
                ui.colored_label(cx.colors.error, text);
            }
            if form.running {
                ui.horizontal(|ui| {
                    let take = resolve(cx.localize, TAKE.message_id, &[]);
                    if ui.add(primary_button(take)).clicked() {
                        self.live.ask(Request::Commit);
                    }
                    if ui
                        .button(resolve(cx.localize, LEAVE.message_id, &[]))
                        .clicked()
                    {
                        self.live.ask(Request::Cancel);
                    }
                });
            }
        });
        ui.separator();
    }

    /// The name, the switches and the placement.
    fn object(
        &mut self,
        ui: &mut Ui,
        cx: &mut PanelContext<'_>,
        id: ObjectId,
        object: &SceneObject,
    ) {
        section_header(
            ui,
            &resolve(cx.localize, OBJECT_SECTION.message_id, &[]),
            None,
        );
        let separator = arc_ui::decimal_separator(cx.language);
        let text = |name: &str| label(cx.localize, name);
        let draft = self.name.take().filter(|(of, _)| *of == id);
        let mut name = draft.map_or_else(|| object.name.clone(), |(_, name)| name);
        let response = row(ui, &text("name"), |ui| {
            ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY))
        });
        if response.lost_focus() && !ui.input(|i| i.key_pressed(Key::Escape)) {
            if name.trim() != object.name && !name.trim().is_empty() {
                cx.actions.push(set(id, "name", name.trim().into()));
            }
        } else if response.has_focus() {
            self.name = Some((id, name));
        }
        for (field, on) in [("hidden", object.hidden), ("locked", object.locked)] {
            let mut now = on;
            if row(ui, &text(field), |ui| ui.checkbox(&mut now, "").changed()) {
                cx.actions.push(set(id, field, now.into()));
            }
        }
        // An object with keys stands where the shown frame has it, and an edit makes a key there.
        let frame = self.live.frame();
        let place = placement_at(object, f64::from(frame)).unwrap_or(object.placement);
        let animated = is_animated(object);
        let key = |to: Placement, channels: &str| {
            let intent = Intent::new(SET_KEY)
                .with("frame", frame)
                .with("placements", vec![shown_at(id, &to)])
                .with("channels", vec![channels]);
            Action::Line(LineAction::Invoke(intent))
        };
        let at = [
            place.translation.x,
            place.translation.y,
            place.translation.z,
        ];
        let shown = text("position");
        let new = row(ui, &shown, |ui| {
            vector(ui, &shown, at, Number::of(Unit::Length), separator, false)
        });
        if let Some(new) = new {
            let translation = Point3::from(new);
            cx.actions.push(if animated {
                let to = Placement {
                    translation,
                    ..place
                };
                key(to, "translation")
            } else {
                set(id, "translation", json!(new))
            });
        }
        let parts = [
            ("rotation", Unit::Angle, place.rotation),
            ("scale", Unit::Plain, place.scale),
        ];
        for (field, unit, value) in parts {
            let now = [value.x, value.y, value.z];
            let shown = text(field);
            let new = row(ui, &shown, |ui| {
                vector(ui, &shown, now, Number::of(unit), separator, false)
            });
            if let (Some(new), true) = (new, animated) {
                let mut to = place;
                let part = if field == "scale" {
                    &mut to.scale
                } else {
                    &mut to.rotation
                };
                *part = Vector3::from(new);
                cx.actions.push(key(to, field));
                continue;
            }
            let axes = ["x", "y", "z"]
                .iter()
                .zip(now.iter().zip(new.iter().flatten()));
            for (axis, (old, new)) in axes {
                if old.to_bits() != new.to_bits() {
                    cx.actions
                        .push(set(id, &format!("{field}_{axis}"), (*new).into()));
                }
            }
        }
    }
}

/// Tells whether a text field has the keyboard and gives it back when the controller asks. The
/// panel in front of the property group does this.
pub(crate) fn keyboard(live: &Live, ui: &Ui) {
    let writes = ui.ctx().text_edit_focused();
    live.set_text_focus(writes, ui.input(|i| i.pointer.any_pressed()));
    if !writes && ui.input(|i| i.key_pressed(egui::Key::Backspace)) {
        live.ask(Request::Back);
    }
    if live.take_release()
        && let Some(field) = ui.memory(|m| m.focused())
    {
        ui.memory_mut(|m| m.surrender_focus(field));
    }
}

/// The settings of a shape that was not edited yet.
fn shape(
    ui: &mut Ui,
    cx: &mut PanelContext<'_>,
    snapshot: &Snapshot,
    id: ObjectId,
    object: &SceneObject,
) {
    let Some((shape, settings)) = shape_of(snapshot, object) else {
        return;
    };
    section_header(ui, &resolve(cx.localize, shape.label, &[]), None);
    ui.push_id("shape", |ui| {
        let fields = Fields::of(cx, false);
        if let Some((name, value)) = fields.show(ui, &shape.settings, &settings) {
            let change = Map::from_iter([(name, value)]);
            let intent = Intent::new(SET).with("id", id.to_string());
            cx.actions.push(Action::Line(LineAction::Invoke(
                intent.with("settings", change),
            )));
        }
    });
    ui.separator();
}

/// The settings of a camera.
fn camera(ui: &mut Ui, cx: &mut PanelContext<'_>, id: ObjectId, object: &SceneObject) {
    let Ok(Some(camera)) = Camera::of(object) else {
        return;
    };
    let title = resolve(cx.localize, CAMERA_SECTION.message_id, &[]);
    let changed = settings_of(
        ui,
        cx,
        &title,
        &camera_schema(),
        serde_json::to_value(&camera),
    );
    if let Some(change) = changed {
        let intent = Intent::new(SET_CAMERA).with("id", id.to_string());
        let line = LineAction::Invoke(intent.with("settings", change));
        cx.actions.push(Action::Line(line));
    }
}

/// The settings of the scene, shown while nothing is selected.
fn scene_settings(ui: &mut Ui, cx: &mut PanelContext<'_>, snapshot: &Snapshot) {
    let Ok((_, settings)) = SceneSettings::of(snapshot) else {
        return;
    };
    let title = resolve(cx.localize, SCENE_SECTION.message_id, &[]);
    if let Some(change) = settings_of(
        ui,
        cx,
        &title,
        &scene_schema(),
        serde_json::to_value(&settings),
    ) {
        let intent = Intent::new(SET_SCENE).with("settings", change);
        cx.actions.push(Action::Line(LineAction::Invoke(intent)));
    }
}

/// The fields of `settings` below `title`: the one that was changed.
fn settings_of(
    ui: &mut Ui,
    cx: &PanelContext<'_>,
    title: &str,
    schema: &Value,
    settings: Result<Value, serde_json::Error>,
) -> Option<Map<String, Value>> {
    let Ok(Value::Object(settings)) = settings else {
        return None;
    };
    section_header(ui, title, None);
    let fields = Fields::of(cx, false);
    let changed = ui.push_id(title, |ui| fields.show(ui, schema, &settings));
    ui.separator();
    changed.inner.map(|change| Map::from_iter([change]))
}

impl Panel for PropertiesPanel {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        keyboard(&self.live, ui);
        let (Some(view), Some(tab)) = (cx.view.as_deref(), cx.tab) else {
            return;
        };
        let Ok(tab) = cx.app.tab(tab) else {
            return;
        };
        let selected = view.selection().last().copied();
        let snapshot = tab.document().snapshot();
        ScrollArea::vertical()
            .id_salt("properties")
            .auto_shrink(false)
            .show(ui, |ui| {
                self.tool(ui, cx);
                let object =
                    selected.and_then(|id| Some((id, SceneObject::of(&snapshot, id).ok()?)));
                let Some((id, object)) = object else {
                    scene_settings(ui, cx, &snapshot);
                    let text = |message: &Message| resolve(cx.localize, message.message_id, &[]);
                    empty_state(ui, &text(&NOTHING), text(&NOTHING_HINT));
                    return;
                };
                ui.push_id(id, |ui| {
                    // A running tool is about to end the shape: its sizes are no help then.
                    if !self.live.form().is_some_and(|form| form.running) {
                        shape(ui, cx, &snapshot, id, &object);
                        modifiers::show(ui, cx, &snapshot, id, &object, &self.kinds);
                        camera(ui, cx, id, &object);
                    }
                    self.object(ui, cx, id, &object);
                });
            });
    }
}
