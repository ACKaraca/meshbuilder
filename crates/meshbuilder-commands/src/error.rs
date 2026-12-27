//! The error codes owned by `meshbuilder-commands`. Messages are in
//! `locales/en-US/meshbuilder-commands.ftl`.

/// The error codes.
pub mod codes {
    use arc_base::{Category, ErrorCode};

    /// The command needs an object and got neither a parameter nor a selection.
    pub const NO_OBJECTS: ErrorCode = ErrorCode {
        code: "mb.cmd.no_objects",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-objects",
    };
    /// The object has no mesh to work on.
    pub const NO_MESH: ErrorCode = ErrorCode {
        code: "mb.cmd.no_mesh",
        category: Category::Conflict,
        message_id: "mb-cmd-no-mesh",
    };
    /// The command needs a component and got neither a parameter nor a picked one.
    pub const NOTHING_NAMED: ErrorCode = ErrorCode {
        code: "mb.cmd.nothing_named",
        category: Category::InvalidInput,
        message_id: "mb-cmd-nothing-named",
    };
    /// The command needs faces and got none.
    pub const NO_FACES: ErrorCode = ErrorCode {
        code: "mb.cmd.no_faces",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-faces",
    };
    /// The command needs edges and got none.
    pub const NO_EDGES: ErrorCode = ErrorCode {
        code: "mb.cmd.no_edges",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-edges",
    };
    /// The command works on one object and several are selected.
    pub const NOT_ONE_OBJECT: ErrorCode = ErrorCode {
        code: "mb.cmd.not_one_object",
        category: Category::InvalidInput,
        message_id: "mb-cmd-not-one-object",
    };
    /// The field of the argument `field` does not exist or changes only through its command.
    pub const FIELD_NOT_EDITABLE: ErrorCode = ErrorCode {
        code: "mb.cmd.field_not_editable",
        category: Category::Unsupported,
        message_id: "mb-cmd-field-not-editable",
    };
    /// The value does not fit the field of the argument `field`.
    pub const FIELD_VALUE: ErrorCode = ErrorCode {
        code: "mb.cmd.field_value",
        category: Category::InvalidInput,
        message_id: "mb-cmd-field-value",
    };
    /// The mesh was edited, so it has no settings of a shape.
    pub const SHAPE_EDITED: ErrorCode = ErrorCode {
        code: "mb.cmd.shape_edited",
        category: Category::InvalidInput,
        message_id: "mb-cmd-shape-edited",
    };
    /// The object has no modifier at the wanted place.
    pub const NO_MODIFIER: ErrorCode = ErrorCode {
        code: "mb.cmd.no_modifier",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-modifier",
    };
    /// The command needs a second object.
    pub const NO_OTHER_OBJECT: ErrorCode = ErrorCode {
        code: "mb.cmd.no_other_object",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-other-object",
    };
    /// The mesh would not come apart.
    pub const ONE_PART: ErrorCode = ErrorCode {
        code: "mb.cmd.one_part",
        category: Category::Conflict,
        message_id: "mb-cmd-one-part",
    };
    /// The mesh has more parts than the argument `max`.
    pub const TOO_MANY_PARTS: ErrorCode = ErrorCode {
        code: "mb.cmd.too_many_parts",
        category: Category::LimitExceeded,
        message_id: "mb-cmd-too-many-parts",
    };
    /// No object has a key at the wanted frames.
    pub const NO_KEYS: ErrorCode = ErrorCode {
        code: "mb.cmd.no_keys",
        category: Category::NotFound,
        message_id: "mb-cmd-no-keys",
    };
    /// The object has no path to follow.
    pub const NO_PATH: ErrorCode = ErrorCode {
        code: "mb.cmd.no_path",
        category: Category::InvalidInput,
        message_id: "mb-cmd-no-path",
    };

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[
        NO_OBJECTS,
        NO_MESH,
        NOTHING_NAMED,
        NO_FACES,
        NO_EDGES,
        NOT_ONE_OBJECT,
        FIELD_NOT_EDITABLE,
        FIELD_VALUE,
        SHAPE_EDITED,
        NO_MODIFIER,
        NO_OTHER_OBJECT,
        ONE_PART,
        TOO_MANY_PARTS,
        NO_KEYS,
        NO_PATH,
    ];
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
