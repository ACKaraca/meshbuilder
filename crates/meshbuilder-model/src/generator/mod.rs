//! Parametric shapes beyond the first four primitives, stored as the JSON text of their settings.
//!
//! A new shape is a variant of [`Generator`] with its settings; it needs no new document field.

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::mesh::PolyMesh;
use crate::primitive::assemble;
use crate::scene::MAX_SIZE;

mod build;
mod curves;
mod solids;

pub use curves::{Lathe, Spiral, Spring, Sweep};
pub use solids::{
    Capsule, Cone, Gear, Grid, Icosphere, Polyhedron, PolyhedronKind, Prism, Pyramid, RoundedBox,
    Stairs, Star, Torus, Tube, Wedge,
};

/// The most vertices of a generated shape; a request beyond it is refused before it allocates.
pub const MAX_VERTICES: u64 = 1 << 21;

/// A shape and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Generator {
    /// A cone about the Z axis; its top may be cut off.
    Cone(Cone),
    /// A ring about the Z axis.
    Torus(Torus),
    /// A hollow cylinder.
    Tube(Tube),
    /// A cylinder with rounded ends.
    Capsule(Capsule),
    /// A pyramid on a rectangle.
    Pyramid(Pyramid),
    /// A ramp: a box cut along a diagonal.
    Wedge(Wedge),
    /// A sphere of even triangles.
    Icosphere(Icosphere),
    /// A regular solid.
    Polyhedron(Polyhedron),
    /// A flat rectangle of columns and rows.
    Grid(Grid),
    /// A box with faces along each side and, if wanted, rounded edges.
    RoundedBox(RoundedBox),
    /// A wire wound into a helix.
    Spring(Spring),
    /// A wire wound outward in a plane.
    Spiral(Spiral),
    /// A flight of stairs.
    Stairs(Stairs),
    /// A toothed wheel.
    Gear(Gear),
    /// A star with a thickness.
    Star(Star),
    /// A prism with a regular base.
    Prism(Prism),
    /// A profile turned about the Z axis.
    Lathe(Lathe),
    /// A profile drawn along a path.
    Sweep(Sweep),
}

impl Default for Generator {
    fn default() -> Self {
        Self::Cone(Cone::default())
    }
}

/// The points and faces of a shape.
pub(crate) type Built = (Vec<Point3>, Vec<Vec<u32>>);

/// The settings of a shape: checked, then built.
pub(crate) trait Shape {
    /// Refuses settings that make no sound mesh. Allocates nothing that grows with a count.
    fn check(&self) -> Result<()>;
    /// The mesh of checked settings.
    fn build(&self) -> Built;
}

/// The error for the setting `name`.
pub(crate) fn out_of_range(name: &'static str) -> Error {
    Error::new(codes::SETTING_RANGE).with_arg("field", name)
}

/// Refuses unless `fits`, naming the setting.
pub(crate) fn require(fits: bool, name: &'static str) -> Result<()> {
    fits.then_some(()).ok_or_else(|| out_of_range(name))
}

/// Refuses a size outside the range of the document.
pub(crate) fn size(name: &'static str, value: f64, zero: bool) -> Result<()> {
    let least = Tolerance::DEFAULT.linear;
    let fits = (least..=MAX_SIZE).contains(&value) || zero && value == 0.0;
    require(fits, name)
}

/// Refuses a count outside `min..=max`.
pub(crate) fn count(name: &'static str, value: u32, min: u32, max: u32) -> Result<()> {
    require((min..=max).contains(&value), name)
}

/// Refuses a shape of more than [`MAX_VERTICES`] vertices.
pub(crate) fn budget(vertices: u64) -> Result<()> {
    if vertices > MAX_VERTICES {
        return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "vertices"));
    }
    Ok(())
}

impl Generator {
    fn shape(&self) -> &dyn Shape {
        match self {
            Self::Cone(s) => s,
            Self::Torus(s) => s,
            Self::Tube(s) => s,
            Self::Capsule(s) => s,
            Self::Pyramid(s) => s,
            Self::Wedge(s) => s,
            Self::Icosphere(s) => s,
            Self::Polyhedron(s) => s,
            Self::Grid(s) => s,
            Self::RoundedBox(s) => s,
            Self::Spring(s) => s,
            Self::Spiral(s) => s,
            Self::Stairs(s) => s,
            Self::Gear(s) => s,
            Self::Star(s) => s,
            Self::Prism(s) => s,
            Self::Lathe(s) => s,
            Self::Sweep(s) => s,
        }
    }

    /// Checks the settings.
    ///
    /// # Errors
    /// `mb.model.setting_range` with the setting that is out of range,
    /// `mb.model.limit_exceeded` beyond [`MAX_VERTICES`].
    pub fn check(&self) -> Result<()> {
        self.shape().check()
    }

    /// The mesh of the shape. Identifiers derive from `operation` and the place of the
    /// component in the shape, so another size keeps every identifier.
    ///
    /// # Errors
    /// The errors of [`Generator::check`]; `mb.model.limit_exceeded` beyond `limits`.
    pub fn mesh(&self, operation: u128, limits: &Limits) -> Result<PolyMesh> {
        self.check()?;
        let (points, faces) = self.shape().build();
        assemble(operation, points, faces, limits)
    }
}

#[cfg(test)]
mod tests;
