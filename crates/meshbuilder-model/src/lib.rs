#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ObjectId(u128);

impl ObjectId {
    pub const fn new(value: u128) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u128 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LayerId(u128);

impl LayerId {
    pub const fn new(value: u128) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u128 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SelectionSetId(u128);

impl SelectionSetId {
    pub const fn new(value: u128) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u128 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ObjectDataId(u128);

impl ObjectDataId {
    pub const fn new(value: u128) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u128 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ComponentId(u64);

impl ComponentId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform([[f64; 4]; 3]);

impl Transform {
    pub const fn identity() -> Self {
        Self([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
    }

    pub fn from_rows(rows: [[f64; 4]; 3]) -> Result<Self, SceneError> {
        if rows.iter().flatten().all(|value| value.is_finite()) {
            Ok(Self(rows))
        } else {
            Err(SceneError::InvalidTransform)
        }
    }

    pub const fn rows(self) -> [[f64; 4]; 3] {
        self.0
    }

    pub fn translation(x: f64, y: f64, z: f64) -> Result<Self, SceneError> {
        Self::from_rows([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
    }

    pub fn concat(self, rhs: Self) -> Result<Self, SceneError> {
        let mut rows = [[0.0; 4]; 3];
        for (row_index, row) in rows.iter_mut().enumerate() {
            for (column_index, value) in row.iter_mut().enumerate() {
                if column_index == 3 {
                    *value = self.0[row_index][3]
                        + (0..3)
                            .map(|index| self.0[row_index][index] * rhs.0[index][3])
                            .sum::<f64>();
                } else {
                    *value = (0..3)
                        .map(|index| self.0[row_index][index] * rhs.0[index][column_index])
                        .sum();
                }
            }
        }
        Self::from_rows(rows)
    }

    pub fn inverse(self) -> Result<Self, SceneError> {
        let [[a, b, c, tx], [d, e, f, ty], [g, h, i, tz]] = self.0;
        let determinant = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
        if !determinant.is_finite() || determinant == 0.0 {
            return Err(SceneError::SingularTransform);
        }

        let reciprocal = determinant.recip();
        let inverse = [
            [
                (e * i - f * h) * reciprocal,
                (c * h - b * i) * reciprocal,
                (b * f - c * e) * reciprocal,
                0.0,
            ],
            [
                (f * g - d * i) * reciprocal,
                (a * i - c * g) * reciprocal,
                (c * d - a * f) * reciprocal,
                0.0,
            ],
            [
                (d * h - e * g) * reciprocal,
                (b * g - a * h) * reciprocal,
                (a * e - b * d) * reciprocal,
                0.0,
            ],
        ];
        let mut rows = inverse;
        for row in &mut rows {
            row[3] = -(row[0] * tx + row[1] * ty + row[2] * tz);
        }
        Self::from_rows(rows)
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::identity()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectKind {
    Mesh,
    SubdivisionMesh,
    CurveSet,
    NurbsSurface,
    Points,
    Volume,
    Light,
    Camera,
    Empty,
    ReferenceProxy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneObject {
    id: ObjectId,
    name: String,
    kind: ObjectKind,
    data: Option<ObjectDataId>,
    parent: Option<ObjectId>,
    local_transform: Transform,
    pivot: Transform,
    layer: LayerId,
    visible: bool,
    selectable: bool,
    renderable: bool,
}

impl SceneObject {
    pub fn new(
        id: ObjectId,
        name: impl Into<String>,
        kind: ObjectKind,
        data: Option<ObjectDataId>,
        layer: LayerId,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            data,
            parent: None,
            local_transform: Transform::identity(),
            pivot: Transform::identity(),
            layer,
            visible: true,
            selectable: true,
            renderable: true,
        }
    }

    pub const fn id(&self) -> ObjectId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn kind(&self) -> ObjectKind {
        self.kind
    }

    pub const fn data(&self) -> Option<ObjectDataId> {
        self.data
    }

    pub const fn parent(&self) -> Option<ObjectId> {
        self.parent
    }

    pub const fn local_transform(&self) -> Transform {
        self.local_transform
    }

    pub const fn pivot(&self) -> Transform {
        self.pivot
    }

    pub const fn layer(&self) -> LayerId {
        self.layer
    }

    pub fn set_local_transform(&mut self, transform: Transform) {
        self.local_transform = transform;
    }

    pub fn set_pivot(&mut self, pivot: Transform) {
        self.pivot = pivot;
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn set_selectable(&mut self, selectable: bool) {
        self.selectable = selectable;
    }

    pub fn set_renderable(&mut self, renderable: bool) {
        self.renderable = renderable;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayMode {
    Normal,
    BoundingBox,
    Wire,
    Reference,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayerFlags {
    pub visible: bool,
    pub selectable: bool,
    pub renderable: bool,
    pub display_mode: DisplayMode,
}

impl Default for LayerFlags {
    fn default() -> Self {
        Self {
            visible: true,
            selectable: true,
            renderable: true,
            display_mode: DisplayMode::Normal,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layer {
    id: LayerId,
    name: String,
    parent: Option<LayerId>,
    flags: LayerFlags,
}

impl Layer {
    pub fn new(id: LayerId, name: impl Into<String>, parent: Option<LayerId>) -> Self {
        Self {
            id,
            name: name.into(),
            parent,
            flags: LayerFlags::default(),
        }
    }

    pub const fn id(&self) -> LayerId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn parent(&self) -> Option<LayerId> {
        self.parent
    }

    pub const fn flags(&self) -> LayerFlags {
        self.flags
    }

    pub fn set_flags(&mut self, flags: LayerFlags) {
        self.flags = flags;
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SelectionSetMembers {
    Objects(BTreeSet<ObjectId>),
    Components {
        object: ObjectId,
        components: BTreeSet<ComponentId>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionSet {
    id: SelectionSetId,
    name: String,
    members: SelectionSetMembers,
}

impl SelectionSet {
    pub fn objects(
        id: SelectionSetId,
        name: impl Into<String>,
        members: BTreeSet<ObjectId>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            members: SelectionSetMembers::Objects(members),
        }
    }

    pub fn components(
        id: SelectionSetId,
        name: impl Into<String>,
        object: ObjectId,
        components: BTreeSet<ComponentId>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            members: SelectionSetMembers::Components { object, components },
        }
    }

    pub const fn id(&self) -> SelectionSetId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn members(&self) -> &SelectionSetMembers {
        &self.members
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReparentMode {
    KeepWorld,
    KeepLocal,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SceneError {
    DuplicateId,
    DuplicateName,
    InvalidName,
    MissingObject(ObjectId),
    MissingLayer(LayerId),
    MissingParent(ObjectId),
    MissingLayerParent(LayerId),
    HierarchyCycle,
    InvalidTransform,
    SingularTransform,
    SelectionSetRequiresMesh,
}

impl fmt::Display for SceneError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for SceneError {}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    objects: BTreeMap<ObjectId, SceneObject>,
    layers: BTreeMap<LayerId, Layer>,
    selection_sets: BTreeMap<SelectionSetId, SelectionSet>,
    current_layer: LayerId,
}

impl Scene {
    pub fn new(root_layer: Layer) -> Result<Self, SceneError> {
        if let Some(parent) = root_layer.parent() {
            return Err(SceneError::MissingLayerParent(parent));
        }
        let current_layer = root_layer.id();
        Ok(Self {
            objects: BTreeMap::new(),
            layers: BTreeMap::from([(root_layer.id(), root_layer)]),
            selection_sets: BTreeMap::new(),
            current_layer,
        })
    }

    pub fn objects(&self) -> &BTreeMap<ObjectId, SceneObject> {
        &self.objects
    }

    pub fn layers(&self) -> &BTreeMap<LayerId, Layer> {
        &self.layers
    }

    pub fn selection_sets(&self) -> &BTreeMap<SelectionSetId, SelectionSet> {
        &self.selection_sets
    }

    pub const fn current_layer(&self) -> LayerId {
        self.current_layer
    }

    pub fn set_current_layer(&mut self, layer: LayerId) -> Result<(), SceneError> {
        if !self.layers.contains_key(&layer) {
            return Err(SceneError::MissingLayer(layer));
        }
        self.current_layer = layer;
        Ok(())
    }

    pub fn add_layer(&mut self, layer: Layer) -> Result<(), SceneError> {
        if self.layers.contains_key(&layer.id()) {
            return Err(SceneError::DuplicateId);
        }
        validate_name(layer.name())?;
        if let Some(parent) = layer.parent() {
            if !self.layers.contains_key(&parent) {
                return Err(SceneError::MissingLayerParent(parent));
            }
        }
        if self
            .layers
            .values()
            .any(|existing| existing.parent() == layer.parent() && existing.name() == layer.name())
        {
            return Err(SceneError::DuplicateName);
        }
        self.layers.insert(layer.id(), layer);
        Ok(())
    }

    pub fn create_object(&mut self, object: SceneObject) -> Result<(), SceneError> {
        if self.objects.contains_key(&object.id()) {
            return Err(SceneError::DuplicateId);
        }
        validate_name(object.name())?;
        if !self.layers.contains_key(&object.layer()) {
            return Err(SceneError::MissingLayer(object.layer()));
        }
        if let Some(parent) = object.parent() {
            if !self.objects.contains_key(&parent) {
                return Err(SceneError::MissingParent(parent));
            }
        }
        self.ensure_sibling_name_available(object.name(), object.parent(), None)?;
        self.objects.insert(object.id(), object);
        Ok(())
    }

    pub fn create_object_in_current_layer(
        &mut self,
        mut object: SceneObject,
    ) -> Result<(), SceneError> {
        object.layer = self.current_layer;
        self.create_object(object)
    }

    pub fn object(&self, id: ObjectId) -> Result<&SceneObject, SceneError> {
        self.objects.get(&id).ok_or(SceneError::MissingObject(id))
    }

    pub fn object_mut(&mut self, id: ObjectId) -> Result<&mut SceneObject, SceneError> {
        self.objects
            .get_mut(&id)
            .ok_or(SceneError::MissingObject(id))
    }

    pub fn rename_object(
        &mut self,
        id: ObjectId,
        name: impl Into<String>,
    ) -> Result<(), SceneError> {
        let name = name.into();
        validate_name(&name)?;
        let object = self.object(id)?;
        self.ensure_sibling_name_available(&name, object.parent(), Some(id))?;
        self.object_mut(id)?.name = name;
        Ok(())
    }

    pub fn reparent_object(
        &mut self,
        id: ObjectId,
        parent: Option<ObjectId>,
        mode: ReparentMode,
    ) -> Result<(), SceneError> {
        let object = self.object(id)?;
        if object.parent() == parent {
            return Ok(());
        }
        if let Some(parent_id) = parent {
            self.object(parent_id)?;
            let mut cursor = Some(parent_id);
            while let Some(ancestor) = cursor {
                if ancestor == id {
                    return Err(SceneError::HierarchyCycle);
                }
                cursor = self.object(ancestor)?.parent();
            }
        }
        self.ensure_sibling_name_available(object.name(), parent, Some(id))?;

        let preserved_world = match mode {
            ReparentMode::KeepWorld => Some(self.world_transform(id)?),
            ReparentMode::KeepLocal => None,
        };
        let new_local = match (preserved_world, parent) {
            (Some(world), Some(parent_id)) => {
                Some(self.world_transform(parent_id)?.inverse()?.concat(world)?)
            }
            (Some(world), None) => Some(world),
            (None, _) => None,
        };

        let object = self.object_mut(id)?;
        object.parent = parent;
        if let Some(transform) = new_local {
            object.local_transform = transform;
        }
        Ok(())
    }

    pub fn set_object_layer(&mut self, id: ObjectId, layer: LayerId) -> Result<(), SceneError> {
        if !self.layers.contains_key(&layer) {
            return Err(SceneError::MissingLayer(layer));
        }
        self.object_mut(id)?.layer = layer;
        Ok(())
    }

    pub fn set_layer_flags(&mut self, id: LayerId, flags: LayerFlags) -> Result<(), SceneError> {
        let layer = self
            .layers
            .get_mut(&id)
            .ok_or(SceneError::MissingLayer(id))?;
        layer.set_flags(flags);
        Ok(())
    }

    pub fn world_transform(&self, id: ObjectId) -> Result<Transform, SceneError> {
        let mut chain = Vec::new();
        let mut cursor = Some(id);
        while let Some(object_id) = cursor {
            let object = self.object(object_id)?;
            chain.push(object.local_transform());
            cursor = object.parent();
        }

        chain
            .into_iter()
            .rev()
            .try_fold(Transform::identity(), |world, local| world.concat(local))
    }

    pub fn effective_layer_flags(&self, layer: LayerId) -> Result<LayerFlags, SceneError> {
        let mut chain = Vec::new();
        let mut cursor = Some(layer);
        while let Some(layer_id) = cursor {
            let current = self
                .layers
                .get(&layer_id)
                .ok_or(SceneError::MissingLayer(layer_id))?;
            chain.push(current.flags());
            cursor = current.parent();
        }

        let mut effective = LayerFlags::default();
        for flags in chain.into_iter().rev() {
            effective.visible &= flags.visible;
            effective.selectable &= flags.selectable;
            effective.renderable &= flags.renderable;
            if flags.display_mode != DisplayMode::Normal {
                effective.display_mode = flags.display_mode;
            }
        }
        Ok(effective)
    }

    pub fn is_object_visible(&self, id: ObjectId) -> Result<bool, SceneError> {
        let object = self.object(id)?;
        Ok(object.visible && self.effective_layer_flags(object.layer())?.visible)
    }

    pub fn is_object_selectable(&self, id: ObjectId) -> Result<bool, SceneError> {
        let object = self.object(id)?;
        Ok(object.selectable
            && self.effective_layer_flags(object.layer())?.selectable
            && self.is_object_visible(id)?)
    }

    pub fn is_object_renderable(&self, id: ObjectId) -> Result<bool, SceneError> {
        let object = self.object(id)?;
        Ok(object.renderable && self.effective_layer_flags(object.layer())?.renderable)
    }

    pub fn add_selection_set(&mut self, set: SelectionSet) -> Result<(), SceneError> {
        if self.selection_sets.contains_key(&set.id()) {
            return Err(SceneError::DuplicateId);
        }
        validate_name(set.name())?;
        if self
            .selection_sets
            .values()
            .any(|existing| existing.name() == set.name())
        {
            return Err(SceneError::DuplicateName);
        }
        match set.members() {
            SelectionSetMembers::Objects(objects) => {
                for object in objects {
                    self.object(*object)?;
                }
            }
            SelectionSetMembers::Components { object, .. } => {
                if !matches!(
                    self.object(*object)?.kind(),
                    ObjectKind::Mesh | ObjectKind::SubdivisionMesh
                ) {
                    return Err(SceneError::SelectionSetRequiresMesh);
                }
            }
        }
        self.selection_sets.insert(set.id(), set);
        Ok(())
    }

    fn ensure_sibling_name_available(
        &self,
        name: &str,
        parent: Option<ObjectId>,
        except: Option<ObjectId>,
    ) -> Result<(), SceneError> {
        if self.objects.values().any(|object| {
            Some(object.id()) != except && object.parent() == parent && object.name() == name
        }) {
            Err(SceneError::DuplicateName)
        } else {
            Ok(())
        }
    }
}

fn validate_name(name: &str) -> Result<(), SceneError> {
    if name.trim().is_empty() {
        Err(SceneError::InvalidName)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        Scene::new(Layer::new(LayerId::new(1), "Root", None)).unwrap()
    }

    fn object(id: u128, name: &str, parent_layer: u128) -> SceneObject {
        SceneObject::new(
            ObjectId::new(id),
            name,
            ObjectKind::Empty,
            None,
            LayerId::new(parent_layer),
        )
    }

    #[test]
    fn rename_and_reparent_preserve_object_identity() {
        let mut scene = scene();
        let mut parent = object(2, "Parent", 1);
        parent.set_local_transform(Transform::translation(5.0, 0.0, 0.0).unwrap());
        scene.create_object(parent).unwrap();
        let mut child = object(3, "Child", 1);
        child.set_local_transform(Transform::translation(2.0, 0.0, 0.0).unwrap());
        scene.create_object(child).unwrap();

        scene.rename_object(ObjectId::new(3), "Renamed").unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepWorld,
            )
            .unwrap();

        let child = scene.object(ObjectId::new(3)).unwrap();
        assert_eq!(child.id(), ObjectId::new(3));
        assert_eq!(child.name(), "Renamed");
        assert_eq!(child.parent(), Some(ObjectId::new(2)));
        assert_eq!(
            scene.world_transform(ObjectId::new(3)).unwrap().rows()[0][3],
            2.0
        );
        assert_eq!(child.local_transform().rows()[0][3], -3.0);
    }

    #[test]
    fn reparent_rejects_cycles_and_keep_local_keeps_channels() {
        let mut scene = scene();
        scene.create_object(object(2, "Parent", 1)).unwrap();
        scene.create_object(object(3, "Child", 1)).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        let local = scene.object(ObjectId::new(3)).unwrap().local_transform();
        assert_eq!(
            scene.reparent_object(
                ObjectId::new(2),
                Some(ObjectId::new(3)),
                ReparentMode::KeepLocal,
            ),
            Err(SceneError::HierarchyCycle)
        );
        assert_eq!(
            scene.object(ObjectId::new(3)).unwrap().local_transform(),
            local
        );
    }

    #[test]
    fn parent_layer_flags_control_visibility_and_selection() {
        let mut scene = scene();
        let mut layer = Layer::new(LayerId::new(4), "Hidden", Some(LayerId::new(1)));
        layer.set_flags(LayerFlags {
            visible: false,
            display_mode: DisplayMode::Reference,
            ..LayerFlags::default()
        });
        scene.add_layer(layer).unwrap();
        scene.create_object(object(2, "Object", 4)).unwrap();

        assert!(!scene.is_object_visible(ObjectId::new(2)).unwrap());
        assert!(!scene.is_object_selectable(ObjectId::new(2)).unwrap());
        assert_eq!(
            scene
                .effective_layer_flags(LayerId::new(4))
                .unwrap()
                .display_mode,
            DisplayMode::Reference
        );
    }

    #[test]
    fn component_selection_sets_store_component_ids_for_meshes() {
        let mut scene = scene();
        let mesh = SceneObject::new(
            ObjectId::new(2),
            "Mesh",
            ObjectKind::Mesh,
            Some(ObjectDataId::new(7)),
            LayerId::new(1),
        );
        scene.create_object(mesh).unwrap();
        let components = BTreeSet::from([ComponentId::new(41), ComponentId::new(90)]);
        let set = SelectionSet::components(
            SelectionSetId::new(3),
            "Corners",
            ObjectId::new(2),
            components.clone(),
        );
        scene.add_selection_set(set).unwrap();

        assert_eq!(
            scene.selection_sets()[&SelectionSetId::new(3)].members(),
            &SelectionSetMembers::Components {
                object: ObjectId::new(2),
                components,
            }
        );
    }

    #[test]
    fn names_are_unique_among_siblings_and_layer_membership_is_required() {
        let mut scene = scene();
        scene.create_object(object(2, "Object", 1)).unwrap();
        assert_eq!(
            scene.create_object(object(3, "Object", 1)),
            Err(SceneError::DuplicateName)
        );
        assert_eq!(
            scene.create_object(object(4, "Other", 99)),
            Err(SceneError::MissingLayer(LayerId::new(99)))
        );
    }

    #[test]
    fn new_objects_use_the_current_layer() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(
                LayerId::new(4),
                "Current",
                Some(LayerId::new(1)),
            ))
            .unwrap();
        scene.set_current_layer(LayerId::new(4)).unwrap();
        scene
            .create_object_in_current_layer(object(2, "Object", 1))
            .unwrap();

        assert_eq!(
            scene.object(ObjectId::new(2)).unwrap().layer(),
            LayerId::new(4)
        );
    }

    #[test]
    fn singular_parent_transform_does_not_change_parenting() {
        let mut scene = scene();
        let mut parent = object(2, "Parent", 1);
        parent.set_local_transform(
            Transform::from_rows([
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap(),
        );
        scene.create_object(parent).unwrap();
        scene.create_object(object(3, "Child", 1)).unwrap();

        assert_eq!(
            scene.reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepWorld,
            ),
            Err(SceneError::SingularTransform)
        );
        assert_eq!(scene.object(ObjectId::new(3)).unwrap().parent(), None);
    }

    fn assert_transform_close(left: Transform, right: Transform) {
        for (left_row, right_row) in left.rows().iter().zip(right.rows().iter()) {
            for (left_value, right_value) in left_row.iter().zip(right_row.iter()) {
                assert!(
                    (left_value - right_value).abs() < 1e-12,
                    "transforms differ: {left:?} vs {right:?}"
                );
            }
        }
    }

    fn assert_point_close(left: [f64; 3], right: [f64; 3]) {
        for (left_value, right_value) in left.iter().zip(right.iter()) {
            assert!(
                (left_value - right_value).abs() < 1e-12,
                "points differ: {left:?} vs {right:?}"
            );
        }
    }

    fn translation_of(transform: Transform) -> [f64; 3] {
        let rows = transform.rows();
        [rows[0][3], rows[1][3], rows[2][3]]
    }

    fn scale_uniform(factor: f64) -> Transform {
        Transform::from_rows([
            [factor, 0.0, 0.0, 0.0],
            [0.0, factor, 0.0, 0.0],
            [0.0, 0.0, factor, 0.0],
        ])
        .unwrap()
    }

    fn rotate_z_90() -> Transform {
        Transform::from_rows([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    }

    fn apply_to_point(transform: Transform, point: [f64; 3]) -> [f64; 3] {
        let rows = transform.rows();
        [
            rows[0][0] * point[0] + rows[0][1] * point[1] + rows[0][2] * point[2] + rows[0][3],
            rows[1][0] * point[0] + rows[1][1] * point[1] + rows[1][2] * point[2] + rows[1][3],
            rows[2][0] * point[0] + rows[2][1] * point[1] + rows[2][2] * point[2] + rows[2][3],
        ]
    }

    fn assert_every_object_has_existing_layer(scene: &Scene) {
        for scene_object in scene.objects().values() {
            assert!(
                scene.layers().contains_key(&scene_object.layer()),
                "object {} references missing layer {}",
                scene_object.id().get(),
                scene_object.layer().get()
            );
        }
    }

    #[test]
    fn transform_identity_is_the_neutral_element() {
        let transform = Transform::translation(3.0, -4.0, 5.0).unwrap();
        assert_transform_close(Transform::identity().concat(transform).unwrap(), transform);
        assert_transform_close(transform.concat(Transform::identity()).unwrap(), transform);
        assert_transform_close(
            Transform::identity().inverse().unwrap(),
            Transform::identity(),
        );
        assert_eq!(Transform::default(), Transform::identity());
    }

    #[test]
    fn transform_inverse_round_trips_rotation_scale_and_translation() {
        let transform = rotate_z_90()
            .concat(Transform::translation(2.0, 3.0, 4.0).unwrap())
            .unwrap()
            .concat(scale_uniform(2.0))
            .unwrap();
        let inverse = transform.inverse().unwrap();
        assert_transform_close(transform.concat(inverse).unwrap(), Transform::identity());
        assert_transform_close(inverse.concat(transform).unwrap(), Transform::identity());

        let point = [1.5, -2.0, 0.5];
        assert_point_close(
            apply_to_point(inverse, apply_to_point(transform, point)),
            point,
        );
    }

    #[test]
    fn transform_concat_matches_sequential_point_mapping() {
        let first = Transform::translation(2.0, 0.0, 0.0).unwrap();
        let second = rotate_z_90();
        let combined = second.concat(first).unwrap();
        let point = [3.0, 1.0, 0.0];
        assert_point_close(
            apply_to_point(combined, point),
            apply_to_point(second, apply_to_point(first, point)),
        );
    }

    #[test]
    fn transform_rejects_non_finite_values_and_singular_inverses() {
        assert_eq!(
            Transform::from_rows([
                [f64::NAN, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]),
            Err(SceneError::InvalidTransform)
        );
        assert_eq!(
            Transform::from_rows([
                [f64::INFINITY, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]),
            Err(SceneError::InvalidTransform)
        );
        let collapsed = Transform::from_rows([
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        assert_eq!(collapsed.inverse(), Err(SceneError::SingularTransform));
    }

    #[test]
    fn scene_rejects_a_root_layer_with_a_parent() {
        let stray = Layer::new(LayerId::new(9), "Stray", Some(LayerId::new(1)));
        assert_eq!(
            Scene::new(stray),
            Err(SceneError::MissingLayerParent(LayerId::new(1)))
        );
    }

    #[test]
    fn layer_catalogue_rejects_duplicates_bad_names_and_missing_parents() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(LayerId::new(2), "Detail", Some(LayerId::new(1))))
            .unwrap();
        assert_eq!(
            scene.add_layer(Layer::new(LayerId::new(3), "Detail", Some(LayerId::new(1)))),
            Err(SceneError::DuplicateName)
        );
        // The same name is free under a different parent.
        scene
            .add_layer(Layer::new(LayerId::new(3), "Detail", Some(LayerId::new(2))))
            .unwrap();
        assert_eq!(
            scene.add_layer(Layer::new(LayerId::new(2), "Other", Some(LayerId::new(1)))),
            Err(SceneError::DuplicateId)
        );
        assert_eq!(
            scene.add_layer(Layer::new(
                LayerId::new(4),
                "Orphan",
                Some(LayerId::new(99))
            )),
            Err(SceneError::MissingLayerParent(LayerId::new(99)))
        );
        assert_eq!(
            scene.add_layer(Layer::new(LayerId::new(5), "   ", None)),
            Err(SceneError::InvalidName)
        );
        assert_eq!(
            scene.set_current_layer(LayerId::new(99)),
            Err(SceneError::MissingLayer(LayerId::new(99)))
        );
        scene.set_current_layer(LayerId::new(2)).unwrap();
        assert_eq!(scene.current_layer(), LayerId::new(2));
    }

    #[test]
    fn create_object_rejects_duplicate_ids_and_blank_names() {
        let mut scene = scene();
        scene.create_object(object(2, "Body", 1)).unwrap();
        assert_eq!(
            scene.create_object(object(2, "Arm", 1)),
            Err(SceneError::DuplicateId)
        );
        assert_eq!(
            scene.create_object(object(3, "", 1)),
            Err(SceneError::InvalidName)
        );
        assert_eq!(
            scene.create_object(object(3, " \t ", 1)),
            Err(SceneError::InvalidName)
        );
        assert_eq!(scene.objects().len(), 1);
    }

    #[test]
    fn duplicate_object_names_are_rejected_only_among_siblings() {
        let mut scene = scene();
        scene.create_object(object(2, "Body", 1)).unwrap();
        scene.create_object(object(3, "Arm", 1)).unwrap();
        scene.create_object(object(4, "Hand", 1)).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();

        // The freed root name is available again.
        scene.create_object(object(5, "Arm", 1)).unwrap();
        // But it may not join a parent that already has an "Arm".
        assert_eq!(
            scene.reparent_object(
                ObjectId::new(5),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal
            ),
            Err(SceneError::DuplicateName)
        );
        assert_eq!(scene.object(ObjectId::new(5)).unwrap().parent(), None);
        // The same name may coexist under a different parent.
        scene
            .reparent_object(
                ObjectId::new(5),
                Some(ObjectId::new(4)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        assert_eq!(
            scene.object(ObjectId::new(5)).unwrap().parent(),
            Some(ObjectId::new(4))
        );
    }

    #[test]
    fn renames_stay_sibling_unique_and_may_keep_their_own_name() {
        let mut scene = scene();
        scene.create_object(object(2, "Body", 1)).unwrap();
        scene.create_object(object(3, "Arm", 1)).unwrap();

        // Keeping your own name is allowed.
        scene.rename_object(ObjectId::new(3), "Arm").unwrap();
        // A sibling's name is not.
        assert_eq!(
            scene.rename_object(ObjectId::new(3), "Body"),
            Err(SceneError::DuplicateName)
        );
        assert_eq!(scene.object(ObjectId::new(3)).unwrap().name(), "Arm");
        assert_eq!(
            scene.rename_object(ObjectId::new(3), "   "),
            Err(SceneError::InvalidName)
        );
        assert_eq!(
            scene.rename_object(ObjectId::new(99), "Ghost"),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );

        // Once the object moves, the former sibling's name becomes free.
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        scene.rename_object(ObjectId::new(3), "Body").unwrap();
        assert_eq!(scene.object(ObjectId::new(3)).unwrap().name(), "Body");
    }

    #[test]
    fn keep_world_reparent_survives_a_round_trip_through_the_root() {
        let mut scene = scene();
        let mut parent = object(2, "Parent", 1);
        parent.set_local_transform(
            scale_uniform(2.0)
                .concat(rotate_z_90())
                .unwrap()
                .concat(Transform::translation(10.0, 0.0, 0.0).unwrap())
                .unwrap(),
        );
        scene.create_object(parent).unwrap();
        let mut child = object(3, "Child", 1);
        let child_local = Transform::translation(3.0, 0.0, 1.0).unwrap();
        child.set_local_transform(child_local);
        scene.create_object(child).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();

        // Unparenting keeps the world transform: it becomes the local one.
        let world = scene.world_transform(ObjectId::new(3)).unwrap();
        scene
            .reparent_object(ObjectId::new(3), None, ReparentMode::KeepWorld)
            .unwrap();
        assert_transform_close(
            scene.object(ObjectId::new(3)).unwrap().local_transform(),
            world,
        );
        assert_point_close(translation_of(world), [0.0, 26.0, 2.0]);

        // Re-parenting compensates back to the original local channels.
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepWorld,
            )
            .unwrap();
        assert_transform_close(
            scene.object(ObjectId::new(3)).unwrap().local_transform(),
            child_local,
        );
    }

    #[test]
    fn keep_world_reparent_compensates_the_whole_ancestor_chain() {
        let mut scene = scene();
        let mut grand = object(2, "Grand", 1);
        grand.set_local_transform(Transform::translation(1.0, 0.0, 0.0).unwrap());
        scene.create_object(grand).unwrap();
        let mut parent = object(3, "Parent", 1);
        parent.set_local_transform(Transform::translation(2.0, 0.0, 0.0).unwrap());
        scene.create_object(parent).unwrap();
        let mut child = object(4, "Child", 1);
        child.set_local_transform(Transform::translation(0.0, 3.0, 0.0).unwrap());
        scene.create_object(child).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        scene
            .reparent_object(
                ObjectId::new(4),
                Some(ObjectId::new(3)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        assert_point_close(
            translation_of(scene.world_transform(ObjectId::new(4)).unwrap()),
            [3.0, 3.0, 0.0],
        );

        scene
            .reparent_object(
                ObjectId::new(4),
                Some(ObjectId::new(2)),
                ReparentMode::KeepWorld,
            )
            .unwrap();
        let child = scene.object(ObjectId::new(4)).unwrap();
        assert_eq!(child.parent(), Some(ObjectId::new(2)));
        assert_point_close(translation_of(child.local_transform()), [2.0, 3.0, 0.0]);
        assert_point_close(
            translation_of(scene.world_transform(ObjectId::new(4)).unwrap()),
            [3.0, 3.0, 0.0],
        );
    }

    #[test]
    fn keep_local_reparent_moves_the_world_with_the_new_parent() {
        let mut scene = scene();
        let mut anchor = object(2, "Anchor", 1);
        anchor.set_local_transform(Transform::translation(10.0, 0.0, 0.0).unwrap());
        scene.create_object(anchor).unwrap();
        let mut child = object(3, "Child", 1);
        child.set_local_transform(Transform::translation(1.0, 0.0, 0.0).unwrap());
        scene.create_object(child).unwrap();

        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        let child = scene.object(ObjectId::new(3)).unwrap();
        assert_transform_close(
            child.local_transform(),
            Transform::translation(1.0, 0.0, 0.0).unwrap(),
        );
        assert_point_close(
            translation_of(scene.world_transform(ObjectId::new(3)).unwrap()),
            [11.0, 0.0, 0.0],
        );
    }

    #[test]
    fn reparent_rejects_cycles_at_every_depth_and_keeps_state() {
        let mut scene = scene();
        scene.create_object(object(2, "A", 1)).unwrap();
        scene.create_object(object(3, "B", 1)).unwrap();
        scene.create_object(object(4, "C", 1)).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        scene
            .reparent_object(
                ObjectId::new(4),
                Some(ObjectId::new(3)),
                ReparentMode::KeepLocal,
            )
            .unwrap();

        // A -> B -> C: re-parenting A under itself, its child or its
        // grandchild all close a cycle and must change nothing.
        for target in [ObjectId::new(2), ObjectId::new(3), ObjectId::new(4)] {
            assert_eq!(
                scene.reparent_object(ObjectId::new(2), Some(target), ReparentMode::KeepLocal),
                Err(SceneError::HierarchyCycle)
            );
        }
        assert_eq!(scene.object(ObjectId::new(2)).unwrap().parent(), None);
        assert_eq!(
            scene.object(ObjectId::new(3)).unwrap().parent(),
            Some(ObjectId::new(2))
        );
        assert_eq!(
            scene.object(ObjectId::new(4)).unwrap().parent(),
            Some(ObjectId::new(3))
        );
    }

    #[test]
    fn reparent_reports_missing_objects_and_leaves_the_scene_untouched() {
        let mut scene = scene();
        scene.create_object(object(2, "A", 1)).unwrap();
        scene.create_object(object(3, "B", 1)).unwrap();
        let before = scene.object(ObjectId::new(3)).unwrap().clone();

        assert_eq!(
            scene.reparent_object(
                ObjectId::new(99),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal
            ),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
        assert_eq!(
            scene.reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(99)),
                ReparentMode::KeepWorld
            ),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
        assert_eq!(
            scene.world_transform(ObjectId::new(99)),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
        assert_eq!(scene.object(ObjectId::new(3)).unwrap(), &before);
    }

    #[test]
    fn reparenting_to_the_current_parent_is_a_no_op() {
        let mut scene = scene();
        scene.create_object(object(2, "Parent", 1)).unwrap();
        let mut child = object(3, "Child", 1);
        child.set_local_transform(Transform::translation(7.0, 0.0, 0.0).unwrap());
        scene.create_object(child).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        let before = scene.object(ObjectId::new(3)).unwrap().clone();

        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepWorld,
            )
            .unwrap();
        assert_eq!(scene.object(ObjectId::new(3)).unwrap(), &before);
    }

    #[test]
    fn keep_world_reparent_rejects_parents_with_singular_worlds() {
        let mut scene = scene();
        let mut singular = object(2, "Singular", 1);
        singular.set_local_transform(
            Transform::from_rows([
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
            ])
            .unwrap(),
        );
        scene.create_object(singular).unwrap();
        let mut middle = object(3, "Middle", 1);
        middle.set_local_transform(Transform::translation(1.0, 0.0, 0.0).unwrap());
        scene.create_object(middle).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        scene.create_object(object(4, "Mover", 1)).unwrap();

        // The parent's own transform is regular, but its world is collapsed
        // by an ancestor, so the compensation has no inverse to use.
        assert_eq!(
            scene.reparent_object(
                ObjectId::new(4),
                Some(ObjectId::new(3)),
                ReparentMode::KeepWorld
            ),
            Err(SceneError::SingularTransform)
        );
        assert_eq!(scene.object(ObjectId::new(4)).unwrap().parent(), None);
    }

    #[test]
    fn objects_keep_exactly_one_existing_layer_across_edits() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(LayerId::new(2), "Work", Some(LayerId::new(1))))
            .unwrap();
        scene.create_object(object(2, "Body", 1)).unwrap();
        scene.create_object(object(3, "Arm", 1)).unwrap();
        scene
            .reparent_object(
                ObjectId::new(3),
                Some(ObjectId::new(2)),
                ReparentMode::KeepLocal,
            )
            .unwrap();
        scene.rename_object(ObjectId::new(3), "Elbow").unwrap();
        assert_every_object_has_existing_layer(&scene);

        scene
            .set_object_layer(ObjectId::new(3), LayerId::new(2))
            .unwrap();
        assert_eq!(
            scene.object(ObjectId::new(3)).unwrap().layer(),
            LayerId::new(2)
        );

        // A missing layer or object is refused and the old layer stays.
        assert_eq!(
            scene.set_object_layer(ObjectId::new(3), LayerId::new(99)),
            Err(SceneError::MissingLayer(LayerId::new(99)))
        );
        assert_eq!(
            scene.set_object_layer(ObjectId::new(99), LayerId::new(2)),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
        assert_eq!(
            scene.object(ObjectId::new(3)).unwrap().layer(),
            LayerId::new(2)
        );

        // Renames and re-parents never disturb the layer.
        scene
            .reparent_object(ObjectId::new(3), None, ReparentMode::KeepLocal)
            .unwrap();
        scene.rename_object(ObjectId::new(3), "Armature").unwrap();
        assert_eq!(
            scene.object(ObjectId::new(3)).unwrap().layer(),
            LayerId::new(2)
        );
        assert_every_object_has_existing_layer(&scene);
    }

    #[test]
    fn restrictive_layer_flags_combine_across_the_chain() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(LayerId::new(2), "Mid", Some(LayerId::new(1))))
            .unwrap();
        scene
            .add_layer(Layer::new(LayerId::new(3), "Leaf", Some(LayerId::new(2))))
            .unwrap();
        scene.create_object(object(2, "Part", 3)).unwrap();

        scene
            .set_layer_flags(
                LayerId::new(1),
                LayerFlags {
                    renderable: false,
                    ..LayerFlags::default()
                },
            )
            .unwrap();
        scene
            .set_layer_flags(
                LayerId::new(2),
                LayerFlags {
                    selectable: false,
                    ..LayerFlags::default()
                },
            )
            .unwrap();

        let effective = scene.effective_layer_flags(LayerId::new(3)).unwrap();
        assert!(!effective.renderable);
        assert!(!effective.selectable);
        assert!(effective.visible);
        assert!(!scene.is_object_renderable(ObjectId::new(2)).unwrap());
        assert!(!scene.is_object_selectable(ObjectId::new(2)).unwrap());
        assert!(scene.is_object_visible(ObjectId::new(2)).unwrap());
        assert_eq!(
            scene.effective_layer_flags(LayerId::new(99)),
            Err(SceneError::MissingLayer(LayerId::new(99)))
        );

        // The object's own switch applies on top of the inherited flags.
        scene
            .object_mut(ObjectId::new(2))
            .unwrap()
            .set_visible(false);
        assert!(!scene.is_object_visible(ObjectId::new(2)).unwrap());
    }

    #[test]
    fn display_mode_inherits_until_a_deeper_layer_overrides_it() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(
                LayerId::new(2),
                "Reference",
                Some(LayerId::new(1)),
            ))
            .unwrap();
        scene
            .set_layer_flags(
                LayerId::new(2),
                LayerFlags {
                    display_mode: DisplayMode::Reference,
                    ..LayerFlags::default()
                },
            )
            .unwrap();
        scene
            .add_layer(Layer::new(LayerId::new(3), "Detail", Some(LayerId::new(2))))
            .unwrap();

        // A child left in Normal mode still shows the inherited mode.
        assert_eq!(
            scene
                .effective_layer_flags(LayerId::new(3))
                .unwrap()
                .display_mode,
            DisplayMode::Reference
        );
        // A deeper explicit mode overrides the inherited one.
        scene
            .set_layer_flags(
                LayerId::new(3),
                LayerFlags {
                    display_mode: DisplayMode::Wire,
                    ..LayerFlags::default()
                },
            )
            .unwrap();
        assert_eq!(
            scene
                .effective_layer_flags(LayerId::new(3))
                .unwrap()
                .display_mode,
            DisplayMode::Wire
        );
    }

    #[test]
    fn parent_layer_visibility_restricts_descendants_two_levels_deep() {
        let mut scene = scene();
        scene
            .add_layer(Layer::new(LayerId::new(2), "Hidden", Some(LayerId::new(1))))
            .unwrap();
        scene
            .set_layer_flags(
                LayerId::new(2),
                LayerFlags {
                    visible: false,
                    ..LayerFlags::default()
                },
            )
            .unwrap();
        scene
            .add_layer(Layer::new(LayerId::new(3), "Detail", Some(LayerId::new(2))))
            .unwrap();
        scene.create_object(object(2, "Part", 3)).unwrap();

        assert!(!scene.is_object_visible(ObjectId::new(2)).unwrap());
        assert!(!scene.is_object_selectable(ObjectId::new(2)).unwrap());
        assert!(scene.is_object_renderable(ObjectId::new(2)).unwrap());
        assert!(
            scene
                .effective_layer_flags(LayerId::new(1))
                .unwrap()
                .visible
        );
    }

    #[test]
    fn component_selection_sets_bind_to_component_ids() {
        let mut scene = scene();
        scene
            .create_object(SceneObject::new(
                ObjectId::new(2),
                "Mesh",
                ObjectKind::Mesh,
                Some(ObjectDataId::new(7)),
                LayerId::new(1),
            ))
            .unwrap();
        scene
            .add_selection_set(SelectionSet::components(
                SelectionSetId::new(3),
                "Corners",
                ObjectId::new(2),
                BTreeSet::from([ComponentId::new(90), ComponentId::new(41)]),
            ))
            .unwrap();
        let SelectionSetMembers::Components {
            object: object_id,
            components,
        } = scene.selection_sets()[&SelectionSetId::new(3)].members()
        else {
            panic!("expected component members");
        };
        assert_eq!(object_id, &ObjectId::new(2));
        // The set stores the component identifiers themselves, ordered.
        assert_eq!(
            components,
            &BTreeSet::from([ComponentId::new(41), ComponentId::new(90)])
        );

        // A second set on the same object holds its own components.
        scene
            .add_selection_set(SelectionSet::components(
                SelectionSetId::new(4),
                "Seams",
                ObjectId::new(2),
                BTreeSet::from([ComponentId::new(7)]),
            ))
            .unwrap();
        let SelectionSetMembers::Components { components, .. } =
            scene.selection_sets()[&SelectionSetId::new(4)].members()
        else {
            panic!("expected component members");
        };
        assert_eq!(components, &BTreeSet::from([ComponentId::new(7)]));
    }

    #[test]
    fn component_selection_sets_require_a_mesh_object() {
        let mut scene = scene();
        scene
            .create_object(SceneObject::new(
                ObjectId::new(2),
                "Subdiv",
                ObjectKind::SubdivisionMesh,
                None,
                LayerId::new(1),
            ))
            .unwrap();
        scene.create_object(object(3, "Empty", 1)).unwrap();
        let corners = BTreeSet::from([ComponentId::new(1)]);

        scene
            .add_selection_set(SelectionSet::components(
                SelectionSetId::new(4),
                "Subdiv corners",
                ObjectId::new(2),
                corners.clone(),
            ))
            .unwrap();
        assert_eq!(
            scene.add_selection_set(SelectionSet::components(
                SelectionSetId::new(5),
                "Empty corners",
                ObjectId::new(3),
                corners,
            )),
            Err(SceneError::SelectionSetRequiresMesh)
        );
        assert_eq!(
            scene.add_selection_set(SelectionSet::components(
                SelectionSetId::new(5),
                "Ghost corners",
                ObjectId::new(99),
                BTreeSet::new(),
            )),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
    }

    #[test]
    fn object_selection_sets_validate_ids_names_and_members() {
        let mut scene = scene();
        scene.create_object(object(2, "Body", 1)).unwrap();
        scene
            .add_selection_set(SelectionSet::objects(
                SelectionSetId::new(3),
                "Set",
                BTreeSet::from([ObjectId::new(2)]),
            ))
            .unwrap();

        assert_eq!(
            scene.add_selection_set(SelectionSet::objects(
                SelectionSetId::new(3),
                "Other",
                BTreeSet::from([ObjectId::new(2)]),
            )),
            Err(SceneError::DuplicateId)
        );
        assert_eq!(
            scene.add_selection_set(SelectionSet::objects(
                SelectionSetId::new(4),
                "Set",
                BTreeSet::from([ObjectId::new(2)]),
            )),
            Err(SceneError::DuplicateName)
        );
        assert_eq!(
            scene.add_selection_set(SelectionSet::objects(
                SelectionSetId::new(4),
                "   ",
                BTreeSet::from([ObjectId::new(2)]),
            )),
            Err(SceneError::InvalidName)
        );
        assert_eq!(
            scene.add_selection_set(SelectionSet::objects(
                SelectionSetId::new(4),
                "Ghost set",
                BTreeSet::from([ObjectId::new(99)]),
            )),
            Err(SceneError::MissingObject(ObjectId::new(99)))
        );
        let SelectionSetMembers::Objects(members) =
            scene.selection_sets()[&SelectionSetId::new(3)].members()
        else {
            panic!("expected object members");
        };
        assert_eq!(members, &BTreeSet::from([ObjectId::new(2)]));
    }
}
