//! The list of the mesh operations, and the names of their settings.

use meshbuilder_model::tools::extrude::ExtrudeFaces;
use meshbuilder_model::tools::inset::InsetFaces;
use meshbuilder_model::tools::loop_cut::InsertLoop;
use meshbuilder_model::tools::place::{Move, Rotate, Scale};
use meshbuilder_model::tools::remove::{Delete, Merge};
use meshbuilder_model::tools::subdivide::Subdivide;

use crate::Message;
use crate::tool::Tool;

macro_rules! tool {
    ($operation:ty, message_id: $label:literal, message_id: $description:literal) => {
        Tool::of::<$operation>(
            Message { message_id: $label },
            Message {
                message_id: $description,
            },
        )
    };
}

/// Every mesh operation.
#[must_use]
#[rustfmt::skip]
#[allow(clippy::too_many_lines, reason = "a list")]
pub fn tools() -> Vec<Tool> {
    vec![
        // Faces.
        tool!(ExtrudeFaces, message_id: "mb-cmd-mesh-extrude", message_id: "mb-cmd-mesh-extrude-description"),
        tool!(InsetFaces, message_id: "mb-cmd-mesh-inset", message_id: "mb-cmd-mesh-inset-description"),
        tool!(Subdivide, message_id: "mb-cmd-mesh-subdivide", message_id: "mb-cmd-mesh-subdivide-description"),
        // Edges.
        tool!(InsertLoop, message_id: "mb-cmd-mesh-insert-loop", message_id: "mb-cmd-mesh-insert-loop-description"),
        // Vertices and anything.
        tool!(Merge, message_id: "mb-cmd-mesh-merge", message_id: "mb-cmd-mesh-merge-description"),
        tool!(Delete, message_id: "mb-cmd-mesh-delete", message_id: "mb-cmd-mesh-delete-description"),
        tool!(Move, message_id: "mb-cmd-mesh-move", message_id: "mb-cmd-mesh-move-description"),
        tool!(Rotate, message_id: "mb-cmd-mesh-rotate", message_id: "mb-cmd-mesh-rotate-description"),
        tool!(Scale, message_id: "mb-cmd-mesh-scale", message_id: "mb-cmd-mesh-scale-description"),
    ]
}

/// The message identifier of the name of a setting or of one of its choices.
#[must_use]
#[rustfmt::skip]
pub fn setting_label(name: &str) -> Option<&'static str> {
    let message = match name {
        "angle" => Message { message_id: "mb-set-angle" },
        "at" => Message { message_id: "mb-set-at" },
        "axis" => Message { message_id: "mb-set-axis" },
        "center" => Message { message_id: "mb-set-center" },
        "count" => Message { message_id: "mb-set-count" },
        "depth" => Message { message_id: "mb-set-depth" },
        "distance" => Message { message_id: "mb-set-distance" },
        "factor" => Message { message_id: "mb-set-factor" },
        "factors" => Message { message_id: "mb-set-factors" },
        "first" => Message { message_id: "mb-set-first" },
        "individual" => Message { message_id: "mb-set-individual" },
        "last" => Message { message_id: "mb-set-last" },
        "levels" => Message { message_id: "mb-set-levels" },
        "pivot" => Message { message_id: "mb-set-pivot" },
        "translation" => Message { message_id: "mb-set-translation" },
        "simple" => Message { message_id: "mb-set-simple" },
        "x" => Message { message_id: "mb-set-x" },
        "y" => Message { message_id: "mb-set-y" },
        "z" => Message { message_id: "mb-set-z" },
        "cut" => Message { message_id: "mb-set-cut" },
        "object" => Message { message_id: "mb-set-object" },
        "relative" => Message { message_id: "mb-set-relative" },
        "offset" => Message { message_id: "mb-set-offset" },
        "merge" => Message { message_id: "mb-set-merge" },
        "radius" => Message { message_id: "mb-set-radius" },
        "thickness" => Message { message_id: "mb-set-thickness" },
        "operation" => Message { message_id: "mb-set-operation" },
        "union" => Message { message_id: "mb-set-union" },
        "difference" => Message { message_id: "mb-set-difference" },
        "intersection" => Message { message_id: "mb-set-intersection" },
        "ratio" => Message { message_id: "mb-set-ratio" },
        "strength" => Message { message_id: "mb-set-strength" },
        "iterations" => Message { message_id: "mb-set-iterations" },
        "height" => Message { message_id: "mb-set-height" },
        "size" => Message { message_id: "mb-set-size" },
        "seed" => Message { message_id: "mb-set-seed" },
        "length" => Message { message_id: "mb-set-length" },
        "phase" => Message { message_id: "mb-set-phase" },
        "from" => Message { message_id: "mb-set-from" },
        "to" => Message { message_id: "mb-set-to" },
        "keep_volume" => Message { message_id: "mb-set-keep-volume" },
        "width" => Message { message_id: "mb-set-width" },
        "steps" => Message { message_id: "mb-set-steps" },
        _ => return None,
    };
    Some(message.message_id)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// Every setting and every choice has a name for the settings panel.
    #[test]
    fn every_setting_has_a_label() {
        let mut missing = Vec::new();
        let tools = tools().into_iter().map(|tool| tool.settings);
        let modifiers = crate::modifier::modifier_kinds();
        for settings in tools.chain(modifiers.into_iter().map(|kind| kind.settings)) {
            let properties = settings.get("properties").and_then(Value::as_object);
            for (name, schema) in properties.into_iter().flatten() {
                missing.extend(setting_label(name).is_none().then(|| name.clone()));
                let mut choices = Vec::new();
                collect_choices(schema, &mut choices);
                missing.extend(choices.into_iter().filter(|c| setting_label(c).is_none()));
            }
        }
        assert!(missing.is_empty(), "without a label: {missing:?}");
    }

    fn collect_choices(schema: &Value, out: &mut Vec<String>) {
        match schema {
            Value::Object(map) => {
                for (key, value) in map {
                    match (key.as_str(), value) {
                        ("const", Value::String(text)) => out.push(text.clone()),
                        ("enum", Value::Array(list)) => {
                            out.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
                        }
                        ("oneOf" | "anyOf", list) => collect_choices(list, out),
                        _ => {}
                    }
                }
            }
            Value::Array(list) => list.iter().for_each(|s| collect_choices(s, out)),
            _ => {}
        }
    }
}
