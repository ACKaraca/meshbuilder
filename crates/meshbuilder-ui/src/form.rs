//! Fields for the settings of a tool, a shape or a modifier, made from their JSON Schema: a new
//! operation gets its panel without code of its own.

use arc_app::shell::PanelContext;
use arc_base::Dimension;
use arc_ui::egui::{self, DragValue, Ui};
use arc_ui::{Localize, resolve};
use meshbuilder_commands::tools::setting_label;
use meshbuilder_model::operation::parse_quantity;
use serde_json::{Map, Value, json};

use crate::tooling::TARGETS;

struct Message {
    message_id: &'static str,
}

const AUTOMATIC: Message = Message {
    message_id: "mb-ui-automatic",
};

const NO_OBJECT: Message = Message {
    message_id: "mb-ui-no-other-object",
};
const ADD_POINT: Message = Message {
    message_id: "mb-ui-add-point",
};
const REMOVE_POINT: Message = Message {
    message_id: "mb-ui-remove-point",
};

/// Whether a name says which variant a list of settings belongs to; it is no setting.
fn is_tag(name: &str, property: &Value) -> bool {
    name == "shape" || (name == "kind" && property.get("const").is_some())
}

/// The settings that stand first, in this order; the others follow by name.
const FIRST: [&str; 10] = [
    "kind", "width", "depth", "height", "radius", "distance", "amount", "count", "segments",
    "rings",
];

/// What a number measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Nothing.
    Plain,
    /// Meters.
    Length,
    /// Radians, shown in degrees.
    Angle,
}

/// The limits and the unit of a number.
#[derive(Debug, Clone, Copy)]
pub struct Number {
    /// What it measures.
    pub unit: Unit,
    /// Only whole numbers.
    pub whole: bool,
    /// The least value.
    pub min: f64,
    /// The greatest value.
    pub max: f64,
    /// The width of the field when several share a row; the unit is left out then.
    pub width: Option<f32>,
}

impl Number {
    /// A number of `unit` without limits.
    #[must_use]
    pub fn of(unit: Unit) -> Self {
        Self {
            unit,
            whole: false,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
            width: None,
        }
    }
}

/// The name of a setting or a choice in the language of the window.
#[must_use]
pub fn label(localize: &dyn Localize, name: &str) -> String {
    setting_label(name).map_or_else(|| name.to_owned(), |id| resolve(localize, id, &[]))
}

/// A field for a number: dragged, or typed with a unit and either decimal separator. `live` also
/// returns the values during a drag; otherwise only its end counts.
pub fn number(
    ui: &mut Ui,
    name: &str,
    value: f64,
    kind: Number,
    separator: char,
    live: bool,
) -> Option<f64> {
    let factor = if kind.unit == Unit::Angle {
        180.0 / std::f64::consts::PI
    } else {
        1.0
    };
    let draft = ui.scope_id().with(("draft", name));
    let mut shown = ui
        .data(|d| d.get_temp::<f64>(draft))
        .unwrap_or(value * factor);
    let suffix = match kind.unit {
        Unit::Plain => "",
        Unit::Length if kind.width.is_some() => "",
        Unit::Length => " m",
        Unit::Angle => "\u{b0}",
    };
    let speed = match kind.unit {
        _ if kind.whole => 0.1,
        Unit::Angle => 0.5,
        Unit::Length => (value.abs() * 0.01).max(0.002),
        Unit::Plain => 0.01,
    };
    let unit = kind.unit;
    let digits = if kind.width.is_some() { 3 } else { 4 };
    let field = DragValue::new(&mut shown)
        .speed(speed)
        .range(kind.min * factor..=kind.max * factor)
        .suffix(suffix)
        .update_while_editing(false)
        .custom_formatter(move |n, _| {
            let text = format!("{n:.digits$}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            let text = if text == "-0" { "0" } else { text };
            text.replace('.', &separator.to_string())
        })
        .custom_parser(move |text| match unit {
            Unit::Length => parse_quantity(text, Dimension::LENGTH).ok(),
            _ => {
                let text = text.trim().trim_end_matches('\u{b0}').trim();
                text.replace(',', ".").parse().ok()
            }
        });
    let response = match kind.width {
        Some(width) => ui.add_sized([width, ui.spacing().interact_size.y], field),
        None => ui.add(field),
    };
    let accessible = name.to_owned();
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::SpinButton, true, accessible.clone())
    });
    let read = |shown: f64| {
        let shown = if kind.whole { shown.round() } else { shown };
        Some(shown / factor)
    };
    if response.dragged() {
        ui.data_mut(|d| d.insert_temp(draft, shown));
        return if live && response.changed() {
            read(shown)
        } else {
            None
        };
    }
    let drafted = ui.data_mut(|d| d.remove_temp::<f64>(draft)).is_some();
    if (drafted && !live) || response.changed() {
        return read(shown);
    }
    None
}

/// Three numbers side by side: their new values.
pub fn vector(
    ui: &mut Ui,
    name: &str,
    value: [f64; 3],
    kind: Number,
    separator: char,
    live: bool,
) -> Option<[f64; 3]> {
    let mut out = None;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
        let kind = Number {
            width: Some(width.max(24.0)),
            ..kind
        };
        for (axis, letter) in ["X", "Y", "Z"].into_iter().enumerate() {
            let one = value.get(axis).copied().unwrap_or_default();
            if let Some(new) = number(ui, &format!("{name} {letter}"), one, kind, separator, live) {
                let mut all = value;
                if let Some(slot) = all.get_mut(axis) {
                    *slot = new;
                }
                out = Some(all);
            }
        }
    });
    out
}

/// A row of a panel: the name on the left, `field` on the right.
pub fn row<R>(ui: &mut Ui, name: &str, field: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let width = (ui.available_width() * 0.38).max(60.0);
        let height = ui.spacing().interact_size.y;
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(width);
                ui.add(egui::Label::new(name).truncate());
            },
        );
        field(ui)
    })
    .inner
}

/// `schema` with the definition it refers to in its place.
fn resolved<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let name = schema.get("$ref").and_then(Value::as_str);
    let name = name.and_then(|r| r.strip_prefix("#/$defs/"));
    name.and_then(|name| root.get("$defs")?.get(name))
        .unwrap_or(schema)
}

/// Whether `schema` allows `null`, and the schema of the other values.
fn nullable<'a>(root: &'a Value, schema: &'a Value) -> (bool, &'a Value) {
    let list = schema.get("anyOf").and_then(Value::as_array);
    let is_null = |s: &&Value| s.get("type") == Some(&json!("null"));
    if let Some(list) = list
        && list.iter().any(|s| is_null(&s))
        && let Some(other) = list.iter().find(|s| !is_null(s))
    {
        return (true, resolved(root, other));
    }
    let types = schema.get("type").and_then(Value::as_array);
    (
        types.is_some_and(|t| t.contains(&json!("null"))),
        resolved(root, schema),
    )
}

fn choices(schema: &Value) -> Vec<String> {
    let texts = |list: &Value| -> Vec<String> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(Value::as_str).map(str::to_owned).collect()
    };
    if let Some(list) = schema.get("enum") {
        return texts(list);
    }
    let list = schema.get("oneOf").and_then(Value::as_array);
    let each = list.into_iter().flatten().flat_map(|s| {
        s.get("const")
            .and_then(Value::as_str)
            .map(|c| vec![c.to_owned()])
            .unwrap_or_else(|| s.get("enum").map(texts).unwrap_or_default())
    });
    each.collect()
}

fn is_type(schema: &Value, name: &str) -> bool {
    match schema.get("type") {
        Some(Value::String(one)) => one == name,
        Some(Value::Array(list)) => list.iter().any(|t| t == name),
        _ => false,
    }
}

fn number_kind(schema: &Value) -> Number {
    let limit = |name: &str| schema.get(name).and_then(Value::as_f64);
    let unit = match schema.get("x-arc-quantity").and_then(Value::as_str) {
        Some("length") => Unit::Length,
        Some("angle") => Unit::Angle,
        _ => Unit::Plain,
    };
    Number {
        unit,
        whole: is_type(schema, "integer"),
        min: limit("minimum").unwrap_or(f64::NEG_INFINITY),
        max: limit("maximum").unwrap_or(f64::INFINITY),
        width: None,
    }
}

/// Whether `schema` is the identifier of an object.
fn is_object(schema: &Value) -> bool {
    schema.get("format") == Some(&json!("uuid"))
}

fn is_points(value: &Value) -> bool {
    let list = value.as_array().filter(|list| !list.is_empty());
    list.is_some_and(|list| list.iter().all(Value::is_array))
}

fn three(value: &Value) -> Option<[f64; 3]> {
    serde_json::from_value(value.clone()).ok()
}

/// The points of a profile or path: a row of numbers for each, with buttons that add and remove.
fn points(ui: &mut Ui, cx: &Fields<'_>, name: &str, value: &Value) -> Option<Value> {
    let mut list: Vec<Vec<f64>> = serde_json::from_value(value.clone()).ok()?;
    let mut changed = false;
    let mut removed = None;
    let mut added = None;
    ui.vertical(|ui| {
        for (index, point) in list.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    for (part, number_now) in point.iter_mut().enumerate() {
                        let text = format!("{name} {} {}", index + 1, part + 1);
                        let kind = Number::of(Unit::Length);
                        let new = number(ui, &text, *number_now, kind, cx.separator, false);
                        if let Some(new) = new {
                            *number_now = new;
                            changed = true;
                        }
                    }
                    let button = |ui: &mut Ui, sign: &str, message: &Message| {
                        let text = resolve(cx.localize, message.message_id, &[]);
                        let response = ui.small_button(sign).on_hover_text(&text);
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, &text)
                        });
                        response.clicked()
                    };
                    if button(ui, "+", &ADD_POINT) {
                        added = Some(index);
                    }
                    if button(ui, "\u{2212}", &REMOVE_POINT) {
                        removed = Some(index);
                    }
                });
            });
        }
    });
    if let Some(index) = added
        && let Some(here) = list.get(index).cloned()
    {
        // Half way to the next point, or as far past the last one as the one before it.
        let other = list
            .get(index + 1)
            .or_else(|| list.get(index.checked_sub(1)?));
        let last = index + 1 == list.len();
        let ends = here.iter().zip(other.unwrap_or(&here));
        let new = ends.map(|(a, b)| {
            if last {
                a + (a - b)
            } else {
                f64::midpoint(*a, *b)
            }
        });
        let new = new.collect();
        list.insert(index + 1, new);
        changed = true;
    }
    // Fewer than two points are no line.
    if let Some(index) = removed.filter(|_| list.len() > 2) {
        list.remove(index);
        changed = true;
    }
    changed.then(|| json!(list))
}

/// The names whose three numbers are lengths along the axes.
const PLACES: [&str; 5] = ["translation", "pivot", "center", "offset", "point"];

/// The field of one setting: its new value.
fn field(
    ui: &mut Ui,
    cx: &Fields<'_>,
    name: &str,
    text: &str,
    schema: &Value,
    value: &Value,
) -> Option<Value> {
    let list = choices(schema);
    if !list.is_empty() {
        let current = value.as_str().unwrap_or_default();
        let mut picked = None;
        let combo = egui::ComboBox::from_id_salt(("choice", name))
            .selected_text(label(cx.localize, current))
            .width(ui.available_width() - 4.0);
        combo.show_ui(ui, |ui| {
            for choice in &list {
                let shown = label(cx.localize, choice);
                if ui.selectable_label(choice == current, shown).clicked() {
                    picked = Some(Value::from(choice.as_str()));
                }
            }
        });
        return picked;
    }
    if is_object(schema) {
        let current = value.as_str().unwrap_or_default();
        let name_of = cx.objects.iter().find(|(id, _)| id == current);
        let mut picked = None;
        let none = resolve(cx.localize, NO_OBJECT.message_id, &[]);
        let combo = egui::ComboBox::from_id_salt(("object", name))
            .selected_text(name_of.map_or(none.as_str(), |(_, name)| name))
            .width(ui.available_width() - 4.0);
        combo.show_ui(ui, |ui| {
            if ui.selectable_label(current.is_empty(), &none).clicked() {
                picked = Some(Value::Null);
            }
            for (id, name) in &cx.objects {
                if ui.selectable_label(id == current, name).clicked() {
                    picked = Some(Value::from(id.as_str()));
                }
            }
        });
        return picked;
    }
    if is_type(schema, "boolean") {
        let mut on = value.as_bool().unwrap_or_default();
        return ui.checkbox(&mut on, "").changed().then_some(on.into());
    }
    if schema.get("x-arc-quantity").is_some()
        || is_type(schema, "number")
        || is_type(schema, "integer")
    {
        let kind = number_kind(schema);
        let now = value.as_f64().unwrap_or_default();
        let new = number(ui, text, now, kind, cx.separator, cx.live)?;
        return Some(if kind.whole {
            #[allow(clippy::cast_possible_truncation, reason = "a rounded count")]
            let whole = new as i64;
            whole.into()
        } else {
            new.into()
        });
    }
    if is_points(value) {
        return points(ui, cx, text, value);
    }
    if is_type(schema, "array")
        && let Some(numbers) = three(value)
    {
        if name.contains("color") || name == "background" {
            return color(ui, name, numbers, cx.live);
        }
        let unit = if PLACES.contains(&name) {
            Unit::Length
        } else {
            Unit::Plain
        };
        let kind = Number::of(unit);
        return vector(ui, text, numbers, kind, cx.separator, cx.live).map(|v| json!(v));
    }
    None
}

/// A color of the document, which is sRGB with parts from 0 to 1. Without `live`, the colors a
/// drag in the picker passes through do not count: each one would be a step to undo.
fn color(ui: &mut Ui, name: &str, value: [f64; 3], live: bool) -> Option<Value> {
    let draft = ui.scope_id().with(("draft", name));
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a part of 1 as a byte"
    )]
    let now = value.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut shown = ui.data(|d| d.get_temp::<[u8; 3]>(draft)).unwrap_or(now);
    let response = ui.color_edit_button_srgb(&mut shown);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, name));
    let changed = response.changed();
    let as_parts = |c: [u8; 3]| json!(c.map(|c| f64::from(c) / 255.0));
    if !live && ui.input(|i| i.pointer.any_down()) {
        if changed {
            ui.data_mut(|d| d.insert_temp(draft, shown));
        }
        return None;
    }
    let drafted = ui.data_mut(|d| d.remove_temp::<[u8; 3]>(draft)).is_some();
    (changed || drafted).then(|| as_parts(shown))
}

/// What the fields of a form share.
pub struct Fields<'a> {
    /// The messages.
    pub localize: &'a dyn Localize,
    /// The decimal separator.
    pub separator: char,
    /// Values count while they are dragged.
    pub live: bool,
    /// The identifiers and names of the objects a setting can name.
    pub objects: Vec<(String, String)>,
}

impl<'a> Fields<'a> {
    /// The fields of a panel.
    #[must_use]
    pub fn of(cx: &PanelContext<'a>, live: bool) -> Self {
        Self {
            localize: cx.localize,
            separator: arc_ui::decimal_separator(cx.language),
            live,
            objects: Vec::new(),
        }
    }

    /// A row for every setting in `schema` that a field can show: the one that was changed.
    pub fn show(
        &self,
        ui: &mut Ui,
        schema: &Value,
        settings: &Map<String, Value>,
    ) -> Option<(String, Value)> {
        let mut out = None;
        let properties = schema.get("properties").and_then(Value::as_object);
        let mut properties: Vec<_> = properties.into_iter().flatten().collect();
        let place = |name: &str| FIRST.iter().position(|n| *n == name).unwrap_or(FIRST.len());
        properties.sort_by_key(|(name, _)| place(name));
        for (name, property) in properties {
            if TARGETS.contains(&name.as_str()) || is_tag(name, property) {
                continue;
            }
            let (optional, inner) = nullable(schema, resolved(schema, property));
            let value = settings
                .get(name)
                .or_else(|| property.get("default"))
                .cloned()
                .unwrap_or_default();
            let names_object = is_object(inner);
            let shows = !choices(inner).is_empty()
                || names_object
                || inner.get("x-arc-quantity").is_some()
                || ["boolean", "number", "integer"]
                    .iter()
                    .any(|t| is_type(inner, t))
                || (is_type(inner, "array")
                    && (optional || three(&value).is_some() || is_points(&value)));
            if !shows {
                continue;
            }
            let text = label(self.localize, name);
            let changed = row(ui, &text, |ui| {
                if !optional || names_object {
                    return field(ui, self, name, &text, inner, &value);
                }
                // Three numbers need the whole row, below the check box.
                let layout = if is_type(inner, "array") {
                    egui::Layout::top_down(egui::Align::Min)
                } else {
                    egui::Layout::left_to_right(egui::Align::Center)
                };
                ui.with_layout(layout, |ui| {
                    let mut automatic = value.is_null();
                    let shown = resolve(self.localize, AUTOMATIC.message_id, &[]);
                    let given = !automatic;
                    if ui.checkbox(&mut automatic, shown).changed() {
                        let start = if is_type(inner, "array") {
                            json!([0.0, 0.0, 0.0])
                        } else {
                            json!(0)
                        };
                        return Some(if automatic { Value::Null } else { start });
                    }
                    given.then(|| field(ui, self, name, &text, inner, &value))?
                })
                .inner
            });
            if let Some(value) = changed {
                out = Some((name.clone(), value));
            }
        }
        out
    }
}
