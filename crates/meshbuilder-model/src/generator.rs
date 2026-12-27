//! Parametric shapes beyond the first four primitives, stored as the JSON text of their settings.
//!
//! A new shape is a variant of [`Generator`] with its settings; it needs no new document field.

use arc_base::math::Point3;
use arc_base::{Error, Limits, Result, Tolerance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::mesh::PolyMesh;
use crate::operation::Length;
use crate::primitive::{MAX_SEGMENTS, MIN_SEGMENTS, assemble, circle};
use crate::scene::MAX_SIZE;

/// A shape and its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Generator {
    /// A cone about the Z axis; its top may be cut off.
    Cone(Cone),
}

impl Default for Generator {
    fn default() -> Self {
        Self::Cone(Cone::default())
    }
}

/// The settings of a cone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Cone {
    /// The radius at the bottom.
    pub radius: Length,
    /// The radius at the top; zero ends in a point.
    pub top_radius: Length,
    /// The size along Z.
    pub height: Length,
    /// The faces around the axis.
    #[schemars(range(min = 3, max = 1024))]
    pub segments: u32,
}

impl Default for Cone {
    fn default() -> Self {
        Self {
            radius: Length(0.5),
            top_radius: Length(0.0),
            height: Length(1.0),
            segments: 32,
        }
    }
}

/// Refuses a size outside the range of the document.
fn size(name: &'static str, value: Length, zero: bool) -> Result<()> {
    let least = Tolerance::DEFAULT.linear;
    let fits = (least..=MAX_SIZE).contains(&value.0) || zero && value.0 == 0.0;
    fits.then_some(())
        .ok_or_else(|| Error::new(codes::SETTING_RANGE).with_arg("field", name))
}

/// Refuses a count outside `min..=max`.
fn count(name: &'static str, value: u32, min: u32, max: u32) -> Result<()> {
    (min..=max)
        .contains(&value)
        .then_some(())
        .ok_or_else(|| Error::new(codes::SETTING_RANGE).with_arg("field", name))
}

impl Generator {
    /// Checks the settings.
    ///
    /// # Errors
    /// `mb.model.setting_range` with the setting that is out of range.
    pub fn check(&self) -> Result<()> {
        match self {
            Self::Cone(cone) => {
                size("radius", cone.radius, false)?;
                size("top_radius", cone.top_radius, true)?;
                size("height", cone.height, false)?;
                count("segments", cone.segments, MIN_SEGMENTS, MAX_SEGMENTS)
            }
        }
    }

    /// The mesh of the shape. Identifiers derive from `operation` and the place of the
    /// component in the shape, so another size keeps every identifier.
    ///
    /// # Errors
    /// The errors of [`Generator::check`]; `mb.model.limit_exceeded` beyond `limits`.
    pub fn mesh(&self, operation: u128, limits: &Limits) -> Result<PolyMesh> {
        self.check()?;
        let (points, faces) = match self {
            Self::Cone(cone) => cone.build(),
        };
        assemble(operation, points, faces, limits)
    }
}

type Built = (Vec<Point3>, Vec<Vec<u32>>);

impl Cone {
    fn build(&self) -> Built {
        let (n, z) = (self.segments, self.height.0 / 2.0);
        let mut points: Vec<Point3> = circle(self.radius.0, -z, n).collect();
        let mut faces: Vec<Vec<u32>> = vec![(0..n).rev().collect()];
        let sides = |i: u32| (i, (i + 1) % n);
        if self.top_radius.0 == 0.0 {
            points.push(Point3::new(0.0, 0.0, z));
            faces.extend((0..n).map(sides).map(|(i, next)| vec![i, next, n]));
        } else {
            points.extend(circle(self.top_radius.0, z, n));
            faces.push((n..2 * n).collect());
            faces.extend(
                (0..n)
                    .map(sides)
                    .map(|(i, next)| vec![i, next, n + next, n + i]),
            );
        }
        (points, faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::volume;

    #[test]
    fn a_cone_is_closed_and_has_its_volume() {
        for top in [0.0, 0.25] {
            let cone = Cone {
                top_radius: Length(top),
                segments: 256,
                ..Cone::default()
            };
            let mesh = Generator::Cone(cone).mesh(1, &Limits::STRICT).unwrap();
            assert_eq!((mesh.edges().border, mesh.edges().non_manifold), (0, 0));
            let exact = std::f64::consts::PI / 3.0 * (0.25 + 0.5 * top + top * top);
            assert!((volume(&mesh) - exact).abs() < 1.0e-3, "{top}");
        }
    }

    #[test]
    fn settings_out_of_range_are_refused() {
        let cone = Cone {
            segments: 2,
            ..Cone::default()
        };
        let error = Generator::Cone(cone).check().unwrap_err();
        assert_eq!(error.code(), "mb.model.setting_range");
    }
}
