//! What the window shows that is not in the document: the result of a tool before it is
//! committed, the places of objects during a drag, what is picked, and the form of the tool.
//!
//! The controller of the viewport writes it; the extractor of the scene and the panels read it.
//! It is shared by all tabs: identifiers of objects do not repeat between documents, and only
//! the tab in front has a form.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use arc_base::{Error, Limits, ObjectId, Result};
use arc_doc::Snapshot;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::animation::{placement_at, world_matrix_at};
use meshbuilder_model::operation::Selection;
use meshbuilder_model::scene::{self, SceneObject};
use meshbuilder_model::transform::{Matrix, Placement};
use serde_json::{Map, Value};

use crate::pick::Mode;

/// The object whose components are picked.
#[derive(Debug, Clone, PartialEq)]
pub struct Edited {
    /// The scene object.
    pub object: ObjectId,
    /// What a click picks.
    pub mode: Mode,
    /// What is picked.
    pub picked: Selection,
}

/// How the viewport draws the meshes.
// shortcut: one choice for all documents, keep it by document when people compare two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    /// Shaded faces with their edges.
    #[default]
    Edges,
    /// Shaded faces alone.
    Surface,
    /// Faces under sun and sky, with cast shadows, as a picture shows them.
    Lit,
    /// Edges alone.
    Wire,
    /// Faces that show what is behind them, with edges.
    XRay,
}

impl Display {
    /// What lies behind a face is seen.
    #[must_use]
    pub fn shows_behind(self) -> bool {
        matches!(self, Self::Wire | Self::XRay)
    }
}

/// The settings of a tool as a panel shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    /// The message identifier of the name.
    pub title: String,
    /// The JSON Schema of the settings.
    pub schema: Value,
    /// The settings.
    pub settings: Map<String, Value>,
    /// The tool runs and waits for the pointer or a number; otherwise it is the last one that ran,
    /// and a changed setting runs it again.
    pub running: bool,
    /// Why there is no result.
    pub problem: Option<Problem>,
}

/// An error to show: its message identifier and arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// The message identifier.
    pub message: &'static str,
    /// The arguments.
    pub args: Vec<(String, arc_base::error::Value)>,
}

impl From<&Error> for Problem {
    fn from(error: &Error) -> Self {
        let args = error.arguments().iter();
        Self {
            message: error.message_id(),
            args: args.map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
        }
    }
}

/// What a panel asks of the tool.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Another value of a setting.
    Set(String, Value),
    /// The result is taken.
    Commit,
    /// The tool ends without a result.
    Cancel,
    /// The last click of a drawn line is taken back.
    Back,
}

#[derive(Debug, Default)]
struct State {
    meshes: BTreeMap<ObjectId, Arc<PolyMesh>>,
    placements: BTreeMap<ObjectId, Placement>,
    edited: Option<Edited>,
    form: Option<Form>,
    requests: Vec<Request>,
    release: bool,
    text_focus: Option<[bool; 2]>,
    display: Display,
    /// The shown frame; `None` before one was chosen.
    frame: Option<i32>,
    playing: bool,
}

/// The shared state.
#[derive(Debug, Clone, Default)]
pub struct Live(Arc<Mutex<State>>);

impl Live {
    /// Every method replaces whole values, so the state is sound even after a panic elsewhere.
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Shows `mesh` in place of the mesh object `id`; `None` shows the one of the document.
    pub fn set_mesh(&self, id: ObjectId, mesh: Option<Arc<PolyMesh>>) {
        let mut state = self.state();
        match mesh {
            Some(mesh) => state.meshes.insert(id, mesh),
            None => state.meshes.remove(&id),
        };
    }

    /// Shows objects at `placements` relative to their parents, and only them.
    pub fn set_placements(&self, placements: BTreeMap<ObjectId, Placement>) {
        self.state().placements = placements;
    }

    /// The object whose components are picked.
    #[must_use]
    pub fn edited(&self) -> Option<Edited> {
        self.state().edited.clone()
    }

    /// Sets what [`Live::edited`] gives: whether that is a change.
    pub fn set_edited(&self, edited: Option<Edited>) -> bool {
        let mut state = self.state();
        let changed = state.edited != edited;
        state.edited = edited;
        changed
    }

    /// The form of the tool.
    #[must_use]
    pub fn form(&self) -> Option<Form> {
        self.state().form.clone()
    }

    /// Shows `form`.
    pub fn set_form(&self, form: Option<Form>) {
        self.state().form = form;
    }

    /// Asks the controller for something.
    pub fn ask(&self, request: Request) {
        self.state().requests.push(request);
    }

    /// Asks a panel to take the keyboard from the command line: the answer to a tool was typed
    /// there, and the next key is meant for the viewport again.
    pub fn release_keys(&self) {
        self.state().release = true;
    }

    /// Whether [`Live::release_keys`] was called since the last call.
    #[must_use]
    pub fn take_release(&self) -> bool {
        std::mem::take(&mut self.state().release)
    }

    /// How the viewport draws the meshes.
    #[must_use]
    pub fn display(&self) -> Display {
        self.state().display
    }

    /// Changes how the viewport draws the meshes; the caller asks for them to be drawn again.
    pub fn set_display(&self, display: Display) {
        self.state().display = display;
    }

    /// The frame the viewport shows; the first one until another is chosen.
    // shortcut: one frame for all documents, keep it by document when people compare animations.
    #[must_use]
    pub fn frame(&self) -> i32 {
        self.state().frame.unwrap_or(1)
    }

    /// Shows `frame`.
    pub fn set_frame(&self, frame: i32) {
        self.state().frame = Some(frame);
    }

    /// Whether the animation plays.
    #[must_use]
    pub fn playing(&self) -> bool {
        self.state().playing
    }

    /// Plays the animation or stops it.
    pub fn set_playing(&self, playing: bool) {
        self.state().playing = playing;
    }

    /// Tells whether a text field had the keyboard when this frame was drawn, and whether a
    /// button of the mouse went down.
    pub fn set_text_focus(&self, focused: bool, pressed: bool) {
        self.state().text_focus = Some([focused, pressed]);
    }

    /// Whether a text field had the keyboard and a button went down; `None` when no panel told since the last call.
    #[must_use]
    pub fn take_text_focus(&self) -> Option<[bool; 2]> {
        self.state().text_focus.take()
    }

    /// What was asked since the last call.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.state().requests)
    }

    /// The matrix from the coordinates of the scene object `id` to those of the scene at the shown
    /// frame.
    ///
    /// # Errors
    /// The errors of [`world_matrix_at`].
    pub fn world_matrix(&self, snapshot: &Snapshot, id: ObjectId) -> Result<Matrix> {
        let frame = f64::from(self.frame());
        let placements = self.state().placements.clone();
        if placements.is_empty() {
            return world_matrix_at(snapshot, id, frame);
        }
        let own = |id: ObjectId| match placements.get(&id) {
            Some(placement) => Ok(placement.matrix()),
            None => Ok(placement_at(&SceneObject::of(snapshot, id)?, frame)?.matrix()),
        };
        let mut matrix = own(id)?;
        for parent in scene::ancestors(snapshot, id)? {
            matrix = own(parent)?.after(&matrix);
        }
        Ok(matrix)
    }

    /// The mesh to draw of the scene object `id`: the result of the running tool, else the one
    /// of the document. Modifiers are left out while its components are picked, so what is
    /// picked is what is drawn.
    ///
    /// # Errors
    /// The errors of [`scene::evaluated`].
    pub fn mesh(
        &self,
        snapshot: &Snapshot,
        id: ObjectId,
        limits: &Limits,
    ) -> Result<Option<Arc<PolyMesh>>> {
        let Some(mesh) = SceneObject::of(snapshot, id)?.mesh else {
            return Ok(None);
        };
        let (shown, edited) = {
            let state = self.state();
            let edited = state.edited.as_ref().is_some_and(|e| e.object == id);
            (state.meshes.get(&mesh).cloned(), edited)
        };
        match shown {
            Some(mesh) if edited => Ok(Some(mesh)),
            Some(mesh) => scene::evaluated_from(snapshot, id, &mesh, limits).map(Some),
            None if edited => scene::mesh_of(snapshot, id, limits),
            None => Ok(scene::evaluated(snapshot, id, limits)?.map(|e| Arc::clone(&e.mesh))),
        }
    }

    /// What the modifiers make of the mesh whose components are picked; `None` without any.
    ///
    /// # Errors
    /// The errors of [`scene::evaluated`].
    pub fn modified(
        &self,
        snapshot: &Snapshot,
        id: ObjectId,
        limits: &Limits,
    ) -> Result<Option<Arc<PolyMesh>>> {
        let object = SceneObject::of(snapshot, id)?;
        let edited = self.edited().is_some_and(|e| e.object == id);
        if !edited || !object.modifiers.iter().any(|m| m.enabled) {
            return Ok(None);
        }
        let cage = self.mesh(snapshot, id, limits)?;
        cage.map(|cage| scene::evaluated_from(snapshot, id, &cage, limits))
            .transpose()
    }
}
