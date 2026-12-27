//! `meshbuilder-cli`: the shared headless subcommands of the Arc suite
//! ([`arc_command::headless`]: `commands`, `describe`, `validate-params`, `run`, `play`, `batch`,
//! `inspect`, `validate`, `serve`, `mcp`) over the MeshBuilder types and commands. The working
//! file is a document package with the extension `meshb`; every error becomes an exit code. The
//! product adds `render` and `render-sequence` ([`render`]).

mod render;

use std::ffi::OsString;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use arc_command::Clock;
use arc_command::headless::{self, Exit};
use arc_doc::package::LockOwner;

/// The system clock.
struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_millis(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    }
}

/// The first of the environment variables that is set, or `fallback`.
fn env(names: &[&str], fallback: &str) -> String {
    names
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| fallback.to_owned())
}

/// The arguments, with a seed from the operating system for a `run` that names none: the shared
/// runner takes seed 0 then, which gives the objects of two runs the same identifiers.
fn arguments() -> Vec<OsString> {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let seeded = args
        .iter()
        .filter_map(|a| a.to_str())
        .any(|a| a == "--seed" || a.starts_with("--seed="));
    if !seeded && args.first().is_some_and(|a| a == "run") {
        // `RandomState` takes its keys from the operating system.
        let seed = RandomState::new().build_hasher().finish();
        args.insert(1, OsString::from(format!("--seed={seed}")));
    }
    args
}

fn main() -> ExitCode {
    let owner = LockOwner {
        user: env(&["USER", "USERNAME"], "unknown"),
        host: env(&["HOSTNAME", "COMPUTERNAME"], "localhost"),
        application: format!("meshbuilder-cli {}", env!("CARGO_PKG_VERSION")),
        time_unix_ms: SystemClock.now_unix_millis(),
    };
    let exit = match meshbuilder_commands::product(Arc::new(SystemClock), owner) {
        Ok(product) => {
            let mut arguments = arguments();
            let first = arguments.first().and_then(|a| a.to_str());
            match first.and_then(render::Kind::of) {
                Some(kind) => {
                    arguments.remove(0);
                    match render::run(kind, arguments, &product, &mut io::stdout()) {
                        Ok(()) => Exit::Success,
                        Err(error) => headless::report_error(error, &mut io::stderr()),
                    }
                }
                None => headless::run(
                    arguments,
                    &product,
                    io::stdin().lock(),
                    io::stdout(),
                    io::stderr(),
                ),
            }
        }
        Err(error) => {
            let _ = writeln!(io::stderr(), "{{\"error\":\"{}\"}}", error.code());
            Exit::Internal
        }
    };
    ExitCode::from(exit.code())
}
