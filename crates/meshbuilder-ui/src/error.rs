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
    /// An edge command was started without a picked edge.
    pub const NO_EDGES: ErrorCode = ErrorCode {
        code: "mb.ui.no_edges",
        category: Category::InvalidInput,
        message_id: "mb-ui-no-edges",
    };
    /// A tool was started without one selected object that has a mesh.
    pub const NO_OBJECT: ErrorCode = ErrorCode {
        code: "mb.ui.no_object",
        category: Category::InvalidInput,
        message_id: "mb-ui-no-object",
    };

    /// A key was asked for without a selected object.
    pub const NOTHING_SELECTED: ErrorCode = ErrorCode {
        code: "mb.ui.nothing_selected",
        category: Category::InvalidInput,
        message_id: "mb-ui-select-first",
    };
    /// An object was to follow a path without both of them selected.
    pub const NO_PATH_PAIR: ErrorCode = ErrorCode {
        code: "mb.ui.no_path_pair",
        category: Category::InvalidInput,
        message_id: "mb-ui-no-path-pair",
    };
    /// A click of the knife hit no surface of the edited object.
    pub const CUT_OFF_SURFACE: ErrorCode = ErrorCode {
        code: "mb.ui.cut_off_surface",
        category: Category::InvalidInput,
        message_id: "mb-ui-cut-off-surface",
    };
    /// The line of the knife between two clicks leaves the surface.
    pub const CUT_LEAVES_SURFACE: ErrorCode = ErrorCode {
        code: "mb.ui.cut_leaves_surface",
        category: Category::InvalidInput,
        message_id: "mb-ui-cut-leaves-surface",
    };

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[
        NO_FACES,
        NO_COMPONENTS,
        NO_EDGES,
        NO_OBJECT,
        NOTHING_SELECTED,
        NO_PATH_PAIR,
        CUT_OFF_SURFACE,
        CUT_LEAVES_SURFACE,
    ];
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
