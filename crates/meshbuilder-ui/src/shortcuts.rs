//! The single keys over the viewport and the entries of its context menu.
//!
//! Every entry is a line: a command or an option of the strip, with settings as `name=value`.

use arc_app::shell::ContextEntry;
use arc_command::Registry;
use arc_ui::{Intent, LineAction};
use serde_json::Value;

use crate::pick::Mode;

struct Message {
    message_id: &'static str,
}

/// The keys in object mode.
const OBJECT_KEYS: &[(char, &str)] = &[
    ('g', "meshbuilder.object.move"),
    ('r', "meshbuilder.object.rotate"),
    ('s', "meshbuilder.object.scale"),
    ('x', "meshbuilder.object.delete"),
    ('D', "meshbuilder.object.duplicate"),
    ('j', "meshbuilder.object.join"),
    ('h', "view.hide"),
    ('i', "view.isolate"),
    ('u', "view.show_all"),
    ('k', "animation.key"),
    ('p', "animation.play"),
];

/// The keys in the component modes.
const MESH_KEYS: &[(char, &str)] = &[
    ('g', "meshbuilder.mesh.move"),
    ('r', "meshbuilder.mesh.rotate"),
    ('s', "meshbuilder.mesh.scale"),
    ('e', "meshbuilder.mesh.extrude_faces"),
    ('i', "meshbuilder.mesh.inset_faces"),
    ('b', "meshbuilder.mesh.bevel"),
    ('c', "meshbuilder.mesh.insert_loop"),
    ('k', "meshbuilder.mesh.knife"),
    ('f', "meshbuilder.mesh.fill"),
    ('w', "meshbuilder.mesh.bridge"),
    ('j', "meshbuilder.mesh.connect"),
    ('m', "meshbuilder.mesh.merge"),
    ('t', "meshbuilder.mesh.triangulate"),
    ('p', "meshbuilder.mesh.separate"),
    ('u', "meshbuilder.mesh.unwrap"),
    ('v', "meshbuilder.mesh.slide"),
    ('n', "meshbuilder.mesh.make_consistent"),
    ('D', "meshbuilder.mesh.duplicate_faces"),
    ('x', "meshbuilder.mesh.delete"),
    ('a', "meshbuilder.mesh.select kind=all"),
    ('l', "meshbuilder.mesh.select kind=linked"),
    ('+', "meshbuilder.mesh.select kind=grow"),
    ('-', "meshbuilder.mesh.select kind=shrink"),
];

/// An entry of a menu. A command without a label has its own; an empty line separates.
type Entry = (&'static str, Option<Message>);

macro_rules! entries {
    ($($line:literal $(, message_id: $label:literal)?;)*) => {
        &[$(($line, entries!(@ $($label)?))),*]
    };
    (@) => { None };
    (@ $label:literal) => { Some(Message { message_id: $label }) };
}

const OBJECT_MENU: &[Entry] = entries![
    "meshbuilder.object.move";
    "meshbuilder.object.rotate";
    "meshbuilder.object.scale";
    "";
    "meshbuilder.object.duplicate";
    "meshbuilder.object.instance";
    "meshbuilder.object.join";
    "meshbuilder.object.group";
    "";
    "animation.key", message_id: "mb-ui-key-add";
    "view.hide", message_id: "mb-ui-menu-hide";
    "view.isolate", message_id: "mb-ui-menu-isolate";
    "view.show_all", message_id: "mb-ui-menu-show-all";
    "";
    "meshbuilder.object.delete";
];
const FACE_MENU: &[Entry] = entries![
    "meshbuilder.mesh.extrude_faces";
    "meshbuilder.mesh.inset_faces";
    "meshbuilder.mesh.bridge";
    "meshbuilder.mesh.subdivide";
    "meshbuilder.mesh.poke";
    "meshbuilder.mesh.triangulate";
    "";
    "meshbuilder.mesh.duplicate_faces";
    "meshbuilder.mesh.separate";
    "meshbuilder.mesh.flip";
    "meshbuilder.mesh.shade mode=smooth", message_id: "mb-ui-menu-smooth";
    "meshbuilder.mesh.shade mode=flat", message_id: "mb-ui-menu-flat";
    "";
    "meshbuilder.mesh.select kind=linked", message_id: "mb-ui-menu-linked";
    "meshbuilder.mesh.select kind=grow", message_id: "mb-ui-menu-grow";
    "";
    "meshbuilder.mesh.dissolve";
    "meshbuilder.mesh.delete";
];
const EDGE_MENU: &[Entry] = entries![
    "meshbuilder.mesh.bevel";
    "meshbuilder.mesh.insert_loop";
    "meshbuilder.mesh.extrude_edges";
    "meshbuilder.mesh.bridge";
    "meshbuilder.mesh.fill";
    "meshbuilder.mesh.slide";
    "";
    "meshbuilder.mesh.mark_edges sharp=true", message_id: "mb-ui-menu-sharp";
    "meshbuilder.mesh.mark_edges seam=true", message_id: "mb-ui-menu-seam";
    "";
    "meshbuilder.mesh.select kind=edge_loop", message_id: "mb-ui-menu-edge-loop";
    "meshbuilder.mesh.select kind=edge_ring", message_id: "mb-ui-menu-edge-ring";
    "";
    "meshbuilder.mesh.collapse";
    "meshbuilder.mesh.dissolve";
    "meshbuilder.mesh.delete";
];
const VERTEX_MENU: &[Entry] = entries![
    "meshbuilder.mesh.bevel_vertices";
    "meshbuilder.mesh.connect";
    "meshbuilder.mesh.merge";
    "meshbuilder.mesh.relax";
    "meshbuilder.mesh.flatten";
    "";
    "meshbuilder.mesh.select kind=linked", message_id: "mb-ui-menu-linked";
    "meshbuilder.mesh.select kind=grow", message_id: "mb-ui-menu-grow";
    "";
    "meshbuilder.mesh.dissolve";
    "meshbuilder.mesh.delete";
];

/// What a line of this module starts.
fn intent(line: &str) -> Intent {
    let mut parts = line.split(' ');
    let command = Intent::new(parts.next().unwrap_or_default());
    parts
        .filter_map(|part| part.split_once('='))
        .fold(command, |intent, (name, text)| {
            let value = serde_json::from_str(text).unwrap_or_else(|_| Value::from(text));
            intent.with(name, value)
        })
}

/// The command of `letter` in `mode`.
pub(crate) fn command(letter: char, mode: Mode) -> Option<Intent> {
    let keys = if mode == Mode::Object {
        OBJECT_KEYS
    } else {
        MESH_KEYS
    };
    let (_, line) = keys.iter().find(|(key, _)| *key == letter)?;
    // The key of the bevel means what is picked.
    if mode == Mode::Vertex && letter == 'b' {
        return Some(intent("meshbuilder.mesh.bevel_vertices"));
    }
    Some(intent(line))
}

/// The context menu in `mode`.
pub(crate) fn menu(mode: Mode, registry: &Registry) -> Vec<ContextEntry> {
    let list = match mode {
        Mode::Object => OBJECT_MENU,
        Mode::Vertex => VERTEX_MENU,
        Mode::Edge => EDGE_MENU,
        Mode::Face => FACE_MENU,
    };
    let entry = |(line, label): &Entry| {
        let intent = intent(line);
        let own = || registry.get(&intent.command).map(|spec| spec.label());
        match label.as_ref().map(|l| l.message_id).or_else(own) {
            Some(label) => ContextEntry::new(label, LineAction::Invoke(intent)),
            None => ContextEntry::separator(),
        }
    };
    list.iter().map(entry).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_key_and_entry_names_something() {
        let registry = meshbuilder_commands::registry().unwrap();
        let known = |line: &str| {
            let command = intent(line).command;
            !command.starts_with("meshbuilder.") || registry.get(&command).is_some()
        };
        for keys in [OBJECT_KEYS, MESH_KEYS] {
            assert!(keys.iter().all(|(_, line)| known(line)));
            let letters: BTreeSet<char> = keys.iter().map(|(key, _)| *key).collect();
            assert_eq!(letters.len(), keys.len(), "a key has one meaning");
            // Taken by the modes and the soft selection.
            assert!(!letters.contains(&'o') && !letters.iter().any(char::is_ascii_digit));
        }
        for list in [OBJECT_MENU, FACE_MENU, EDGE_MENU, VERTEX_MENU] {
            assert!(list.iter().all(|(line, _)| line.is_empty() || known(line)));
        }
        let smooth = intent("meshbuilder.mesh.shade mode=smooth");
        assert_eq!(smooth.params.get("mode"), Some(&Value::from("smooth")));
        let sharp = intent("meshbuilder.mesh.mark_edges sharp=true");
        assert_eq!(sharp.params.get("sharp"), Some(&Value::from(true)));
    }
}
