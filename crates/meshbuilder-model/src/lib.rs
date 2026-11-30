#![forbid(unsafe_code)]

pub mod identity;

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
}
