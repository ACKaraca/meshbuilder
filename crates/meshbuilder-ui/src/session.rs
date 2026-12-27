//! A tool that waits for the pointer or a number: extruding, moving, turning and so on.
//!
//! It starts with settings that already give a result and shows that result at once. The pointer
//! changes one setting, typed text sets it exactly, and the settings panel changes any of them. A
//! click or Enter takes the result by running the command of the tool once; Escape and the
//! secondary button leave everything as it was.

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_base::id::Identifier;
use arc_base::math::{Point3, Vector3};
use arc_base::{Dimension, Error, Limits, ObjectId, Result};
use arc_doc::Snapshot;
use meshbuilder_commands::mesh::{MOVE, ROTATE, SCALE};
use meshbuilder_commands::object::{
    MOVE_OBJECTS, ROTATE_OBJECTS, SCALE_OBJECTS, changed_placements, scaled,
};
use meshbuilder_commands::tool::{Picked, Tool};
use meshbuilder_model::PolyMesh;
use meshbuilder_model::error::codes::DISTANCE_INVALID;
use meshbuilder_model::operation::{Drag, Selection, parse_quantity};
use meshbuilder_model::transform::Matrix;
use serde_json::{Map, Value, json};

use crate::cutting::Cut;
use crate::gizmo::{Verb, across, along, around};
use crate::live::{Live, Problem};
use crate::pick::Pointer;

/// What a tool works on.
#[derive(Debug)]
#[allow(clippy::large_enum_variant, reason = "one session runs at a time")]
pub(crate) enum Subject {
    /// Components of the mesh of an object.
    Mesh {
        tool: Tool,
        object: ObjectId,
        /// The mesh object and its mesh before the tool.
        mesh: ObjectId,
        base: Arc<PolyMesh>,
        picked: Selection,
        world: Matrix,
        inverse: Matrix,
    },
    /// Whole objects, none below another.
    Objects {
        ids: Vec<ObjectId>,
        /// The frame they are shown at.
        frame: i32,
    },
}

/// The axis a drag is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hold {
    pub axis: usize,
    /// Held to the plane across the axis instead.
    pub plane: bool,
}

/// How a drag snaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Snap {
    #[default]
    Off,
    /// To round numbers.
    Step,
    /// To vertices that do not move.
    Vertex,
}

/// A running tool.
#[derive(Debug)]
pub(crate) struct Session {
    pub subject: Subject,
    pub verb: Option<Verb>,
    /// The settings; those that are left out take their defaults.
    pub settings: Map<String, Value>,
    /// The settings the drag starts from.
    initial: Map<String, Value>,
    pub hold: Option<Hold>,
    /// Where the pointer was when it started to change the setting.
    anchor: Option<Pointer>,
    /// Typed text or the panel set the value: the pointer no longer changes it.
    pub fixed: bool,
    /// The value is the text in the command line.
    pub typed: bool,
    /// A handle is held: its release takes the result.
    pub held: bool,
    /// The middle of what is worked on and the average normal of the picked faces.
    pub center: Point3,
    pub normal: Vector3,
    /// The unit vectors a drag is held to.
    pub axes: [Vector3; 3],
    pub problem: Option<Problem>,
    /// The line that the tool draws in place of a drag.
    pub cut: Option<Cut>,
    /// The value for the label beside the pointer: numbers with their unit.
    pub shown: Vec<(f64, &'static str)>,
}

/// The nearest multiple of `step`.
fn round(value: f64, step: f64) -> f64 {
    (value / step).round() * step
}

/// A round length that spans at least ten pixels at `at`.
fn length_step(pointer: &Pointer, at: &Point3) -> f64 {
    let least = pointer.pixel_at(at).unwrap_or(0.01) * 10.0;
    10.0_f64.powf(least.log10().ceil())
}

impl Session {
    pub fn new(
        subject: Subject,
        verb: Option<Verb>,
        settings: Map<String, Value>,
        center: Point3,
        normal: Vector3,
        axes: [Vector3; 3],
    ) -> Self {
        Self {
            subject,
            verb,
            initial: settings.clone(),
            settings,
            hold: None,
            anchor: None,
            fixed: false,
            typed: false,
            held: false,
            center,
            normal,
            axes,
            problem: None,
            cut: None,
            shown: Vec::new(),
        }
    }

    /// The drag of the tool; a verb has its own.
    pub fn drag(&self) -> Option<Drag> {
        match &self.subject {
            Subject::Mesh { tool, .. } => tool.drag,
            Subject::Objects { .. } => None,
        }
    }

    /// The command that gives the result.
    pub fn command(&self) -> &str {
        match (&self.subject, self.verb) {
            (Subject::Mesh { tool, .. }, _) => &tool.command,
            (Subject::Objects { .. }, Some(Verb::Rotate)) => ROTATE_OBJECTS,
            (Subject::Objects { .. }, Some(Verb::Scale)) => SCALE_OBJECTS,
            (Subject::Objects { .. }, _) => MOVE_OBJECTS,
        }
    }

    /// The parameters of the command without the settings.
    pub fn target(&self) -> Map<String, Value> {
        let mut out = Map::new();
        match &self.subject {
            Subject::Mesh { object, picked, .. } => {
                out.insert("id".into(), object.to_string().into());
                if let Ok(Value::Object(picked)) = serde_json::to_value(Picked::from(picked)) {
                    out.extend(picked);
                }
            }
            Subject::Objects { ids, frame } => {
                out.insert("frame".into(), (*frame).into());
                let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
                out.insert("objects".into(), ids.into());
            }
        }
        out
    }

    /// Whether the settings leave everything as it is, so there is nothing to take.
    pub fn is_idle(&self) -> bool {
        match self.verb {
            None => self.cut.as_ref().is_some_and(Cut::is_idle),
            // Turning by nothing leaves everything, whatever the axis.
            Some(Verb::Rotate) => self.settings.get("angle") == Some(&json!(0.0)),
            Some(_) => self.settings == self.initial,
        }
    }

    /// Holds the drag to an axis or, when it is held to it already, lets it go.
    pub fn toggle_hold(&mut self, hold: Hold) {
        if self.cut.is_some() {
            return;
        }
        self.hold = (self.hold != Some(hold)).then_some(hold);
    }

    /// Follows the pointer. `target` is a vertex to snap to.
    pub fn follow(&mut self, pointer: &Pointer, snap: Snap, target: Option<Point3>) {
        if self.draw_to(pointer) || self.fixed {
            return;
        }
        let Some(anchor) = self.anchor else {
            self.anchor = Some(*pointer);
            return;
        };
        let step = snap == Snap::Step;
        if let Some(verb) = self.verb {
            match verb {
                Verb::Move => {
                    let way = target.map(|t| self.held_way(t - self.center));
                    if let Some(way) = way.or_else(|| self.way(&anchor, pointer, step)) {
                        self.set_way(way);
                    }
                }
                Verb::Rotate => {
                    if let Some(angle) = self.angle(&anchor, pointer) {
                        let step = if step { 15.0_f64.to_radians() } else { 0.0 };
                        let angle = if step > 0.0 {
                            round(angle, step)
                        } else {
                            angle
                        };
                        self.set_angle(angle, pointer);
                    }
                }
                Verb::Scale => {
                    let from = around(&anchor, &self.center).map(|(distance, _)| distance);
                    let to = around(pointer, &self.center).map(|(distance, _)| distance);
                    if let (Some(from), Some(to)) = (from, to) {
                        let factor = to / from.max(1.0);
                        self.set_factor(if step { round(factor, 0.1) } else { factor });
                    }
                }
            }
            return;
        }
        let Some(drag) = self.drag() else {
            return;
        };
        let number = |name: &str| self.initial.get(name).and_then(Value::as_f64);
        // How far the pointer went to the right, in pixels and in meters at the middle.
        let right = pointer
            .on_screen(&pointer.at)
            .zip(anchor.on_screen(&anchor.at))
            .map_or(0.0, |(to, from)| to[0] - from[0]);
        let meters = right * pointer.pixel_at(&self.center).unwrap_or_default();
        let grid = length_step(pointer, &self.center);
        let lengths = |value: f64| if step { round(value, grid) } else { value };
        let (name, value) = match drag {
            Drag::Along(name) => {
                let from = along(&anchor, &self.center, &self.normal);
                let to = along(pointer, &self.center, &self.normal);
                let way = to.zip(from).map_or(meters, |(to, from)| to - from);
                (name, lengths(number(name).unwrap_or_default() + way))
            }
            Drag::Width(name) => {
                let value = number(name).unwrap_or_default() + meters;
                (name, lengths(value).max(0.0))
            }
            Drag::Part(name) => {
                let value = number(name).unwrap_or_default() + right / 400.0;
                (name, if step { round(value, 0.05) } else { value })
            }
            Drag::Turn(name) => {
                let value = number(name).unwrap_or_default() + (right / 2.0).to_radians();
                let step_size = 15.0_f64.to_radians();
                (name, if step { round(value, step_size) } else { value })
            }
            Drag::Way(name) => {
                if let Some(way) = self.way(&anchor, pointer, step) {
                    let way = self.to_object(way);
                    self.settings
                        .insert(name.into(), json!([way.x, way.y, way.z]));
                    self.shown = [way.x, way.y, way.z].map(|v| (v, "m")).to_vec();
                }
                return;
            }
        };
        self.set_number(name, value);
    }

    fn set_number(&mut self, name: &str, value: f64) {
        self.settings.insert(name.into(), json!(value));
        self.shown = vec![match self.drag() {
            Some(Drag::Turn(_)) => (value.to_degrees(), "\u{b0}"),
            Some(Drag::Part(_)) => (value, ""),
            _ => (value, "m"),
        }];
    }

    /// `way` as far as the axis or plane lets it.
    fn held_way(&self, way: Vector3) -> Vector3 {
        match self.hold {
            None => way,
            Some(Hold { axis, plane }) => {
                let axis = self.axes.get(axis).copied().unwrap_or_default();
                let part = axis * way.dot(&axis);
                if plane { way - part } else { part }
            }
        }
    }

    /// The way of the pointer in the scene.
    fn way(&self, from: &Pointer, to: &Pointer, step: bool) -> Option<Vector3> {
        let grid = length_step(to, &self.center);
        let mut way = match self.hold {
            Some(Hold { axis, plane: false }) => {
                let axis = self.axes.get(axis)?;
                let way = along(to, &self.center, axis)? - along(from, &self.center, axis)?;
                return Some(axis * if step { round(way, grid) } else { way });
            }
            Some(Hold { axis, plane: true }) => {
                let normal = self.axes.get(axis)?;
                across(to, &self.center, normal)? - across(from, &self.center, normal)?
            }
            None => {
                let normal = to.camera.forward();
                across(to, &self.center, &normal)? - across(from, &self.center, &normal)?
            }
        };
        if step {
            way = self
                .axes
                .iter()
                .map(|axis| axis * round(way.dot(axis), grid))
                .sum();
        }
        Some(way)
    }

    /// The angle of the pointer around the middle, counterclockwise about the axis of
    /// [`Session::turning`].
    fn angle(&self, from: &Pointer, to: &Pointer) -> Option<f64> {
        let turn = around(to, &self.center)?.1 - around(from, &self.center)?.1;
        // The nearest way around.
        let turn = turn.sin().atan2(turn.cos());
        // Seen from the tip of the axis the screen turns the same way, else the other way.
        let away = self.turning(to).dot(&to.camera.forward()) > 0.0;
        Some(if away { -turn } else { turn })
    }

    /// The axis a rotation turns about: the held one, else the line of sight.
    fn turning(&self, pointer: &Pointer) -> Vector3 {
        let held = self.hold.and_then(|h| self.axes.get(h.axis)).copied();
        held.unwrap_or_else(|| -pointer.camera.forward())
    }

    /// A way of the scene in the coordinates of the object; of the scene for whole objects.
    fn to_object(&self, way: Vector3) -> Vector3 {
        match &self.subject {
            Subject::Mesh { inverse, .. } => inverse.vector(&way),
            Subject::Objects { .. } => way,
        }
    }

    fn set_way(&mut self, way: Vector3) {
        let own = self.to_object(way);
        self.settings
            .insert("translation".into(), json!([own.x, own.y, own.z]));
        self.shown = match self.hold {
            Some(Hold { axis, plane: false }) => {
                let axis = self.axes.get(axis).copied().unwrap_or_default();
                vec![(way.dot(&axis), "m")]
            }
            _ => [way.x, way.y, way.z].map(|v| (v, "m")).to_vec(),
        };
    }

    // shortcut: an object with different scales along its axes is turned in its own coordinates,
    // which shears it on the screen; turn in the scene when the operation takes a matrix.
    fn set_angle(&mut self, angle: f64, pointer: &Pointer) {
        let axis = self.to_object(self.turning(pointer));
        let mirrored = matches!(&self.subject, Subject::Mesh { world, .. } if world.is_mirrored());
        let own = if mirrored { -angle } else { angle };
        self.settings.insert("angle".into(), json!(own));
        self.settings
            .insert("axis".into(), json!([axis.x, axis.y, axis.z]));
        self.shown = vec![(angle.to_degrees(), "\u{b0}")];
    }

    fn set_factor(&mut self, factor: f64) {
        let factors = [0, 1, 2].map(|i| match self.hold {
            Some(Hold { axis, plane }) if (axis == i) == plane => 1.0,
            _ => factor,
        });
        self.settings.insert("factors".into(), json!(factors));
        self.shown = vec![(factor, "\u{d7}")];
    }

    /// Takes typed numbers for the setting the drag changes: a length, an angle in degrees, a
    /// factor, or for a way up to three lengths separated by `;`. A leading `x`, `y` or `z`
    /// names the axis.
    ///
    /// # Errors
    /// The errors of the quantity parser.
    pub fn type_in(&mut self, text: &str, pointer: &Pointer) -> Result<()> {
        // `x1` holds the drag to the axis first, as the key does.
        let text = text.trim_start();
        let named = ['x', 'y', 'z'].iter().position(|a| text.starts_with(*a));
        let text = match named {
            Some(axis) if self.cut.is_none() => {
                self.hold = Some(Hold { axis, plane: false });
                text.get(1..).unwrap_or_default()
            }
            _ => text,
        };
        let length = |text: &str| parse_quantity(text, Dimension::LENGTH);
        let degrees = |text: &str| {
            let number = text.trim().trim_end_matches('\u{b0}').replace(',', ".");
            match number.trim().parse::<f64>() {
                Ok(number) => Ok(number.to_radians()),
                Err(_) => parse_quantity(text, Dimension::ANGLE),
            }
        };
        let plain = |text: &str| {
            let number = text.trim().replace(',', ".").parse::<f64>();
            number.map_err(|e| Error::new(DISTANCE_INVALID).with_source(e))
        };
        let list = |read: &dyn Fn(&str) -> Result<f64>| {
            let parts = text.split(';').filter(|part| !part.trim().is_empty());
            parts.map(read).collect::<Result<Vec<f64>>>()
        };
        match (self.verb, self.drag()) {
            (Some(Verb::Rotate), _) => self.set_angle(degrees(text)?, pointer),
            (Some(Verb::Scale), _) => match list(&plain)?.as_slice() {
                [x, y, z] => {
                    self.settings.insert("factors".into(), json!([x, y, z]));
                    self.shown = vec![(*x, "\u{d7}"), (*y, "\u{d7}"), (*z, "\u{d7}")];
                }
                other => {
                    let factor = other.first().copied();
                    self.set_factor(factor.ok_or_else(|| Error::new(DISTANCE_INVALID))?);
                }
            },
            (Some(Verb::Move), _) | (None, Some(Drag::Way(_))) => {
                let numbers = list(&length)?;
                let way = match (self.hold, numbers.as_slice()) {
                    (Some(Hold { axis, plane: false }), [one]) => {
                        self.axes.get(axis).copied().unwrap_or_default() * *one
                    }
                    (_, numbers) => {
                        let ways = self.axes.iter().zip(numbers);
                        ways.map(|(axis, n)| axis * *n).sum()
                    }
                };
                if self.verb.is_some() {
                    self.set_way(way);
                } else if let Some(Drag::Way(name)) = self.drag() {
                    let own = self.to_object(way);
                    self.settings
                        .insert(name.into(), json!([own.x, own.y, own.z]));
                }
            }
            (None, Some(Drag::Along(name) | Drag::Width(name))) => {
                self.set_number(name, length(text)?);
            }
            (None, Some(Drag::Turn(name))) => self.set_number(name, degrees(text)?),
            (None, Some(Drag::Part(name))) => self.set_number(name, plain(text)?),
            (None, None) => {}
        }
        Ok(())
    }

    /// What the settings make: shown through `live` in place of what the document holds.
    ///
    /// # Errors
    /// The errors of the operation or of the placements.
    pub fn preview(&self, snapshot: &Snapshot, live: &Live) -> Result<()> {
        match &self.subject {
            Subject::Mesh {
                tool,
                object,
                mesh,
                base,
                picked,
                ..
            } => {
                let shown = self.cut.as_ref().and_then(|cut| cut.show(*object, live));
                if let Some(shown) = shown {
                    return shown;
                }
                let settings = Value::Object(self.settings.clone());
                let seed = object.as_u128();
                let made = tool.preview(&settings, base, picked, seed, &Limits::DEFAULT)?;
                live.set_mesh(*mesh, Some(Arc::new(made.mesh)));
                if let Some(mut edited) = live.edited() {
                    edited.picked = made.picked;
                    live.set_edited(Some(edited));
                }
            }
            Subject::Objects { ids, frame } => {
                live.set_placements(self.placements(snapshot, ids, *frame)?);
            }
        }
        Ok(())
    }

    fn placements(
        &self,
        snapshot: &Snapshot,
        ids: &[ObjectId],
        frame: i32,
    ) -> Result<BTreeMap<ObjectId, meshbuilder_model::transform::Placement>> {
        let three = |name: &str| -> Option<Vector3> {
            let value = self.settings.get(name)?.clone();
            serde_json::from_value::<[f64; 3]>(value)
                .ok()
                .map(Vector3::from)
        };
        let individual = self.settings.get("individual").and_then(Value::as_bool);
        let individual = individual.unwrap_or(self.verb == Some(Verb::Move));
        let pivot = three("pivot").map(Point3::from);
        let changed = match self.verb {
            Some(Verb::Rotate) => {
                let angle = self.settings.get("angle").and_then(Value::as_f64);
                let (angle, axis) = (angle.unwrap_or_default(), three("axis"));
                let axis = axis
                    .and_then(|a| a.try_normalize(0.0))
                    .unwrap_or(Vector3::z());
                changed_placements(
                    snapshot,
                    ids,
                    pivot,
                    individual,
                    Some(frame),
                    |world, pivot| Matrix::rotation(pivot, axis, angle).after(world),
                )
            }
            Some(Verb::Scale) => {
                let factors = three("factors").unwrap_or(Vector3::repeat(1.0));
                changed_placements(
                    snapshot,
                    ids,
                    pivot,
                    individual,
                    Some(frame),
                    |world, pivot| scaled(world, pivot, factors),
                )
            }
            _ => {
                let way = Matrix::translation(three("translation").unwrap_or_default());
                changed_placements(snapshot, ids, pivot, individual, Some(frame), |world, _| {
                    way.after(world)
                })
            }
        };
        Ok(changed?.into_iter().collect())
    }
}

/// The verb of a command, and whether it works on whole objects.
pub(crate) fn verb_of(command: &str) -> Option<(Verb, bool)> {
    Some(match command {
        MOVE => (Verb::Move, false),
        ROTATE => (Verb::Rotate, false),
        SCALE => (Verb::Scale, false),
        MOVE_OBJECTS => (Verb::Move, true),
        ROTATE_OBJECTS => (Verb::Rotate, true),
        SCALE_OBJECTS => (Verb::Scale, true),
        _ => return None,
    })
}

/// The command of `verb` for whole objects or for components.
pub(crate) fn command_of(verb: Verb, objects: bool) -> &'static str {
    match (verb, objects) {
        (Verb::Move, false) => MOVE,
        (Verb::Rotate, false) => ROTATE,
        (Verb::Scale, false) => SCALE,
        (Verb::Move, true) => MOVE_OBJECTS,
        (Verb::Rotate, true) => ROTATE_OBJECTS,
        (Verb::Scale, true) => SCALE_OBJECTS,
    }
}
