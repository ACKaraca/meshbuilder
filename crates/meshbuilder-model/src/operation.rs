//! What every mesh operation is: named settings and a function from a mesh and the components
//! picked on it to a new mesh and what is picked afterwards.
//!
//! The commands, the tools of the window with their live preview and the panel of the last
//! operation are all made from this description, so a new operation is one type that implements
//! [`Operation`] and one line in the tool list of `meshbuilder-commands`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use arc_base::math::Vector3;
use arc_base::{Dimension, Error, Limits, Result};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};

use crate::attributes::edge_key;
use crate::error::codes;
use crate::identity::ComponentId;
use crate::mesh::{PolyMesh, sides};

/// Components of one mesh.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    /// The vertices.
    pub vertices: BTreeSet<ComponentId>,
    /// The edges, each by its two vertices, the smaller identifier first.
    pub edges: BTreeSet<[ComponentId; 2]>,
    /// The faces.
    pub faces: BTreeSet<ComponentId>,
}

impl Selection {
    /// These faces.
    #[must_use]
    pub fn of_faces(faces: impl IntoIterator<Item = ComponentId>) -> Self {
        Self {
            faces: faces.into_iter().collect(),
            ..Self::default()
        }
    }

    /// These edges, whatever the order of their ends.
    #[must_use]
    pub fn of_edges(edges: impl IntoIterator<Item = [ComponentId; 2]>) -> Self {
        Self {
            edges: edges.into_iter().map(edge_key).collect(),
            ..Self::default()
        }
    }

    /// These vertices.
    #[must_use]
    pub fn of_vertices(vertices: impl IntoIterator<Item = ComponentId>) -> Self {
        Self {
            vertices: vertices.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Whether nothing is picked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.edges.is_empty() && self.faces.is_empty()
    }

    /// Checks that `mesh` has every component.
    ///
    /// # Errors
    /// `mb.model.vertex_not_found`, `mb.model.edge_not_found` or `mb.model.face_not_found`.
    pub fn check(&self, mesh: &PolyMesh) -> Result<()> {
        let kept = self.clone().kept(mesh);
        if let Some(id) = self.vertices.difference(&kept.vertices).next() {
            return Err(Error::new(codes::VERTEX_NOT_FOUND).with_arg("vertex", id.to_string()));
        }
        if let Some([a, b]) = self.edges.difference(&kept.edges).next() {
            return Err(Error::new(codes::EDGE_NOT_FOUND).with_arg("edge", format!("{a} {b}")));
        }
        if let Some(id) = self.faces.difference(&kept.faces).next() {
            return Err(Error::new(codes::FACE_NOT_FOUND).with_arg("face", id.to_string()));
        }
        Ok(())
    }

    /// The components that `mesh` has.
    #[must_use]
    pub fn kept(mut self, mesh: &PolyMesh) -> Self {
        if !self.vertices.is_empty() {
            let ids: BTreeSet<_> = mesh.vertices().iter().map(|(id, _)| *id).collect();
            self.vertices.retain(|id| ids.contains(id));
        }
        if !self.faces.is_empty() {
            let ids: BTreeSet<_> = mesh.faces().iter().map(|(id, _)| *id).collect();
            self.faces.retain(|id| ids.contains(id));
        }
        if !self.edges.is_empty() {
            let id = |v: u32| mesh.vertices().get(v as usize).map(|(id, _)| *id);
            let ids: BTreeSet<_> = mesh
                .faces()
                .iter()
                .flat_map(|(_, corners)| sides(corners))
                .filter_map(|[a, b]| Some(edge_key([id(a)?, id(b)?])))
                .collect();
            self.edges.retain(|key| ids.contains(key));
        }
        self
    }

    /// The indices of the picked faces.
    #[must_use]
    pub fn face_indices(&self, mesh: &PolyMesh) -> BTreeSet<usize> {
        let faces = mesh.faces().iter().enumerate();
        faces
            .filter(|(_, (id, _))| self.faces.contains(id))
            .map(|(index, _)| index)
            .collect()
    }

    /// The picked edges and the sides of the picked faces, as vertex indices, the lower one
    /// first.
    #[must_use]
    pub fn edge_indices(&self, mesh: &PolyMesh) -> BTreeSet<[u32; 2]> {
        let index: HashMap<ComponentId, u32> =
            mesh.vertices().iter().map(|(id, _)| *id).zip(0..).collect();
        let mut out: BTreeSet<[u32; 2]> = self
            .edges
            .iter()
            .filter_map(|[a, b]| Some(crate::edit::key([*index.get(a)?, *index.get(b)?])))
            .collect();
        for (id, corners) in mesh.faces() {
            if self.faces.contains(id) {
                out.extend(sides(corners).map(crate::edit::key));
            }
        }
        out
    }

    /// The picked vertices and those of the picked edges and faces, as indices.
    #[must_use]
    pub fn vertex_indices(&self, mesh: &PolyMesh) -> BTreeSet<u32> {
        let mut ids = self.vertices.clone();
        ids.extend(self.edges.iter().flatten());
        let mut out: BTreeSet<u32> = (0..)
            .zip(mesh.vertices())
            .filter(|(_, (id, _))| ids.contains(id))
            .map(|(index, _)| index)
            .collect();
        for (id, corners) in mesh.faces() {
            if self.faces.contains(id) {
                out.extend(corners);
            }
        }
        out
    }
}

/// What an operation needs to be picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// Faces.
    Faces,
    /// Edges; the sides of picked faces count as well.
    Edges,
    /// Vertices; those of picked edges and faces count as well.
    Vertices,
    /// Any component.
    Any,
}

/// The setting that a drag of the pointer changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    /// A length: the way of the pointer along the average normal of what is picked.
    Along(&'static str),
    /// A length that is never negative: how far the pointer went to the right.
    Width(&'static str),
    /// A part of 1: how far the pointer went to the right, the whole view being 2.
    Part(&'static str),
    /// An angle: how far the pointer went to the right, the whole view being a full turn.
    Turn(&'static str),
    /// A way in the plane of the view.
    Way(&'static str),
}

/// The result of an operation.
#[derive(Debug, Clone, PartialEq)]
pub struct Changed {
    /// The new mesh.
    pub mesh: PolyMesh,
    /// What is picked afterwards, such as the face that was extruded.
    pub picked: Selection,
}

impl Changed {
    /// `mesh` with `picked`, less what `mesh` does not have.
    #[must_use]
    pub fn new(mesh: PolyMesh, picked: Selection) -> Self {
        let picked = picked.kept(&mesh);
        Self { mesh, picked }
    }
}

/// An operation on a mesh: the type holds the settings, with their defaults.
pub trait Operation: Serialize + DeserializeOwned + JsonSchema + Default + 'static {
    /// The last part of the command identifier, `meshbuilder.mesh.<name>`.
    const NAME: &'static str;
    /// What has to be picked.
    const TAKES: Takes;
    /// Whether the operation works on the whole mesh when nothing is picked.
    const WHOLE: bool = false;
    /// The setting a drag changes; `None` for an operation that is complete at once.
    const DRAG: Option<Drag> = None;

    /// Runs the operation. `picked` holds only components of `mesh`, and at least one of the kind
    /// in [`Operation::TAKES`] unless [`Operation::WHOLE`] is set. `operation` is what new
    /// identifiers derive from.
    ///
    /// # Errors
    /// The errors of the operation; `mesh` is untouched.
    fn apply(
        &self,
        mesh: &PolyMesh,
        picked: &Selection,
        operation: u128,
        limits: &Limits,
    ) -> Result<Changed>;
}

/// Reads a quantity: a number in SI units, or a text such as `10 cm`, `30 deg` or `1/2 m`. In a
/// text without a point a comma separates the decimals.
///
/// # Errors
/// The `solve.*` codes of the parser.
pub fn parse_quantity(text: &str, dimension: Dimension) -> Result<f64> {
    let text = text.trim();
    let separator = if text.contains('.') { '.' } else { ',' };
    if let Ok(number) = text.replace(separator, ".").parse::<f64>() {
        return Ok(number);
    }
    arc_solve::parse_quantity(text, &arc_solve::Context::new(), separator, dimension)
        .map(|q| q.value())
}

fn read_quantity<'de, D: Deserializer<'de>>(
    deserializer: D,
    dimension: Dimension,
) -> std::result::Result<f64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Form {
        Number(f64),
        Text(String),
    }
    let value = match Form::deserialize(deserializer)? {
        Form::Number(number) => number,
        Form::Text(text) => {
            parse_quantity(&text, dimension).map_err(|e| D::Error::custom(e.code()))?
        }
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(D::Error::custom("not a finite number"))
    }
}

macro_rules! quantity {
    ($(#[$doc:meta])* $name:ident, $dimension:expr, $kind:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub f64);

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                read_quantity(d, $dimension).map(Self)
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }
            fn schema_name() -> Cow<'static, str> {
                stringify!($name).into()
            }
            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({"type": ["number", "string"], "x-arc-quantity": $kind})
            }
        }
    };
}

quantity!(
    /// A length in meters; read from a number or from a text with a unit.
    Length,
    Dimension::LENGTH,
    "length"
);
quantity!(
    /// An angle in radians; read from a number or from a text with a unit.
    Angle,
    Dimension::ANGLE,
    "angle"
);

/// An axis of the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Axis {
    /// The X axis.
    X,
    /// The Y axis.
    Y,
    /// The Z axis.
    #[default]
    Z,
}

impl Axis {
    /// The unit vector along the axis.
    #[must_use]
    pub fn unit(self) -> Vector3 {
        match self {
            Self::X => Vector3::x(),
            Self::Y => Vector3::y(),
            Self::Z => Vector3::z(),
        }
    }

    /// The place of the axis in a list of coordinates.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// How an effect gets weaker from its middle to its rim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Falloff {
    /// Round in the middle and at the rim.
    #[default]
    Smooth,
    /// A half ball.
    Sphere,
    /// A cone.
    Linear,
    /// A thin tip.
    Sharp,
    /// The same everywhere, with a step at the rim.
    Constant,
}

impl Falloff {
    /// The strength at `part` of the way from the middle to the rim: 1 in the middle, 0 from the
    /// rim on.
    #[must_use]
    pub fn at(self, part: f64) -> f64 {
        let left = 1.0 - part.max(0.0);
        if left <= 0.0 || left.is_nan() {
            return 0.0;
        }
        match self {
            Self::Smooth => left * left * (3.0 - 2.0 * left),
            Self::Sphere => (left * (2.0 - left)).sqrt(),
            Self::Linear => left,
            Self::Sharp => left * left,
            Self::Constant => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn quantities_read_units_and_both_decimal_separators() {
        for (text, meters) in [
            ("0,5", 0.5),
            ("0.5", 0.5),
            ("50 cm", 0.5),
            ("1,5 m", 1.5),
            ("-2", -2.0),
        ] {
            let read = parse_quantity(text, Dimension::LENGTH).unwrap();
            assert!((read - meters).abs() < 1e-12, "{text}: {read}");
        }
        assert!(parse_quantity("30 deg", Dimension::LENGTH).is_err());
        assert!(parse_quantity("abc", Dimension::LENGTH).is_err());
        let angle: Angle = "180 deg".parse_json();
        assert!((angle.0 - std::f64::consts::PI).abs() < 1e-12);
    }

    trait ParseJson {
        fn parse_json<T: DeserializeOwned>(&self) -> T;
    }
    impl ParseJson for str {
        fn parse_json<T: DeserializeOwned>(&self) -> T {
            T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(self))
                .unwrap()
        }
    }
}
