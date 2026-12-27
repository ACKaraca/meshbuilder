//! The format mapping of MeshBuilder: scene objects to OBJ and STL files, and
//! OBJ, STL, PLY and glTF files to scene objects ([`import`]).
//!
//! [`export_mesh`] places the mesh of every wanted object, after its modifiers, in document
//! coordinates, turns its faces into triangles and hands them to the writers of `arc-io-mesh`. What the format cannot
//! hold is counted in the loss report. The command [`EXPORT_MESH`] writes the file.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use arc_base::{Error, Limits, ObjectId, Result};
use arc_command::{CommandSpec, Context, IdParam, Permission, Registry, UndoBehavior};
use arc_doc::Snapshot;
use arc_io_common::loss::{Argument, LossItem, Outcome, Reason, Severity};
use arc_io_mesh::{Encoding, LossReport, MeshPart, MeshScene, Preserved, WriteOptions, obj, stl};
use meshbuilder_model::scene::{self, MeshData, SceneObject};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod import;

pub use import::IMPORT_MESH;

/// The identifier of the export command.
pub const EXPORT_MESH: &str = "meshbuilder.file.export_mesh";

/// The error codes owned by `meshbuilder-io`.
pub mod codes {
    use arc_base::{Category, ErrorCode};

    /// Neither the parameter nor the extension of the path names a known format.
    pub const FORMAT_UNKNOWN: ErrorCode = ErrorCode {
        code: "mb.io.format_unknown",
        category: Category::Unsupported,
        message_id: "mb-io-format-unknown",
    };
    /// No wanted object has a mesh.
    pub const NOTHING_TO_EXPORT: ErrorCode = ErrorCode {
        code: "mb.io.nothing_to_export",
        category: Category::InvalidInput,
        message_id: "mb-io-nothing-to-export",
    };
    /// Neither the parameter nor the extension of the path names a format that can be read.
    pub const IMPORT_FORMAT_UNKNOWN: ErrorCode = ErrorCode {
        code: "mb.io.import_format_unknown",
        category: Category::Unsupported,
        message_id: "mb-io-import-format-unknown",
    };
    /// The file has no faces.
    pub const NOTHING_TO_IMPORT: ErrorCode = ErrorCode {
        code: "mb.io.nothing_to_import",
        category: Category::InvalidInput,
        message_id: "mb-io-nothing-to-import",
    };
    /// The unit of the file is not a length.
    pub const UNIT_INVALID: ErrorCode = ErrorCode {
        code: "mb.io.unit_invalid",
        category: Category::InvalidInput,
        message_id: "mb-io-unit-invalid",
    };

    /// Every code of this crate.
    pub const ALL: &[ErrorCode] = &[
        FORMAT_UNKNOWN,
        NOTHING_TO_EXPORT,
        IMPORT_FORMAT_UNKNOWN,
        NOTHING_TO_IMPORT,
        UNIT_INVALID,
    ];
}

const TRIANGULATED: Reason = Reason {
    code: "mb.io.faces_triangulated",
    outcome: Outcome::Approximated,
    severity: Severity::Info,
    message_id: "mb-io-faces-triangulated",
};
const HIERARCHY_FLATTENED: Reason = Reason {
    code: "mb.io.hierarchy_flattened",
    outcome: Outcome::Dropped,
    severity: Severity::Info,
    message_id: "mb-io-hierarchy-flattened",
};
const PARAMETERS_DROPPED: Reason = Reason {
    code: "mb.io.parameters_dropped",
    outcome: Outcome::Dropped,
    severity: Severity::Info,
    message_id: "mb-io-parameters-dropped",
};
const MODIFIER_SKIPPED: Reason = Reason {
    code: "mb.io.modifier_skipped",
    outcome: Outcome::Dropped,
    severity: Severity::Warning,
    message_id: "mb-io-modifier-skipped",
};

/// The format of a mesh file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// OBJ, one object per scene object.
    Obj,
    /// Binary STL.
    Stl,
}

impl Format {
    /// The format of the file extension of `path`.
    #[must_use]
    pub fn of_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("obj") {
            Some(Self::Obj)
        } else if extension.eq_ignore_ascii_case("stl") {
            Some(Self::Stl)
        } else {
            None
        }
    }
}

/// A written mesh file.
#[derive(Debug, Clone, PartialEq)]
pub struct Export {
    /// The bytes of the file.
    pub bytes: Vec<u8>,
    /// The objects written.
    pub objects: usize,
    /// The triangles written.
    pub triangles: usize,
    /// What the format could not hold.
    pub report: LossReport,
}

/// Adds an item for `count` occurrences to `report`.
fn add_loss(report: &mut LossReport, reason: Reason, object: ObjectId, name: &str, count: usize) {
    if count == 0 {
        return;
    }
    let total = match reason.outcome {
        Outcome::Approximated => &mut report.summary.approximated,
        _ => &mut report.summary.dropped,
    };
    *total = total.saturating_add(count as u64);
    let arguments = BTreeMap::from([
        ("name".to_owned(), Argument::Text(name.to_owned())),
        (
            "count".to_owned(),
            Argument::Int(i64::try_from(count).unwrap_or(i64::MAX)),
        ),
    ]);
    if report.items.len() >= arc_io_common::loss::MAX_LOSS_ITEMS {
        report.truncated = true;
        return;
    }
    report.items.push(LossItem {
        outcome: reason.outcome,
        severity: reason.severity,
        source_id: None,
        record_kind: Some(scene::OBJECT.to_owned()),
        object_id: Some(object.to_string()),
        reason: reason.code.to_owned(),
        message_id: reason.message_id.to_owned(),
        arguments,
    });
}

/// Writes the scene objects `only`, or every one, as a file of `format`. Coordinates are meters
/// in document coordinates.
///
/// # Errors
/// `mb.io.nothing_to_export` when no wanted object has a mesh, the errors of the model for an
/// object that cannot be placed and those of the writers.
pub fn export_mesh(
    snapshot: &Snapshot,
    only: Option<&[ObjectId]>,
    format: Format,
    limits: &Limits,
) -> Result<Export> {
    let ids = match only {
        Some(ids) => ids.to_vec(),
        None => scene::objects(snapshot)?.into_keys().collect(),
    };
    let mut meshes = MeshScene::default();
    let mut losses = Vec::new();
    let mut triangles = 0_usize;
    for id in ids {
        let object = SceneObject::of(snapshot, id)?;
        let Some(mesh_id) = object.mesh else {
            continue;
        };
        let data = MeshData::of(snapshot, mesh_id, limits)?;
        let has_parameters =
            !matches!(data, MeshData::Edited(_)) || object.modifiers.iter().any(|m| m.enabled);
        let Some(drawn) = scene::evaluated(snapshot, id, limits)? else {
            continue;
        };
        let mesh = &drawn.mesh;
        let placed = mesh.to_triangles(&scene::world_matrix(snapshot, id)?, limits)?;
        triangles = triangles.saturating_add(placed.triangle_count());
        let polygons = mesh.faces().iter().filter(|(_, c)| c.len() > 3).count();
        let has_parent = !scene::ancestors(snapshot, id)?.is_empty();
        losses.push((TRIANGULATED, id, object.name.clone(), polygons));
        losses.push((
            HIERARCHY_FLATTENED,
            id,
            object.name.clone(),
            usize::from(has_parent),
        ));
        losses.push((
            PARAMETERS_DROPPED,
            id,
            object.name.clone(),
            usize::from(has_parameters),
        ));
        losses.push((
            MODIFIER_SKIPPED,
            id,
            object.name.clone(),
            drawn.problems.len(),
        ));
        meshes.meshes.push(MeshPart {
            name: object.name,
            mesh: placed,
            material: None,
            preserved: Preserved::default(),
        });
    }
    if triangles == 0 {
        return Err(Error::new(codes::NOTHING_TO_EXPORT));
    }
    let written = match format {
        Format::Obj => obj::write(&meshes, &mut WriteOptions::default())?,
        Format::Stl => stl::write(
            &meshes,
            &mut WriteOptions::with_encoding(Encoding::BinaryLittleEndian),
        )?,
    };
    let mut report = written.report;
    for (reason, id, name, count) in losses {
        add_loss(&mut report, reason, id, &name, count);
    }
    Ok(Export {
        bytes: written.bytes,
        objects: meshes.meshes.len(),
        triangles,
        report,
    })
}

/// Parameters of [`EXPORT_MESH`].
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// The file to write, inside the session's write roots; an existing file is replaced.
    #[schemars(length(min = 1, max = 4095))]
    pub path: String,
    /// The format; by default the one the extension of the path names.
    #[serde(default)]
    pub format: Option<Format>,
    /// The scene objects to write; every one when empty.
    #[serde(default)]
    #[schemars(length(max = 100_000))]
    pub objects: Vec<IdParam>,
}

/// What [`EXPORT_MESH`] returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Exported {
    /// The name of the file, without its directory.
    pub file: String,
    /// The bytes written.
    pub bytes: usize,
    /// The objects written.
    pub objects: usize,
    /// The triangles written.
    pub triangles: usize,
    /// The loss report.
    pub report: serde_json::Value,
}

/// Writes `bytes` to a new file beside `path` and puts it in the place of `path`, so a failed
/// write leaves the old file as it was.
fn replace(ctx: &mut Context<'_>, path: &Path, bytes: &[u8]) -> Result<()> {
    let io = |e| Error::new(arc_command::error::codes::PATH_IO).with_source(e);
    let temporary = path.with_file_name(format!(".meshbuilder-{:016x}.tmp", ctx.random_u64()));
    let mut file = ctx.create_new(&temporary)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(io);
    drop(file);
    let result = written.and_then(|()| ctx.replace_file(&temporary, path));
    if result.is_err() {
        // The export already failed; a temporary file that cannot be removed adds nothing.
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn export(ctx: &mut Context<'_>, p: ExportParams) -> Result<Exported> {
    ctx.checkpoint()?;
    let path = Path::new(&p.path);
    let format = p
        .format
        .or_else(|| Format::of_path(path))
        .ok_or_else(|| Error::new(codes::FORMAT_UNKNOWN))?;
    let ids: Vec<ObjectId> = p.objects.iter().map(|id| id.0).collect();
    let only = (!ids.is_empty()).then_some(ids.as_slice());
    let mut export = export_mesh(ctx.snapshot(), only, format, ctx.limits())?;
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    export.report.header.file_name = Some(file.to_string());
    export.report.header.application = Some("meshbuilder".to_owned());
    export.report.header.application_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    let report = serde_json::to_value(&export.report)
        .map_err(|e| Error::new(arc_command::error::codes::RESULT_INVALID).with_source(e))?;
    ctx.checkpoint()?;
    replace(ctx, path, &export.bytes)?;
    Ok(Exported {
        file: file.into_owned(),
        bytes: export.bytes.len(),
        objects: export.objects,
        triangles: export.triangles,
        report,
    })
}

/// A message of this crate.
struct Message {
    message_id: &'static str,
}

const LABEL: Message = Message {
    message_id: "mb-io-export-mesh",
};
const DESCRIPTION: Message = Message {
    message_id: "mb-io-export-mesh-description",
};

/// Registers [`IMPORT_MESH`] and [`EXPORT_MESH`], which has the permission classes `read` and
/// `file_write` and is not undoable.
///
/// # Errors
/// `cmd.duplicate` when the identifier is already registered.
pub fn register(registry: &mut Registry) -> Result<()> {
    import::register(registry)?;
    registry.register(
        CommandSpec::new(
            EXPORT_MESH,
            LABEL.message_id,
            DESCRIPTION.message_id,
            export,
        )
        .with_positional(["path"])
        .with_example(serde_json::json!({"path": "scene.obj"}))
        .with_undo(UndoBehavior::NotUndoable)
        .with_permissions([Permission::Read, Permission::FileWrite]),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_well_formed() {
        assert!(arc_base::error::registry_problems(super::codes::ALL).is_empty());
    }
}
