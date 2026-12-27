//! The MeshBuilder desktop application (wiring only): the MeshBuilder types and commands in the
//! windowed shell of `arc-app`, with a viewport that draws every scene object. The binary builds
//! this product and starts the event loop; tests drive the same product headless.

use std::sync::Arc;

use arc_app::commands as app;
use arc_app::product::{
    Entry, Extractor, FileType, PathDialog, PathFilter, PathMode, Product, ProductBuilder,
};
use arc_app::shell::{self, CommandLinePanel, InitialView, ShellConfig, ToolItem, ViewportPanel};
use arc_base::{Error, Result};
use arc_command::Clock;
use arc_doc::package::LockOwner;
use arc_gpu::extract::Extractor as Extract;
use arc_ui::{Axis, Binding, Dock, DockLayout, Menu, MenuItem};
use meshbuilder_commands::mesh::{EXTRUDE, INSET, LOOP, MERGE, SUBDIVIDE};
use meshbuilder_commands::object::{CREATE, DELETE, DUPLICATE};
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_model::scene::OBJECT;
use meshbuilder_ui::interaction::MeshInteraction;
use meshbuilder_ui::live::Live;
use meshbuilder_ui::panels::{OutlinerPanel, PropertiesPanel};

pub mod extract;
pub use meshbuilder_ui::shade;

/// The viewport panel.
pub const VIEWPORT: &str = "meshbuilder.viewport";
/// The property grid.
pub const PROPERTIES: &str = "meshbuilder.properties";
/// The list of the scene.
pub const OUTLINER: &str = "meshbuilder.outliner";
/// The command line.
pub const COMMAND_LINE: &str = "meshbuilder.command_line";

/// A message of the application.
struct Message {
    message_id: &'static str,
}

const TITLE: Message = Message {
    message_id: "mb-app-title",
};
const FILE_MESHB: Message = Message {
    message_id: "mb-app-file-meshb",
};
const PANEL_VIEWPORT: Message = Message {
    message_id: "mb-app-panel-viewport",
};
const PANEL_PROPERTIES: Message = Message {
    message_id: "mb-app-panel-properties",
};
const PANEL_OUTLINER: Message = Message {
    message_id: "mb-app-panel-outliner",
};
const PANEL_COMMAND_LINE: Message = Message {
    message_id: "mb-app-panel-command-line",
};
const TOOL_BOX: Message = Message {
    message_id: "mb-app-tool-box",
};
const TOOL_PLANE: Message = Message {
    message_id: "mb-app-tool-plane",
};
const TOOL_CYLINDER: Message = Message {
    message_id: "mb-app-tool-cylinder",
};
const TOOL_SPHERE: Message = Message {
    message_id: "mb-app-tool-sphere",
};
const TOOL_EXTRUDE: Message = Message {
    message_id: "mb-app-tool-extrude",
};
const TOOL_INSET: Message = Message {
    message_id: "mb-app-tool-inset",
};
const TOOL_SUBDIVIDE: Message = Message {
    message_id: "mb-app-tool-subdivide",
};
const TOOL_LOOP: Message = Message {
    message_id: "mb-app-tool-loop",
};
const TOOL_MERGE: Message = Message {
    message_id: "mb-app-tool-merge",
};
const TOOL_DUPLICATE: Message = Message {
    message_id: "mb-app-tool-duplicate",
};
const TOOL_DELETE: Message = Message {
    message_id: "mb-app-tool-delete",
};
const TOOL_UNDO: Message = Message {
    message_id: "mb-app-tool-undo",
};
const TOOL_REDO: Message = Message {
    message_id: "mb-app-tool-redo",
};
const TOOL_ZOOM_EXTENTS: Message = Message {
    message_id: "mb-app-tool-zoom-extents",
};
const MENU_MODEL: Message = Message {
    message_id: "mb-app-menu-model",
};
const IMPORT_TITLE: Message = Message {
    message_id: "mb-app-import-title",
};
const IMPORT_FILTER: Message = Message {
    message_id: "mb-app-import-filter",
};
const TOOL_IMPORT: Message = Message {
    message_id: "mb-app-tool-import",
};
const TOOL_EXPORT: Message = Message {
    message_id: "mb-app-tool-export",
};
const EXPORT_TITLE: Message = Message {
    message_id: "mb-app-export-title",
};
const EXPORT_FILTER_OBJ: Message = Message {
    message_id: "mb-app-export-filter-obj",
};
const EXPORT_FILTER_STL: Message = Message {
    message_id: "mb-app-export-filter-stl",
};

fn entry(
    id: &str,
    label: &Message,
    make: impl Fn() -> Box<dyn shell::Panel> + Send + Sync + 'static,
) -> Entry {
    Entry {
        id: id.into(),
        message_id: label.message_id.into(),
        factory: Arc::new(make),
    }
}

/// The product of the application: the types and commands of `meshbuilder-commands`, the shell
/// commands and settings, the `meshb` package, four panels and the extractor of scene objects.
///
/// # Errors
/// The registries' errors; none occur for this set.
pub fn product(clock: Arc<dyn Clock>, owner: LockOwner) -> Result<Product> {
    let live = Live::default();
    let mut builder = ProductBuilder::new("meshbuilder", env!("CARGO_PKG_VERSION"))
        .with_types(meshbuilder_commands::types()?)
        .with_commands(meshbuilder_commands::registry()?);
    app::register(builder.commands_mut())?;
    shell::prefs::register_settings(&mut builder)?;
    builder.package_extension("meshb");
    builder.file_type(FileType {
        extension: "meshb".into(),
        message_id: FILE_MESHB.message_id.into(),
        open: true,
        save: true,
    })?;
    builder.panel(entry(VIEWPORT, &PANEL_VIEWPORT, || {
        shell::panel(ViewportPanel::new())
    }))?;
    let shown = live.clone();
    builder.panel(entry(PROPERTIES, &PANEL_PROPERTIES, move || {
        shell::panel(PropertiesPanel::new(shown.clone()))
    }))?;
    builder.panel(entry(OUTLINER, &PANEL_OUTLINER, || {
        shell::panel(OutlinerPanel::default())
    }))?;
    builder.panel(entry(COMMAND_LINE, &PANEL_COMMAND_LINE, || {
        shell::panel(CommandLinePanel)
    }))?;
    builder.extractor(Extractor {
        id: "meshbuilder.scene".into(),
        types: vec![OBJECT.into()],
        factory: Arc::new({
            let live = live.clone();
            move || -> Extract {
                let live = live.clone();
                shell::extractor(move |snapshot, object, cancel| {
                    extract::extract(&live, snapshot, object, cancel)
                })
            }
        }),
    })?;
    builder.extraction_dependents(extract::dependents);
    let commands = meshbuilder_commands::registry()?;
    builder.interaction(move || Box::new(MeshInteraction::new(commands.clone(), live.clone())));
    let filter = |label: &Message, extension: &str| PathFilter {
        message_id: label.message_id.into(),
        extensions: vec![extension.into()],
    };
    builder.path_dialog(
        EXPORT_MESH,
        PathDialog {
            mode: PathMode::Save,
            title: EXPORT_TITLE.message_id.into(),
            filters: vec![
                filter(&EXPORT_FILTER_OBJ, "obj"),
                filter(&EXPORT_FILTER_STL, "stl"),
            ],
            default_name: Some("{document}.obj".into()),
        },
    );
    let extensions = ["obj", "stl", "ply", "glb", "gltf"];
    builder.path_dialog(
        IMPORT_MESH,
        PathDialog {
            mode: PathMode::Open,
            title: IMPORT_TITLE.message_id.into(),
            filters: vec![PathFilter {
                message_id: IMPORT_FILTER.message_id.into(),
                extensions: extensions.map(String::from).to_vec(),
            }],
            default_name: None,
        },
    );
    builder.build(clock, owner)
}

fn tabs(panel: &str) -> Dock {
    Dock::Tabs {
        tabs: vec![panel.to_owned()],
        active: 0,
    }
}

/// A button that submits `line` to the command line.
fn button(label: &Message, line: impl Into<String>) -> ToolItem {
    ToolItem::Button {
        label: label.message_id.into(),
        hint: None,
        line: line.into(),
    }
}

/// The shell configuration: the viewport in the middle, the scene list and the property grid on
/// the right, the command line below. `seed` seeds the invocations (see [`ShellConfig::seed`]).
///
/// # Errors
/// None for this layout and menu; their validation errors otherwise.
pub fn config(seed: u64) -> Result<ShellConfig> {
    let split = |axis, fraction, first, second| Dock::Split {
        axis,
        fraction,
        first: Box::new(first),
        second: Box::new(second),
    };
    let right = split(Axis::Vertical, 0.4, tabs(OUTLINER), tabs(PROPERTIES));
    let top = split(Axis::Horizontal, 0.75, tabs(VIEWPORT), right);
    let root = split(Axis::Vertical, 0.8, top, tabs(COMMAND_LINE));
    let binding = |keys: &str, command: &str| Binding {
        keys: keys.into(),
        command: command.into(),
    };
    let item = |command: &str| MenuItem::Command {
        command: command.into(),
    };
    let mut menu = shell::default_menu()?.items().to_vec();
    menu.push(MenuItem::Submenu {
        label: MENU_MODEL.message_id.into(),
        items: vec![
            item(DUPLICATE),
            item(DELETE),
            MenuItem::Separator,
            item(IMPORT_MESH),
            item(EXPORT_MESH),
        ],
    });
    Ok(ShellConfig {
        layout: DockLayout::new(root, Vec::new())?,
        menu: Menu::new(menu)?,
        bindings: vec![
            binding("Ctrl+N", app::FILE_NEW),
            binding("Ctrl+O", app::FILE_OPEN),
            binding("Ctrl+S", app::FILE_SAVE),
            binding("Ctrl+Shift+S", app::FILE_SAVE_AS),
            binding("Ctrl+D", DUPLICATE),
            binding("Delete", DELETE),
            binding("Ctrl+W", app::FILE_CLOSE),
            binding("Ctrl+Q", app::APP_QUIT),
        ],
        // Dark by default; the user's choice overrides it.
        appearance: arc_ui::Appearance {
            theme: arc_ui::ThemeId::Dark,
            ..arc_ui::Appearance::default()
        },
        toolbar: vec![
            button(&TOOL_BOX, format!("{CREATE} box")),
            button(&TOOL_PLANE, format!("{CREATE} plane")),
            button(&TOOL_CYLINDER, format!("{CREATE} cylinder")),
            button(&TOOL_SPHERE, format!("{CREATE} sphere")),
            ToolItem::Separator,
            button(&TOOL_EXTRUDE, EXTRUDE),
            button(&TOOL_INSET, INSET),
            button(&TOOL_SUBDIVIDE, SUBDIVIDE),
            button(&TOOL_LOOP, LOOP),
            button(&TOOL_MERGE, MERGE),
            ToolItem::Separator,
            button(&TOOL_DUPLICATE, DUPLICATE),
            button(&TOOL_DELETE, DELETE),
            button(&TOOL_UNDO, app::EDIT_UNDO),
            button(&TOOL_REDO, app::EDIT_REDO),
            ToolItem::Separator,
            button(&TOOL_IMPORT, IMPORT_MESH),
            button(&TOOL_EXPORT, EXPORT_MESH),
            ToolItem::Separator,
            ToolItem::ZoomExtents {
                label: TOOL_ZOOM_EXTENTS.message_id.into(),
            },
        ],
        command_tabs: Vec::new(),
        offer_contextual_tabs: false,
        quick_access: Vec::new(),
        icons: Vec::new(),
        status: Vec::new(),
        status_text: None,
        display: None,
        overlays: None,
        work_plane: None,
        initial_view: Some(InitialView {
            toward_camera: [1.0, -1.4, 0.9],
        }),
        start_title: Some(TITLE.message_id.into()),
        start_items: Vec::new(),
        seed,
    })
}

/// The languages the operating system asks for, in the order the environment names them.
#[must_use]
pub fn os_locales() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|n| std::env::var(n).ok())
        .collect()
}

/// The messages of the shell and of every MeshBuilder crate, for the requested languages.
///
/// # Errors
/// `app.locale.catalog_invalid` when a catalog does not parse.
pub fn localizer(requested: &[String]) -> Result<arc_app::locale::Localizer> {
    let mut catalogs = arc_app::locale::shell_catalogs()?;
    for (language, text) in [
        (
            "en-US",
            concat!(
                include_str!("../../../locales/en-US/meshbuilder.ftl"),
                include_str!("../../../locales/en-US/meshbuilder-commands.ftl"),
                include_str!("../../../locales/en-US/meshbuilder-io.ftl"),
                include_str!("../../../locales/en-US/meshbuilder-model.ftl"),
                include_str!("../../../locales/en-US/meshbuilder-ui.ftl"),
            ),
        ),
        (
            "tr-TR",
            concat!(
                include_str!("../../../locales/tr-TR/meshbuilder.ftl"),
                include_str!("../../../locales/tr-TR/meshbuilder-commands.ftl"),
                include_str!("../../../locales/tr-TR/meshbuilder-io.ftl"),
                include_str!("../../../locales/tr-TR/meshbuilder-model.ftl"),
                include_str!("../../../locales/tr-TR/meshbuilder-ui.ftl"),
            ),
        ),
    ] {
        catalogs.append(language, text)?;
    }
    arc_app::locale::Localizer::new(catalogs, requested)
}

/// The window title.
#[must_use]
pub fn title(localizer: &arc_app::locale::Localizer) -> String {
    localizer.format(TITLE.message_id, &[]).text
}

/// The error of a start-up step, for the report on standard error.
#[must_use]
pub fn describe(error: &Error, localizer: Option<&arc_app::locale::Localizer>) -> String {
    match localizer {
        Some(l) => format!("{}: {}", error.code(), l.format_error(error).text),
        None => error.code().to_owned(),
    }
}
