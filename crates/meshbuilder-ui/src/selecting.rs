//! Picking by what is picked: loops, connected parts, everything and the like; and hiding objects.

use std::collections::BTreeSet;

use arc_app::commands::SELECT_SET;
use arc_app::shell::InteractionContext;
use arc_base::{Error, ObjectId, Result};
use arc_command::Invocation;
use arc_ui::Intent;
use meshbuilder_commands::mesh::SELECT;
use meshbuilder_commands::object::SET_FIELD;
use meshbuilder_commands::tool::Picked;
use meshbuilder_model::scene::{self, SceneObject};
use serde_json::{Map, Value, json};

use crate::error::codes;
use crate::focus::{converted, mesh_of};
use crate::interaction::MeshInteraction;
use crate::pick::Mode;

/// The texts that hide the selected objects, hide the others and show every object.
const HIDE: &str = "view.hide";
const ISOLATE: &str = "view.isolate";
const SHOW_ALL: &str = "view.show_all";

/// What `kind` starts from and what it gives; the current kind of components for the others.
fn modes(kind: &str) -> (Option<Mode>, Option<Mode>) {
    match kind {
        "edge_loop" | "edge_ring" => (Some(Mode::Edge), Some(Mode::Edge)),
        "face_loop" | "similar_normal" => (Some(Mode::Face), Some(Mode::Face)),
        "boundary" => (Some(Mode::Face), Some(Mode::Edge)),
        "border" | "non_manifold" | "edges" => (None, Some(Mode::Edge)),
        "faces" => (None, Some(Mode::Face)),
        "vertices" => (None, Some(Mode::Vertex)),
        _ => (None, None),
    }
}

impl MeshInteraction {
    /// Picks what the parameter `kind` says, starting from what is picked.
    pub(crate) fn select(
        &mut self,
        cx: &InteractionContext<'_>,
        params: &Map<String, Value>,
    ) -> Result<()> {
        let kind = params.get("kind").and_then(Value::as_str);
        let kind = kind.unwrap_or_default().to_owned();
        let snapshot = cx.document()?.snapshot();
        let (from, to) = modes(&kind);
        if self.mode == Mode::Object {
            let selected: BTreeSet<ObjectId> = cx.selection().iter().copied().collect();
            let every = scene::objects(&snapshot)?.into_keys().filter(|id| {
                let free = SceneObject::of(&snapshot, *id).is_ok_and(|o| !o.locked);
                free && scene::is_visible(&snapshot, *id).unwrap_or_default()
            });
            let objects: Vec<String> = match kind.as_str() {
                "all" => every.map(|id| id.to_string()).collect(),
                "inverse" => every
                    .filter(|id| !selected.contains(id))
                    .map(|id| id.to_string())
                    .collect(),
                _ => {
                    self.set_mode(cx, from.or(to).unwrap_or(Mode::Face));
                    return Err(Error::new(codes::NO_COMPONENTS));
                }
            };
            cx.ask(Intent::new(SELECT_SET).with("objects", objects));
            return Ok(());
        }
        let object = self.object.ok_or_else(|| Error::new(codes::NO_OBJECT))?;
        let mesh = mesh_of(&snapshot, object).ok_or_else(|| Error::new(codes::NO_OBJECT))?;
        let start = match from {
            Some(mode) => converted(&mesh, &self.picked, mode),
            None => self.picked.clone(),
        };
        let free = ["all", "inverse", "border", "non_manifold"].contains(&kind.as_str());
        if start.is_empty() && !free {
            return Err(Error::new(codes::NO_COMPONENTS));
        }
        // Nothing picked has no kind: its inverse is everything.
        let kind = if start.is_empty() && kind == "inverse" {
            "all"
        } else {
            &kind
        };
        let mut params = params.clone();
        params.insert("kind".into(), kind.into());
        params.insert("id".into(), object.to_string().into());
        if let Ok(Value::Object(picked)) = serde_json::to_value(Picked::from(&start)) {
            params.extend(picked);
        }
        let outcome = cx.invoke(Invocation::new(SELECT, Value::Object(params)))?;
        let found: Option<Picked> = serde_json::from_value(outcome.value).ok();
        let found = found.map(|f| f.selection()).transpose()?;
        let found = found.unwrap_or_default();
        let mode = to.unwrap_or(self.mode);
        if mode != self.mode {
            self.set_mode(cx, mode);
        }
        self.set_picked(Some(object), converted(&mesh, &found, mode));
        Ok(())
    }

    /// Hides or shows objects: `None` when `text` asks for nothing of the kind.
    pub(crate) fn view_option(
        &mut self,
        cx: &InteractionContext<'_>,
        text: &str,
    ) -> Result<Option<bool>> {
        if ![HIDE, ISOLATE, SHOW_ALL].contains(&text) {
            return Ok(None);
        }
        let snapshot = cx.document()?.snapshot();
        let selected = cx.selection();
        if text != SHOW_ALL && selected.is_empty() {
            return Err(Error::new(codes::NO_OBJECT));
        }
        // What the selected objects need to stay visible, and what belongs to them.
        let mut kept = scene::with_descendants(&snapshot, selected.iter().copied())?;
        for id in selected {
            kept.extend(scene::ancestors(&snapshot, *id)?);
        }
        let hidden = |id: &ObjectId| SceneObject::of(&snapshot, *id).is_ok_and(|o| o.hidden);
        let objects = scene::objects(&snapshot)?.into_keys();
        let objects: Vec<String> = objects
            .filter(|id| match text {
                HIDE => selected.contains(id),
                ISOLATE => !kept.contains(id) && !hidden(id),
                _ => hidden(id),
            })
            .map(|id| id.to_string())
            .collect();
        if objects.is_empty() {
            return Ok(Some(true));
        }
        let params = json!({"objects": objects, "field": "hidden", "value": text != SHOW_ALL});
        let Value::Object(params) = params else {
            return Ok(Some(true));
        };
        self.run(cx, SET_FIELD, params)?;
        Ok(Some(true))
    }
}
