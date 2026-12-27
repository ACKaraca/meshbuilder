//! The brush in the viewport: from the pointer over a mesh to the samples of a stroke, the mesh
//! to show meanwhile and the parameters of the command that takes it.
//!
//! [`Sculpting`] is made when the brush is taken up and lives until another tool is chosen. What
//! it prepares for the first stroke serves the next ones too.

use std::f64::consts::TAU;
use std::sync::Arc;

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::error::codes::PARAMS_INVALID;
use arc_command::schema::schema_for;
use arc_doc::Snapshot;
use arc_ui::ProductOverlay;
use arc_ui::hooks::OverlayColor;
use meshbuilder_model::PolyMesh;
use meshbuilder_model::animation::world_matrix_at;
use meshbuilder_model::operation::Length;
use meshbuilder_model::scene::{self, MAX_SIZE, SceneObject};
use meshbuilder_model::sculpt::{Brush, BrushKind, Contact, LEAST_SPACING, Sample, Stroke};
use meshbuilder_model::transform::Matrix;
use serde_json::{Map, Value};

use crate::error::codes;
use crate::gizmo::across;
use crate::live::Form;
use crate::pick::Pointer;

/// The straight parts the circle of the brush is drawn with.
const PARTS: u32 = 64;
/// The least way between two samples in pixels: a closer one hits the same place.
const LEAST_STEP: f64 = 1.0;
/// The most samples of one move of the pointer.
const MOST_STEPS: f64 = 1000.0;
/// The smallest radius the keys make.
const LEAST_RADIUS: f64 = 1.0e-4;

struct Message {
    message_id: &'static str,
}

const TITLE: Message = Message {
    message_id: "mb-ui-sculpt",
};

/// The keys held at the start of a stroke, which change the brush for this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    /// Lowers instead of raises, or the other way round when the brush is inverted.
    pub invert: bool,
    /// Smooths, whatever the brush is.
    pub smooth: bool,
}

/// A stroke between press and release.
#[derive(Debug)]
struct Running {
    brush: Brush,
    samples: Vec<Sample>,
    /// Where the pointer was at the last sample, on the plane of [`Pointer::at`].
    last: Point3,
    /// Where a grab took hold in the scene, and how far it went.
    hold: Point3,
    gone: Vector3,
    /// The stroke has as many samples as one may have.
    full: bool,
}

/// A brush over the mesh of one object.
#[derive(Debug)]
pub struct Sculpting {
    object: ObjectId,
    mesh: ObjectId,
    revision: u64,
    base: Arc<PolyMesh>,
    brush: Brush,
    stroke: Stroke,
    /// From the coordinates of the object to those of the scene, and back.
    placed: Matrix,
    inverse: Matrix,
    frame: i32,
    contact: Option<Contact>,
    running: Option<Running>,
    /// The mesh changed since the last [`Sculpting::preview`].
    changed: bool,
}

/// The mesh of `object` with its identifier and its place.
fn read(
    snapshot: &Snapshot,
    object: ObjectId,
    frame: i32,
) -> Result<(ObjectId, Arc<PolyMesh>, Matrix)> {
    let missing = || Error::new(codes::NO_OBJECT);
    let id = SceneObject::of(snapshot, object)?.mesh;
    let mesh = scene::mesh_of(snapshot, object, &Limits::DEFAULT)?;
    let placed = world_matrix_at(snapshot, object, f64::from(frame))?;
    Ok((id.ok_or_else(missing)?, mesh.ok_or_else(missing)?, placed))
}

impl Sculpting {
    /// Takes up `brush` for the mesh of `object` as it stands at `frame`.
    ///
    /// # Errors
    /// `mb.ui.no_object` for an object without a mesh, and the errors of the model.
    pub fn new(snapshot: &Snapshot, object: ObjectId, brush: Brush, frame: i32) -> Result<Self> {
        let (mesh, base, placed) = read(snapshot, object, frame)?;
        Ok(Self {
            frame,
            object,
            mesh,
            revision: snapshot.revision(),
            brush,
            stroke: Stroke::new(base.clone(), brush)?,
            base,
            inverse: placed.inverse()?,
            placed,
            contact: None,
            running: None,
            changed: false,
        })
    }

    /// The object under the brush.
    #[must_use]
    pub fn object(&self) -> ObjectId {
        self.object
    }

    /// Whether a stroke runs.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Goes on with the document as it is now, such as after the commit of a stroke or an undo.
    /// A running stroke ends without a result when the document changed.
    ///
    /// # Errors
    /// As [`Sculpting::new`]; the brush has to be laid down then.
    pub fn refresh(&mut self, snapshot: &Snapshot) -> Result<()> {
        if self.revision == snapshot.revision() {
            return Ok(());
        }
        let (mesh, base, placed) = read(snapshot, self.object, self.frame)?;
        self.stroke.restart(base.clone(), self.brush)?;
        self.inverse = placed.inverse()?;
        (self.mesh, self.base, self.placed) = (mesh, base, placed);
        self.revision = snapshot.revision();
        (self.running, self.contact, self.changed) = (None, None, false);
        Ok(())
    }

    /// The place under the pointer in the coordinates of the object, and the direction from there
    /// to the viewer.
    fn under(&mut self, pointer: &Pointer) -> Option<(Contact, Vector3)> {
        let (start, direction, _) = pointer.sight(&pointer.at)?;
        let way = self.inverse.vector(&direction).try_normalize(0.0)?;
        let contact = self.stroke.hit(self.inverse.point(&start), way)?;
        Some((contact, -way))
    }

    /// Moves the circle of the brush under the pointer: whether there is a surface.
    pub fn hover(&mut self, pointer: &Pointer) -> bool {
        self.contact = self.under(pointer).map(|(contact, _)| contact);
        self.contact.is_some()
    }

    /// Begins a stroke: whether there is a surface under the pointer. Without one the press is
    /// for someone else.
    ///
    /// # Errors
    /// The errors of [`Brush::check`].
    pub fn press(&mut self, pointer: &Pointer, held: Held) -> Result<bool> {
        self.cancel()?;
        let Some((contact, view)) = self.under(pointer) else {
            self.contact = None;
            return Ok(false);
        };
        let mut brush = self.brush;
        brush.invert ^= held.invert;
        if held.smooth {
            brush.brush = BrushKind::Smooth;
        }
        self.stroke.restart(self.base.clone(), brush)?;
        self.contact = Some(contact);
        self.running = Some(Running {
            brush,
            samples: Vec::new(),
            last: pointer.at,
            hold: self.placed.point(&contact.at),
            gone: Vector3::zeros(),
            full: false,
        });
        self.touch(Sample {
            view: Some(view.into()),
            ..Sample::new(contact.at)
        });
        Ok(true)
    }

    fn touch(&mut self, sample: Sample) {
        let Some(running) = &mut self.running else {
            return;
        };
        // A stroke that is full stays as it is and can still be taken.
        running.full |= self.stroke.add(&sample).is_err();
        if !running.full {
            running.samples.push(sample);
            self.changed = true;
        }
    }

    /// Leads the running stroke to the pointer. A quick move gets samples along its whole way.
    pub fn drag(&mut self, pointer: &Pointer) {
        let Some(running) = &mut self.running else {
            return;
        };
        if running.full {
            return;
        }
        let (brush, last) = (running.brush, running.last);
        if brush.brush == BrushKind::Grab {
            let normal = pointer.camera.forward();
            let Some(gone) = across(pointer, &running.hold, &normal) else {
                return;
            };
            let way = self.inverse.vector(&(gone - running.gone));
            running.gone = gone;
            if let Some(contact) = &mut self.contact {
                contact.at += way;
            }
            let first = running.samples.first().copied();
            if let Some(first) = first {
                self.touch(Sample {
                    way: way.into(),
                    ..first
                });
            }
            return;
        }
        let way = pointer.at - last;
        let pixels = way.norm() * pointer.pixels_per_unit;
        let step = (self.radius_on_screen(pointer) * brush.spacing.max(LEAST_SPACING))
            .max(LEAST_STEP)
            .max(pixels / MOST_STEPS);
        if pixels.is_nan() || pixels < step {
            return;
        }
        let mut at = step;
        while at <= pixels {
            let place = last + way * (at / pixels);
            if let Some(running) = &mut self.running {
                running.last = place;
            }
            at += step;
            let between = Pointer {
                at: place,
                ..*pointer
            };
            if let Some((contact, view)) = self.under(&between) {
                self.contact = Some(contact);
                self.touch(Sample {
                    view: Some(view.into()),
                    ..Sample::new(contact.at)
                });
            }
        }
    }

    /// The radius of the brush in pixels where it is now.
    fn radius_on_screen(&self, pointer: &Pointer) -> f64 {
        let Some(contact) = &self.contact else {
            return 0.0;
        };
        let across = tangent(&contact.normal) * self.brush.radius.0;
        let pixel = pointer.pixel_at(&self.placed.point(&contact.at));
        pixel.map_or(0.0, |pixel| self.placed.vector(&across).norm() / pixel)
    }

    /// The mesh object and the mesh to show in its place, when it changed since the last call.
    /// Ask once per frame: it copies the vertices.
    pub fn preview(&mut self) -> Option<(ObjectId, Arc<PolyMesh>)> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        Some((self.mesh, Arc::new(self.stroke.mesh().ok()?)))
    }

    /// Ends the stroke: the parameters of [`SCULPT`](meshbuilder_commands::sculpt::SCULPT), or
    /// `None` when none runs. The mesh of the command is the one of the last preview.
    pub fn release(&mut self) -> Option<Map<String, Value>> {
        let running = self.running.take()?;
        let Ok(Value::Object(mut params)) = serde_json::to_value(running.brush) else {
            return None;
        };
        params.insert("id".into(), self.object.to_string().into());
        let samples = serde_json::to_value(running.samples).ok()?;
        params.insert("samples".into(), samples);
        Some(params)
    }

    /// Gives up the running stroke, or the one whose command failed: the mesh is the one of the
    /// document again.
    ///
    /// # Errors
    /// The errors of [`Brush::check`].
    pub fn cancel(&mut self) -> Result<()> {
        self.running = None;
        self.changed = false;
        self.stroke.restart(self.base.clone(), self.brush)
    }

    /// The object of the mesh that [`Sculpting::preview`] replaces.
    #[must_use]
    pub fn mesh(&self) -> ObjectId {
        self.mesh
    }

    /// The circle of the brush on the surface.
    #[must_use]
    pub fn overlays(&self) -> Vec<ProductOverlay> {
        let Some(Contact { at, normal }) = self.contact else {
            return Vec::new();
        };
        let u = tangent(&normal);
        let v = normal.cross(&u);
        let radius = self.brush.radius.0;
        let points = (0..=PARTS).map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(PARTS)).sin_cos();
            self.placed.point(&(at + (u * cos + v * sin) * radius))
        });
        let circle = ProductOverlay::Path {
            points: points.collect(),
            dashed: false,
        };
        vec![circle.colored(OverlayColor::Accent)]
    }

    /// The settings of the brush.
    #[must_use]
    pub fn brush(&self) -> &Brush {
        &self.brush
    }

    /// Sets the brush for the next stroke.
    ///
    /// # Errors
    /// The errors of [`Brush::check`]; the brush stays as it is then.
    pub fn set_brush(&mut self, brush: Brush) -> Result<()> {
        brush.check()?;
        self.brush = brush;
        Ok(())
    }

    /// Makes the radius `factor` times as large.
    pub fn scale_radius(&mut self, factor: f64) {
        let radius = self.brush.radius.0 * factor;
        if radius.is_finite() {
            self.brush.radius = Length(radius.clamp(LEAST_RADIUS, MAX_SIZE));
        }
    }

    /// Makes the brush stronger by `step`, a part of the full strength.
    pub fn change_strength(&mut self, step: f64) {
        let strength = self.brush.strength + step;
        if strength.is_finite() {
            self.brush.strength = strength.clamp(0.0, 1.0);
        }
    }

    /// The settings for the panel.
    #[must_use]
    pub fn form(&self) -> Form {
        let settings = match serde_json::to_value(self.brush) {
            Ok(Value::Object(settings)) => settings,
            _ => Map::new(),
        };
        Form {
            title: TITLE.message_id.to_owned(),
            schema: schema_for::<Brush>(),
            settings,
            running: false,
            problem: None,
        }
    }

    /// Changes one setting, as [`Request::Set`](crate::live::Request::Set) asks.
    ///
    /// # Errors
    /// `cmd.params.invalid` for a value of another form and the errors of [`Brush::check`]; the
    /// brush stays as it is then.
    pub fn set(&mut self, name: String, value: Value) -> Result<()> {
        let mut settings = self.form().settings;
        settings.insert(name, value);
        let brush = serde_json::from_value(Value::Object(settings));
        self.set_brush(brush.map_err(|_| Error::new(PARAMS_INVALID))?)
    }
}

/// A unit vector across the unit vector `normal`.
fn tangent(normal: &Vector3) -> Vector3 {
    let mut beside = Vector3::zeros();
    beside[normal.iamin()] = 1.0;
    let across = normal.cross(&beside);
    across.try_normalize(0.0).unwrap_or_else(Vector3::x)
}
