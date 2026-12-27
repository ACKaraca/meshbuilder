//! The list of the mesh operations, and the names of their settings.

use meshbuilder_model::tools::extrude::ExtrudeFaces;
use meshbuilder_model::tools::inset::InsetFaces;
use meshbuilder_model::tools::loop_cut::InsertLoop;
use meshbuilder_model::tools::place::{Move, Rotate, Scale};
use meshbuilder_model::tools::remove::{Delete, Merge};
use meshbuilder_model::tools::subdivide::Subdivide;
use meshbuilder_model::tools::uv::{PackUv, ProjectUv, TransformUv, Unwrap};

use meshbuilder_model::tools::bevel::{BevelEdges, BevelVertices};
use meshbuilder_model::tools::bridge::Bridge;
use meshbuilder_model::tools::fill::Fill;
use meshbuilder_model::tools::knife::Knife;
use meshbuilder_model::tools::slice::Slice;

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
        // Texture coordinates.
        tool!(ProjectUv, message_id: "mb-cmd-mesh-project-uv", message_id: "mb-cmd-mesh-project-uv-description"),
        tool!(Unwrap, message_id: "mb-cmd-mesh-unwrap", message_id: "mb-cmd-mesh-unwrap-description"),
        tool!(TransformUv, message_id: "mb-cmd-mesh-transform-uv", message_id: "mb-cmd-mesh-transform-uv-description"),
        tool!(PackUv, message_id: "mb-cmd-mesh-pack-uv", message_id: "mb-cmd-mesh-pack-uv-description"),
        // Cutting and joining.
        tool!(BevelEdges, message_id: "mb-cmd-mesh-bevel", message_id: "mb-cmd-mesh-bevel-description"),
        tool!(BevelVertices, message_id: "mb-cmd-mesh-bevel-vertices", message_id: "mb-cmd-mesh-bevel-vertices-description"),
        tool!(Bridge, message_id: "mb-cmd-mesh-bridge", message_id: "mb-cmd-mesh-bridge-description"),
        tool!(Fill, message_id: "mb-cmd-mesh-fill", message_id: "mb-cmd-mesh-fill-description"),
        tool!(Slice, message_id: "mb-cmd-mesh-slice", message_id: "mb-cmd-mesh-slice-description"),
        tool!(Knife, message_id: "mb-cmd-mesh-knife", message_id: "mb-cmd-mesh-knife-description"),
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
#[allow(clippy::too_many_lines, reason = "a list")]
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
        "simple" => Message { message_id: "mb-set-simple" },
        "cut" => Message { message_id: "mb-set-cut" },
        "object" => Message { message_id: "mb-set-object" },
        "relative" => Message { message_id: "mb-set-relative" },
        "merge_distance" => Message { message_id: "mb-set-merge-distance" },
        "merge" => Message { message_id: "mb-set-merge" },
        "thickness" => Message { message_id: "mb-set-thickness" },
        "operation" => Message { message_id: "mb-set-operation" },
        "union" => Message { message_id: "mb-set-union" },
        "difference" => Message { message_id: "mb-set-difference" },
        "intersection" => Message { message_id: "mb-set-intersection" },
        "ratio" => Message { message_id: "mb-set-ratio" },
        "strength" => Message { message_id: "mb-set-strength" },
        "iterations" => Message { message_id: "mb-set-iterations" },
        "size" => Message { message_id: "mb-set-size" },
        "seed" => Message { message_id: "mb-set-seed" },
        "length" => Message { message_id: "mb-set-length" },
        "phase" => Message { message_id: "mb-set-phase" },
        "from" => Message { message_id: "mb-set-from" },
        "to" => Message { message_id: "mb-set-to" },
        "keep_volume" => Message { message_id: "mb-set-keep-volume" },
        "back" => Message { message_id: "mb-set-back" },
        "both" => Message { message_id: "mb-set-both" },
        "clamp" => Message { message_id: "mb-set-clamp" },
        "face" => Message { message_id: "mb-set-face" },
        "fan" => Message { message_id: "mb-set-fan" },
        "fill" => Message { message_id: "mb-set-fill" },
        "front" => Message { message_id: "mb-set-front" },
        "grid" => Message { message_id: "mb-set-grid" },
        "keep" => Message { message_id: "mb-set-keep" },
        "point" => Message { message_id: "mb-set-point" },
        "snap" => Message { message_id: "mb-set-snap" },
        "twist" => Message { message_id: "mb-set-twist" },
        "mode" => Message { message_id: "mb-set-mode" },
        "sharp" => Message { message_id: "mb-set-sharp" },
        "seam" => Message { message_id: "mb-set-seam" },
        "crease" => Message { message_id: "mb-set-crease" },
        "keep_border" => Message { message_id: "mb-set-keep-border" },
        "plane" => Message { message_id: "mb-set-plane" },
        "amount" => Message { message_id: "mb-set-amount" },
        "align_to" => Message { message_id: "mb-set-align-to" },
        "copy" => Message { message_id: "mb-set-copy" },
        "weld" => Message { message_id: "mb-set-weld" },
        "direction" => Message { message_id: "mb-set-direction" },
        "fit" => Message { message_id: "mb-set-fit" },
        "min" => Message { message_id: "mb-set-min" },
        "middle" => Message { message_id: "mb-set-middle" },
        "max" => Message { message_id: "mb-set-max" },
        "auto" => Message { message_id: "mb-set-auto" },
        "flat" => Message { message_id: "mb-set-flat" },
        "positive_to_negative" => Message { message_id: "mb-set-positive-to-negative" },
        "negative_to_positive" => Message { message_id: "mb-set-negative-to-positive" },
        "soft" => Message { message_id: "mb-set-soft" },
        "soft_radius" => Message { message_id: "mb-set-soft-radius" },
        "soft_falloff" => Message { message_id: "mb-set-soft-falloff" },
        "connected" => Message { message_id: "mb-set-connected" },
        "linear" => Message { message_id: "mb-set-linear" },
        "constant" => Message { message_id: "mb-set-constant" },
        "brush" => Message { message_id: "mb-set-brush" },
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
        "clay" => Message { message_id: "mb-set-clay" },
        "scrape" => Message { message_id: "mb-set-scrape" },
        "color" => Message { message_id: "mb-set-color" },
        "roughness" => Message { message_id: "mb-set-roughness" },
        "metallic" => Message { message_id: "mb-set-metallic" },
        "opacity" => Message { message_id: "mb-set-opacity" },
        "emission" => Message { message_id: "mb-set-emission" },
        "perspective" => Message { message_id: "mb-set-perspective" },
        "parallel" => Message { message_id: "mb-set-parallel" },
        "fov" => Message { message_id: "mb-set-fov" },
        "near" => Message { message_id: "mb-set-near" },
        "far" => Message { message_id: "mb-set-far" },
        "start" => Message { message_id: "mb-set-start" },
        "end" => Message { message_id: "mb-set-end" },
        "rate" => Message { message_id: "mb-set-rate" },
        "camera" => Message { message_id: "mb-set-camera" },
        "background" => Message { message_id: "mb-set-background" },
        "transparent" => Message { message_id: "mb-set-transparent" },
        "frame" => Message { message_id: "mb-set-frame" },
        "ease_in" => Message { message_id: "mb-set-ease-in" },
        "ease_out" => Message { message_id: "mb-set-ease-out" },
        "ease_in_out" => Message { message_id: "mb-set-ease-in-out" },
        "hold" => Message { message_id: "mb-set-hold" },
        "repeat" => Message { message_id: "mb-set-repeat" },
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
        let tools = tools().into_iter().map(|tool| tool.settings);
        let modifiers = crate::modifier::modifier_kinds();
        let modifiers = modifiers.into_iter().map(|kind| kind.settings);
        for settings in tools.chain(modifiers).chain([schema_for::<Brush>()]) {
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
