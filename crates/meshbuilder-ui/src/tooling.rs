//! Starting, running and adjusting tools.

use std::path::{Path, absolute};
use std::time::{SystemTime, UNIX_EPOCH};

use arc_app::commands::SELECT_SET;
use arc_app::shell::{InteractionContext, ViewRequest};
use arc_base::{Error, ObjectId, Result};
use arc_command::error::codes::PATH_IO;
use arc_command::{Invocation, Invoker, Outcome, Roots};
use arc_ui::Intent;
use meshbuilder_commands::material::CREATE as CREATE_MATERIAL;
use meshbuilder_commands::mesh::{DELETE_COMPONENTS, SELECT};
use meshbuilder_commands::object::{CREATE, DELETE, DUPLICATE};
use meshbuilder_commands::scene::{CREATE_CAMERA, CREATE_EMPTY, GROUP};
use meshbuilder_commands::shapes::shapes;
use meshbuilder_commands::tool::{Picked, Tool};
use meshbuilder_model::animation::world_matrix_at;
use meshbuilder_model::operation::{Drag, Selection, Takes};
use meshbuilder_model::scene::{self, SceneObject};
use serde_json::{Map, Value, json};

use crate::cutting;
use crate::error::codes;
use crate::focus::{Focus, WORLD, mesh_of, of_components, of_objects, users};
use crate::gizmo::{Handle, Verb};
use crate::interaction::{FILES, MeshInteraction};
use crate::live::{Form, Problem, Request};
use crate::pick::{Mode, Pointer};
use crate::picture::{PICTURE, SEQUENCE, add_view};
use crate::session::{Hold, Session, Subject, command_of, verb_of};

/// The parameters that name what a command works on.
pub(crate) const TARGETS: [&str; 5] = ["id", "objects", "vertices", "edges", "faces"];

struct Message {
    message_id: &'static str,
}

/// The commands that make something, and what a new one is called.
const NAMES: [(&str, Message); 4] = [
    (
        CREATE_CAMERA,
        Message {
            message_id: "mb-ui-name-camera",
        },
    ),
    (
        CREATE_EMPTY,
        Message {
            message_id: "mb-ui-name-empty",
        },
    ),
    (
        GROUP,
        Message {
            message_id: "mb-ui-name-group",
        },
    ),
    (
        CREATE_MATERIAL,
        Message {
            message_id: "mb-ui-name-material",
        },
    ),
];

/// The tool that ran last, so its settings can still be changed.
#[derive(Debug)]
pub(crate) struct Last {
    command: String,
    target: Map<String, Value>,
    settings: Map<String, Value>,
    title: String,
    schema: Value,
    /// The revision the command left. After any other change the settings are gone.
    revision: u64,
    problem: Option<Problem>,
}

/// The objects a session shows in another state.
fn affected(cx: &InteractionContext<'_>, session: &Session) -> Vec<ObjectId> {
    let Ok(document) = cx.document() else {
        return Vec::new();
    };
    let snapshot = document.snapshot();
    match &session.subject {
        Subject::Mesh { mesh, .. } => users(&snapshot, *mesh),
        Subject::Objects { ids, .. } => {
            scene::with_descendants(&snapshot, ids.iter().copied()).unwrap_or_default()
        }
    }
}

/// Another seed for every call, from the clock.
fn seed() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |t| u64::from(t.subsec_nanos()) ^ (t.as_secs() << 30))
}

impl MeshInteraction {
    fn tool(&self, command: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.command == command)
    }

    /// Runs `command`, or starts the tool of it. Without an object or components in `params` it
    /// works on what is picked.
    pub(crate) fn start(
        &mut self,
        cx: &InteractionContext<'_>,
        command: &str,
        params: Map<String, Value>,
        over_view: bool,
    ) -> Result<()> {
        self.cancel(cx);
        self.lay_down(cx);
        let components = self.mode != Mode::Object;
        if command == SELECT && !params.contains_key("id") {
            return self.select(cx, &params);
        }
        if TARGETS.iter().any(|name| params.contains_key(*name)) {
            return self.run(cx, command, params).map(|_| ());
        }
        if components && command == DELETE {
            return self.start(cx, DELETE_COMPONENTS, params, over_view);
        }
        if let Some((verb, _)) = verb_of(command) {
            return self.start_verb(cx, verb, params, over_view);
        }
        let Some(tool) = self.tool(command).cloned() else {
            let outcome = self.run(cx, command, params)?;
            // The copy lies on the original: it is carried off at once. The shell selects it
            // only after this.
            if command == DUPLICATE
                && let Some(copies) = &outcome.selection
            {
                let session = self.object_session(cx, Verb::Move, Map::new(), copies)?;
                self.follow_from_here(session, over_view);
            }
            return Ok(());
        };
        let given = !params.is_empty();
        let mut session = self.mesh_session(cx, &tool, None, params)?;
        if given || (!session.start_line() && tool.drag.is_none()) {
            return self.finish(cx, session).map_err(|(e, _)| e);
        }
        self.follow_from_here(session, over_view);
        Ok(())
    }

    /// Starts `session`; with the pointer `over_view` it follows from where that is now.
    fn follow_from_here(&mut self, mut session: Session, over_view: bool) {
        if over_view && let Some(pointer) = self.pointer {
            session.follow(&pointer, self.snap, None);
        }
        self.begin(session);
    }

    /// The object that a tool or a brush works on: the edited one, the selected one, or the only
    /// one there is, which gets selected.
    pub(crate) fn edited(&self, cx: &InteractionContext<'_>) -> Result<ObjectId> {
        match (self.object, cx.selection()) {
            (Some(object), _) if self.mode != Mode::Object => Ok(object),
            (_, [one]) => Ok(*one),
            (_, []) => {
                let snapshot = cx.document()?.snapshot();
                let objects = scene::objects(&snapshot)?.into_keys();
                let mut meshes = objects
                    .filter(|id| SceneObject::of(&snapshot, *id).is_ok_and(|o| o.mesh.is_some()));
                let (Some(only), None) = (meshes.next(), meshes.next()) else {
                    return Err(Error::new(codes::NO_OBJECT));
                };
                cx.ask(Intent::new(SELECT_SET).with("objects", vec![only.to_string()]));
                Ok(only)
            }
            _ => Err(Error::new(codes::NO_OBJECT)),
        }
    }

    /// A session of `tool` on the picked components of the edited object, or on the whole mesh of
    /// the selected one.
    fn mesh_session(
        &mut self,
        cx: &InteractionContext<'_>,
        tool: &Tool,
        verb: Option<Verb>,
        params: Map<String, Value>,
    ) -> Result<Session> {
        let snapshot = cx.document()?.snapshot();
        let object = self.edited(cx)?;
        let draws = params.is_empty() && cutting::draws(&tool.command);
        let picked = if self.mode == Mode::Object {
            Selection::default()
        } else {
            self.picked.clone()
        };
        // In a component mode a command never falls back to the whole mesh by accident.
        if picked.is_empty() && !(tool.whole && (self.mode == Mode::Object || draws)) {
            let (mode, code) = match tool.takes {
                Takes::Faces => (Mode::Face, codes::NO_FACES),
                Takes::Edges => (Mode::Edge, codes::NO_EDGES),
                Takes::Vertices | Takes::Any => (Mode::Vertex, codes::NO_COMPONENTS),
            };
            if self.mode == Mode::Object || matches!(tool.takes, Takes::Faces | Takes::Edges) {
                self.set_mode(cx, mode);
            }
            return Err(Error::new(code));
        }
        let scene_object = SceneObject::of(&snapshot, object)?;
        let (Some(mesh), Some(base)) = (scene_object.mesh, mesh_of(&snapshot, object)) else {
            return Err(Error::new(codes::NO_OBJECT));
        };
        let picked = if draws {
            cutting::scope(&tool.command, &base, &picked)
        } else {
            picked
        };
        let frame = self.live.frame();
        let world = world_matrix_at(&snapshot, object, f64::from(frame))?;
        let every = Selection::of_vertices(base.vertices().iter().map(|(id, _)| *id));
        let around = if picked.is_empty() { &every } else { &picked };
        let focus = of_components(&base, &world, around);
        let focus = focus.ok_or_else(|| Error::new(codes::NO_COMPONENTS))?;
        let given_soft = params.contains_key("soft");
        let mut settings = match &tool.defaults {
            Value::Object(defaults) => defaults.clone(),
            _ => Map::new(),
        };
        if self.soft && verb.is_some() && !given_soft {
            settings.insert("soft".into(), true.into());
            if let Some(radius) = &self.soft_radius {
                settings.insert("soft_radius".into(), radius.clone());
            }
        }
        settings.extend(params);
        let mut initial = settings.clone();
        if let Some(Drag::Along(name) | Drag::Width(name)) = tool.drag {
            initial.insert(name.into(), json!(0.0));
        }
        let subject = Subject::Mesh {
            tool: tool.clone(),
            object,
            mesh,
            base,
            picked,
            inverse: world.inverse()?,
            world,
        };
        let axes = self.axes(&focus, verb);
        let mut session = Session::new(subject, verb, initial, focus.center, focus.normal, axes);
        session.settings = settings;
        Ok(session)
    }

    fn axes(&self, focus: &Focus, verb: Option<Verb>) -> [arc_base::math::Vector3; 3] {
        // Factors go along the axes of the object, whatever the handles of the others do.
        if self.own_axes || verb == Some(Verb::Scale) {
            focus.own_axes
        } else {
            WORLD
        }
    }

    /// Starts to move, turn or scale the picked components or the selected objects; with
    /// parameters it does so at once.
    fn start_verb(
        &mut self,
        cx: &InteractionContext<'_>,
        verb: Verb,
        params: Map<String, Value>,
        over_view: bool,
    ) -> Result<()> {
        let given = !params.is_empty();
        let session = self.verb_session(cx, verb, params)?;
        if given {
            return self.finish(cx, session).map_err(|(e, _)| e);
        }
        self.follow_from_here(session, over_view);
        Ok(())
    }

    fn verb_session(
        &mut self,
        cx: &InteractionContext<'_>,
        verb: Verb,
        params: Map<String, Value>,
    ) -> Result<Session> {
        if self.mode != Mode::Object {
            let tool = self.tool(command_of(verb, false)).cloned();
            let tool = tool.ok_or_else(|| Error::new(codes::NO_COMPONENTS))?;
            return self.mesh_session(cx, &tool, Some(verb), params);
        }
        self.object_session(cx, verb, params, cx.selection())
    }

    /// A session that moves, turns or scales the objects `selected`.
    fn object_session(
        &self,
        cx: &InteractionContext<'_>,
        verb: Verb,
        params: Map<String, Value>,
        selected: &[ObjectId],
    ) -> Result<Session> {
        let snapshot = cx.document()?.snapshot();
        let frame = self.live.frame();
        let mut ids = Vec::new();
        for id in selected {
            let above = scene::ancestors(&snapshot, *id)?;
            if !above.iter().any(|a| selected.contains(a)) {
                ids.push(*id);
            }
        }
        let focus =
            of_objects(&snapshot, &ids, frame).ok_or_else(|| Error::new(codes::NO_OBJECT))?;
        let mut settings = match verb {
            Verb::Move => json!({"translation": [0.0, 0.0, 0.0]}),
            Verb::Rotate => json!({"angle": 0.0, "axis": [0.0, 0.0, 1.0], "individual": false}),
            Verb::Scale => json!({"factors": [1.0, 1.0, 1.0], "individual": false}),
        }
        .as_object()
        .cloned()
        .unwrap_or_default();
        settings.extend(params);
        let axes = self.axes(&focus, Some(verb));
        let subject = Subject::Objects { ids, frame };
        Ok(Session::new(
            subject,
            Some(verb),
            settings,
            focus.center,
            focus.normal,
            axes,
        ))
    }

    /// Starts the drag of `handle`, pressed at `start`.
    pub(crate) fn grab(
        &mut self,
        cx: &InteractionContext<'_>,
        handle: Handle,
        start: &Pointer,
    ) -> Result<()> {
        let mut session = self.verb_session(cx, handle.verb, Map::new())?;
        session.hold = handle.axis.map(|axis| Hold { axis, plane: false });
        session.held = true;
        session.follow(start, self.snap, None);
        self.begin(session);
        Ok(())
    }

    fn begin(&mut self, session: Session) {
        self.last = None;
        self.dirty = true;
        self.moved = false;
        self.session = Some(session);
    }

    /// Shows the document again in place of what `session` showed.
    fn hide(&mut self, cx: &InteractionContext<'_>, session: &Session) {
        match &session.subject {
            Subject::Mesh { mesh, .. } => self.live.set_mesh(*mesh, None),
            Subject::Objects { .. } => self.live.set_placements(std::collections::BTreeMap::new()),
        }
        self.shown_picks = None;
        cx.ask_extraction(&affected(cx, session));
    }

    /// Ends the running tool without a result: whether there was one.
    pub(crate) fn cancel(&mut self, cx: &InteractionContext<'_>) -> bool {
        let Some(session) = self.session.take() else {
            return false;
        };
        self.hide(cx, &session);
        true
    }

    /// Takes the result of the running tool. The tool goes on when its command fails.
    pub(crate) fn commit(&mut self, cx: &InteractionContext<'_>) -> Result<()> {
        let Some(session) = self.session.take() else {
            return Ok(());
        };
        self.hide(cx, &session);
        if session.is_idle() {
            return Ok(());
        }
        self.finish(cx, session).map_err(|(error, mut session)| {
            if !session.held {
                session.problem = Some(Problem::from(&error));
                self.session = Some(*session);
                self.dirty = true;
            }
            error
        })
    }

    /// Runs the command of `session`.
    fn finish(
        &mut self,
        cx: &InteractionContext<'_>,
        session: Session,
    ) -> std::result::Result<(), (Error, Box<Session>)> {
        let target = session.target();
        let mut params = target.clone();
        params.extend(session.settings.clone());
        let command = session.command().to_owned();
        let revision = match self.run(cx, &command, params) {
            Ok(outcome) => outcome.revision,
            Err(error) => return Err((error, Box::new(session))),
        };
        if let Some(radius) = session.settings.get("soft_radius") {
            self.soft_radius = Some(radius.clone());
        }
        let (title, schema) = self.described(&session);
        self.last = Some(Last {
            command,
            target,
            settings: session.settings,
            title,
            schema,
            revision,
            problem: None,
        });
        Ok(())
    }

    /// The name and the schema of the settings of `session`.
    fn described(&self, session: &Session) -> (String, Value) {
        match &session.subject {
            Subject::Mesh { tool, .. } => {
                let mut schema = tool.settings.clone();
                cutting::hide_points(&tool.command, &mut schema);
                (tool.label.to_owned(), schema)
            }
            Subject::Objects { .. } => {
                let spec = self.registry.get(session.command());
                spec.map_or_else(Default::default, |s| {
                    let mut schema = s.params_schema().clone();
                    // The command also takes a text with a unit; the panel has a field for it.
                    if let Some(angle) = schema.pointer_mut("/properties/angle") {
                        *angle = json!({"type": "number", "x-arc-quantity": "angle"});
                    }
                    (s.label().to_owned(), schema)
                })
            }
        }
    }

    /// Runs a command to its end and takes what it picked and selected.
    pub(crate) fn run(
        &mut self,
        cx: &InteractionContext<'_>,
        command: &str,
        mut params: Map<String, Value>,
    ) -> Result<Outcome> {
        self.last = None;
        if command == SEQUENCE {
            return self.start_recording(cx, params);
        }
        if command == CREATE
            && !params.contains_key("name")
            && let Some(shape) = params.get("shape").and_then(Value::as_str)
            && let Some(shape) = shapes().into_iter().find(|s| s.name == shape)
        {
            // A person reads the name in the language of the window.
            let name = (self.names)(cx.language(), shape.label);
            params.insert("name".into(), name.into());
        }
        if let Some((_, message)) = NAMES.iter().find(|(of, _)| *of == command)
            && !params.contains_key("name")
        {
            let name = (self.names)(cx.language(), message.message_id);
            params.insert("name".into(), name.into());
        }
        let mut invocation = Invocation::new(command, Value::Object(params));
        invocation.seed = seed();
        let first = command == CREATE && {
            let snapshot = cx.document()?.snapshot();
            scene::objects(&snapshot)?.is_empty()
        };
        if command == PICTURE
            && let Some(params) = invocation.params.as_object_mut()
        {
            add_view(params, &cx.document()?.snapshot(), cx.camera());
            // The picture shows the frame of the window.
            let frame = self.live.frame();
            params.entry("frame").or_insert_with(|| frame.into());
        }
        let outcome = if FILES.contains(&command) {
            self.run_on_file(cx, invocation)?
        } else {
            cx.invoke(invocation)?
        };
        if first {
            self.view = Some(ViewRequest::Extents);
        }
        if let Some(objects) = &outcome.selection {
            let objects: Vec<String> = objects.iter().map(ToString::to_string).collect();
            cx.ask(Intent::new(SELECT_SET).with("objects", objects));
        }
        self.take_picks(cx, &outcome.value);
        Ok(outcome)
    }

    /// Picks what the result `value` of a mesh command names.
    pub(crate) fn take_picks(&mut self, cx: &InteractionContext<'_>, value: &Value) {
        let read = || {
            let picked: Picked = serde_json::from_value(value.get("picked")?.clone()).ok()?;
            let object: ObjectId = value.get("id")?.as_str()?.parse().ok()?;
            Some((object, picked.selection().ok()?))
        };
        if self.mode == Mode::Object {
            return;
        }
        if let Some((object, picked)) = read() {
            let converted = cx.document().ok().and_then(|document| {
                let mesh = mesh_of(&document.snapshot(), object)?;
                Some(crate::focus::converted(&mesh, &picked, self.mode))
            });
            self.set_picked(Some(object), converted.unwrap_or(picked));
        }
    }

    /// Runs an import, export or picture in the folder of its file. The person who typed the path or chose
    /// it in a dialog means that folder, and the session of the window has none. A relative path
    /// starts at the folder of the document.
    fn run_on_file(
        &mut self,
        cx: &InteractionContext<'_>,
        mut invocation: Invocation,
    ) -> Result<Outcome> {
        let typed = invocation.params.get("path").and_then(Value::as_str);
        let base = cx.document_path().and_then(Path::parent);
        let path = base.unwrap_or(Path::new("")).join(typed.unwrap_or("."));
        let path = absolute(path).map_err(|e| Error::new(PATH_IO).with_source(e))?;
        let folder = path.parent().unwrap_or(&path);
        let mut session = cx.session().clone();
        session.roots = Roots::new([folder], [folder])?;
        let shown = path.display().to_string();
        if let Value::Object(params) = &mut invocation.params {
            params.insert("path".into(), shown.as_str().into());
        }
        invocation.selection = cx.selection().to_vec();
        let outcome = Invoker::new(&self.registry).invoke(cx.document()?, &session, invocation)?;
        self.files.push(shown);
        Ok(outcome)
    }

    /// Carries out what the panel of the tool asked for.
    pub(crate) fn answer(&mut self, cx: &InteractionContext<'_>, request: Request) -> Result<()> {
        match request {
            Request::Cancel => {
                self.cancel(cx);
                self.last = None;
                Ok(())
            }
            Request::Commit => self.commit(cx),
            Request::Back => {
                self.draw_back();
                Ok(())
            }
            Request::Set(name, value) => {
                if let Some(sculpting) = &mut self.sculpting {
                    return sculpting.set(name, value);
                }
                if let Some(session) = &mut self.session {
                    session.settings.insert(name, value);
                    session.fixed = true;
                    session.shown.clear();
                    self.dirty = true;
                    return Ok(());
                }
                self.adjust(cx, name, value)
            }
        }
    }

    /// Runs the last tool again with another setting in place of its first run.
    fn adjust(&mut self, cx: &InteractionContext<'_>, name: String, value: Value) -> Result<()> {
        let document = cx.document()?;
        let last = self.last.take();
        let Some(mut last) = last.filter(|l| l.revision == document.snapshot().revision()) else {
            return Ok(());
        };
        let old = last.settings.insert(name.clone(), value);
        let worked = last.problem.is_none();
        document.undo().wait()?;
        let mut params = last.target.clone();
        params.extend(last.settings.clone());
        match self.run(cx, &last.command, params) {
            Ok(outcome) => {
                last.revision = outcome.revision;
                last.problem = None;
            }
            Err(error) => {
                document.redo().wait()?;
                last.revision = document.snapshot().revision();
                last.problem = Some(Problem::from(&error));
                if let (true, Some(old)) = (worked, old) {
                    last.settings.insert(name, old);
                }
            }
        }
        self.last = Some(last);
        Ok(())
    }

    /// The form of the running tool or of the last one.
    pub(crate) fn form(&self, revision: u64) -> Option<Form> {
        if let Some(session) = &self.session {
            let (title, schema) = self.described(session);
            return Some(Form {
                title,
                schema,
                settings: session.settings.clone(),
                running: true,
                problem: session.problem.clone(),
            });
        }
        let last = self.last.as_ref().filter(|l| l.revision == revision)?;
        Some(Form {
            title: last.title.clone(),
            schema: last.schema.clone(),
            settings: last.settings.clone(),
            running: false,
            problem: last.problem.clone(),
        })
    }
}
