//! The list of the mesh operations, and the names of their settings.

use meshbuilder_model::tools::extrude::ExtrudeFaces;
use meshbuilder_model::tools::inset::InsetFaces;
use meshbuilder_model::tools::loop_cut::InsertLoop;
use meshbuilder_model::tools::place::{Move, Rotate, Scale};
use meshbuilder_model::tools::remove::{Delete, Merge};
use meshbuilder_model::tools::subdivide::Subdivide;
use meshbuilder_model::tools::uv::{PackUv, ProjectUv, TransformUv, Unwrap};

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
        // Texture coordinates.
        tool!(ProjectUv, message_id: "mb-cmd-mesh-project-uv", message_id: "mb-cmd-mesh-project-uv-description"),
        tool!(Unwrap, message_id: "mb-cmd-mesh-unwrap", message_id: "mb-cmd-mesh-unwrap-description"),
        tool!(TransformUv, message_id: "mb-cmd-mesh-transform-uv", message_id: "mb-cmd-mesh-transform-uv-description"),
        tool!(PackUv, message_id: "mb-cmd-mesh-pack-uv", message_id: "mb-cmd-mesh-pack-uv-description"),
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
        "hidden" => Message { message_id: "mb-set-hidden" },
        "locked" => Message { message_id: "mb-set-locked" },
        "name" => Message { message_id: "mb-set-name" },
        "position" => Message { message_id: "mb-set-position" },
        "rotation" => Message { message_id: "mb-set-rotation" },
        "scale" => Message { message_id: "mb-set-scale" },
        "major_radius" => Message { message_id: "mb-set-major-radius" },
        "minor_radius" => Message { message_id: "mb-set-minor-radius" },
        "sides" => Message { message_id: "mb-set-sides" },
        "kind" => Message { message_id: "mb-set-kind" },
        "tetrahedron" => Message { message_id: "mb-set-tetrahedron" },
        "octahedron" => Message { message_id: "mb-set-octahedron" },
        "dodecahedron" => Message { message_id: "mb-set-dodecahedron" },
        "icosahedron" => Message { message_id: "mb-set-icosahedron" },
        "columns" => Message { message_id: "mb-set-columns" },
        "rows" => Message { message_id: "mb-set-rows" },
        "rounding" => Message { message_id: "mb-set-rounding" },
        "x_segments" => Message { message_id: "mb-set-x-segments" },
        "y_segments" => Message { message_id: "mb-set-y-segments" },
        "z_segments" => Message { message_id: "mb-set-z-segments" },
        "wire_radius" => Message { message_id: "mb-set-wire-radius" },
        "turns" => Message { message_id: "mb-set-turns" },
        "segments" => Message { message_id: "mb-set-segments" },
        "radius" => Message { message_id: "mb-set-radius" },
        "top_radius" => Message { message_id: "mb-set-top-radius" },
        "height" => Message { message_id: "mb-set-height" },
        "width" => Message { message_id: "mb-set-width" },
        "rings" => Message { message_id: "mb-set-rings" },
        "inner_radius" => Message { message_id: "mb-set-inner-radius" },
        "steps" => Message { message_id: "mb-set-steps" },
        "tooth_depth" => Message { message_id: "mb-set-tooth-depth" },
        "teeth" => Message { message_id: "mb-set-teeth" },
        "points" => Message { message_id: "mb-set-points" },
        "profile" => Message { message_id: "mb-set-profile" },
        "caps" => Message { message_id: "mb-set-caps" },
        "path" => Message { message_id: "mb-set-path" },
        "closed" => Message { message_id: "mb-set-closed" },
        "smooth" => Message { message_id: "mb-set-smooth" },
        "samples" => Message { message_id: "mb-set-samples" },
        "method" => Message { message_id: "mb-set-method" },
        "planar" => Message { message_id: "mb-set-planar" },
        "box" => Message { message_id: "mb-set-box" },
        "cylinder" => Message { message_id: "mb-set-cylinder" },
        "sphere" => Message { message_id: "mb-set-sphere" },
        "x" => Message { message_id: "mb-set-x" },
        "y" => Message { message_id: "mb-set-y" },
        "z" => Message { message_id: "mb-set-z" },
        "normal" => Message { message_id: "mb-set-normal" },
        "margin" => Message { message_id: "mb-set-margin" },
        "offset" => Message { message_id: "mb-set-offset" },
        "soft" => Message { message_id: "mb-set-soft" },
        "soft_radius" => Message { message_id: "mb-set-soft-radius" },
        "soft_falloff" => Message { message_id: "mb-set-soft-falloff" },
        "connected" => Message { message_id: "mb-set-connected" },
        "linear" => Message { message_id: "mb-set-linear" },
        "sharp" => Message { message_id: "mb-set-sharp" },
        "constant" => Message { message_id: "mb-set-constant" },
        "brush" => Message { message_id: "mb-set-brush" },
        "strength" => Message { message_id: "mb-set-strength" },
        "falloff" => Message { message_id: "mb-set-falloff" },
        "spacing" => Message { message_id: "mb-set-spacing" },
        "invert" => Message { message_id: "mb-set-invert" },
        "symmetry_x" => Message { message_id: "mb-set-symmetry-x" },
        "symmetry_y" => Message { message_id: "mb-set-symmetry-y" },
        "symmetry_z" => Message { message_id: "mb-set-symmetry-z" },
        "front_faces" => Message { message_id: "mb-set-front-faces" },
        "auto_smooth" => Message { message_id: "mb-set-auto-smooth" },
        "draw" => Message { message_id: "mb-set-draw" },
        "grab" => Message { message_id: "mb-set-grab" },
        "inflate" => Message { message_id: "mb-set-inflate" },
        "flatten" => Message { message_id: "mb-set-flatten" },
        "pinch" => Message { message_id: "mb-set-pinch" },
        "crease" => Message { message_id: "mb-set-crease" },
        "clay" => Message { message_id: "mb-set-clay" },
        "scrape" => Message { message_id: "mb-set-scrape" },
        _ => return None,
    };
    Some(message.message_id)
}

#[cfg(test)]
mod tests {
    use arc_command::schema::schema_for;
    use meshbuilder_model::sculpt::Brush;
    use serde_json::Value;

    use super::*;

    /// Every setting and every choice has a name for the settings panel.
    #[test]
    fn every_setting_has_a_label() {
        let mut missing = Vec::new();
        let brush = schema_for::<Brush>();
        for settings in tools().into_iter().map(|t| t.settings).chain([brush]) {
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
