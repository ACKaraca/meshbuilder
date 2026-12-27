//! The modifiers of the selected object in the property panel: one section each, in the order
//! they work in.

use arc_app::shell::{Action, PanelContext};
use arc_base::ObjectId;
use arc_doc::Snapshot;
use arc_ui::controls::section_header;
use arc_ui::egui::{self, Ui};
use arc_ui::{Intent, LineAction, resolve};
use meshbuilder_commands::modifier::{ADD, APPLY, ENABLE, Kind, REMOVE, REORDER, SET};
use meshbuilder_model::scene::{self, SceneObject};
use serde_json::{Map, Value, json};

use crate::form::{Fields, row};

struct Message {
    message_id: &'static str,
}

const SECTION: Message = Message {
    message_id: "mb-ui-section-modifiers",
};
const ADD_ONE: Message = Message {
    message_id: "mb-ui-modifier-add",
};
const ON: Message = Message {
    message_id: "mb-ui-modifier-on",
};
const UP: Message = Message {
    message_id: "mb-ui-modifier-up",
};
const DOWN: Message = Message {
    message_id: "mb-ui-modifier-down",
};
const BAKE: Message = Message {
    message_id: "mb-ui-modifier-apply",
};
const TAKE_AWAY: Message = Message {
    message_id: "mb-ui-modifier-remove",
};

/// The section of the modifiers of `object`. `kinds` is `modifier_kinds()`.
pub(crate) fn show(
    ui: &mut Ui,
    cx: &mut PanelContext<'_>,
    snapshot: &Snapshot,
    id: ObjectId,
    object: &SceneObject,
    kinds: &[Kind],
) {
    if object.mesh.is_none() {
        return;
    }
    let localize = cx.localize;
    let text = |message: &str| resolve(localize, message, &[]);
    section_header(ui, &text(SECTION.message_id), None);
    let mut actions = Vec::new();
    let mut run = |command: &str, params: Value| {
        let mut intent = Intent::new(command).with("id", id.to_string());
        for (name, value) in params.as_object().into_iter().flatten() {
            intent = intent.with(name, value.clone());
        }
        actions.push(Action::Line(LineAction::Invoke(intent)));
    };
    let drawn = scene::evaluated(snapshot, id, &arc_base::Limits::DEFAULT);
    let drawn = drawn.ok().flatten();
    let fields = Fields {
        localize,
        separator: arc_ui::decimal_separator(cx.language),
        live: false,
        objects: others(snapshot, id),
    };
    let last = object.modifiers.len().saturating_sub(1);
    for (index, modifier) in object.modifiers.iter().enumerate() {
        let written = serde_json::to_value(&modifier.kind).unwrap_or_default();
        let part = |name: &str| written.get(name).cloned().unwrap_or_default();
        let name = part("kind");
        let Some(kind) = kinds
            .iter()
            .find(|k| Some(k.name.as_str()) == name.as_str())
        else {
            continue;
        };
        ui.push_id(("modifier", index), |ui| {
            if let Some((command, params)) = heading(ui, cx, kind, modifier.enabled, index, last) {
                run(command, params);
            }
            let settings = part("settings");
            let empty = Map::new();
            let settings = settings.as_object().unwrap_or(&empty);
            if let Some((name, value)) = fields.show(ui, &kind.settings, settings) {
                let change = Map::from_iter([(name, value)]);
                run(SET, json!({"index": index, "settings": change}));
            }
            let problems = drawn.iter().flat_map(|d| &d.problems);
            for (_, error) in problems.filter(|(of, _)| *of == index) {
                let args: Vec<_> = error
                    .arguments()
                    .iter()
                    .map(|(k, v)| (*k, v.clone()))
                    .collect();
                let shown = resolve(localize, error.message_id(), &args);
                ui.colored_label(cx.colors.error, shown);
            }
        });
        ui.add_space(ui.spacing().item_spacing.y);
    }
    row(ui, "", |ui| {
        ui.menu_button(text(ADD_ONE.message_id), |ui| {
            for kind in kinds {
                let button = ui.button(text(kind.label));
                if button.on_hover_text(text(kind.description)).clicked() {
                    run(ADD, json!({"kind": kind.name}));
                    ui.close();
                }
            }
        });
    });
    ui.separator();
    cx.actions.append(&mut actions);
}

/// The line above the settings of a modifier: its switch, its name and what can be done to it. The
/// command that was asked for, with its parameters.
fn heading(
    ui: &mut Ui,
    cx: &PanelContext<'_>,
    kind: &Kind,
    enabled: bool,
    index: usize,
    last: usize,
) -> Option<(&'static str, Value)> {
    let localize = cx.localize;
    let text = |message: &str| resolve(localize, message, &[]);
    let mut out = None;
    ui.horizontal(|ui| {
        let mut on = enabled;
        let toggle = ui.checkbox(&mut on, "").on_hover_text(text(ON.message_id));
        if toggle.changed() {
            out = Some((ENABLE, json!({"index": index, "enabled": on})));
        }
        ui.strong(text(kind.label))
            .on_hover_text(text(kind.description));
        let end = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(end, |ui| {
            let icon = |ui: &mut Ui, name: &str, message: &Message, enabled: bool| {
                icon_button(ui, cx, name, message.message_id, enabled)
            };
            if icon(ui, "trash", &TAKE_AWAY, true) {
                out = Some((REMOVE, json!({"index": index})));
            }
            if icon(ui, "check", &BAKE, true) {
                out = Some((APPLY, json!({"index": index})));
            }
            if icon(ui, "chevron-down", &DOWN, index < last) {
                out = Some((REORDER, json!({"index": index, "to": index + 1})));
            }
            if icon(ui, "chevron-up", &UP, index > 0) {
                let to = index.saturating_sub(1);
                out = Some((REORDER, json!({"index": index, "to": to})));
            }
        });
    });
    out
}

/// A button that shows the icon `name` and is called by the message `message`, which also stands
/// for the icon when there is none.
pub(crate) fn icon_button(
    ui: &mut Ui,
    cx: &PanelContext<'_>,
    name: &str,
    message: &str,
    enabled: bool,
) -> bool {
    let text = resolve(cx.localize, message, &[]);
    let size = egui::Vec2::splat(ui.spacing().interact_size.y * 0.7);
    let color = ui.visuals().text_color();
    let image = cx.icons.and_then(|i| i.image(name, size, color));
    let button = match image {
        Some(image) => egui::Button::image(image),
        None => egui::Button::new(text.clone()),
    };
    let response = ui.add_enabled(enabled, button.frame(false));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &text));
    response.on_hover_text(&text).clicked()
}

/// The scene objects a setting of `id` can name.
fn others(snapshot: &Snapshot, id: ObjectId) -> Vec<(String, String)> {
    let objects = scene::objects(snapshot).unwrap_or_default().into_keys();
    objects
        .filter(|other| *other != id)
        .filter_map(|other| {
            let object = SceneObject::of(snapshot, other).ok()?;
            Some((other.to_string(), object.name))
        })
        .collect()
}
