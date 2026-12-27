//! The shown frame in the viewport: what moves is drawn again, keys are made where objects stand,
//! and the picture can follow a camera.

use std::ops::RangeInclusive;
use std::path::PathBuf;

use arc_app::shell::{InteractionContext, ViewRequest};
use arc_base::math::Point3;
use arc_base::{Error, ObjectId, Result};
use arc_command::Outcome;
use arc_command::error::codes::PARAMS_INVALID;
use arc_geom::view::{Projection, ViewFrame};
use meshbuilder_commands::animation::{DELETE_KEYS, FOLLOW_PATH, SET_KEY};
use meshbuilder_commands::scene::{CREATE_CAMERA, SET_CAMERA, SET_SCENE};
use meshbuilder_model::animation::{is_animated, placement_at, world_matrix_at};
use meshbuilder_model::camera::{camera_of, camera_placement, scene_camera};
use meshbuilder_model::error::codes::NO_CAMERA;
use meshbuilder_model::material::SceneSettings;
use meshbuilder_model::scene::{self, SceneObject};
use meshbuilder_model::transform::Placement;
use serde_json::{Map, Value, json};

use crate::error::codes;
use crate::interaction::MeshInteraction;
use crate::live::Live;
use crate::picture::{PICTURE, add_view, frames_of, numbered};

/// The texts of the buttons beside the commands: playing and stepping, keys and cameras.
pub(crate) const PLAY: &str = "animation.play";
pub(crate) const TO_START: &str = "animation.to_start";
pub(crate) const TO_END: &str = "animation.to_end";
pub(crate) const BACK: &str = "animation.back";
pub(crate) const FORWARD: &str = "animation.forward";
pub(crate) const KEY: &str = "animation.key";
pub(crate) const REMOVE_KEY: &str = "animation.remove_key";
const FOLLOW: &str = "animation.follow";
const ADD_CAMERA: &str = "camera.add";
const LOOK_THROUGH: &str = "camera.look_through";
const TO_VIEW: &str = "camera.to_view";
const USE: &str = "camera.use";

/// A placement as [`SET_KEY`] takes it.
pub(crate) fn shown_at(id: ObjectId, placement: &Placement) -> Value {
    let three = |v: &arc_base::math::Vector3| [v.x, v.y, v.z];
    json!({
        "id": id.to_string(),
        "translation": three(&placement.translation.coords),
        "rotation": three(&placement.rotation),
        "scale": three(&placement.scale),
    })
}

/// The camera whose view the viewport follows.
#[derive(Debug)]
pub(crate) struct Following {
    camera: ObjectId,
    /// The view that was asked for last.
    asked: ViewFrame,
    /// The viewport has not had a frame to take it over.
    pending: bool,
}

fn params(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(params) => params,
        _ => Map::new(),
    }
}

/// Where a camera that shows `view` stands. The eye of a parallel view may be anywhere behind
/// what it shows and is often very far; the camera comes close enough to be seen beside it.
// shortcut: cuts off what lies more than three view heights in front of the target, measure the
// scene when that is seen.
fn eye_of(view: &ViewFrame) -> Point3 {
    let (eye, target) = (view.eye(), view.target());
    match view.projection() {
        Projection::Orthographic { height } if (eye - target).norm() > 3.0 * height => {
            target - view.forward() * (3.0 * height)
        }
        _ => eye,
    }
}

/// Where `view` stands, what it looks at and its lens, as the parameters of a camera.
fn taken_from(view: &ViewFrame) -> Map<String, Value> {
    let (eye, target) = (eye_of(view), view.target());
    let settings = match view.projection() {
        Projection::Perspective { vertical_fov } => {
            json!({"kind": "perspective", "fov": vertical_fov})
        }
        Projection::Orthographic { height } => json!({"kind": "parallel", "height": height}),
    };
    params(json!({
        "position": [eye.x, eye.y, eye.z],
        "target": [target.x, target.y, target.z],
        "settings": settings,
    }))
}

/// The pictures of a sequence: one is taken with every frame of the window, which shows them pass
/// and stays usable.
#[derive(Debug)]
pub(crate) struct Recording {
    path: PathBuf,
    /// The size and the view.
    params: Map<String, Value>,
    frames: RangeInclusive<i32>,
}

impl MeshInteraction {
    /// Takes the first picture of the sequence `params`; [`Self::record`] takes the others.
    pub(crate) fn start_recording(
        &mut self,
        cx: &InteractionContext<'_>,
        mut params: Map<String, Value>,
    ) -> Result<Outcome> {
        let mut number = |name: &str| {
            let value = params.remove(name).filter(|v| !v.is_null());
            let value = value.map(serde_json::from_value::<i32>).transpose();
            value.map_err(|e| Error::new(PARAMS_INVALID).with_source(e))
        };
        let (start, end) = (number("start")?, number("end")?);
        let settings = SceneSettings::of(&cx.document()?.snapshot())?.1;
        let mut frames = frames_of(&settings, start, end)?;
        let path = params.remove("path");
        let path = path.as_ref().and_then(Value::as_str).unwrap_or_default();
        // The view of the window at the start serves all pictures.
        add_view(&mut params, &cx.document()?.snapshot(), cx.camera());
        self.live.set_playing(false);
        let first = frames.next().unwrap_or(settings.start);
        let recording = Recording {
            path: path.into(),
            params,
            frames,
        };
        let outcome = self.take_picture(cx, &recording, first)?;
        self.recording = Some(recording);
        Ok(outcome)
    }

    fn take_picture(
        &mut self,
        cx: &InteractionContext<'_>,
        recording: &Recording,
        frame: i32,
    ) -> Result<Outcome> {
        let mut params = recording.params.clone();
        let path = numbered(&recording.path, frame);
        params.insert("path".into(), path.display().to_string().into());
        params.insert("frame".into(), frame.into());
        self.live.set_frame(frame);
        self.run(cx, PICTURE, params)
    }

    /// Takes the next picture of a running sequence: whether there was one.
    pub(crate) fn record(&mut self, cx: &InteractionContext<'_>) -> Result<bool> {
        // A picture that fails ends the sequence.
        let Some(mut recording) = self.recording.take() else {
            return Ok(false);
        };
        let Some(frame) = recording.frames.next() else {
            return Ok(false);
        };
        self.take_picture(cx, &recording, frame)?;
        self.recording = Some(recording);
        Ok(true)
    }

    /// Draws what moves again when another frame is shown, and keeps to the followed camera.
    pub(crate) fn show_frame(&mut self, cx: &InteractionContext<'_>) {
        let Ok(document) = cx.document() else {
            return;
        };
        let snapshot = document.snapshot();
        let frame = self.live.frame();
        if self.frame != Some(frame) {
            let first = self.frame.replace(frame).is_none();
            // A tool or a brush holds the places of the frame it started at.
            if !first {
                self.cancel(cx);
                self.lay_down(cx);
            }
            let objects = scene::objects(&snapshot).unwrap_or_default().into_keys();
            let moving =
                objects.filter(|id| SceneObject::of(&snapshot, *id).is_ok_and(|o| is_animated(&o)));
            let moving = scene::with_descendants(&snapshot, moving).unwrap_or_default();
            if !moving.is_empty() {
                cx.ask_extraction(&moving);
            }
        }
        let Some(following) = &mut self.following else {
            return;
        };
        if *cx.camera() == following.asked {
            following.pending = false;
        } else if !std::mem::take(&mut following.pending) {
            // The person turned the view: it is theirs again.
            self.following = None;
            return;
        }
        match camera_of(&snapshot, following.camera, f64::from(frame)) {
            Ok(view) if view != following.asked => {
                following.asked = view;
                following.pending = true;
                self.view = Some(ViewRequest::Camera(view));
            }
            Ok(_) => {}
            Err(_) => self.following = None,
        }
    }

    /// The selected camera, else the one that takes the pictures.
    fn camera(&self, cx: &InteractionContext<'_>) -> Result<ObjectId> {
        let snapshot = cx.document()?.snapshot();
        let is_camera =
            |id: &&ObjectId| SceneObject::of(&snapshot, **id).is_ok_and(|o| o.camera.is_some());
        let selected = cx.selection().iter().rfind(is_camera).copied();
        let camera = match selected {
            Some(camera) => Some(camera),
            None => scene_camera(&snapshot)?,
        };
        camera.ok_or_else(|| Error::new(NO_CAMERA))
    }

    /// Carries out a button about time or cameras: whether `text` is one.
    pub(crate) fn scene_option(&mut self, cx: &InteractionContext<'_>, text: &str) -> Result<bool> {
        match text {
            PLAY => {
                self.cancel(cx);
                self.live.set_playing(!self.live.playing());
            }
            TO_START | TO_END | BACK | FORWARD => {
                self.live.set_playing(false);
                step(
                    &self.live,
                    &SceneSettings::of(&cx.document()?.snapshot())?.1,
                    text,
                );
            }
            KEY => self.key_selected(cx)?,
            REMOVE_KEY => {
                let frames = json!({"frames": [self.live.frame()]});
                self.run(cx, DELETE_KEYS, params(frames))?;
            }
            FOLLOW => self.follow_path(cx)?,
            ADD_CAMERA => {
                self.run(cx, CREATE_CAMERA, taken_from(cx.camera()))?;
            }
            LOOK_THROUGH => {
                if self.following.take().is_some() {
                    self.view = Some(ViewRequest::Previous);
                    return Ok(true);
                }
                let camera = self.camera(cx)?;
                let snapshot = cx.document()?.snapshot();
                let asked = camera_of(&snapshot, camera, f64::from(self.live.frame()))?;
                self.view = Some(ViewRequest::Camera(asked));
                self.following = Some(Following {
                    camera,
                    asked,
                    pending: true,
                });
            }
            TO_VIEW => self.camera_to_view(cx)?,
            USE => {
                let camera = self.camera(cx)?.to_string();
                self.run(
                    cx,
                    SET_SCENE,
                    params(json!({"settings": {"camera": camera}})),
                )?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Keys the selected objects where they are shown.
    fn key_selected(&mut self, cx: &InteractionContext<'_>) -> Result<()> {
        let snapshot = cx.document()?.snapshot();
        let frame = self.live.frame();
        let shown = |id: &ObjectId| {
            let placement = placement_at(&SceneObject::of(&snapshot, *id)?, f64::from(frame))?;
            Ok(shown_at(*id, &placement))
        };
        let placements = cx.selection().iter().map(shown);
        let placements = placements.collect::<Result<Vec<Value>>>()?;
        if placements.is_empty() {
            return Err(Error::new(codes::NOTHING_SELECTED));
        }
        let keys = json!({"frame": frame, "placements": placements});
        self.run(cx, SET_KEY, params(keys)).map(|_| ())
    }

    /// Puts the camera where the viewport looks from.
    fn camera_to_view(&mut self, cx: &InteractionContext<'_>) -> Result<()> {
        let id = self.camera(cx)?;
        let snapshot = cx.document()?.snapshot();
        let frame = self.live.frame();
        let object = SceneObject::of(&snapshot, id)?;
        let mut taken = taken_from(cx.camera());
        if !is_animated(&object) {
            taken.insert("id".into(), id.to_string().into());
            return self.run(cx, SET_CAMERA, taken).map(|_| ());
        }
        let mut world = camera_placement(eye_of(cx.camera()), cx.camera().target())?.matrix();
        if let Some(parent) = scene::ancestors(&snapshot, id)?.first() {
            let above = world_matrix_at(&snapshot, *parent, f64::from(frame))?;
            world = above.inverse()?.after(&world);
        }
        let shown = shown_at(id, &Placement::from_matrix(&world)?);
        let keys = json!({
            "frame": frame,
            "placements": [shown],
            "channels": ["translation", "rotation"],
        });
        self.run(cx, SET_KEY, params(keys)).map(|_| ())
    }

    /// Sends the first selected object along the path of the selected swept shape.
    fn follow_path(&mut self, cx: &InteractionContext<'_>) -> Result<()> {
        let snapshot = cx.document()?.snapshot();
        let is_path = |id: &ObjectId| {
            let object = SceneObject::of(&snapshot, *id).ok()?;
            let shape = meshbuilder_commands::shapes::shape_of(&snapshot, &object)?;
            Some(shape.0.name == "sweep")
        };
        let (paths, movers): (Vec<ObjectId>, Vec<ObjectId>) = cx
            .selection()
            .iter()
            .partition(|id| is_path(id).unwrap_or_default());
        let (Some(curve), Some(mover)) = (paths.first(), movers.first()) else {
            return Err(Error::new(codes::NO_PATH_PAIR));
        };
        let both = json!({"id": mover.to_string(), "curve": curve.to_string()});
        self.run(cx, FOLLOW_PATH, params(both)).map(|_| ())
    }
}

/// Shows the frame that `text` leads to.
fn step(live: &Live, settings: &SceneSettings, text: &str) {
    let frame = live.frame();
    let next = match text {
        TO_START => settings.start,
        TO_END => settings.end,
        BACK if frame <= settings.start => settings.end,
        BACK => frame - 1,
        _ if frame >= settings.end => settings.start,
        _ => frame + 1,
    };
    live.set_frame(next);
}
