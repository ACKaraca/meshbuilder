//! The subcommands that draw pictures without a window:
//!
//! - `render <file> --output <png> [--frame N]` draws one frame, by default the first one.
//! - `render-sequence <file> --output <name-####.png> [--start N] [--end N]` draws a file for
//!   every frame, by default those of the scene; the `#` signs become the number of the frame.
//!
//! Both take `--width N`, `--height N` and `--write-root D`. The picture is what the camera of the
//! scene sees. Without `--write-root` a file can be written only to the folder that the output
//! names, which must exist.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_base::{Error, Limits, Result};
use arc_command::Roots;
use arc_command::error::codes;
use arc_command::headless::Product;
use arc_doc::package::{Mode, Package};
use arc_doc::{DocumentConfig, LoadOptions};
use arc_gpu::{Gpu, GpuSettings};
use meshbuilder_model::animation::MAX_FRAME;
use meshbuilder_model::material::{MAX_SIDE, SceneSettings};
use meshbuilder_ui::picture::{Painter, png};
use serde_json::json;

/// What to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One frame.
    Picture,
    /// A file for every frame.
    Sequence,
}

impl Kind {
    /// The kind of the subcommand `name`.
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "render" => Some(Self::Picture),
            "render-sequence" => Some(Self::Sequence),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct Options {
    file: Option<PathBuf>,
    output: Option<PathBuf>,
    width: Option<u32>,
    height: Option<u32>,
    start: Option<i32>,
    end: Option<i32>,
    write_roots: Vec<PathBuf>,
}

fn usage(reason: impl Into<String>) -> Error {
    Error::new(codes::CLI_USAGE).with_detail("reason", reason.into())
}

fn parse(kind: Kind, args: Vec<OsString>) -> Result<Options> {
    let mut o = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str().filter(|a| a.starts_with("--")) else {
            if o.file.replace(PathBuf::from(arg)).is_some() {
                return Err(usage("arguments"));
            }
            continue;
        };
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(OsString::from(value))),
            None => (flag, None),
        };
        let missing = || usage(format!("missing_value:{name}"));
        let value = inline.or_else(|| args.next()).ok_or_else(missing)?;
        let number = || {
            let number = value.to_str().and_then(|v| v.parse::<i32>().ok());
            number.ok_or_else(|| usage(format!("number:{name}")))
        };
        let side = || {
            let side = u32::try_from(number()?).ok();
            side.filter(|s| (1..=MAX_SIDE).contains(s))
                .ok_or_else(|| usage(format!("size:{name}")))
        };
        let frame = || {
            let frame = number()?;
            (-MAX_FRAME..=MAX_FRAME)
                .contains(&frame)
                .then_some(frame)
                .ok_or_else(|| usage(format!("frame:{name}")))
        };
        match (name, kind) {
            ("--output", _) => o.output = Some(PathBuf::from(&value)),
            ("--write-root", _) => o.write_roots.push(PathBuf::from(&value)),
            ("--width", _) => o.width = Some(side()?),
            ("--height", _) => o.height = Some(side()?),
            ("--frame", Kind::Picture) => o.start = Some(frame()?),
            ("--start", Kind::Sequence) => o.start = Some(frame()?),
            ("--end", Kind::Sequence) => o.end = Some(frame()?),
            _ => return Err(usage(format!("unknown_flag:{name}"))),
        }
    }
    Ok(o)
}

/// `name` with its last run of `#` signs replaced by `frame`, filled with zeros.
fn numbered(name: &str, frame: i32) -> Option<String> {
    let end = name.rfind('#')? + 1;
    let start = name.get(..end)?.trim_end_matches('#').len();
    let (before, after) = (name.get(..start)?, name.get(end..)?);
    Some(format!(
        "{before}{frame:0width$}{after}",
        width = end - start
    ))
}

/// Runs the subcommand `kind`.
///
/// # Errors
/// `cmd.cli.usage`, the errors of the package, the model and the renderer, and `cmd.path.*` for
/// the output.
pub fn run<W: Write>(
    kind: Kind,
    args: Vec<OsString>,
    product: &Product,
    stdout: &mut W,
) -> Result<()> {
    let io = |e| Error::new(codes::PATH_IO).with_source(e);
    let mut o = parse(kind, args)?;
    let (Some(file), Some(output)) = (o.file, o.output) else {
        return Err(usage("missing:file_and_output"));
    };
    let output = std::path::absolute(output).map_err(io)?;
    let name = output.file_name().and_then(|n| n.to_str());
    let name = name.ok_or_else(|| usage("output"))?;
    if kind == Kind::Sequence && !name.contains('#') {
        return Err(usage("output:needs_#"));
    }
    let folder = output.parent().unwrap_or_else(|| Path::new("/"));
    if o.write_roots.is_empty() {
        o.write_roots.push(folder.to_owned());
    }
    // Checked before anything is drawn.
    let roots = Roots::new(std::iter::empty::<&PathBuf>(), &o.write_roots)?;

    let limits = Limits::DEFAULT;
    let package = Package::open(&file, Mode::ReadOnly, &limits)?;
    let document = package.open_document(
        Arc::clone(&product.types),
        Arc::clone(&product.evaluators),
        &LoadOptions {
            limits,
            ..LoadOptions::default()
        },
        DocumentConfig::default(),
    )?;
    let snapshot = document.snapshot();
    let (_, mut settings) = SceneSettings::of(&snapshot)?;
    settings.width = o.width.unwrap_or(settings.width);
    settings.height = o.height.unwrap_or(settings.height);
    let (width, height) = (settings.width, settings.height);
    let start = o.start.unwrap_or(settings.start);
    let end = match kind {
        Kind::Picture => start,
        Kind::Sequence => o.end.unwrap_or(settings.end),
    };
    if start > end {
        return Err(usage("frames:start_after_end"));
    }

    let gpu = Gpu::new(&GpuSettings::default())?;
    let mut painter = Painter::new(&gpu, &snapshot, settings)?;
    for frame in start..=end {
        let bytes = png(&painter.paint(f64::from(frame))?)?;
        let path = match kind {
            Kind::Picture => output.clone(),
            Kind::Sequence => folder.join(numbered(name, frame).ok_or_else(|| usage("output"))?),
        };
        roots.create_write(&path)?.write_all(&bytes).map_err(io)?;
    }
    let report = gpu.report();
    let line = json!({
        "output": output.to_string_lossy(), "width": width, "height": height,
        "start": start, "end": end,
        "adapter": {"name": report.name, "software": report.software},
    });
    writeln!(stdout, "{line}")
        .and_then(|()| stdout.flush())
        .map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_numbered_at_the_signs() {
        let name = |name, frame| numbered(name, frame);
        assert_eq!(name("a-####.png", 7).as_deref(), Some("a-0007.png"));
        assert_eq!(name("a#b##.png", 123).as_deref(), Some("a#b123.png"));
        assert_eq!(name("####", -5).as_deref(), Some("-005"));
        assert_eq!(name("a.png", 1), None);
    }
}
