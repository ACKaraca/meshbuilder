//! The command tabs above the viewport: which tools a tab holds and the icon of each. The names
//! and the descriptions are those of the commands.

use arc_app::commands as app;
use arc_app::shell::{ButtonSize, CommandGroup, CommandTab, ToolItem};
use arc_command::Registry;
use meshbuilder_commands::mesh::{DELETE_COMPONENTS, EXTRUDE, INSET, LOOP, MERGE, SUBDIVIDE};
use meshbuilder_commands::modifier::{ADD, Kind, modifier_kinds};
use meshbuilder_commands::object::{
    CREATE, DELETE, DUPLICATE, INSTANCE, MOVE_OBJECTS, ROTATE_OBJECTS, SCALE_OBJECTS,
};
use meshbuilder_commands::shapes::shapes;
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};

/// A message of the tabs.
struct Message {
    message_id: &'static str,
}

/// A group of tools: its name and the command and the icon of each; an icon that starts with `!`
/// is drawn large.
type Tools = (Message, &'static [(&'static str, &'static str)]);

const ZOOM_EXTENTS: Message = Message {
    message_id: "mb-app-tool-zoom-extents",
};

const EDIT: &[Tools] = &[
    (
        Message {
            message_id: "mb-app-group-change",
        },
        &[
            (MOVE_OBJECTS, "!move"),
            (ROTATE_OBJECTS, "rotate"),
            (SCALE_OBJECTS, "scale"),
            (DUPLICATE, "duplicate"),
            (INSTANCE, "instance"),
            (DELETE, "delete"),
        ],
    ),
    (
        Message {
            message_id: "mb-app-group-history",
        },
        &[(app::EDIT_UNDO, "undo"), (app::EDIT_REDO, "redo")],
    ),
    (
        Message {
            message_id: "mb-app-group-files",
        },
        &[(IMPORT_MESH, "import"), (EXPORT_MESH, "export")],
    ),
];

const MESH: &[Tools] = &[(
    Message {
        message_id: "mb-app-group-faces",
    },
    &[
        (EXTRUDE, "!extrude"),
        (INSET, "!inset"),
        (LOOP, "!loop-cut"),
        (SUBDIVIDE, "subdivide"),
        (MERGE, "merge"),
        (DELETE_COMPONENTS, "delete"),
    ],
)];

fn button(registry: &Registry, (command, icon): (&str, &str)) -> Option<ToolItem> {
    let spec = registry.get(command)?;
    let large = icon.strip_prefix('!');
    Some(ToolItem::IconButton {
        label: spec.label().to_owned(),
        hint: Some(spec.description().to_owned()),
        line: command.to_owned(),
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
        items: tools.iter().filter_map(|t| button(registry, *t)).collect(),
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

const LOOKS: [Look; 4] = [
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
    let label = Message {
        message_id: "mb-app-tab-edit",
    };
    let edit = tab(registry, &label, EDIT);
    let label = Message {
        message_id: "mb-app-tab-mesh",
    };
    vec![
        create(),
        edit,
        tab(registry, &label, MESH),
        modify(),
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
        "sculpt-crease",
        "sculpt-draw",
        "sculpt-flatten",
        "sculpt-grab",
        "sculpt-inflate",
        "sculpt-mask",
        "sculpt-pinch",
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

    use super::*;

    #[test]
    fn every_tool_is_a_command_with_an_icon() {
        let registry = meshbuilder_commands::registry().unwrap();
        arc_app::shell::check_icons(&icons()).unwrap();
        let own = icons().into_iter().map(|(name, _)| name);
        let starter = arc_ui::icons::STARTER
            .iter()
            .map(|(name, _)| (*name).to_owned());
        let names: Vec<String> = own.chain(starter).collect();
        let tools = |list: &[Tools]| -> Vec<(&str, &str)> {
            list.iter()
                .flat_map(|(_, tools)| tools.iter().copied())
                .collect()
        };
        for (command, icon) in [EDIT, MESH].into_iter().flat_map(tools) {
            let known = registry.get(command).is_some();
            assert!(known || command.starts_with("app."), "{command}");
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
