//! The command tabs above the viewport: which tools a tab holds and the icon of each. The names
//! and the descriptions are those of the commands.

use arc_app::shell::{ButtonSize, CommandGroup, CommandTab, ToolItem};
use arc_command::Registry;
use meshbuilder_commands::modifier::{ADD, Kind, modifier_kinds};
use meshbuilder_commands::object::CREATE;
use meshbuilder_commands::shapes::shapes;

/// A message of the tabs.
struct Message {
    message_id: &'static str,
}

/// A tool: the line that starts it, its icon and its name where that of the command does not say
/// enough. An icon that starts with `!` is drawn large.
type Tool = (&'static str, &'static str, Option<Message>);

/// A group of tools with its name.
type Tools = (Message, &'static [Tool]);

const ZOOM_EXTENTS: Message = Message {
    message_id: "mb-app-tool-zoom-extents",
};

/// The tools of a tab: lines with their icons and, where needed, names.
macro_rules! tools {
    ($(message_id: $group:literal => [$($line:literal, $icon:literal $(, message_id: $name:literal)?;)*])*) => {
        &[$((
            Message { message_id: $group },
            &[$(($line, $icon, tools!(@name $($name)?))),*],
        )),*]
    };
    (@name) => { None };
    (@name $name:literal) => { Some(Message { message_id: $name }) };
}

#[rustfmt::skip]
const EDIT: &[Tools] = tools![
    message_id: "mb-app-group-change" => [
        "meshbuilder.object.move", "!move";
        "meshbuilder.object.rotate", "rotate";
        "meshbuilder.object.scale", "scale";
        "meshbuilder.object.duplicate", "duplicate";
        "meshbuilder.object.instance", "instance";
        "meshbuilder.object.delete", "delete";
    ]
    message_id: "mb-app-group-combine" => [
        "meshbuilder.object.boolean operation=union", "!boolean-union", message_id: "mb-app-tool-union";
        "meshbuilder.object.boolean operation=difference", "!boolean-difference", message_id: "mb-app-tool-difference";
        "meshbuilder.object.boolean operation=intersection", "!boolean-intersection", message_id: "mb-app-tool-intersection";
        "meshbuilder.object.join", "join", message_id: "mb-app-tool-join";
        "meshbuilder.object.separate", "separate", message_id: "mb-app-tool-separate";
    ]
    message_id: "mb-app-group-show" => [
        "view.hide", "hide", message_id: "mb-app-tool-hide";
        "view.isolate", "isolate", message_id: "mb-app-tool-isolate";
        "view.show_all", "show-all", message_id: "mb-app-tool-show-all";
    ]
    message_id: "mb-app-group-history" => [
        "app.edit.undo", "undo";
        "app.edit.redo", "redo";
    ]
    message_id: "mb-app-group-files" => [
        "meshbuilder.file.import_mesh", "import";
        "meshbuilder.file.export_mesh", "export";
    ]
];

#[rustfmt::skip]
const MESH: &[Tools] = tools![
    message_id: "mb-app-group-add" => [
        "meshbuilder.mesh.extrude_faces", "!extrude", message_id: "mb-app-tool-extrude";
        "meshbuilder.mesh.inset_faces", "!inset", message_id: "mb-app-tool-inset";
        "meshbuilder.mesh.bevel", "!bevel", message_id: "mb-app-tool-bevel";
        "meshbuilder.mesh.insert_loop", "!loop-cut", message_id: "mb-app-tool-loop";
        "meshbuilder.mesh.bevel_vertices", "bevel-vertices", message_id: "mb-app-tool-bevel-vertices";
        "meshbuilder.mesh.extrude_edges", "extrude-edges";
        "meshbuilder.mesh.duplicate_faces", "duplicate-faces";
        "meshbuilder.mesh.solidify", "solidify";
        "meshbuilder.mesh.bridge", "bridge";
        "meshbuilder.mesh.fill", "fill";
        "meshbuilder.mesh.poke", "poke";
        "meshbuilder.mesh.subdivide", "subdivide";
    ]
    message_id: "mb-app-group-cut" => [
        "meshbuilder.mesh.knife", "!knife", message_id: "mb-app-tool-knife";
        "meshbuilder.mesh.slice", "slice";
        "meshbuilder.mesh.connect", "connect";
        "meshbuilder.mesh.split_edges", "split-edges";
    ]
    message_id: "mb-app-group-remove" => [
        "meshbuilder.mesh.merge", "merge";
        "meshbuilder.mesh.merge_near", "merge-near";
        "meshbuilder.mesh.collapse", "collapse-edge";
        "meshbuilder.mesh.dissolve", "dissolve";
        "meshbuilder.mesh.separate", "separate-faces";
        "meshbuilder.mesh.rip", "rip";
        "meshbuilder.mesh.delete", "delete", message_id: "mb-app-tool-delete";
    ]
];

#[rustfmt::skip]
const SHAPE: &[Tools] = tools![
    message_id: "mb-app-group-move" => [
        "meshbuilder.mesh.shrink_fatten", "!shrink-fatten", message_id: "mb-app-tool-shrink";
        "meshbuilder.mesh.slide", "slide";
        "meshbuilder.mesh.relax", "relax";
        "meshbuilder.mesh.flatten", "flatten";
        "meshbuilder.mesh.align", "align";
        "meshbuilder.mesh.to_sphere", "to-sphere";
        "meshbuilder.mesh.randomize", "randomize";
        "meshbuilder.mesh.mirror", "mirror";
        "meshbuilder.mesh.symmetrize", "symmetrize";
    ]
    message_id: "mb-app-group-faces" => [
        "meshbuilder.mesh.triangulate", "triangulate";
        "meshbuilder.mesh.quadrangulate", "quadrangulate";
        "meshbuilder.mesh.spin_edge", "spin-edge";
        "meshbuilder.mesh.flip", "flip";
        "meshbuilder.mesh.make_consistent", "make-consistent";
        "meshbuilder.mesh.clean", "clean";
    ]
    message_id: "mb-app-group-shading" => [
        "meshbuilder.mesh.shade mode=smooth", "shade-smooth", message_id: "mb-app-tool-smooth";
        "meshbuilder.mesh.shade mode=flat", "shade-flat", message_id: "mb-app-tool-flat";
        "meshbuilder.mesh.shade mode=auto", "shade-auto", message_id: "mb-app-tool-auto";
        "meshbuilder.mesh.mark_edges sharp=true", "mark-sharp", message_id: "mb-app-tool-sharp";
        "meshbuilder.mesh.mark_edges seam=true", "mark-seam", message_id: "mb-app-tool-seam";
        "meshbuilder.mesh.mark_edges crease=1", "mark-crease", message_id: "mb-app-tool-crease";
    ]
];

#[rustfmt::skip]
const SELECT: &[Tools] = tools![
    message_id: "mb-app-group-select" => [
        "meshbuilder.mesh.select kind=all", "!select-all", message_id: "mb-app-tool-all";
        "meshbuilder.mesh.select kind=inverse", "!select-invert", message_id: "mb-app-tool-inverse";
        "meshbuilder.mesh.select kind=linked", "select-linked", message_id: "mb-app-tool-linked";
        "meshbuilder.mesh.select kind=grow", "select-more", message_id: "mb-app-tool-grow";
        "meshbuilder.mesh.select kind=shrink", "select-less", message_id: "mb-app-tool-less";
        "meshbuilder.mesh.select kind=edge_loop", "select-loop", message_id: "mb-app-tool-edge-loop";
        "meshbuilder.mesh.select kind=edge_ring", "select-ring", message_id: "mb-app-tool-edge-ring";
        "meshbuilder.mesh.select kind=face_loop", "loop-cut", message_id: "mb-app-tool-face-loop";
        "meshbuilder.mesh.select kind=similar_normal", "align", message_id: "mb-app-tool-similar";
        "meshbuilder.mesh.select kind=boundary", "select-boundary", message_id: "mb-app-tool-boundary";
        "meshbuilder.mesh.select kind=border", "separate-faces", message_id: "mb-app-tool-border";
        "meshbuilder.mesh.select kind=non_manifold", "make-consistent", message_id: "mb-app-tool-non-manifold";
    ]
];

#[rustfmt::skip]
const UV: &[Tools] = tools![
    message_id: "mb-app-group-uv" => [
        "meshbuilder.mesh.unwrap", "!uv-unwrap";
        "meshbuilder.mesh.project_uv method=box", "uv-box", message_id: "mb-app-tool-uv-box";
        "meshbuilder.mesh.project_uv method=cylinder", "uv-cylinder", message_id: "mb-app-tool-uv-cylinder";
        "meshbuilder.mesh.project_uv method=sphere", "uv-sphere", message_id: "mb-app-tool-uv-sphere";
        "meshbuilder.mesh.project_uv method=planar", "uv-planar", message_id: "mb-app-tool-uv-planar";
        "meshbuilder.mesh.transform_uv", "uv-transform";
        "meshbuilder.mesh.pack_uv", "uv-pack";
    ]
];

#[rustfmt::skip]
const SCULPT: &[Tools] = tools![
    message_id: "mb-app-group-brushes" => [
        "sculpt.draw", "!sculpt-draw", message_id: "mb-app-tool-draw";
        "sculpt.clay", "!sculpt-clay", message_id: "mb-app-tool-clay";
        "sculpt.smooth", "!sculpt-smooth", message_id: "mb-app-tool-sculpt-smooth";
        "sculpt.grab", "!sculpt-grab", message_id: "mb-app-tool-grab";
        "sculpt.inflate", "sculpt-inflate", message_id: "mb-app-tool-inflate";
        "sculpt.flatten", "sculpt-flatten", message_id: "mb-app-tool-sculpt-flatten";
        "sculpt.pinch", "sculpt-pinch", message_id: "mb-app-tool-pinch";
        "sculpt.crease", "sculpt-crease", message_id: "mb-app-tool-sculpt-crease";
        "sculpt.scrape", "sculpt-scrape", message_id: "mb-app-tool-scrape";
    ]
];

#[rustfmt::skip]
const SCENE: &[Tools] = tools![
    message_id: "mb-app-group-camera" => [
        "camera.add", "!camera", message_id: "mb-app-tool-camera-add";
        "camera.look_through", "!display-shaded", message_id: "mb-app-tool-look-through";
        "camera.to_view", "move", message_id: "mb-app-tool-camera-to-view";
        "camera.use", "check", message_id: "mb-app-tool-camera-use";
    ]
    message_id: "mb-app-group-structure" => [
        "meshbuilder.object.create_empty", "empty", message_id: "mb-app-tool-empty";
        "meshbuilder.object.group", "group", message_id: "mb-app-tool-group";
    ]
    message_id: "mb-app-group-pictures" => [
        "meshbuilder.render.picture", "!render-image";
        "meshbuilder.render.sequence", "render-sequence";
    ]
];

#[rustfmt::skip]
const ANIMATION: &[Tools] = tools![
    message_id: "mb-app-group-play" => [
        "animation.play", "!play", message_id: "mb-app-tool-play";
        "animation.to_start", "to-start", message_id: "mb-app-tool-to-start";
        "animation.back", "step-back", message_id: "mb-app-tool-back";
        "animation.forward", "step-forward", message_id: "mb-app-tool-forward";
        "animation.to_end", "to-end", message_id: "mb-app-tool-to-end";
    ]
    message_id: "mb-app-group-keys" => [
        "animation.key", "!key-add", message_id: "mb-app-tool-key";
        "animation.remove_key", "key-delete", message_id: "mb-app-tool-key-remove";
        "meshbuilder.animation.clear", "clean", message_id: "mb-app-tool-clear";
    ]
    message_id: "mb-app-group-ways" => [
        "meshbuilder.animation.set_interpolation interpolation=smooth", "wave", message_id: "mb-app-tool-smooth-way";
        "meshbuilder.animation.set_interpolation interpolation=linear", "slide", message_id: "mb-app-tool-linear-way";
        "meshbuilder.animation.set_interpolation interpolation=constant", "stairs", message_id: "mb-app-tool-constant-way";
    ]
    message_id: "mb-app-group-paths" => [
        "meshbuilder.animation.orbit", "torus", message_id: "mb-app-tool-orbit";
        "animation.follow", "curve-deform", message_id: "mb-app-tool-follow";
    ]
];

fn button(registry: &Registry, (line, icon, name): &Tool) -> Option<ToolItem> {
    let command = line.split(' ').next().unwrap_or_default();
    // Lines without a command choose something in the viewport.
    let spec = registry.get(command);
    let label = match name {
        Some(name) => name.message_id,
        None => spec?.label(),
    };
    let large = icon.strip_prefix('!');
    Some(ToolItem::IconButton {
        label: label.to_owned(),
        hint: spec.map(|spec| spec.description().to_owned()),
        line: (*line).to_owned(),
        icon: large.unwrap_or(icon).to_owned(),
        size: if large.is_some() {
            ButtonSize::Large
        } else {
            ButtonSize::Small
        },
    })
}

fn tab(registry: &Registry, label: &Message, groups: &[Tools]) -> CommandTab {
    let group = |(label, tools): &Tools| CommandGroup {
        label: label.message_id.to_owned(),
        items: tools.iter().filter_map(|t| button(registry, t)).collect(),
    };
    CommandTab {
        label: label.message_id.to_owned(),
        groups: groups.iter().map(group).collect(),
        context: None,
    }
}

/// The shapes, the first ones large.
fn create() -> CommandTab {
    let item =
        |(index, shape): (usize, meshbuilder_commands::shapes::ShapeInfo)| ToolItem::IconButton {
            label: shape.label.to_owned(),
            hint: None,
            line: format!("{CREATE} {}", shape.name),
            icon: shape.name.replace('_', "-"),
            size: if index < LARGE_SHAPES {
                ButtonSize::Large
            } else {
                ButtonSize::Small
            },
        };
    CommandTab {
        label: TAB_CREATE.message_id.to_owned(),
        groups: vec![CommandGroup {
            label: GROUP_SHAPES.message_id.to_owned(),
            items: shapes().into_iter().enumerate().map(item).collect(),
        }],
        context: None,
    }
}

const LARGE_SHAPES: usize = 1;
const TAB_CREATE: Message = Message {
    message_id: "mb-app-tab-create",
};
const GROUP_SHAPES: Message = Message {
    message_id: "mb-app-group-shapes",
};

/// The modifiers, the first ones large. Each button adds one to the selected object.
fn modify() -> CommandTab {
    let item = |(index, kind): (usize, Kind)| ToolItem::IconButton {
        label: kind.label.to_owned(),
        hint: Some(kind.description.to_owned()),
        line: format!("{ADD} {}", kind.name),
        icon: modifier_icon(&kind.name).to_owned(),
        size: if index < LARGE_MODIFIERS {
            ButtonSize::Large
        } else {
            ButtonSize::Small
        },
    };
    CommandTab {
        label: TAB_MODIFY.message_id.to_owned(),
        groups: vec![CommandGroup {
            label: GROUP_MODIFY.message_id.to_owned(),
            items: modifier_kinds().into_iter().enumerate().map(item).collect(),
        }],
        context: None,
    }
}

/// The icon of the modifier `name`.
fn modifier_icon(name: &str) -> &str {
    match name {
        "catmull_clark" => "subsurf",
        "radial_array" => "array-radial",
        "boolean" => "boolean-difference",
        "wireframe" => "display-wire",
        "stretch" => "scale",
        "spherify" => "cast",
        "smooth" => "relax",
        same => same,
    }
}

const LARGE_MODIFIERS: usize = 2;
const TAB_MODIFY: Message = Message {
    message_id: "mb-app-tab-modify",
};
const GROUP_MODIFY: Message = Message {
    message_id: "mb-app-group-modify",
};

/// A way to draw the meshes: the text that chooses it, its icon, its name and what it shows.
type Look = (&'static str, &'static str, Message, Message);

const LOOKS: [Look; 5] = [
    (
        "display.edges",
        "display-edges",
        Message {
            message_id: "mb-app-display-edges",
        },
        Message {
            message_id: "mb-app-display-edges-hint",
        },
    ),
    (
        "display.surface",
        "display-shaded",
        Message {
            message_id: "mb-app-display-surface",
        },
        Message {
            message_id: "mb-app-display-surface-hint",
        },
    ),
    (
        "display.lit",
        "display-material",
        Message {
            message_id: "mb-app-display-lit",
        },
        Message {
            message_id: "mb-app-display-lit-hint",
        },
    ),
    (
        "display.wire",
        "display-wire",
        Message {
            message_id: "mb-app-display-wire",
        },
        Message {
            message_id: "mb-app-display-wire-hint",
        },
    ),
    (
        "display.xray",
        "display-xray",
        Message {
            message_id: "mb-app-display-xray",
        },
        Message {
            message_id: "mb-app-display-xray-hint",
        },
    ),
];

const TAB_VIEW: Message = Message {
    message_id: "mb-app-tab-view",
};
const GROUP_DISPLAY: Message = Message {
    message_id: "mb-app-group-display",
};

/// How the viewport draws, and the whole scene in view.
fn view() -> CommandTab {
    let look = |(line, icon, label, hint): &Look| ToolItem::IconButton {
        label: label.message_id.to_owned(),
        hint: Some(hint.message_id.to_owned()),
        line: (*line).to_owned(),
        icon: (*icon).to_owned(),
        size: ButtonSize::Large,
    };
    let mut items: Vec<ToolItem> = LOOKS.iter().map(look).collect();
    items.push(ToolItem::ZoomExtentsIcon {
        label: ZOOM_EXTENTS.message_id.to_owned(),
        hint: None,
        icon: "zoom-extents".to_owned(),
        size: ButtonSize::Large,
    });
    CommandTab {
        label: TAB_VIEW.message_id.to_owned(),
        groups: vec![CommandGroup {
            label: GROUP_DISPLAY.message_id.to_owned(),
            items,
        }],
        context: None,
    }
}

/// The command tabs.
#[must_use]
pub fn command_tabs(registry: &Registry) -> Vec<CommandTab> {
    let tab = |label: Message, groups| tab(registry, &label, groups);
    vec![
        create(),
        tab(
            Message {
                message_id: "mb-app-tab-edit",
            },
            EDIT,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-select",
            },
            SELECT,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-mesh",
            },
            MESH,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-shape",
            },
            SHAPE,
        ),
        modify(),
        tab(
            Message {
                message_id: "mb-app-tab-uv",
            },
            UV,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-sculpt",
            },
            SCULPT,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-scene",
            },
            SCENE,
        ),
        tab(
            Message {
                message_id: "mb-app-tab-animation",
            },
            ANIMATION,
        ),
        view(),
    ]
}

/// The icons by name: the SVG sources of `apps/meshbuilder/icons`.
#[must_use]
#[rustfmt::skip]
#[allow(clippy::too_many_lines, reason = "a list")]
pub fn icons() -> Vec<(String, String)> {
    macro_rules! icons {
        ($($name:literal),* $(,)?) => {
            vec![$(($name.to_owned(), include_str!(concat!("../icons/", $name, ".svg")).to_owned())),*]
        };
    }
    icons![
        "align",
        "apply",
        "array",
        "array-radial",
        "assign-material",
        "bend",
        "bevel",
        "bevel-vertices",
        "boolean-difference",
        "boolean-intersection",
        "boolean-union",
        "box",
        "bridge",
        "camera",
        "capsule",
        "cast",
        "clean",
        "collapse-edge",
        "cone",
        "connect",
        "curve-deform",
        "cylinder",
        "decimate",
        "delete",
        "displace",
        "display-edges",
        "display-material",
        "display-shaded",
        "display-wire",
        "display-xray",
        "dissolve",
        "duplicate",
        "duplicate-faces",
        "empty",
        "export",
        "extrude",
        "extrude-edges",
        "fill",
        "flatten",
        "flip",
        "gear",
        "grid",
        "group",
        "hide",
        "icosphere",
        "import",
        "inset",
        "instance",
        "isolate",
        "join",
        "key-add",
        "key-delete",
        "knife",
        "lathe",
        "lattice",
        "loop-cut",
        "make-consistent",
        "mark-crease",
        "mark-seam",
        "mark-sharp",
        "material",
        "merge",
        "merge-near",
        "mirror",
        "move",
        "pause",
        "plane",
        "play",
        "poke",
        "polyhedron",
        "prism",
        "pyramid",
        "quadrangulate",
        "randomize",
        "redo",
        "relax",
        "remesh",
        "render-image",
        "render-sequence",
        "rip",
        "rotate",
        "rounded-box",
        "scale",
        "sculpt-clay",
        "sculpt-crease",
        "sculpt-draw",
        "sculpt-flatten",
        "sculpt-grab",
        "sculpt-inflate",
        "sculpt-mask",
        "sculpt-pinch",
        "sculpt-scrape",
        "sculpt-smooth",
        "select-all",
        "select-boundary",
        "select-invert",
        "select-less",
        "select-linked",
        "select-loop",
        "select-more",
        "select-ring",
        "separate",
        "separate-faces",
        "shade-auto",
        "shade-flat",
        "shade-smooth",
        "shell",
        "show-all",
        "shrink-fatten",
        "slice",
        "slide",
        "solidify",
        "sphere",
        "spin-edge",
        "spiral",
        "split-edges",
        "spring",
        "stairs",
        "star",
        "step-back",
        "step-forward",
        "subdivide",
        "subsurf",
        "sweep",
        "symmetrize",
        "taper",
        "timeline",
        "to-end",
        "to-sphere",
        "to-start",
        "torus",
        "triangulate",
        "tube",
        "twist",
        "undo",
        "uv-box",
        "uv-cylinder",
        "uv-pack",
        "uv-planar",
        "uv-sphere",
        "uv-transform",
        "uv-unwrap",
        "wave",
        "wedge",
        "weld",
        "zoom-extents",
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn every_tool_is_a_command_with_an_icon() {
        let registry = crate::commands().unwrap();
        arc_app::shell::check_icons(&icons()).unwrap();
        let own = icons().into_iter().map(|(name, _)| name);
        let starter = arc_ui::icons::STARTER
            .iter()
            .map(|(name, _)| (*name).to_owned());
        let names: Vec<String> = own.chain(starter).collect();
        let every = [EDIT, SELECT, MESH, SHAPE, UV, SCULPT, SCENE, ANIMATION]
            .into_iter()
            .flatten();
        for (line, icon, _) in every.flat_map(|(_, tools)| tools.iter()) {
            let command = line.split(' ').next().unwrap();
            if command.starts_with("meshbuilder.") {
                let parsed = arc_command::line::parse_line(&registry, &BTreeMap::new(), line);
                assert!(parsed.is_ok_and(|p| p.is_some()), "{line}");
            }
            let icon = icon.trim_start_matches('!').to_owned();
            assert!(names.contains(&icon), "{icon}");
        }
        for kind in modifier_kinds() {
            let icon = modifier_icon(&kind.name).to_owned();
            assert!(names.contains(&icon), "{icon}");
        }
        for shape in shapes() {
            assert!(
                names.contains(&shape.name.replace('_', "-")),
                "{}",
                shape.name
            );
        }
    }
}
