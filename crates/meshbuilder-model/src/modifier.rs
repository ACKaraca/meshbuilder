//! What changes the mesh of an object before it is drawn, without changing the mesh itself.
//!
//! A new modifier is a type with its settings that implements [`Modify`], a variant of
//! [`ModifierKind`] with its line in [`ModifierKind::settings`] and
//! [`ModifierKind::settings_mut`], and a line in `modifier_kinds` of `meshbuilder-commands`; it
//! needs no new document field.
//!
//! Everything works in the coordinates of the object, so an object that only moves draws the
//! same mesh. Another object a modifier refers to comes with its place relative to it.

pub mod boolean;
pub(crate) mod build;
pub mod copies;
pub mod deform;
pub mod reduce;
pub mod shell;
pub mod subdivision;

use std::sync::Arc;

use arc_base::{Error, Limits, ObjectId, Result};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::mesh::PolyMesh;
use crate::transform::Matrix;

/// The most modifiers of an object.
pub const MAX_MODIFIERS: usize = 64;

/// The most corners of faces a modifier makes: a million quadrilaterals.
pub const MAX_CORNERS: u64 = 4_000_000;

/// The scene object a setting refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectRef(pub ObjectId);

impl JsonSchema for ObjectRef {
    fn inline_schema() -> bool {
        true
    }
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ObjectRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "format": "uuid"})
    }
}

/// What a modifier needs of another object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refers {
    /// Nothing.
    Nowhere,
    /// Its place.
    Place(ObjectId),
    /// Its place and its mesh.
    Shape(ObjectId),
}

/// Another object as a modifier sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Other {
    /// The mesh it draws; empty when only its place was asked for.
    pub mesh: Arc<PolyMesh>,
    /// From its coordinates to those of the object with the modifier.
    pub matrix: Matrix,
    /// The material of its faces without one of their own.
    pub material: Option<ObjectId>,
}

/// The settings of a modifier and what they do.
pub trait Modify {
    /// Checks the settings.
    ///
    /// # Errors
    /// `mb.model.setting_range` with the setting that is out of range.
    fn check(&self) -> Result<()>;

    /// The other object the modifier needs.
    fn refers(&self) -> Refers {
        Refers::Nowhere
    }

    /// The setting that refers to another object.
    fn reference(&mut self) -> Option<&mut ObjectRef> {
        None
    }

    /// What the modifier makes of `mesh`. The settings are checked; `other` is the object of
    /// [`Modify::refers`], and new identifiers derive from `operation`.
    ///
    /// # Errors
    /// The errors of the modifier; the caller goes on with `mesh`.
    fn run(
        &self,
        mesh: &PolyMesh,
        other: Option<&Other>,
        operation: u128,
        limits: &Limits,
    ) -> Result<PolyMesh>;
}

/// One entry of the modifiers of an object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Modifier {
    /// Whether it is used.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// What it does.
    #[serde(flatten)]
    pub kind: ModifierKind,
}

const fn yes() -> bool {
    true
}

/// What a modifier does, with its settings.
// A bevel of the whole mesh goes here as `Bevel(tools::bevel::Bevel)`, with an implementation of
// `Modify` that runs the operation with an empty selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "settings", rename_all = "snake_case")]
pub enum ModifierKind {
    /// Splits every face and rounds the surface.
    CatmullClark(subdivision::CatmullClark),
    /// Adds the mirror image.
    Mirror(copies::Mirror),
    /// Repeats the mesh in a row.
    Array(copies::Array),
    /// Repeats the mesh around an axis.
    RadialArray(copies::RadialArray),
    /// Gives a surface a thickness.
    Solidify(shell::Solidify),
    /// Joins, cuts or intersects with another object.
    Boolean(boolean::Boolean),
    /// Leaves fewer triangles.
    Decimate(reduce::Decimate),
    /// Evens out bumps.
    Smooth(deform::Smooth),
    /// Merges vertices that lie close together.
    Weld(reduce::Weld),
    /// Moves the surface in and out by noise.
    Displace(deform::Displace),
    /// Moves the surface up and down in waves.
    Wave(deform::Wave),
    /// Bends along an arc.
    Bend(deform::Bend),
    /// Turns the ends against each other.
    Twist(deform::Twist),
    /// Makes one end smaller or larger.
    Taper(deform::Taper),
    /// Stretches along an axis.
    Stretch(deform::Stretch),
    /// Leaves bars along the edges.
    Wireframe(shell::Wireframe),
    /// Splits every face into triangles.
    Triangulate(reduce::Triangulate),
    /// Moves the surface towards a sphere.
    Spherify(deform::Spherify),
    /// Sweeps the outline of a surface around an axis.
    Lathe(shell::Lathe),
}

/// Calls `$use` with the settings of a kind.
macro_rules! settings {
    ($kind:expr) => {
        match $kind {
            ModifierKind::CatmullClark(s) => s,
            ModifierKind::Mirror(s) => s,
            ModifierKind::Array(s) => s,
            ModifierKind::RadialArray(s) => s,
            ModifierKind::Solidify(s) => s,
            ModifierKind::Boolean(s) => s,
            ModifierKind::Decimate(s) => s,
            ModifierKind::Smooth(s) => s,
            ModifierKind::Weld(s) => s,
            ModifierKind::Displace(s) => s,
            ModifierKind::Wave(s) => s,
            ModifierKind::Bend(s) => s,
            ModifierKind::Twist(s) => s,
            ModifierKind::Taper(s) => s,
            ModifierKind::Stretch(s) => s,
            ModifierKind::Wireframe(s) => s,
            ModifierKind::Triangulate(s) => s,
            ModifierKind::Spherify(s) => s,
            ModifierKind::Lathe(s) => s,
        }
    };
}

impl ModifierKind {
    /// The settings.
    #[must_use]
    pub fn settings(&self) -> &dyn Modify {
        settings!(self)
    }

    /// The settings, to be changed.
    pub fn settings_mut(&mut self) -> &mut dyn Modify {
        settings!(self)
    }
}

/// The mesh after the enabled `modifiers`, in order, and the modifiers that failed with their
/// index: such a one is left out. `others` holds what each modifier refers to.
#[must_use]
pub fn apply_all(
    modifiers: &[Modifier],
    others: Vec<Result<Option<Other>>>,
    mesh: &Arc<PolyMesh>,
    limits: &Limits,
) -> (Arc<PolyMesh>, Vec<(usize, Error)>) {
    let mut mesh = Arc::clone(mesh);
    let mut problems = Vec::new();
    for ((index, modifier), other) in modifiers.iter().enumerate().zip(others) {
        if !modifier.enabled {
            continue;
        }
        // The low bits are for modifiers that run several times.
        let operation = (index as u128 + 1) << 32;
        let settings = modifier.kind.settings();
        let result = settings.check().and(other).and_then(|other| {
            let made = settings.run(&mesh, other.as_ref(), operation, limits)?;
            if made.faces().is_empty() {
                return Err(Error::new(codes::MESH_EMPTY));
            }
            Ok(made)
        });
        match result {
            Ok(made) => mesh = Arc::new(made),
            Err(error) => problems.push((index, error)),
        }
    }
    (mesh, problems)
}

/// Refuses a setting outside `min..=max`.
pub(crate) fn within(name: &'static str, value: f64, min: f64, max: f64) -> Result<()> {
    (min..=max)
        .contains(&value)
        .then_some(())
        .ok_or_else(|| Error::new(codes::SETTING_RANGE).with_arg("field", name))
}

/// Refuses a mesh with more corners than [`MAX_CORNERS`], before it is made.
pub(crate) fn check_corners(corners: u64) -> Result<()> {
    if corners > MAX_CORNERS {
        return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "corners"));
    }
    Ok(())
}

/// The corners of all faces of `mesh`.
pub(crate) fn corner_count(mesh: &PolyMesh) -> u64 {
    mesh.faces().iter().map(|(_, c)| c.len() as u64).sum()
}

#[cfg(test)]
pub(crate) mod testing {
    //! Running a modifier in the tests.
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::{Modify, Other};
    use crate::mesh::PolyMesh;
    use crate::tools::testing::LIMITS;

    /// The result of `settings`, which must succeed and give the same again.
    pub(crate) fn run(settings: &impl Modify, mesh: &PolyMesh) -> PolyMesh {
        run_with(settings, mesh, None)
    }

    pub(crate) fn run_with(
        settings: &impl Modify,
        mesh: &PolyMesh,
        other: Option<&Other>,
    ) -> PolyMesh {
        settings.check().unwrap();
        let out = settings.run(mesh, other, 1 << 32, &LIMITS).unwrap();
        assert_eq!(settings.run(mesh, other, 1 << 32, &LIMITS).unwrap(), out);
        out
    }

    /// The code `settings` refuses the mesh with.
    pub(crate) fn refused(settings: &impl Modify, mesh: &PolyMesh) -> &'static str {
        let result = settings.check();
        let result = result.and_then(|()| settings.run(mesh, None, 1 << 32, &LIMITS));
        result.unwrap_err().code()
    }
}
