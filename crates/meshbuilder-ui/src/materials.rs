//! The materials of the document: a list with their colors, the settings of the one that is
//! chosen there, and the button that gives it to what is picked.

use std::collections::BTreeSet;

use arc_app::shell::{Action, Panel, PanelContext};
use arc_base::ObjectId;
use arc_ui::controls::{empty_state, section_header};
use arc_ui::egui::{self, Color32, Key, ScrollArea, Sense, Ui};
use arc_ui::{Intent, LineAction, resolve};
use meshbuilder_commands::material::{
    ASSIGN, CREATE, DELETE, DUPLICATE, RENAME, SET, surface_schema,
};
use meshbuilder_model::material::{Material, materials};
use serde_json::{Map, Value};

use crate::form::{Fields, label, row};
use crate::live::Live;
use crate::modifiers::icon_button;
use crate::panels::keyboard;
use crate::pick::Mode;

struct Message {
    message_id: &'static str,
}

const SECTION: Message = Message {
    message_id: "mb-ui-section-materials",
};
const NONE: Message = Message {
    message_id: "mb-ui-no-material",
};
const NONE_HINT: Message = Message {
    message_id: "mb-ui-no-material-hint",
};
const NEW: Message = Message {
    message_id: "mb-ui-material-new",
};
const NAME: Message = Message {
    message_id: "mb-ui-material-name",
};
const COPY: Message = Message {
    message_id: "mb-ui-material-copy",
};
const TAKE_AWAY: Message = Message {
    message_id: "mb-ui-material-delete",
};
const GIVE: Message = Message {
    message_id: "mb-ui-material-assign",
};

/// The panel of the materials.
pub struct MaterialsPanel {
    live: Live,
    schema: Value,
    chosen: Option<ObjectId>,
    /// The materials of the last frame: a new one is chosen.
    known: BTreeSet<ObjectId>,
    /// The name being typed and the material it is for.
    name: Option<(ObjectId, String)>,
}

fn run(cx: &mut PanelContext<'_>, intent: Intent) {
    cx.actions.push(Action::Line(LineAction::Invoke(intent)));
}

/// The command that gives `material` to the picked faces in face mode, else to the selected
/// objects; `None` when there is nothing to give it to.
fn assignment(live: &Live, selection: &[ObjectId], material: ObjectId) -> Option<Intent> {
    let intent = Intent::new(ASSIGN).with("material", material.to_string());
    match live.edited() {
        Some(edited) if edited.mode == Mode::Face => {
            let faces = edited.picked.faces.iter().map(ToString::to_string);
            let faces: Vec<String> = faces.collect();
            (!faces.is_empty()).then(|| {
                let intent = intent.with("id", edited.object.to_string());
                intent.with("faces", faces)
            })
        }
        _ => {
            let objects: Vec<String> = selection.iter().map(ToString::to_string).collect();
            (!objects.is_empty()).then(|| intent.with("objects", objects))
        }
    }
}

/// A square in the color of the material.
fn swatch(ui: &mut Ui, material: &Material) {
    let size = egui::Vec2::splat(ui.spacing().interact_size.y * 0.7);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a part of 1 as a byte"
    )]
    let [r, g, b] = material
        .surface
        .color
        .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    ui.painter()
        .rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
}

impl MaterialsPanel {
    /// The panel that asks `live` what is picked.
    #[must_use]
    pub fn new(live: Live) -> Self {
        Self {
            live,
            schema: surface_schema(),
            chosen: None,
            known: BTreeSet::new(),
            name: None,
        }
    }

    /// The name and the settings of the chosen material, and the button that assigns it.
    fn chosen(
        &mut self,
        ui: &mut Ui,
        cx: &mut PanelContext<'_>,
        id: ObjectId,
        material: &Material,
        selection: &[ObjectId],
    ) {
        let shown = label(cx.localize, "name");
        let draft = self.name.take().filter(|(of, _)| *of == id);
        let mut name = draft.map_or_else(|| material.name.clone(), |(_, name)| name);
        let response = row(ui, &shown, |ui| {
            let field = egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY);
            let response = ui.add(field);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &shown));
            response
        });
        if response.lost_focus() && !ui.input(|i| i.key_pressed(Key::Escape)) {
            if name.trim() != material.name && !name.trim().is_empty() {
                let intent = Intent::new(RENAME).with("id", id.to_string());
                run(cx, intent.with("name", name.trim()));
            }
        } else if response.has_focus() {
            self.name = Some((id, name));
        }
        let settings = serde_json::to_value(&material.surface).unwrap_or_default();
        let empty = Map::new();
        let settings = settings.as_object().unwrap_or(&empty);
        let fields = Fields::of(cx, false);
        if let Some((name, value)) = fields.show(ui, &self.schema, settings) {
            let change = Map::from_iter([(name, value)]);
            let intent = Intent::new(SET).with("id", id.to_string());
            run(cx, intent.with("settings", change));
        }
        let give = assignment(&self.live, selection, id);
        let text = resolve(cx.localize, GIVE.message_id, &[]);
        if ui
            .add_enabled(give.is_some(), egui::Button::new(text))
            .clicked()
            && let Some(intent) = give
        {
            run(cx, intent);
        }
    }
}

impl Panel for MaterialsPanel {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        keyboard(&self.live, ui);
        let (Some(view), Some(tab)) = (cx.view.as_deref(), cx.tab) else {
            return;
        };
        let Ok(tab) = cx.app.tab(tab) else {
            return;
        };
        let selection = view.selection().to_vec();
        let snapshot = tab.document().snapshot();
        let all = materials(&snapshot).unwrap_or_default();
        let mut list: Vec<(&ObjectId, &Material)> = all.iter().collect();
        list.sort_by_cached_key(|(_, m)| arc_ui::fold_case(&m.name, cx.language));
        let new = all.keys().rfind(|id| !self.known.contains(id));
        self.chosen = new
            .copied()
            .filter(|_| !self.known.is_empty())
            .or(self.chosen.filter(|id| all.contains_key(id)))
            .or(list.first().map(|(id, _)| **id));
        self.known = all.keys().copied().collect();
        ScrollArea::vertical()
            .id_salt("materials")
            .auto_shrink(false)
            .show(ui, |ui| {
                // A command would end a running tool and lose its result.
                if self.live.form().is_some_and(|form| form.running) {
                    ui.disable();
                }
                let text = |message: &Message| resolve(cx.localize, message.message_id, &[]);
                section_header(ui, &text(&SECTION), None);
                let chosen = self.chosen;
                ui.horizontal(|ui| {
                    let one = chosen.map(|id| id.to_string());
                    if icon_button(ui, cx, "plus", NEW.message_id, true) {
                        let name = resolve(cx.localize, NAME.message_id, &[]);
                        run(cx, Intent::new(CREATE).with("name", name));
                    }
                    for (command, icon, message) in
                        [(DUPLICATE, "duplicate", COPY), (DELETE, "trash", TAKE_AWAY)]
                    {
                        let enabled = one.is_some();
                        if icon_button(ui, cx, icon, message.message_id, enabled)
                            && let Some(id) = &one
                        {
                            run(cx, Intent::new(command).with("id", id.as_str()));
                        }
                    }
                });
                if list.is_empty() {
                    let text = |message: &Message| resolve(cx.localize, message.message_id, &[]);
                    empty_state(ui, &text(&NONE), text(&NONE_HINT));
                    return;
                }
                for (id, material) in &list {
                    ui.horizontal(|ui| {
                        swatch(ui, material);
                        let on = chosen == Some(**id);
                        if ui.selectable_label(on, &material.name).clicked() {
                            self.chosen = Some(**id);
                        }
                    });
                }
                ui.separator();
                let found = self.chosen.and_then(|id| Some((id, all.get(&id)?)));
                if let Some((id, material)) = found {
                    ui.push_id(id, |ui| self.chosen(ui, cx, id, material, &selection));
                }
            });
    }
}
