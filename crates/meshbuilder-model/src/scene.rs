//! The document types of the scene and the readers over them.
//!
//! A scene object's parent is its header owner, so deleting a parent takes its children along.
//! Its mesh is a separate object that several scene objects may share.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use arc_base::math::Vector3;
use arc_base::{Dimension, Error, Limits, ObjectId, Quantity, Result, Tolerance, id::Identifier};
use arc_doc::schema::{EnumVariant, Severity};
use arc_doc::{
    Bound, Cardinality, FieldDecl, Finding, GeometryBytes, GeometryEncoding, Object, OnCopy,
    OnDelete, ReferenceSpec, RelationshipRule, Schema, SchemaVersion, Snapshot, Strength, TypeDecl,
    TypeKey, TypeRegistry, Value, ValueType,
};

use crate::animation::Animation;
use crate::attributes::{self, Attributes};
use crate::cache;
use crate::camera::Camera;
use crate::error::codes;
use crate::generator::Generator;
use crate::material::{Material, SceneSettings};
use crate::mesh::{ENCODING, ENCODING_VERSION, PolyMesh};
use crate::modifier::{self, MAX_MODIFIERS, Modifier, Other, Refers};
use crate::primitive::{MAX_RINGS, MAX_SEGMENTS, MIN_RINGS, MIN_SEGMENTS, Primitive};
use crate::transform::{Matrix, Placement};

/// The type key of a scene object.
pub const OBJECT: &str = "meshbuilder.object";
/// The type key of the mesh scene objects draw.
pub const MESH: &str = "meshbuilder.mesh";
/// The type key of a material.
pub const MATERIAL: &str = "meshbuilder.material";
/// The type key of the settings of the scene; a document has at most one.
pub const SETTINGS: &str = "meshbuilder.settings";

/// The most bytes of an object name.
pub const NAME_BYTES: u64 = 256;
/// The largest size of a primitive, in meters.
pub const MAX_SIZE: f64 = 1.0e6;
/// The largest scale factor.
pub const MAX_SCALE: f64 = 1.0e6;
/// The most ancestors of a scene object.
pub const MAX_DEPTH: usize = 256;

/// The field names of a scene object, in declared order.
pub const OBJECT_FIELDS: [&str; 15] = [
    "name",
    "translation",
    "rotation_x",
    "rotation_y",
    "rotation_z",
    "scale_x",
    "scale_y",
    "scale_z",
    "mesh",
    "hidden",
    "locked",
    "material",
    "modifiers",
    "camera",
    "animation",
];

/// The field names of a mesh, in declared order.
pub const MESH_FIELDS: [&str; 10] = [
    "shape",
    "width",
    "depth",
    "height",
    "radius",
    "segments",
    "rings",
    "geometry",
    "attributes",
    "recipe",
];

/// The field names of a material, in declared order.
pub const MATERIAL_FIELDS: [&str; 2] = ["name", "settings"];

/// The field names of the scene settings, in declared order.
pub const SETTINGS_FIELDS: [&str; 1] = ["settings"];

/// The most bytes of a JSON text in a field.
pub const TEXT_BYTES: u64 = 1 << 20;

/// The shapes of a mesh; the discriminant is the stored code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Shape {
    /// An edited polygon mesh, stored in `geometry`, or a shape that `recipe` describes.
    Edited = 0,
    /// A box.
    Box = 1,
    /// A plane.
    Plane = 2,
    /// A cylinder.
    Cylinder = 3,
    /// A sphere.
    Sphere = 4,
}

/// The types of a MeshBuilder document. A minor version only appends optional fields, so a
/// document of an earlier one opens.
///
/// # Errors
/// The registry's errors; none occur for these declarations.
pub fn types() -> Result<TypeRegistry> {
    let mut registry = TypeRegistry::new();
    register(&mut registry)?;
    Ok(registry)
}

fn text(name: &str) -> FieldDecl {
    FieldDecl::new(name, ValueType::String).with_bound(Bound::Length { max: TEXT_BYTES })
}

/// A field that version 1.1 added.
fn later(field: FieldDecl, aspect: &str) -> FieldDecl {
    field.optional().in_aspect(aspect).since_minor(1)
}

fn object_fields() -> Vec<FieldDecl> {
    let [
        name,
        translation,
        rx,
        ry,
        rz,
        sx,
        sy,
        sz,
        mesh,
        hidden,
        locked,
        material,
        modifiers,
        camera,
        animation,
    ] = OBJECT_FIELDS;
    let angle = |name: &str| {
        FieldDecl::new(name, ValueType::Quantity(Dimension::ANGLE)).in_aspect("geometry")
    };
    let scale = |name: &str| {
        FieldDecl::new(name, ValueType::F64)
            .with_bound(Bound::Real {
                min: -MAX_SCALE,
                max: MAX_SCALE,
            })
            .in_aspect("geometry")
    };
    let mesh_reference = ReferenceSpec {
        targets: TypeKey::new(MESH).into_iter().collect(),
        rule: RelationshipRule {
            strength: Strength::Associative,
            on_delete: OnDelete::Block,
            on_copy: OnCopy::ShareTarget,
            cardinality: Cardinality::Optional,
        },
    };
    let material_reference = ReferenceSpec {
        targets: TypeKey::new(MATERIAL).into_iter().collect(),
        rule: RelationshipRule {
            strength: Strength::Associative,
            on_delete: OnDelete::Block,
            on_copy: OnCopy::ShareTarget,
            cardinality: Cardinality::Optional,
        },
    };
    vec![
        FieldDecl::new(name, ValueType::String)
            .with_bound(Bound::Length { max: NAME_BYTES })
            .in_aspect("identity"),
        FieldDecl::new(translation, ValueType::Point3).in_aspect("geometry"),
        angle(rx),
        angle(ry),
        angle(rz),
        scale(sx),
        scale(sy),
        scale(sz),
        FieldDecl::new(mesh, ValueType::Reference(mesh_reference))
            .optional()
            .in_aspect("geometry"),
        later(FieldDecl::new(hidden, ValueType::Bool), "display"),
        later(FieldDecl::new(locked, ValueType::Bool), "display"),
        later(
            FieldDecl::new(material, ValueType::Reference(material_reference)),
            "display",
        ),
        later(text(modifiers), "geometry"),
        later(text(camera), "display"),
        later(text(animation), "animation"),
    ]
}

fn mesh_fields() -> Vec<FieldDecl> {
    let [
        shape,
        width,
        depth,
        height,
        radius,
        segments,
        rings,
        geometry,
        attributes,
        recipe,
    ] = MESH_FIELDS;
    let size = |name: &str| {
        FieldDecl::new(name, ValueType::Quantity(Dimension::LENGTH))
            .with_bound(Bound::Real {
                min: Tolerance::DEFAULT.linear,
                max: MAX_SIZE,
            })
            .optional()
            .in_aspect("geometry")
    };
    let count = |name: &str, min: u32, max: u32| {
        FieldDecl::new(name, ValueType::I64)
            .with_bound(Bound::Int {
                min: min.into(),
                max: max.into(),
            })
            .optional()
            .in_aspect("geometry")
    };
    let shapes = [
        ("edited", Shape::Edited),
        ("box", Shape::Box),
        ("plane", Shape::Plane),
        ("cylinder", Shape::Cylinder),
        ("sphere", Shape::Sphere),
    ]
    .map(|(name, shape)| EnumVariant::new(name, shape as u32));
    let encoding = GeometryEncoding {
        name: ENCODING.to_owned(),
        version: ENCODING_VERSION,
    };
    vec![
        FieldDecl::new(shape, ValueType::Enum(shapes.to_vec())).in_aspect("geometry"),
        size(width),
        size(depth),
        size(height),
        size(radius),
        count(segments, MIN_SEGMENTS, MAX_SEGMENTS),
        count(rings, MIN_RINGS, MAX_RINGS),
        // shortcut: the whole mesh is one value, so an edit writes all of it to the journal;
        // upgrade to chunked assets (ADR-0006) when dense meshes arrive.
        FieldDecl::new(geometry, ValueType::Geometry(encoding))
            .optional()
            .in_aspect("geometry"),
        later(
            FieldDecl::new(
                attributes,
                ValueType::Geometry(GeometryEncoding {
                    name: attributes::ENCODING.to_owned(),
                    version: attributes::ENCODING_VERSION,
                }),
            ),
            "geometry",
        ),
        later(text(recipe), "geometry"),
    ]
}

/// Adds the types of [`types`] to `registry`.
///
/// # Errors
/// The registry's errors, such as an already registered type.
pub fn register(registry: &mut TypeRegistry) -> Result<()> {
    let [material_name, material_settings] = MATERIAL_FIELDS;
    let material = vec![
        FieldDecl::new(material_name, ValueType::String)
            .with_bound(Bound::Length { max: NAME_BYTES })
            .in_aspect("identity"),
        text(material_settings).in_aspect("display"),
    ];
    let settings = SETTINGS_FIELDS.map(|name| text(name).in_aspect("display"));

    let (first, second) = (SchemaVersion::new(1, 0), SchemaVersion::new(1, 1));
    let types: [(_, _, _, arc_doc::TypeValidator); 4] = [
        (OBJECT, second, object_fields(), check_object),
        (MESH, second, mesh_fields(), check_mesh),
        (MATERIAL, first, material, check_material),
        (SETTINGS, first, settings.to_vec(), check_settings),
    ];
    for (key, version, fields, validator) in types {
        let mut decl = TypeDecl::new(TypeKey::new(key)?, Schema::new(version, fields));
        decl.validators.push(validator);
        registry.register(decl)?;
    }
    Ok(())
}

fn finding(result: Result<()>) -> Vec<Finding> {
    let error = result.err().into_iter();
    error
        .map(|error| Finding {
            severity: Severity::Error,
            error,
        })
        .collect()
}

fn check_object(values: &[Option<Value>]) -> Vec<Finding> {
    finding(SceneObject::read(values).and_then(|object| {
        let smallest = object
            .placement
            .scale
            .iter()
            .fold(f64::MAX, |m, s| m.min(s.abs()));
        if smallest < Tolerance::DEFAULT.linear {
            return Err(Error::new(codes::SCALE_ZERO));
        }
        Camera::of(&object)?;
        Animation::of(&object)?;
        Ok(())
    }))
}

fn check_mesh(values: &[Option<Value>]) -> Vec<Finding> {
    finding(MeshData::read(values, &Limits::DEFAULT).map(drop))
}

fn check_material(values: &[Option<Value>]) -> Vec<Finding> {
    finding(Material::read(values).map(drop))
}

fn check_settings(values: &[Option<Value>]) -> Vec<Finding> {
    finding(SceneSettings::read(values).map(drop))
}

/// The value of a JSON text of a field.
pub(crate) fn from_text<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| Error::new(codes::SETTINGS_INVALID).with_source(e))
}

/// The JSON text of a field for `value`.
pub(crate) fn to_text<T: serde::Serialize>(value: &T) -> Value {
    // Plain data without maps of other keys than texts: writing it as JSON does not fail.
    Value::String(serde_json::to_string(value).unwrap_or_default())
}

/// The fields of a scene object.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneObject {
    /// The name.
    pub name: String,
    /// The placement relative to the parent.
    pub placement: Placement,
    /// The mesh the object draws, if any.
    pub mesh: Option<ObjectId>,
    /// The object and what is below it are not drawn.
    pub hidden: bool,
    /// The object cannot be picked in the viewport.
    pub locked: bool,
    /// The material of the faces without one of their own.
    pub material: Option<ObjectId>,
    /// What changes the mesh before it is drawn, in order.
    pub modifiers: Vec<Modifier>,
    /// The camera the object is, as JSON.
    pub camera: Option<String>,
    /// How the object moves over time, as JSON.
    pub animation: Option<String>,
}

fn wrong_type() -> Error {
    Error::new(codes::WRONG_TYPE)
}

/// The live object `id` of the type `key`.
fn typed(snapshot: &Snapshot, id: ObjectId, key: &str) -> Result<Arc<Object>> {
    let handle = snapshot.resolve(id)?;
    let object = Arc::clone(snapshot.get(handle)?);
    let found = snapshot.type_key(handle).map(TypeKey::as_str);
    (found == Some(key))
        .then_some(object)
        .ok_or_else(wrong_type)
}

impl SceneObject {
    /// The scene object `id`.
    ///
    /// # Errors
    /// `doc.object.not_found`, or `mb.model.wrong_type` for another type.
    pub fn of(snapshot: &Snapshot, id: ObjectId) -> Result<Self> {
        Self::read(&typed(snapshot, id, OBJECT)?.values)
    }

    /// Reads the field values of a scene object.
    ///
    /// # Errors
    /// `mb.model.wrong_type` when the values are not those of a scene object.
    pub fn read(values: &[Option<Value>]) -> Result<Self> {
        let [
            Some(Value::String(name)),
            Some(Value::Point3(translation)),
            Some(Value::Quantity(rx)),
            Some(Value::Quantity(ry)),
            Some(Value::Quantity(rz)),
            Some(Value::F64(sx)),
            Some(Value::F64(sy)),
            Some(Value::F64(sz)),
            mesh,
            later @ ..,
        ] = values
        else {
            return Err(wrong_type());
        };
        let reference = |value: &Option<Value>| match value {
            None => Ok(None),
            Some(Value::Reference(id)) => Ok(Some(*id)),
            Some(_) => Err(wrong_type()),
        };
        // An object of the first version has no later fields.
        let later = |index: usize| later.get(index).unwrap_or(&None);
        let flag = |index| match later(index) {
            None => Ok(false),
            Some(Value::Bool(flag)) => Ok(*flag),
            Some(_) => Err(wrong_type()),
        };
        let text = |index| match later(index) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(wrong_type()),
        };
        let modifiers: Vec<Modifier> = text(3)?
            .map(|text| from_text(&text))
            .transpose()?
            .unwrap_or_default();
        if modifiers.len() > MAX_MODIFIERS {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "modifiers"));
        }
        Ok(Self {
            name: name.clone(),
            placement: Placement {
                translation: *translation,
                rotation: Vector3::new(rx.value(), ry.value(), rz.value()),
                scale: Vector3::new(*sx, *sy, *sz),
            },
            mesh: reference(mesh)?,
            hidden: flag(0)?,
            locked: flag(1)?,
            material: reference(later(2))?,
            modifiers,
            camera: text(4)?,
            animation: text(5)?,
        })
    }

    /// The field values, in the order of [`OBJECT_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        let mut values = vec![Some(Value::String(self.name.clone()))];
        values.extend(placement_values(&self.placement).map(Some));
        values.extend([
            self.mesh.map(Value::Reference),
            self.hidden.then_some(Value::Bool(true)),
            self.locked.then_some(Value::Bool(true)),
            self.material.map(Value::Reference),
            (!self.modifiers.is_empty()).then(|| to_text(&self.modifiers)),
            self.camera.clone().map(Value::String),
            self.animation.clone().map(Value::String),
        ]);
        values
    }
}

/// The values of the placement fields: `translation` to `scale_z` of [`OBJECT_FIELDS`].
#[must_use]
pub fn placement_values(placement: &Placement) -> [Value; 7] {
    let angle = |v: f64| Value::Quantity(Quantity::new(v, Dimension::ANGLE));
    let Placement {
        translation,
        rotation,
        scale,
    } = placement;
    [
        Value::Point3(*translation),
        angle(rotation.x),
        angle(rotation.y),
        angle(rotation.z),
        Value::F64(scale.x),
        Value::F64(scale.y),
        Value::F64(scale.z),
    ]
}

/// The primitive of the stored code `shape` with exactly its parameters.
fn read_primitive(shape: u32, parameters: [&Option<Value>; 6]) -> Result<Primitive> {
    let error = || Error::new(codes::SHAPE_FIELDS);
    let length = |v: &Quantity| v.value();
    let count = |v: &i64| u32::try_from(*v).map_err(|_| error());
    Ok(match (shape, parameters) {
        (
            1,
            [
                Some(Value::Quantity(width)),
                Some(Value::Quantity(depth)),
                Some(Value::Quantity(height)),
                None,
                None,
                None,
            ],
        ) => Primitive::Box {
            width: length(width),
            depth: length(depth),
            height: length(height),
        },
        (
            2,
            [
                Some(Value::Quantity(width)),
                Some(Value::Quantity(depth)),
                None,
                None,
                None,
                None,
            ],
        ) => Primitive::Plane {
            width: length(width),
            depth: length(depth),
        },
        (
            3,
            [
                None,
                None,
                Some(Value::Quantity(height)),
                Some(Value::Quantity(radius)),
                Some(Value::I64(segments)),
                None,
            ],
        ) => Primitive::Cylinder {
            radius: length(radius),
            height: length(height),
            segments: count(segments)?,
        },
        (
            4,
            [
                None,
                None,
                None,
                Some(Value::Quantity(radius)),
                Some(Value::I64(segments)),
                Some(Value::I64(rings)),
            ],
        ) => Primitive::Sphere {
            radius: length(radius),
            segments: count(segments)?,
            rings: count(rings)?,
        },
        _ => return Err(error()),
    })
}

/// The content of a mesh object.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshData {
    /// A primitive that still follows its parameters.
    Primitive(Primitive),
    /// A shape that follows the settings of its generator.
    Generated(Generator),
    /// An edited mesh.
    Edited(PolyMesh),
}

impl MeshData {
    /// The mesh object `id`.
    ///
    /// # Errors
    /// `doc.object.not_found`, `mb.model.wrong_type` for another type and the errors of
    /// [`MeshData::read`].
    pub fn of(snapshot: &Snapshot, id: ObjectId, limits: &Limits) -> Result<Self> {
        Self::read(&typed(snapshot, id, MESH)?.values, limits)
    }

    /// Reads the field values of a mesh.
    ///
    /// # Errors
    /// `mb.model.shape_fields` when the values are not exactly those of the shape, and the
    /// errors of [`PolyMesh::decode`].
    pub fn read(values: &[Option<Value>], limits: &Limits) -> Result<Self> {
        let error = || Error::new(codes::SHAPE_FIELDS);
        let [
            Some(Value::Enum(shape)),
            a,
            b,
            c,
            d,
            e,
            f,
            geometry,
            later @ ..,
        ] = values
        else {
            return Err(error());
        };
        let parameters = [a, b, c, d, e, f];
        // A mesh of the first version has no later fields.
        let (attributes, recipe) = match later {
            [] => (&None, &None),
            [attributes, recipe] => (attributes, recipe),
            _ => return Err(error()),
        };
        if let Some(recipe) = recipe {
            let alone = parameters.iter().all(|p| p.is_none()) && geometry.is_none();
            return match recipe {
                Value::String(text) if *shape == 0 && alone && attributes.is_none() => {
                    let generator: Generator = from_text(text)?;
                    generator.check()?;
                    Ok(Self::Generated(generator))
                }
                _ => Err(error()),
            };
        }
        match (*shape, parameters, geometry) {
            (0, [None, None, None, None, None, None], Some(Value::Geometry(bytes))) => {
                let mesh = PolyMesh::decode(&bytes.0, limits)?;
                match attributes {
                    None => Ok(Self::Edited(mesh)),
                    Some(Value::Geometry(bytes)) => {
                        let attributes = Attributes::decode(&bytes.0, limits)?;
                        Ok(Self::Edited(mesh.with_attributes(attributes)))
                    }
                    Some(_) => Err(error()),
                }
            }
            (shape, parameters, None) if attributes.is_none() => {
                read_primitive(shape, parameters).map(Self::Primitive)
            }
            _ => Err(error()),
        }
    }

    /// The field values, in the order of [`MESH_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        let length = |v: f64| Some(Value::Quantity(Quantity::new(v, Dimension::LENGTH)));
        let count = |v: u32| Some(Value::I64(v.into()));
        let shape = |s: Shape| Some(Value::Enum(s as u32));
        let (mut geometry, mut attributes, mut recipe) = (None, None, None);
        let mut values = match self {
            Self::Generated(generator) => {
                recipe = Some(to_text(generator));
                vec![shape(Shape::Edited), None, None, None, None, None, None]
            }
            Self::Edited(mesh) => {
                geometry = Some(Value::Geometry(GeometryBytes(mesh.encode())));
                attributes = (!mesh.attributes().is_empty())
                    .then(|| Value::Geometry(GeometryBytes(mesh.attributes().encode())));
                vec![shape(Shape::Edited), None, None, None, None, None, None]
            }
            Self::Primitive(Primitive::Box {
                width,
                depth,
                height,
            }) => vec![
                shape(Shape::Box),
                length(*width),
                length(*depth),
                length(*height),
                None,
                None,
                None,
            ],
            Self::Primitive(Primitive::Plane { width, depth }) => vec![
                shape(Shape::Plane),
                length(*width),
                length(*depth),
                None,
                None,
                None,
                None,
            ],
            Self::Primitive(Primitive::Cylinder {
                radius,
                height,
                segments,
            }) => vec![
                shape(Shape::Cylinder),
                None,
                None,
                length(*height),
                length(*radius),
                count(*segments),
                None,
            ],
            Self::Primitive(Primitive::Sphere {
                radius,
                segments,
                rings,
            }) => vec![
                shape(Shape::Sphere),
                None,
                None,
                None,
                length(*radius),
                count(*segments),
                count(*rings),
            ],
        };
        values.extend([geometry, attributes, recipe]);
        values
    }

    /// The polygon mesh; that of a primitive derives its identifiers from `id`, the identifier
    /// of the mesh object.
    ///
    /// # Errors
    /// The errors of [`Primitive::mesh`].
    pub fn mesh(self, id: ObjectId, limits: &Limits) -> Result<PolyMesh> {
        match self {
            Self::Primitive(primitive) => primitive.mesh(id.as_u128(), limits),
            Self::Generated(generator) => generator.mesh(id.as_u128(), limits),
            Self::Edited(mesh) => Ok(mesh),
        }
    }
}

/// The scene objects of a document with their parents, in identifier order.
///
/// # Errors
/// `doc.type.*` when the type is not registered.
pub fn objects(snapshot: &Snapshot) -> Result<BTreeMap<ObjectId, Option<ObjectId>>> {
    Ok(snapshot
        .iter_type(OBJECT)?
        .map(|(_, object)| (object.id, object.header.owner))
        .collect())
}

/// The ancestors of the scene object `id`, its parent first.
///
/// # Errors
/// `mb.model.hierarchy_cycle` when the walk returns to `id`, `mb.model.hierarchy_too_deep`
/// beyond [`MAX_DEPTH`] ancestors, and the errors of an ancestor that is no scene object.
pub fn ancestors(snapshot: &Snapshot, id: ObjectId) -> Result<Vec<ObjectId>> {
    let mut out = Vec::new();
    let mut at = typed(snapshot, id, OBJECT)?;
    while let Some(parent) = at.header.owner {
        if parent == id {
            return Err(Error::new(codes::HIERARCHY_CYCLE));
        }
        if out.len() >= MAX_DEPTH {
            return Err(Error::new(codes::HIERARCHY_TOO_DEEP)
                .with_arg("max", i64::try_from(MAX_DEPTH).unwrap_or(i64::MAX)));
        }
        out.push(parent);
        at = typed(snapshot, parent, OBJECT)?;
    }
    Ok(out)
}

/// `roots` and every scene object below them.
///
/// # Errors
/// As [`objects`].
pub fn with_descendants(
    snapshot: &Snapshot,
    roots: impl IntoIterator<Item = ObjectId>,
) -> Result<Vec<ObjectId>> {
    let mut children: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();
    for (id, parent) in objects(snapshot)? {
        if let Some(parent) = parent {
            children.entry(parent).or_default().push(id);
        }
    }
    let mut pending: Vec<ObjectId> = roots.into_iter().collect();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if seen.insert(id) {
            out.push(id);
            pending.extend(children.get(&id).into_iter().flatten());
        }
    }
    Ok(out)
}

/// The matrix from the coordinates of the scene object `id` to those of the document.
///
/// # Errors
/// The errors of [`ancestors`]; `mb.model.transform_out_of_range` when the product of the
/// placements is outside the range of numbers.
pub fn world_matrix(snapshot: &Snapshot, id: ObjectId) -> Result<Matrix> {
    let mut matrix = SceneObject::of(snapshot, id)?.placement.matrix();
    for parent in ancestors(snapshot, id)? {
        let outer = SceneObject::of(snapshot, parent)?.placement.matrix();
        matrix = outer.after(&matrix);
    }
    matrix
        .is_finite()
        .then_some(matrix)
        .ok_or_else(|| Error::new(codes::TRANSFORM_OUT_OF_RANGE))
}

/// The mesh of the scene object `id` that commands edit, in its own coordinates; `None` for an
/// object without a mesh. [`evaluated`] is the one it draws. A mesh that did not change since the
/// last call comes from a cache.
///
/// # Errors
/// The errors of [`SceneObject::of`] and [`MeshData::of`].
pub fn mesh_of(
    snapshot: &Snapshot,
    id: ObjectId,
    limits: &Limits,
) -> Result<Option<Arc<PolyMesh>>> {
    let Some(mesh) = SceneObject::of(snapshot, id)?.mesh else {
        return Ok(None);
    };
    let stored = typed(snapshot, mesh, MESH)?;
    Ok(Some(Arc::clone(&stored_mesh(&stored, limits)?.mesh)))
}

/// The mesh in the values of the mesh object `stored`.
fn stored_mesh(stored: &Arc<Object>, limits: &Limits) -> Result<Arc<Evaluated>> {
    let key = cache::Key::new(stored, limits);
    cache::get_or(key, || {
        let mesh = MeshData::read(&stored.values, limits)?.mesh(stored.id, limits)?;
        Ok(Evaluated {
            mesh: Arc::new(mesh),
            problems: Vec::new(),
        })
    })
}

/// What a scene object draws.
#[derive(Debug)]
pub struct Evaluated {
    /// The mesh after the modifiers, in the coordinates of the object.
    pub mesh: Arc<PolyMesh>,
    /// The modifiers that were left out, by their index, and why.
    pub problems: Vec<(usize, Error)>,
}

/// The most steps from an object over the objects its modifiers refer to.
pub const MAX_REFERENCES: usize = 32;

/// What the scene object `id` draws: the mesh of [`mesh_of`] after its modifiers; `None` for an
/// object without a mesh. A modifier that fails is left out and reported, so the object is always
/// there. The result comes from a cache while the mesh, the modifiers and the objects they refer
/// to stay as they are; moving the object alone changes nothing.
///
/// # Errors
/// The errors of [`mesh_of`].
pub fn evaluated(
    snapshot: &Snapshot,
    id: ObjectId,
    limits: &Limits,
) -> Result<Option<Arc<Evaluated>>> {
    let modifiers = SceneObject::of(snapshot, id)?.modifiers;
    evaluated_with(snapshot, id, &modifiers, limits)
}

/// As [`evaluated`], with `modifiers` in the place of those of the object.
///
/// # Errors
/// The errors of [`mesh_of`].
pub fn evaluated_with(
    snapshot: &Snapshot,
    id: ObjectId,
    modifiers: &[Modifier],
    limits: &Limits,
) -> Result<Option<Arc<Evaluated>>> {
    let Some(mesh) = SceneObject::of(snapshot, id)?.mesh else {
        return Ok(None);
    };
    let stored = typed(snapshot, mesh, MESH)?;
    let base = stored_mesh(&stored, limits)?;
    if !modifiers.iter().any(|m| m.enabled) {
        return Ok(Some(base));
    }
    let mut key = cache::Key::new(&stored, limits);
    key.modifiers = serde_json::to_string(modifiers).unwrap_or_default();
    let others = referred(snapshot, id, modifiers, limits, &mut key);
    cache::get_or(key, || {
        let (mesh, problems) = modifier::apply_all(modifiers, others, &base.mesh, limits);
        Ok(Evaluated { mesh, problems })
    })
    .map(Some)
}

/// What the scene object `id` would draw with the mesh `base`, such as the result of a running
/// tool. Nothing is kept.
///
/// # Errors
/// Those of [`SceneObject::of`].
pub fn evaluated_from(
    snapshot: &Snapshot,
    id: ObjectId,
    base: &Arc<PolyMesh>,
    limits: &Limits,
) -> Result<Arc<PolyMesh>> {
    let object = SceneObject::of(snapshot, id)?;
    let (Some(mesh), true) = (object.mesh, object.modifiers.iter().any(|m| m.enabled)) else {
        return Ok(Arc::clone(base));
    };
    let mut key = cache::Key::new(&typed(snapshot, mesh, MESH)?, limits);
    let others = referred(snapshot, id, &object.modifiers, limits, &mut key);
    Ok(modifier::apply_all(&object.modifiers, others, base, limits).0)
}

/// What each of `modifiers` refers to, which also goes into `key`.
fn referred(
    snapshot: &Snapshot,
    id: ObjectId,
    modifiers: &[Modifier],
    limits: &Limits,
    key: &mut cache::Key,
) -> Vec<Result<Option<Other>>> {
    let mut others = Vec::with_capacity(modifiers.len());
    for modifier in modifiers {
        let refers = if modifier.enabled {
            modifier.kind.settings().refers()
        } else {
            Refers::Nowhere
        };
        let other = other(snapshot, id, refers, limits);
        others.push(match other {
            Ok(Some((shape, other))) => {
                key.refer(Ok((shape.as_ref(), &other)));
                Ok(Some(other))
            }
            Ok(None) => Ok(None),
            Err(error) => {
                key.refer(Err(error.code()));
                Err(error)
            }
        });
    }
    others
}

/// What a modifier of the object `id` refers to, with the evaluation its mesh comes from.
type Referred = (Option<Arc<Evaluated>>, Other);

fn other(
    snapshot: &Snapshot,
    id: ObjectId,
    refers: Refers,
    limits: &Limits,
) -> Result<Option<Referred>> {
    let missing = |e: Error| Error::new(codes::MODIFIER_TARGET_MISSING).with_source(e);
    let (target, shape) = match refers {
        Refers::Nowhere => return Ok(None),
        Refers::Place(target) => (target, None),
        Refers::Shape(target) => {
            SceneObject::of(snapshot, target).map_err(missing)?;
            if is_circular(snapshot, id, target) {
                return Err(Error::new(codes::MODIFIER_CYCLE)
                    .with_arg("max", i64::try_from(MAX_REFERENCES).unwrap_or(i64::MAX)));
            }
            let shape = evaluated(snapshot, target, limits).map_err(missing)?;
            let shape = shape.ok_or_else(|| Error::new(codes::MODIFIER_TARGET_MISSING))?;
            (target, Some(shape))
        }
    };
    let object = SceneObject::of(snapshot, target).map_err(missing)?;
    let matrix = world_matrix(snapshot, id)?
        .inverse()?
        .after(&world_matrix(snapshot, target)?);
    let other = Other {
        mesh: shape
            .as_ref()
            .map(|s| Arc::clone(&s.mesh))
            .unwrap_or_default(),
        matrix,
        material: object.material,
    };
    Ok(Some((shape, other)))
}

/// Whether the shape of `target` depends on that of `id`, or on a chain of more than
/// [`MAX_REFERENCES`] objects. The answer does not depend on where an evaluation started, so
/// every object of a circle looks the same whoever asks.
fn is_circular(snapshot: &Snapshot, id: ObjectId, target: ObjectId) -> bool {
    let mut level = BTreeSet::from([target]);
    for _ in 0..MAX_REFERENCES {
        if level.contains(&id) {
            return true;
        }
        let objects = level
            .iter()
            .filter_map(|o| SceneObject::of(snapshot, *o).ok());
        let modifiers = objects.flat_map(|o| o.modifiers).filter(|m| m.enabled);
        level = modifiers
            .filter_map(|m| match m.kind.settings().refers() {
                Refers::Shape(next) => Some(next),
                Refers::Nowhere | Refers::Place(_) => None,
            })
            .collect();
        if level.is_empty() {
            return false;
        }
    }
    true
}

/// Whether the scene object `id` is drawn: neither it nor one above it is hidden.
///
/// # Errors
/// The errors of [`ancestors`].
pub fn is_visible(snapshot: &Snapshot, id: ObjectId) -> Result<bool> {
    let chain = std::iter::once(id).chain(ancestors(snapshot, id)?);
    for object in chain {
        if SceneObject::of(snapshot, object)?.hidden {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `wanted` when no sibling below `parent` has that name, else `wanted` with the first free
/// number from 2 on. The object `except` does not count.
///
/// # Errors
/// As [`objects`].
pub fn free_name(
    snapshot: &Snapshot,
    parent: Option<ObjectId>,
    wanted: &str,
    except: Option<ObjectId>,
) -> Result<String> {
    let taken: BTreeSet<String> = snapshot
        .iter_type(OBJECT)?
        .filter(|(_, o)| o.header.owner == parent && Some(o.id) != except)
        .filter_map(|(_, o)| SceneObject::read(&o.values).ok())
        .map(|o| o.name)
        .collect();
    if !taken.contains(wanted) {
        return Ok(wanted.to_owned());
    }
    // One more candidate than there are taken names, so one of them is free.
    let numbered = (2..=taken.len() + 2).map(|n| format!("{wanted} {n}"));
    Ok(numbered
        .into_iter()
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| wanted.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_values_round_trip_for_every_shape() {
        let primitives = [
            Primitive::Box {
                width: 1.0,
                depth: 2.0,
                height: 3.0,
            },
            Primitive::Plane {
                width: 1.0,
                depth: 2.0,
            },
            Primitive::Cylinder {
                radius: 1.0,
                height: 2.0,
                segments: 8,
            },
            Primitive::Sphere {
                radius: 1.0,
                segments: 8,
                rings: 4,
            },
        ];
        let mut all: Vec<MeshData> = primitives.into_iter().map(MeshData::Primitive).collect();
        let edited = primitives[0].mesh(1, &Limits::STRICT).unwrap();
        all.push(MeshData::Edited(edited.clone()));
        let mut marks = Attributes::default();
        let sharp = crate::attributes::EdgeAttributes {
            sharp: true,
            ..Default::default()
        };
        marks.set_edge([edited.vertices()[0].0, edited.vertices()[1].0], sharp);
        all.push(MeshData::Edited(edited.with_attributes(marks)));
        all.push(MeshData::Generated(Generator::default()));
        for data in &all {
            let values = data.values();
            assert_eq!(&MeshData::read(&values, &Limits::STRICT).unwrap(), data);
            assert!(check_mesh(&values).is_empty());
            assert_eq!(MESH_FIELDS.len(), values.len());
            // Any field too few or too many breaks the shape; attributes are a mesh's own choice.
            for (index, other) in all[4]
                .values()
                .into_iter()
                .chain(all[3].values())
                .enumerate()
            {
                let mut changed = values.clone();
                let field = index % MESH_FIELDS.len();
                let slot = &mut changed[field];
                if field < 8 && slot.is_some() != other.is_some() {
                    *slot = other;
                    assert_eq!(check_mesh(&changed).len(), 1, "{data:?}, field {index}");
                }
            }
        }
    }

    #[test]
    fn flat_objects_are_refused() {
        let object = |scale| SceneObject {
            name: "a".into(),
            placement: Placement {
                scale,
                ..Placement::default()
            },
            ..SceneObject::default()
        };
        assert!(check_object(&object(Vector3::new(1.0, -1.0, 0.5)).values()).is_empty());
        let found = check_object(&object(Vector3::new(1.0, 0.0, 1.0)).values());
        assert_eq!(found[0].error.code(), "mb.model.scale_zero");
    }
}
