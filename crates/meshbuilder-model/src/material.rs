//! Materials and the settings of the scene, stored as JSON texts: a new setting with a default
//! needs no new document field.

use std::collections::BTreeMap;

use arc_base::{Error, ObjectId, Result};
use arc_doc::{Snapshot, Value};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::codes;
use crate::scene::{self, MATERIAL, SETTINGS};

/// How a surface looks. Colors are sRGB with parts from 0 to 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Surface {
    /// The color.
    pub color: [f64; 3],
    /// 0 for a mirror, 1 for a matt surface.
    #[schemars(range(min = 0, max = 1))]
    pub roughness: f64,
    /// 0 for plastic, wood or paint, 1 for metal.
    #[schemars(range(min = 0, max = 1))]
    pub metallic: f64,
    /// 0 for an invisible surface, 1 for a solid one.
    #[schemars(range(min = 0, max = 1))]
    pub opacity: f64,
    /// The strength of the light the surface gives off in its color.
    #[schemars(range(min = 0, max = 1000))]
    pub emission: f64,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            color: [0.69, 0.71, 0.74],
            roughness: 0.5,
            metallic: 0.0,
            opacity: 1.0,
            emission: 0.0,
        }
    }
}

/// A material.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    /// The name.
    pub name: String,
    /// The look.
    pub surface: Surface,
}

impl Material {
    /// Reads the field values of a material.
    ///
    /// # Errors
    /// `mb.model.wrong_type` for other values, `mb.model.settings_invalid` for a text that is
    /// not the look of a surface and `mb.model.setting_range` for a part outside its range.
    pub fn read(values: &[Option<Value>]) -> Result<Self> {
        let [Some(Value::String(name)), Some(Value::String(text))] = values else {
            return Err(Error::new(codes::WRONG_TYPE));
        };
        let surface: Surface = scene::from_text(text)?;
        let parts = [surface.roughness, surface.metallic, surface.opacity];
        let inside = parts
            .iter()
            .chain(&surface.color)
            .all(|v| (0.0..=1.0).contains(v));
        if !inside || !(0.0..=1000.0).contains(&surface.emission) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "settings"));
        }
        Ok(Self {
            name: name.clone(),
            surface,
        })
    }

    /// The field values, in the order of [`scene::MATERIAL_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        vec![
            Some(Value::String(self.name.clone())),
            Some(scene::to_text(&self.surface)),
        ]
    }
}

/// The materials of a document, in identifier order.
///
/// # Errors
/// `doc.type.*` when the type is not registered, and the errors of [`Material::read`].
pub fn materials(snapshot: &Snapshot) -> Result<BTreeMap<ObjectId, Material>> {
    snapshot
        .iter_type(MATERIAL)?
        .map(|(_, object)| Ok((object.id, Material::read(&object.values)?)))
        .collect()
}

/// The settings of the scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SceneSettings {
    /// The first frame of the animation.
    pub start: i32,
    /// The last frame of the animation.
    pub end: i32,
    /// The frames per second.
    #[schemars(range(min = 1, max = 240))]
    pub rate: u32,
    /// The object whose camera takes the pictures.
    pub camera: Option<String>,
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            start: 1,
            end: 100,
            rate: 25,
            camera: None,
        }
    }
}

impl SceneSettings {
    /// Reads the field values of the settings.
    ///
    /// # Errors
    /// `mb.model.wrong_type` for other values, `mb.model.settings_invalid` for a text that is
    /// not the settings and `mb.model.setting_range` for one outside its range.
    pub fn read(values: &[Option<Value>]) -> Result<Self> {
        let [Some(Value::String(text))] = values else {
            return Err(Error::new(codes::WRONG_TYPE));
        };
        let settings: Self = scene::from_text(text)?;
        if settings.start > settings.end || !(1..=240).contains(&settings.rate) {
            return Err(Error::new(codes::SETTING_RANGE).with_arg("field", "settings"));
        }
        Ok(settings)
    }

    /// The field values, in the order of [`scene::SETTINGS_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        vec![Some(scene::to_text(self))]
    }

    /// The settings of a document with the object that holds them, or the defaults.
    ///
    /// # Errors
    /// `doc.type.*` when the type is not registered, and the errors of [`SceneSettings::read`].
    pub fn of(snapshot: &Snapshot) -> Result<(Option<ObjectId>, Self)> {
        match snapshot.iter_type(SETTINGS)?.next() {
            Some((_, object)) => Ok((Some(object.id), Self::read(&object.values)?)),
            None => Ok((None, Self::default())),
        }
    }
}
