//! The error codes owned by `meshbuilder-model`. Messages are in
//! `locales/en-US/meshbuilder-model.ftl`.

/// The error codes.
pub mod codes {
    use arc_base::{Category, ErrorCode};

    /// A polygon mesh breaks a rule of its structure; the detail `reason` names the rule.
    pub const MESH_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.mesh_invalid",
        category: Category::CorruptData,
        message_id: "mb-model-mesh-invalid",
    };
    /// A mesh has more vertices, faces or corners than the limits allow.
    pub const LIMIT_EXCEEDED: ErrorCode = ErrorCode {
        code: "mb.model.limit_exceeded",
        category: Category::LimitExceeded,
        message_id: "mb-model-limit-exceeded",
    };
    /// No free component identifier was found for a new component.
    pub const IDS_EXHAUSTED: ErrorCode = ErrorCode {
        code: "mb.model.ids_exhausted",
        category: Category::FailedOperation,
        message_id: "mb-model-ids-exhausted",
    };
    /// A text is no component identifier.
    pub const COMPONENT_ID_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.component_id_invalid",
        category: Category::InvalidInput,
        message_id: "mb-model-component-id-invalid",
    };
    /// The mesh has no vertex with the identifier of the argument `vertex`.
    pub const VERTEX_NOT_FOUND: ErrorCode = ErrorCode {
        code: "mb.model.vertex_not_found",
        category: Category::NotFound,
        message_id: "mb-model-vertex-not-found",
    };
    /// No edge joins the two vertices of the argument `edge`.
    pub const EDGE_NOT_FOUND: ErrorCode = ErrorCode {
        code: "mb.model.edge_not_found",
        category: Category::NotFound,
        message_id: "mb-model-edge-not-found",
    };
    /// The operation would leave no face.
    pub const MESH_EMPTY: ErrorCode = ErrorCode {
        code: "mb.model.mesh_empty",
        category: Category::InvalidInput,
        message_id: "mb-model-mesh-empty",
    };
    /// A merge needs two vertices.
    pub const MERGE_TOO_FEW: ErrorCode = ErrorCode {
        code: "mb.model.merge_too_few",
        category: Category::InvalidInput,
        message_id: "mb-model-merge-too-few",
    };
    /// The place on an edge is not between its ends.
    pub const FACTOR_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.factor_invalid",
        category: Category::InvalidInput,
        message_id: "mb-model-factor-invalid",
    };
    /// No face beside the edge has four corners.
    pub const LOOP_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.loop_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-loop-unavailable",
    };
    /// The mesh has no face with the identifier of the argument `face`.
    pub const FACE_NOT_FOUND: ErrorCode = ErrorCode {
        code: "mb.model.face_not_found",
        category: Category::NotFound,
        message_id: "mb-model-face-not-found",
    };
    /// The face of the argument `face` has no usable normal or corner.
    pub const FACE_DEGENERATE: ErrorCode = ErrorCode {
        code: "mb.model.face_degenerate",
        category: Category::FailedOperation,
        message_id: "mb-model-face-degenerate",
    };
    /// A distance is not finite or is shorter than the linear tolerance.
    pub const DISTANCE_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.distance_invalid",
        category: Category::InvalidInput,
        message_id: "mb-model-distance-invalid",
    };
    /// The inset distance leaves nothing of the face of the argument `face`.
    pub const INSET_TOO_LARGE: ErrorCode = ErrorCode {
        code: "mb.model.inset_too_large",
        category: Category::InvalidInput,
        message_id: "mb-model-inset-too-large",
    };
    /// The fields of a mesh do not fit its shape: a primitive has exactly the parameters of its
    /// shape, an edited mesh has geometry and no parameters.
    pub const SHAPE_FIELDS: ErrorCode = ErrorCode {
        code: "mb.model.shape_fields",
        category: Category::InvalidInput,
        message_id: "mb-model-shape-fields",
    };
    /// A scale factor is closer to zero than the linear tolerance.
    pub const SCALE_ZERO: ErrorCode = ErrorCode {
        code: "mb.model.scale_zero",
        category: Category::InvalidInput,
        message_id: "mb-model-scale-zero",
    };
    /// A placement is outside the range of numbers.
    pub const TRANSFORM_OUT_OF_RANGE: ErrorCode = ErrorCode {
        code: "mb.model.transform_out_of_range",
        category: Category::FailedOperation,
        message_id: "mb-model-transform-out-of-range",
    };
    /// A placement needs shear, which translation, rotation and scale cannot express.
    pub const TRANSFORM_SHEARED: ErrorCode = ErrorCode {
        code: "mb.model.transform_sheared",
        category: Category::Unsupported,
        message_id: "mb-model-transform-sheared",
    };
    /// The parents of an object form a cycle.
    pub const HIERARCHY_CYCLE: ErrorCode = ErrorCode {
        code: "mb.model.hierarchy_cycle",
        category: Category::Conflict,
        message_id: "mb-model-hierarchy-cycle",
    };
    /// The hierarchy is deeper than the argument `max`.
    pub const HIERARCHY_TOO_DEEP: ErrorCode = ErrorCode {
        code: "mb.model.hierarchy_too_deep",
        category: Category::LimitExceeded,
        message_id: "mb-model-hierarchy-too-deep",
    };
    /// The named object is no scene object, or no mesh where one is needed.
    pub const WRONG_TYPE: ErrorCode = ErrorCode {
        code: "mb.model.wrong_type",
        category: Category::InvalidInput,
        message_id: "mb-model-wrong-type",
    };

    /// The setting of the argument `field` is outside its range.
    pub const SETTING_RANGE: ErrorCode = ErrorCode {
        code: "mb.model.setting_range",
        category: Category::InvalidInput,
        message_id: "mb-model-setting-range",
    };
    /// A text of a field is not the settings it should hold.
    pub const SETTINGS_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.settings_invalid",
        category: Category::CorruptData,
        message_id: "mb-model-settings-invalid",
    };
    /// The faces have no texture coordinates to move or pack.
    pub const UV_MISSING: ErrorCode = ErrorCode {
        code: "mb.model.uv_missing",
        category: Category::InvalidInput,
        message_id: "mb-model-uv-missing",
    };
    /// A modifier that needs another object has none.
    pub const MODIFIER_TARGET: ErrorCode = ErrorCode {
        code: "mb.model.modifier_target",
        category: Category::InvalidInput,
        message_id: "mb-model-modifier-target",
    };
    /// The object a modifier refers to does not exist any more or has no usable mesh.
    pub const MODIFIER_TARGET_MISSING: ErrorCode = ErrorCode {
        code: "mb.model.modifier_target_missing",
        category: Category::NotFound,
        message_id: "mb-model-modifier-target-missing",
    };
    /// The objects modifiers refer to form a circle, or a chain longer than the argument `max`.
    pub const MODIFIER_CYCLE: ErrorCode = ErrorCode {
        code: "mb.model.modifier_cycle",
        category: Category::Conflict,
        message_id: "mb-model-modifier-cycle",
    };
    /// The mesh has no size along the axis of a modifier.
    pub const MODIFIER_FLAT: ErrorCode = ErrorCode {
        code: "mb.model.modifier_flat",
        category: Category::InvalidInput,
        message_id: "mb-model-modifier-flat",
    };
    /// A body to combine is not closed.
    pub const BOOLEAN_OPEN: ErrorCode = ErrorCode {
        code: "mb.model.boolean_open",
        category: Category::InvalidInput,
        message_id: "mb-model-boolean-open",
    };
    /// Two bodies touch in a way that cannot be computed.
    pub const BOOLEAN_FAILED: ErrorCode = ErrorCode {
        code: "mb.model.boolean_failed",
        category: Category::FailedOperation,
        message_id: "mb-model-boolean-failed",
    };
    /// The surface to sweep has no border.
    pub const PROFILE_CLOSED: ErrorCode = ErrorCode {
        code: "mb.model.profile_closed",
        category: Category::InvalidInput,
        message_id: "mb-model-profile-closed",
    };
    /// The surface to sweep lies along the way of the sweep.
    pub const PROFILE_FLAT: ErrorCode = ErrorCode {
        code: "mb.model.profile_flat",
        category: Category::InvalidInput,
        message_id: "mb-model-profile-flat",
    };
    /// An edge of more than two faces, or of two that look in opposite directions, is in the way.
    pub const EDGE_SHARED: ErrorCode = ErrorCode {
        code: "mb.model.edge_shared",
        category: Category::InvalidInput,
        message_id: "mb-model-edge-shared",
    };
    /// No picked edge lies between two faces.
    pub const BEVEL_BORDER: ErrorCode = ErrorCode {
        code: "mb.model.bevel_border",
        category: Category::InvalidInput,
        message_id: "mb-model-bevel-border",
    };
    /// What is picked are not two separate groups of faces or rows of border edges.
    pub const BRIDGE_LOOPS: ErrorCode = ErrorCode {
        code: "mb.model.bridge_loops",
        category: Category::InvalidInput,
        message_id: "mb-model-bridge-loops",
    };
    /// The bridge would run along edges that already have two faces.
    pub const BRIDGE_TOUCHES: ErrorCode = ErrorCode {
        code: "mb.model.bridge_touches",
        category: Category::InvalidInput,
        message_id: "mb-model-bridge-touches",
    };
    /// There is no hole at what is picked.
    pub const NO_HOLE: ErrorCode = ErrorCode {
        code: "mb.model.no_hole",
        category: Category::InvalidInput,
        message_id: "mb-model-no-hole",
    };
    /// The plane cuts no face.
    pub const SLICE_MISSES: ErrorCode = ErrorCode {
        code: "mb.model.slice_misses",
        category: Category::InvalidInput,
        message_id: "mb-model-slice-misses",
    };
    /// A knife path has fewer than two points or too many.
    pub const KNIFE_POINTS: ErrorCode = ErrorCode {
        code: "mb.model.knife_points",
        category: Category::InvalidInput,
        message_id: "mb-model-knife-points",
    };
    /// The point of the path with the number in the argument `point` is not on the mesh.
    pub const KNIFE_OFF_MESH: ErrorCode = ErrorCode {
        code: "mb.model.knife_off_mesh",
        category: Category::InvalidInput,
        message_id: "mb-model-knife-off-mesh",
    };
    /// The part of the path from the point in the argument `point` leaves its face or crosses the path.
    pub const KNIFE_BLOCKED: ErrorCode = ErrorCode {
        code: "mb.model.knife_blocked",
        category: Category::InvalidInput,
        message_id: "mb-model-knife-blocked",
    };

    /// The request would change nothing.
    pub const NOTHING_TO_CHANGE: ErrorCode = ErrorCode {
        code: "mb.model.nothing_to_change",
        category: Category::InvalidInput,
        message_id: "mb-model-nothing-to-change",
    };
    /// The faces around what is picked do not join into one polygon.
    pub const DISSOLVE_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.dissolve_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-dissolve-unavailable",
    };
    /// No picked edge has a face on both sides.
    pub const RIP_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.rip_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-rip-unavailable",
    };
    /// No picked edge lies between two faces that it can turn in.
    pub const SPIN_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.spin_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-spin-unavailable",
    };
    /// No face has two picked vertices that an edge inside it can join.
    pub const CONNECT_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.connect_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-connect-unavailable",
    };
    /// The picked edges have no neighboring edges to slide along.
    pub const SLIDE_UNAVAILABLE: ErrorCode = ErrorCode {
        code: "mb.model.slide_unavailable",
        category: Category::InvalidInput,
        message_id: "mb-model-slide-unavailable",
    };

    /// The setting or sample value of a brush in the argument `setting` is out of its range.
    pub const BRUSH_INVALID: ErrorCode = ErrorCode {
        code: "mb.model.brush_invalid",
        category: Category::InvalidInput,
        message_id: "mb-model-brush-invalid",
    };
    /// A stroke moved no vertex.
    pub const BRUSH_MISSES: ErrorCode = ErrorCode {
        code: "mb.model.brush_misses",
        category: Category::InvalidInput,
        message_id: "mb-model-brush-misses",
    };
    /// The object is no camera.
    pub const NO_CAMERA: ErrorCode = ErrorCode {
        code: "mb.model.no_camera",
        category: Category::InvalidInput,
        message_id: "mb-model-no-camera",
    };
    /// The vertices are equally far from their middle already, as the corners of a box are.
    pub const ALREADY_ROUND: ErrorCode = ErrorCode {
        code: "mb.model.already_round",
        category: Category::InvalidInput,
        message_id: "mb-model-already-round",
    };

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[
        MESH_INVALID,
        LIMIT_EXCEEDED,
        IDS_EXHAUSTED,
        COMPONENT_ID_INVALID,
        VERTEX_NOT_FOUND,
        EDGE_NOT_FOUND,
        MESH_EMPTY,
        MERGE_TOO_FEW,
        FACTOR_INVALID,
        LOOP_UNAVAILABLE,
        FACE_NOT_FOUND,
        FACE_DEGENERATE,
        DISTANCE_INVALID,
        INSET_TOO_LARGE,
        SHAPE_FIELDS,
        SCALE_ZERO,
        TRANSFORM_OUT_OF_RANGE,
        TRANSFORM_SHEARED,
        HIERARCHY_CYCLE,
        HIERARCHY_TOO_DEEP,
        WRONG_TYPE,
        SETTING_RANGE,
        SETTINGS_INVALID,
        UV_MISSING,
        MODIFIER_TARGET,
        MODIFIER_TARGET_MISSING,
        MODIFIER_CYCLE,
        MODIFIER_FLAT,
        BOOLEAN_OPEN,
        BOOLEAN_FAILED,
        PROFILE_CLOSED,
        PROFILE_FLAT,
        EDGE_SHARED,
        BEVEL_BORDER,
        BRIDGE_LOOPS,
        BRIDGE_TOUCHES,
        NO_HOLE,
        SLICE_MISSES,
        KNIFE_POINTS,
        KNIFE_OFF_MESH,
        KNIFE_BLOCKED,
        NOTHING_TO_CHANGE,
        DISSOLVE_UNAVAILABLE,
        RIP_UNAVAILABLE,
        SPIN_UNAVAILABLE,
        CONNECT_UNAVAILABLE,
        SLIDE_UNAVAILABLE,
        BRUSH_INVALID,
        BRUSH_MISSES,
        NO_CAMERA,
        ALREADY_ROUND,
    ];
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
