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

/// The names that say which variant a list of settings belongs to; they are no settings.
const TAGS: [&str; 2] = ["shape", "kind"];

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
    let field = DragValue::new(&mut shown)
        .speed(speed)
        .range(kind.min * factor..=kind.max * factor)
        .suffix(suffix)
        .update_while_editing(false)
        .custom_formatter(move |n, _| {
            let text = format!("{n:.4}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            text.replace('.', &separator.to_string())
        })
        .custom_parser(move |text| match unit {
            Unit::Length => parse_quantity(text, Dimension::LENGTH).ok(),
            _ => {
                let text = text.trim().trim_end_matches('\u{b0}').trim();
                text.replace(',', ".").parse().ok()
            }
        });
    let response = ui.add(field);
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
        ui.spacing_mut().interact_size.x = width.max(24.0);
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
    }
}

fn three(value: &Value) -> Option<[f64; 3]> {
    serde_json::from_value(value.clone()).ok()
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
    if is_type(schema, "array")
        && let Some(numbers) = three(value)
    {
        if name.contains("color") {
            #[allow(clippy::cast_possible_truncation, reason = "a part of a color")]
            let mut color = numbers.map(|c| c as f32);
            let changed = ui.color_edit_button_rgb(&mut color).changed();
            return changed.then(|| json!(color));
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

/// What the fields of a form share.
pub struct Fields<'a> {
    /// The messages.
    pub localize: &'a dyn Localize,
    /// The decimal separator.
    pub separator: char,
    /// Values count while they are dragged.
    pub live: bool,
}

impl<'a> Fields<'a> {
    /// The fields of a panel.
    #[must_use]
    pub fn of(cx: &PanelContext<'a>, live: bool) -> Self {
        Self {
            localize: cx.localize,
            separator: arc_ui::decimal_separator(cx.language),
            live,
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
        for (name, property) in properties.into_iter().flatten() {
            if TARGETS.contains(&name.as_str()) || TAGS.contains(&name.as_str()) {
                continue;
            }
            let (optional, inner) = nullable(schema, resolved(schema, property));
            let value = settings
                .get(name)
                .or_else(|| property.get("default"))
                .cloned()
                .unwrap_or_default();
            let shows = !choices(inner).is_empty()
                || inner.get("x-arc-quantity").is_some()
                || ["boolean", "number", "integer"]
                    .iter()
                    .any(|t| is_type(inner, t))
                || (is_type(inner, "array") && (optional || three(&value).is_some()));
            if !shows {
                continue;
            }
            let text = label(self.localize, name);
            let changed = row(ui, &text, |ui| {
                if !optional {
                    return field(ui, self, name, &text, inner, &value);
                }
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
            });
            if let Some(value) = changed {
                out = Some((name.clone(), value));
            }
        }
        out
    }
}
