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

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[
        NO_OBJECTS,
        NO_MESH,
        NOTHING_NAMED,
        FIELD_NOT_EDITABLE,
        FIELD_VALUE,
    ];
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
