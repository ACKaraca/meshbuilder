//! The document types of the scene and the readers over them.
//!
//! A scene object's parent is its header owner, so deleting a parent takes its children along.
//! Its mesh is a separate object that several scene objects may share.

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_base::math::Vector3;
use arc_base::{Dimension, Error, Limits, ObjectId, Quantity, Result, Tolerance, id::Identifier};
use arc_doc::schema::{EnumVariant, Severity};
use arc_doc::{
    Bound, Cardinality, FieldDecl, Finding, GeometryBytes, GeometryEncoding, Object, OnCopy,
    OnDelete, ReferenceSpec, RelationshipRule, Schema, SchemaVersion, Snapshot, Strength, TypeDecl,
    TypeKey, TypeRegistry, Value, ValueType,
};

use crate::error::codes;
use crate::mesh::{ENCODING, ENCODING_VERSION, PolyMesh};
use crate::primitive::{MAX_RINGS, MAX_SEGMENTS, MIN_RINGS, MIN_SEGMENTS, Primitive};
use crate::transform::{Matrix, Placement};

/// The type key of a scene object.
pub const OBJECT: &str = "meshbuilder.object";
/// The type key of the mesh scene objects draw.
pub const MESH: &str = "meshbuilder.mesh";

/// The most bytes of an object name.
pub const NAME_BYTES: u64 = 256;
/// The largest size of a primitive, in meters.
pub const MAX_SIZE: f64 = 1.0e6;
/// The largest scale factor.
pub const MAX_SCALE: f64 = 1.0e6;
/// The most ancestors of a scene object.
pub const MAX_DEPTH: usize = 256;

/// The field names of a scene object, in declared order.
pub const OBJECT_FIELDS: [&str; 9] = [
    "name",
    "translation",
    "rotation_x",
    "rotation_y",
    "rotation_z",
    "scale_x",
    "scale_y",
    "scale_z",
    "mesh",
];

/// The field names of a mesh, in declared order.
pub const MESH_FIELDS: [&str; 8] = [
    "shape", "width", "depth", "height", "radius", "segments", "rings", "geometry",
];

/// The shapes of a mesh; the discriminant is the stored code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Shape {
    /// An edited polygon mesh, stored in `geometry`.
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

/// The types of a MeshBuilder document, version 1.0 each.
///
/// # Errors
/// The registry's errors; none occur for these declarations.
pub fn types() -> Result<TypeRegistry> {
    let mut registry = TypeRegistry::new();
    register(&mut registry)?;
    Ok(registry)
}

/// Adds the types of [`types`] to `registry`.
///
/// # Errors
/// The registry's errors, such as an already registered type.
pub fn register(registry: &mut TypeRegistry) -> Result<()> {
    let [name, translation, rx, ry, rz, sx, sy, sz, mesh] = OBJECT_FIELDS;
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
    let object = vec![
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
    ];

    let [
        shape,
        width,
        depth,
        height,
        radius,
        segments,
        rings,
        geometry,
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
    let mesh = vec![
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
    ];

    let version = SchemaVersion::new(1, 0);
    for (key, fields, validator) in [
        (OBJECT, object, check_object as arc_doc::TypeValidator),
        (MESH, mesh, check_mesh as arc_doc::TypeValidator),
    ] {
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
        Ok(())
    }))
}

fn check_mesh(values: &[Option<Value>]) -> Vec<Finding> {
    finding(MeshData::read(values, &Limits::DEFAULT).map(drop))
}

/// The fields of a scene object.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneObject {
    /// The name.
    pub name: String,
    /// The placement relative to the parent.
    pub placement: Placement,
    /// The mesh the object draws, if any.
    pub mesh: Option<ObjectId>,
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
        ] = values
        else {
            return Err(wrong_type());
        };
        let mesh = match mesh {
            None => None,
            Some(Value::Reference(id)) => Some(*id),
            Some(_) => return Err(wrong_type()),
        };
        Ok(Self {
            name: name.clone(),
            placement: Placement {
                translation: *translation,
                rotation: Vector3::new(rx.value(), ry.value(), rz.value()),
                scale: Vector3::new(*sx, *sy, *sz),
            },
            mesh,
        })
    }

    /// The field values, in the order of [`OBJECT_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        let mut values = vec![Some(Value::String(self.name.clone()))];
        values.extend(placement_values(&self.placement).map(Some));
        values.push(self.mesh.map(Value::Reference));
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

/// The content of a mesh object.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshData {
    /// A primitive that still follows its parameters.
    Primitive(Primitive),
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
        let [Some(Value::Enum(shape)), parameters @ .., geometry] = values else {
            return Err(error());
        };
        let length = |v: &Quantity| v.value();
        let count = |v: &i64| u32::try_from(*v).map_err(|_| error());
        let (primitive, geometry) = match (*shape, parameters, geometry) {
            (0, [None, None, None, None, None, None], Some(Value::Geometry(bytes))) => {
                return PolyMesh::decode(&bytes.0, limits).map(Self::Edited);
            }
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
                geometry,
            ) => (
                Primitive::Box {
                    width: length(width),
                    depth: length(depth),
                    height: length(height),
                },
                geometry,
            ),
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
                geometry,
            ) => (
                Primitive::Plane {
                    width: length(width),
                    depth: length(depth),
                },
                geometry,
            ),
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
                geometry,
            ) => (
                Primitive::Cylinder {
                    radius: length(radius),
                    height: length(height),
                    segments: count(segments)?,
                },
                geometry,
            ),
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
                geometry,
            ) => (
                Primitive::Sphere {
                    radius: length(radius),
                    segments: count(segments)?,
                    rings: count(rings)?,
                },
                geometry,
            ),
            _ => return Err(error()),
        };
        if geometry.is_some() {
            return Err(error());
        }
        Ok(Self::Primitive(primitive))
    }

    /// The field values, in the order of [`MESH_FIELDS`].
    #[must_use]
    pub fn values(&self) -> Vec<Option<Value>> {
        let length = |v: f64| Some(Value::Quantity(Quantity::new(v, Dimension::LENGTH)));
        let count = |v: u32| Some(Value::I64(v.into()));
        let shape = |s: Shape| Some(Value::Enum(s as u32));
        let mut geometry = None;
        let mut values = match self {
            Self::Edited(mesh) => {
                geometry = Some(Value::Geometry(GeometryBytes(mesh.encode())));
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
        values.push(geometry);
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
    let mut seen = std::collections::BTreeSet::new();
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

/// The mesh the scene object `id` draws, in its own coordinates; `None` for an object without
/// a mesh.
///
/// # Errors
/// The errors of [`SceneObject::of`] and [`MeshData::of`].
pub fn mesh_of(snapshot: &Snapshot, id: ObjectId, limits: &Limits) -> Result<Option<PolyMesh>> {
    let Some(mesh) = SceneObject::of(snapshot, id)?.mesh else {
        return Ok(None);
    };
    MeshData::of(snapshot, mesh, limits)?
        .mesh(mesh, limits)
        .map(Some)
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
    let taken: std::collections::BTreeSet<String> = snapshot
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
        all.push(MeshData::Edited(edited));
        for data in &all {
            let values = data.values();
            assert_eq!(&MeshData::read(&values, &Limits::STRICT).unwrap(), data);
            assert!(check_mesh(&values).is_empty());
            // Any field too few or too many breaks the shape.
            for (index, other) in all[4]
                .values()
                .into_iter()
                .chain(all[3].values())
                .enumerate()
            {
                let mut changed = values.clone();
                let slot = &mut changed[index % MESH_FIELDS.len()];
                if slot.is_some() != other.is_some() {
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
            mesh: None,
        };
        assert!(check_object(&object(Vector3::new(1.0, -1.0, 0.5)).values()).is_empty());
        let found = check_object(&object(Vector3::new(1.0, 0.0, 1.0)).values());
        assert_eq!(found[0].error.code(), "mb.model.scale_zero");
    }
}
