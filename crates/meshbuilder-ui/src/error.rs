//! The error codes owned by `meshbuilder-ui`. Messages are in
//! `locales/en-US/meshbuilder-ui.ftl`.

/// The error codes.
pub mod codes {
    use arc_base::{Category, ErrorCode};

    /// A face command was started in a component mode without a picked face.
    pub const NO_FACES: ErrorCode = ErrorCode {
        code: "mb.ui.no_faces",
        category: Category::InvalidInput,
        message_id: "mb-ui-no-faces",
    };
    /// The move command was started in a component mode without a picked component.
    pub const NO_COMPONENTS: ErrorCode = ErrorCode {
        code: "mb.ui.no_components",
        category: Category::InvalidInput,
        message_id: "mb-ui-no-components",
    };

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[NO_FACES, NO_COMPONENTS];
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
