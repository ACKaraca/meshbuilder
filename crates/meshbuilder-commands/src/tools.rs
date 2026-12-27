//! The list of the mesh operations, and the names of their settings.

use meshbuilder_model::tools::extrude::ExtrudeFaces;
use meshbuilder_model::tools::inset::InsetFaces;
use meshbuilder_model::tools::loop_cut::InsertLoop;
use meshbuilder_model::tools::place::{Move, Rotate, Scale};
use meshbuilder_model::tools::remove::{Delete, Merge};
use meshbuilder_model::tools::subdivide::Subdivide;

use meshbuilder_model::tools::clean::Clean;
use meshbuilder_model::tools::copy::{DuplicateFaces, Mirror, Solidify, Symmetrize};
use meshbuilder_model::tools::extend::ExtrudeEdges;
use meshbuilder_model::tools::normals::{Flip, MakeConsistent, MarkEdges, Shade};
use meshbuilder_model::tools::shape::{
    Align, Flatten, Randomize, Relax, ShrinkFatten, Slide, ToSphere,
};
use meshbuilder_model::tools::topology::{
    Collapse, Connect, Dissolve, MergeNear, Poke, Quadrangulate, Rip, Separate, SpinEdge,
    SplitEdges, Triangulate,
};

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
        tool!(Dissolve, message_id: "mb-cmd-mesh-dissolve", message_id: "mb-cmd-mesh-dissolve-description"),
        tool!(Collapse, message_id: "mb-cmd-mesh-collapse", message_id: "mb-cmd-mesh-collapse-description"),
        tool!(Connect, message_id: "mb-cmd-mesh-connect", message_id: "mb-cmd-mesh-connect-description"),
        tool!(SplitEdges, message_id: "mb-cmd-mesh-split-edges", message_id: "mb-cmd-mesh-split-edges-description"),
        tool!(Poke, message_id: "mb-cmd-mesh-poke", message_id: "mb-cmd-mesh-poke-description"),
        tool!(Triangulate, message_id: "mb-cmd-mesh-triangulate", message_id: "mb-cmd-mesh-triangulate-description"),
        tool!(Quadrangulate, message_id: "mb-cmd-mesh-quadrangulate", message_id: "mb-cmd-mesh-quadrangulate-description"),
        tool!(MergeNear, message_id: "mb-cmd-mesh-merge-near", message_id: "mb-cmd-mesh-merge-near-description"),
        tool!(Separate, message_id: "mb-cmd-mesh-separate", message_id: "mb-cmd-mesh-separate-description"),
        tool!(Rip, message_id: "mb-cmd-mesh-rip", message_id: "mb-cmd-mesh-rip-description"),
        tool!(SpinEdge, message_id: "mb-cmd-mesh-spin-edge", message_id: "mb-cmd-mesh-spin-edge-description"),
        tool!(ExtrudeEdges, message_id: "mb-cmd-mesh-extrude-edges", message_id: "mb-cmd-mesh-extrude-edges-description"),
        tool!(Relax, message_id: "mb-cmd-mesh-relax", message_id: "mb-cmd-mesh-relax-description"),
        tool!(Flatten, message_id: "mb-cmd-mesh-flatten", message_id: "mb-cmd-mesh-flatten-description"),
        tool!(ToSphere, message_id: "mb-cmd-mesh-to-sphere", message_id: "mb-cmd-mesh-to-sphere-description"),
        tool!(ShrinkFatten, message_id: "mb-cmd-mesh-shrink-fatten", message_id: "mb-cmd-mesh-shrink-fatten-description"),
        tool!(Slide, message_id: "mb-cmd-mesh-slide", message_id: "mb-cmd-mesh-slide-description"),
        tool!(Randomize, message_id: "mb-cmd-mesh-randomize", message_id: "mb-cmd-mesh-randomize-description"),
        tool!(Align, message_id: "mb-cmd-mesh-align", message_id: "mb-cmd-mesh-align-description"),
        tool!(Flip, message_id: "mb-cmd-mesh-flip", message_id: "mb-cmd-mesh-flip-description"),
        tool!(MakeConsistent, message_id: "mb-cmd-mesh-make-consistent", message_id: "mb-cmd-mesh-make-consistent-description"),
        tool!(Shade, message_id: "mb-cmd-mesh-shade", message_id: "mb-cmd-mesh-shade-description"),
        tool!(MarkEdges, message_id: "mb-cmd-mesh-mark-edges", message_id: "mb-cmd-mesh-mark-edges-description"),
        tool!(Mirror, message_id: "mb-cmd-mesh-mirror", message_id: "mb-cmd-mesh-mirror-description"),
        tool!(Symmetrize, message_id: "mb-cmd-mesh-symmetrize", message_id: "mb-cmd-mesh-symmetrize-description"),
        tool!(DuplicateFaces, message_id: "mb-cmd-mesh-duplicate-faces", message_id: "mb-cmd-mesh-duplicate-faces-description"),
        tool!(Solidify, message_id: "mb-cmd-mesh-solidify", message_id: "mb-cmd-mesh-solidify-description"),
        tool!(Clean, message_id: "mb-cmd-mesh-clean", message_id: "mb-cmd-mesh-clean-description"),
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
        "offset" => Message { message_id: "mb-set-offset" },
        "height" => Message { message_id: "mb-set-height" },
        "mode" => Message { message_id: "mb-set-mode" },
        "sharp" => Message { message_id: "mb-set-sharp" },
        "seam" => Message { message_id: "mb-set-seam" },
        "crease" => Message { message_id: "mb-set-crease" },
        "strength" => Message { message_id: "mb-set-strength" },
        "iterations" => Message { message_id: "mb-set-iterations" },
        "keep_border" => Message { message_id: "mb-set-keep-border" },
        "plane" => Message { message_id: "mb-set-plane" },
        "amount" => Message { message_id: "mb-set-amount" },
        "seed" => Message { message_id: "mb-set-seed" },
        "to" => Message { message_id: "mb-set-to" },
        "position" => Message { message_id: "mb-set-position" },
        "copy" => Message { message_id: "mb-set-copy" },
        "weld" => Message { message_id: "mb-set-weld" },
        "direction" => Message { message_id: "mb-set-direction" },
        "thickness" => Message { message_id: "mb-set-thickness" },
        "fit" => Message { message_id: "mb-set-fit" },
        "x" => Message { message_id: "mb-set-x" },
        "y" => Message { message_id: "mb-set-y" },
        "z" => Message { message_id: "mb-set-z" },
        "min" => Message { message_id: "mb-set-min" },
        "middle" => Message { message_id: "mb-set-middle" },
        "max" => Message { message_id: "mb-set-max" },
        "auto" => Message { message_id: "mb-set-auto" },
        "flat" => Message { message_id: "mb-set-flat" },
        "smooth" => Message { message_id: "mb-set-smooth" },
        "positive_to_negative" => Message { message_id: "mb-set-positive-to-negative" },
        "negative_to_positive" => Message { message_id: "mb-set-negative-to-positive" },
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
        for tool in tools() {
            let properties = tool.settings.get("properties").and_then(Value::as_object);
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
