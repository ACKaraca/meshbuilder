//! The camera an object can be, and the view it gives.
//!
//! A camera looks along the negative Z axis of its object, with Y up in the picture.

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, ObjectId, Result, Tolerance};
use arc_doc::Snapshot;
use arc_geom::view::{Projection, ViewFrame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::animation::{Animation, Channel, world_matrix_at};
use crate::error::codes;
use crate::material::SceneSettings;
use crate::operation::{Angle, Length};
use crate::scene::{self, MAX_SIZE, SceneObject};
use crate::transform::{Matrix, Placement};

/// The smallest angle of view in radians.
pub const MIN_FOV: f64 = 0.01;
/// The largest angle of view in radians.
pub const MAX_FOV: f64 = 3.0;

/// How a camera sees depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum CameraKind {
    /// What is far away is smaller.
    #[default]
    Perspective,
    /// Everything has its size at any distance.
    Parallel,
}

/// The settings of a camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Camera {
    /// How the camera sees depth.
    pub kind: CameraKind,
    /// The angle from the bottom to the top of the picture, in perspective.
    pub fov: Angle,
    /// The height of what the picture shows, in a parallel view.
    pub height: Length,
    /// Nothing nearer than this is seen.
    pub near: Length,
    /// Nothing farther than this is seen.
    pub far: Length,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            kind: CameraKind::Perspective,
            fov: Angle(40.0_f64.to_radians()),
            height: Length(5.0),
            near: Length(0.01),
            far: Length(10_000.0),
        }
    }
}

impl Camera {
    /// The camera `object` is, if it is one.
    ///
    /// # Errors
    /// `mb.model.settings_invalid` for a text that is no camera, and the errors of
    /// [`Camera::check`].
    pub fn of(object: &SceneObject) -> Result<Option<Self>> {
        let Some(text) = &object.camera else {
            return Ok(None);
        };
        let camera: Self = scene::from_text(text)?;
        camera.check()?;
        Ok(Some(camera))
    }

    /// The text for the field `camera`.
    #[must_use]
    pub fn text(&self) -> String {
        // Plain data: writing it as JSON does not fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Checks the settings.
    ///
    /// # Errors
    /// `mb.model.setting_range` with the setting that is outside its range.
    pub fn check(&self) -> Result<()> {
        let least = Tolerance::DEFAULT.linear;
        let inside = [
            ("fov", (MIN_FOV..=MAX_FOV).contains(&self.fov.0)),
            ("height", (least..=MAX_SIZE).contains(&self.height.0)),
            ("near", (least..=MAX_SIZE).contains(&self.near.0)),
            ("far", self.far.0 > self.near.0 && self.far.0 <= MAX_SIZE),
        ];
        match inside.into_iter().find(|(_, inside)| !inside) {
            Some((field, _)) => Err(Error::new(codes::SETTING_RANGE).with_arg("field", field)),
            None => Ok(()),
        }
    }
}

/// The right, the up and the backward direction of a view along `forward` with Z up; Y is up when
/// the view is vertical. `None` for a direction without a length.
#[must_use]
pub fn view_axes(forward: Vector3) -> Option<[Vector3; 3]> {
    let forward = forward.try_normalize(0.0)?;
    let right = forward.cross(&Vector3::z());
    let right = if right.norm() > Tolerance::DEFAULT.angular {
        right.normalize()
    } else {
        forward.cross(&Vector3::y()).normalize()
    };
    Some([right, right.cross(&forward), -forward])
}

/// The matrix of a camera at `eye` that looks at `target`.
///
/// # Errors
/// `mb.model.setting_range` when the two are the same point.
pub fn looking_at(eye: Point3, target: Point3) -> Result<Matrix> {
    let far_enough = (target - eye).norm() > Tolerance::DEFAULT.linear;
    let axes = view_axes(target - eye).filter(|_| far_enough);
    let axes = axes.ok_or_else(|| Error::new(codes::SETTING_RANGE).with_arg("field", "target"))?;
    Ok(Matrix::new(axes, eye.coords))
}

/// The placement of a camera at `eye` that looks at `target`, in the coordinates of the scene.
///
/// # Errors
/// The errors of [`looking_at`].
pub fn camera_placement(eye: Point3, target: Point3) -> Result<Placement> {
    Placement::from_matrix(&looking_at(eye, target)?)
}

/// The view of the camera `object` at `frame`.
///
/// # Errors
/// `mb.model.no_camera` for an object that is no camera, the errors of [`world_matrix_at`] and
/// those of [`ViewFrame::new`].
pub fn camera_of(snapshot: &Snapshot, object: ObjectId, frame: f64) -> Result<ViewFrame> {
    let own = SceneObject::of(snapshot, object)?;
    let camera = Camera::of(&own)?.ok_or_else(|| Error::new(codes::NO_CAMERA))?;
    let fov = Animation::of(&own)?.at(Channel::Fov, frame);
    let world = world_matrix_at(snapshot, object, frame)?;
    let eye = world.point(&Point3::origin());
    let back = world.vector(&Vector3::z());
    let projection = match camera.kind {
        CameraKind::Perspective => Projection::Perspective {
            vertical_fov: fov.unwrap_or(camera.fov.0),
        },
        CameraKind::Parallel => Projection::Orthographic {
            height: camera.height.0,
        },
    };
    let up = world.vector(&Vector3::y());
    ViewFrame::new(eye, eye - back, up, projection, camera.near.0, camera.far.0)
}

/// The object whose camera takes the pictures, if it is still there and still a camera.
///
/// # Errors
/// The errors of [`SceneSettings::of`].
pub fn scene_camera(snapshot: &Snapshot) -> Result<Option<ObjectId>> {
    let (_, settings) = SceneSettings::of(snapshot)?;
    let id = settings.camera.and_then(|text| text.parse().ok());
    Ok(id.filter(|id| SceneObject::of(snapshot, *id).is_ok_and(|object| object.camera.is_some())))
}
