//! The single keys over the viewport and the entries of its context menu.

use arc_app::shell::ContextEntry;
use arc_command::Registry;
use arc_ui::Intent;
use meshbuilder_commands::mesh::{
    DELETE_COMPONENTS, EXTRUDE, INSET, LOOP, MERGE, MOVE, ROTATE, SCALE, SUBDIVIDE,
};
use meshbuilder_commands::object::{
    DELETE, DUPLICATE, MOVE_OBJECTS, ROTATE_OBJECTS, SCALE_OBJECTS,
};

use crate::pick::Mode;

/// The keys in object mode.
pub const OBJECT_KEYS: &[(char, &str)] = &[
    ('g', MOVE_OBJECTS),
    ('r', ROTATE_OBJECTS),
    ('s', SCALE_OBJECTS),
    ('x', DELETE),
    ('D', DUPLICATE),
];

/// The keys in the component modes.
pub const MESH_KEYS: &[(char, &str)] = &[
    ('g', MOVE),
    ('r', ROTATE),
    ('s', SCALE),
    ('e', EXTRUDE),
    ('i', INSET),
    ('c', LOOP),
    ('m', MERGE),
    ('x', DELETE_COMPONENTS),
];

/// The context menus by mode; an empty text separates.
const OBJECT_MENU: &[&str] = &[
    MOVE_OBJECTS,
    ROTATE_OBJECTS,
    SCALE_OBJECTS,
    "",
    DUPLICATE,
    DELETE,
];
const FACE_MENU: &[&str] = &[EXTRUDE, INSET, SUBDIVIDE, "", DELETE_COMPONENTS];
const EDGE_MENU: &[&str] = &[LOOP, "", DELETE_COMPONENTS];
const VERTEX_MENU: &[&str] = &[MERGE, "", DELETE_COMPONENTS];

/// The command of `letter` in `mode`.
pub(crate) fn command(letter: char, mode: Mode) -> Option<Intent> {
    let keys = if mode == Mode::Object {
        OBJECT_KEYS
    } else {
        MESH_KEYS
    };
    let (_, command) = keys.iter().find(|(key, _)| *key == letter)?;
    Some(Intent::new(*command))
}

/// The context menu in `mode`.
pub(crate) fn menu(mode: Mode, registry: &Registry) -> Vec<ContextEntry> {
    let list = match mode {
        Mode::Object => OBJECT_MENU,
        Mode::Vertex => VERTEX_MENU,
        Mode::Edge => EDGE_MENU,
        Mode::Face => FACE_MENU,
    };
    let entry = |command: &&str| match registry.get(command) {
        Some(spec) => ContextEntry::command(spec.label(), command),
        None => ContextEntry::separator(),
    };
    list.iter().map(entry).collect()
}
