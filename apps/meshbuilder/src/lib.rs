//! The MeshBuilder desktop application (wiring only): the MeshBuilder types and commands in the
//! windowed shell of `arc-app`, with a viewport that draws every scene object. The binary builds
//! this product and starts the event loop; tests drive the same product headless.

use std::sync::Arc;

use arc_app::commands as app;
use arc_app::product::{
    Entry, Extractor, FileType, PathDialog, PathFilter, PathMode, Product, ProductBuilder,
};
use arc_app::shell::{self, CommandLinePanel, InitialView, ShellConfig, ViewportPanel};
use arc_base::{Error, Result};
use arc_command::{Clock, Registry};
use arc_doc::package::LockOwner;
use arc_gpu::extract::Extractor as Extract;
use arc_ui::{Axis, Binding, Dock, DockLayout, Menu, MenuItem};
use meshbuilder_commands::object::{DELETE, DUPLICATE};
use meshbuilder_io::{EXPORT_MESH, IMPORT_MESH};
use meshbuilder_model::scene::OBJECT;
use meshbuilder_ui::interaction::{MeshInteraction, Names};
use meshbuilder_ui::live::Live;
use meshbuilder_ui::materials::MaterialsPanel;
use meshbuilder_ui::panels::{OutlinerPanel, PropertiesPanel};
use meshbuilder_ui::picture::{self, PICTURE, SEQUENCE};
use meshbuilder_ui::timeline::TimelinePanel;

pub mod chrome;
pub mod extract;
pub use meshbuilder_ui::shade;

/// The viewport panel.
pub const VIEWPORT: &str = "meshbuilder.viewport";
/// The property grid.
pub const PROPERTIES: &str = "meshbuilder.properties";
/// The materials of the document.
pub const MATERIALS: &str = "meshbuilder.materials";
/// The list of the scene.
pub const OUTLINER: &str = "meshbuilder.outliner";
/// The command line.
pub const COMMAND_LINE: &str = "meshbuilder.command_line";
/// The timeline.
pub const TIMELINE: &str = "meshbuilder.timeline";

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
const PANEL_MATERIALS: Message = Message {
    message_id: "mb-app-panel-materials",
};
const PANEL_OUTLINER: Message = Message {
    message_id: "mb-app-panel-outliner",
};
const PANEL_COMMAND_LINE: Message = Message {
    message_id: "mb-app-panel-command-line",
};
const PANEL_TIMELINE: Message = Message {
    message_id: "mb-app-panel-timeline",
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
const EXPORT_TITLE: Message = Message {
    message_id: "mb-app-export-title",
};
const EXPORT_FILTER_OBJ: Message = Message {
    message_id: "mb-app-export-filter-obj",
};
const EXPORT_FILTER_STL: Message = Message {
    message_id: "mb-app-export-filter-stl",
};

const EXPORT_FILTER_PLY: Message = Message {
    message_id: "mb-app-export-filter-ply",
};
const EXPORT_FILTER_GLB: Message = Message {
    message_id: "mb-app-export-filter-glb",
};
const PICTURE_TITLE: Message = Message {
    message_id: "mb-app-picture-title",
};
const SEQUENCE_TITLE: Message = Message {
    message_id: "mb-app-sequence-title",
};
const PICTURE_FILTER: Message = Message {
    message_id: "mb-app-picture-filter",
};

/// The commands of the window: those of the document and the picture.
fn commands() -> Result<Registry> {
    let mut registry = meshbuilder_commands::registry()?;
    picture::register(&mut registry)?;
    Ok(registry)
}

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
/// commands and settings, the `meshb` package, five panels and the extractor of scene objects.
///
/// # Errors
/// The registries' errors; none occur for this set.
pub fn product(clock: Arc<dyn Clock>, owner: LockOwner) -> Result<Product> {
    let live = Live::default();
    let mut builder = ProductBuilder::new("meshbuilder", env!("CARGO_PKG_VERSION"))
        .with_types(meshbuilder_commands::types()?)
        .with_commands(commands()?);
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
    let shown = live.clone();
    builder.panel(entry(MATERIALS, &PANEL_MATERIALS, move || {
        shell::panel(MaterialsPanel::new(shown.clone()))
    }))?;
    builder.panel(entry(OUTLINER, &PANEL_OUTLINER, || {
        shell::panel(OutlinerPanel::default())
    }))?;
    let shown = live.clone();
    builder.panel(entry(TIMELINE, &PANEL_TIMELINE, move || {
        shell::panel(TimelinePanel::new(shown.clone()))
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
    let commands = self::commands()?;
    // The identifier itself is a readable name when a catalog does not load.
    let names: Names = |language, id| {
        localizer(&[language.to_owned()]).map_or_else(|_| id.to_owned(), |l| l.format(id, &[]).text)
    };
    builder.interaction(move || {
        let controller = MeshInteraction::new(commands.clone(), live.clone(), names);
        Box::new(controller)
    });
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
                filter(&EXPORT_FILTER_PLY, "ply"),
                filter(&EXPORT_FILTER_GLB, "glb"),
            ],
            default_name: Some("{document}.obj".into()),
        },
    );
    for (command, title) in [(PICTURE, &PICTURE_TITLE), (SEQUENCE, &SEQUENCE_TITLE)] {
        builder.path_dialog(
            command,
            PathDialog {
                mode: PathMode::Save,
                title: title.message_id.into(),
                filters: vec![filter(&PICTURE_FILTER, "png")],
                default_name: Some("{document}.png".into()),
            },
        );
    }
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

/// The shell configuration: the viewport in the middle, the scene list and the property grid on
/// the right, the command line and the timeline below. `seed` seeds the invocations (see [`ShellConfig::seed`]).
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
    let settings = Dock::Tabs {
        tabs: vec![PROPERTIES.to_owned(), MATERIALS.to_owned()],
        active: 0,
    };
    let right = split(Axis::Vertical, 0.3, tabs(OUTLINER), settings);
    let top = split(Axis::Horizontal, 0.75, tabs(VIEWPORT), right);
    let below = split(Axis::Horizontal, 0.4, tabs(COMMAND_LINE), tabs(TIMELINE));
    let root = split(Axis::Vertical, 0.86, top, below);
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
            item(PICTURE),
            item(SEQUENCE),
        ],
    });
    let mut registry = commands()?;
    app::register(&mut registry)?;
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
        toolbar: Vec::new(),
        command_tabs: chrome::command_tabs(&registry),
        offer_contextual_tabs: false,
        quick_access: Vec::new(),
        icons: chrome::icons(),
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
