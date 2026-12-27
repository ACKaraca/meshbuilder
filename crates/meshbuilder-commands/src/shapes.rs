//! The shapes that `meshbuilder.primitive.create` makes: their names, their settings and the way
//! from settings to the data of a mesh and back.

use arc_base::{Error, Limits, Result};
use arc_doc::Snapshot;
use meshbuilder_model::error::codes::SHAPE_FIELDS;
use meshbuilder_model::generator::{
    Capsule, Cone, Gear, Generator, Grid, Icosphere, Lathe, Polyhedron, Prism, Pyramid, RoundedBox,
    Spiral, Spring, Stairs, Star, Sweep, Torus, Tube, Wedge,
};
use meshbuilder_model::operation::Length;
use meshbuilder_model::primitive::Primitive;
use meshbuilder_model::scene::{MeshData, SceneObject};
use schemars::{JsonSchema, schema_for};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Message;
use crate::error::codes;

/// The settings of a box.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct BoxShape {
    /// The size along X.
    width: Length,
    /// The size along Y.
    depth: Length,
    /// The size along Z.
    height: Length,
}

/// The settings of a plane.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct PlaneShape {
    /// The size along X.
    width: Length,
    /// The size along Y.
    depth: Length,
}

/// The settings of a cylinder.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct CylinderShape {
    /// The radius.
    radius: Length,
    /// The size along Z.
    height: Length,
    /// The faces around the axis.
    #[schemars(range(min = 3, max = 1024))]
    segments: u32,
}

/// The settings of a sphere.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct SphereShape {
    /// The radius.
    radius: Length,
    /// The faces around the axis.
    #[schemars(range(min = 3, max = 1024))]
    segments: u32,
    /// The bands from pole to pole.
    #[schemars(range(min = 2, max = 512))]
    rings: u32,
}

impl Default for BoxShape {
    fn default() -> Self {
        Self {
            width: Length(1.0),
            depth: Length(1.0),
            height: Length(1.0),
        }
    }
}

impl Default for PlaneShape {
    fn default() -> Self {
        Self {
            width: Length(1.0),
            depth: Length(1.0),
        }
    }
}

impl Default for CylinderShape {
    fn default() -> Self {
        Self {
            radius: Length(0.5),
            height: Length(1.0),
            segments: 32,
        }
    }
}

impl Default for SphereShape {
    fn default() -> Self {
        Self {
            radius: Length(0.5),
            segments: 32,
            rings: 16,
        }
    }
}

/// A shape that can be made, for menus and settings panels.
#[derive(Debug, Clone)]
pub struct ShapeInfo {
    /// The value of `shape` of the create command.
    pub name: &'static str,
    /// The message identifier of its name in menus.
    pub label: &'static str,
    /// The name of a new object.
    pub object_name: &'static str,
    /// The JSON schema of its settings.
    pub settings: Value,
    /// The default settings.
    pub defaults: Value,
}

fn info<T: JsonSchema + Serialize + Default>(
    name: &'static str,
    object_name: &'static str,
    label: Message,
) -> ShapeInfo {
    ShapeInfo {
        name,
        label: label.message_id,
        object_name,
        settings: schema_for!(T).into(),
        // Plain data: writing it as JSON does not fail.
        defaults: serde_json::to_value(T::default()).unwrap_or_default(),
    }
}

macro_rules! shape {
    ($type:ty, $name:literal, $object:literal, message_id: $label:literal) => {
        info::<$type>($name, $object, Message { message_id: $label })
    };
}

/// Every shape, in the order of a menu.
#[must_use]
#[rustfmt::skip]
pub fn shapes() -> Vec<ShapeInfo> {
    vec![
        shape!(BoxShape, "box", "Box", message_id: "mb-shape-box"),
        shape!(RoundedBox, "rounded_box", "Rounded box", message_id: "mb-shape-rounded-box"),
        shape!(PlaneShape, "plane", "Plane", message_id: "mb-shape-plane"),
        shape!(Grid, "grid", "Grid", message_id: "mb-shape-grid"),
        shape!(CylinderShape, "cylinder", "Cylinder", message_id: "mb-shape-cylinder"),
        shape!(Tube, "tube", "Tube", message_id: "mb-shape-tube"),
        shape!(Cone, "cone", "Cone", message_id: "mb-shape-cone"),
        shape!(Capsule, "capsule", "Capsule", message_id: "mb-shape-capsule"),
        shape!(SphereShape, "sphere", "Sphere", message_id: "mb-shape-sphere"),
        shape!(Icosphere, "icosphere", "Ico sphere", message_id: "mb-shape-icosphere"),
        shape!(Torus, "torus", "Torus", message_id: "mb-shape-torus"),
        shape!(Pyramid, "pyramid", "Pyramid", message_id: "mb-shape-pyramid"),
        shape!(Wedge, "wedge", "Wedge", message_id: "mb-shape-wedge"),
        shape!(Prism, "prism", "Prism", message_id: "mb-shape-prism"),
        shape!(Polyhedron, "polyhedron", "Polyhedron", message_id: "mb-shape-polyhedron"),
        shape!(Star, "star", "Star", message_id: "mb-shape-star"),
        shape!(Gear, "gear", "Gear", message_id: "mb-shape-gear"),
        shape!(Stairs, "stairs", "Stairs", message_id: "mb-shape-stairs"),
        shape!(Spring, "spring", "Spring", message_id: "mb-shape-spring"),
        shape!(Spiral, "spiral", "Spiral", message_id: "mb-shape-spiral"),
        shape!(Lathe, "lathe", "Lathe", message_id: "mb-shape-lathe"),
        shape!(Sweep, "sweep", "Sweep", message_id: "mb-shape-sweep"),
    ]
}

/// The schema of the `shape` parameter: the names of [`shapes`].
pub(crate) fn name_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let names: Vec<&str> = shapes().iter().map(|s| s.name).collect();
    schemars::json_schema!({"type": "string", "enum": names})
}

/// The schema of a `settings` parameter: the settings of every shape side by side.
pub(crate) fn settings_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let mut properties = Map::new();
    for shape in shapes() {
        let own = shape.settings.get("properties").and_then(Value::as_object);
        for (name, schema) in own.into_iter().flatten() {
            // What one shape asks of a number another may not.
            let mut schema = schema.clone();
            if let Some(schema) = schema.as_object_mut() {
                for key in ["default", "minimum", "maximum", "description"] {
                    schema.remove(key);
                }
            }
            properties.entry(name.clone()).or_insert(schema);
        }
    }
    let properties = Value::Object(properties);
    schemars::json_schema!({"type": ["object", "null"], "properties": properties})
}

fn parse<T: DeserializeOwned>(settings: Map<String, Value>) -> Result<T> {
    serde_json::from_value(settings.into()).map_err(|e| {
        Error::new(codes::FIELD_VALUE)
            .with_arg("field", "settings")
            .with_source(e)
    })
}

/// Puts `changes` into `settings`, which holds every setting of the shape.
///
/// # Errors
/// `mb.model.shape_fields` for a setting the shape does not have.
pub(crate) fn merge(
    settings: &mut Map<String, Value>,
    changes: impl IntoIterator<Item = (String, Value)>,
) -> Result<()> {
    for (name, value) in changes {
        let slot = settings
            .get_mut(&name)
            .ok_or_else(|| Error::new(SHAPE_FIELDS))?;
        *slot = value;
    }
    Ok(())
}

/// The data of a mesh of the shape `name` with every setting in `settings`. The sizes of the
/// four primitives are checked when the document takes them.
///
/// # Errors
/// `mb.cmd.field_value` for an unknown shape or a value of the wrong kind, and the errors of
/// [`Generator::check`].
pub(crate) fn data(name: &str, mut settings: Map<String, Value>) -> Result<MeshData> {
    let primitive = match name {
        "box" => {
            let s: BoxShape = parse(settings)?;
            Primitive::Box {
                width: s.width.0,
                depth: s.depth.0,
                height: s.height.0,
            }
        }
        "plane" => {
            let s: PlaneShape = parse(settings)?;
            Primitive::Plane {
                width: s.width.0,
                depth: s.depth.0,
            }
        }
        "cylinder" => {
            let s: CylinderShape = parse(settings)?;
            Primitive::Cylinder {
                radius: s.radius.0,
                height: s.height.0,
                segments: s.segments,
            }
        }
        "sphere" => {
            let s: SphereShape = parse(settings)?;
            Primitive::Sphere {
                radius: s.radius.0,
                segments: s.segments,
                rings: s.rings,
            }
        }
        _ => {
            settings.insert("shape".into(), name.into());
            let generator: Generator = parse(settings)?;
            generator.check()?;
            return Ok(MeshData::Generated(generator));
        }
    };
    Ok(MeshData::Primitive(primitive))
}

/// The shape of `object` and its settings, while its mesh is one that was not edited.
#[must_use]
pub fn shape_of(
    snapshot: &Snapshot,
    object: &SceneObject,
) -> Option<(ShapeInfo, Map<String, Value>)> {
    let data = MeshData::of(snapshot, object.mesh?, &Limits::DEFAULT).ok()?;
    let (name, settings) = settings_of(&data).ok()?;
    let shape = shapes().into_iter().find(|s| s.name == name)?;
    Some((shape, settings))
}

/// The name and the settings of a shape that was not edited.
///
/// # Errors
/// `mb.cmd.shape_edited` for an edited mesh.
pub(crate) fn settings_of(data: &MeshData) -> Result<(String, Map<String, Value>)> {
    let edited = || Error::new(codes::SHAPE_EDITED);
    let (name, value) = match data {
        MeshData::Primitive(primitive) => match *primitive {
            Primitive::Box {
                width,
                depth,
                height,
            } => (
                "box",
                json!({"width": width, "depth": depth, "height": height}),
            ),
            Primitive::Plane { width, depth } => ("plane", json!({"width": width, "depth": depth})),
            Primitive::Cylinder {
                radius,
                height,
                segments,
            } => (
                "cylinder",
                json!({"radius": radius, "height": height, "segments": segments}),
            ),
            Primitive::Sphere {
                radius,
                segments,
                rings,
            } => (
                "sphere",
                json!({"radius": radius, "segments": segments, "rings": rings}),
            ),
        },
        MeshData::Generated(generator) => ("", serde_json::to_value(generator).unwrap_or_default()),
        MeshData::Edited(_) => return Err(edited()),
    };
    let Value::Object(mut settings) = value else {
        return Err(edited());
    };
    let name = match settings.remove("shape") {
        Some(Value::String(tag)) => tag,
        _ => name.to_owned(),
    };
    Ok((name, settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_builds_from_its_defaults_and_back() {
        for shape in shapes() {
            let Value::Object(defaults) = shape.defaults else {
                panic!("{}: no defaults", shape.name);
            };
            let data = data(shape.name, defaults.clone()).unwrap();
            assert_eq!(settings_of(&data).unwrap(), (shape.name.into(), defaults));
        }
    }

    /// Every setting and every choice of a shape has a name for the settings panel.
    #[test]
    fn every_setting_has_a_label() {
        let mut missing = Vec::new();
        for shape in shapes() {
            let properties = shape.settings.get("properties").and_then(Value::as_object);
            for (name, schema) in properties.into_iter().flatten() {
                missing.extend(
                    crate::tools::setting_label(name)
                        .is_none()
                        .then(|| name.clone()),
                );
                let choices = schema.to_string();
                for choice in ["tetrahedron", "octahedron", "dodecahedron", "icosahedron"] {
                    if choices.contains(choice) && crate::tools::setting_label(choice).is_none() {
                        missing.push(choice.to_owned());
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "without a label: {missing:?}");
    }
}
