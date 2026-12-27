//! A document with the product's types, its commands and a session with a fresh directory.

#![allow(dead_code, reason = "each test binary uses a subset")]
#![allow(clippy::unwrap_used, reason = "test code")]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arc_base::{Limits, ObjectId, Result};
use arc_command::{Invocation, Invoker, Permission, Registry, Roots, Session, Surface};
use arc_doc::graph::Evaluators;
use arc_doc::{Document, DocumentConfig, Snapshot};
use meshbuilder_commands::{registry, types};
use meshbuilder_model::{PolyMesh, scene};
use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Env {
    pub document: Document,
    pub commands: Registry,
    pub session: Session,
    pub dir: PathBuf,
    seed: u64,
}

impl Env {
    pub fn new() -> Self {
        let config = DocumentConfig {
            workers: 0,
            ..DocumentConfig::default()
        };
        let document = Document::open(
            Snapshot::empty(Arc::new(types().unwrap())),
            Arc::new(Evaluators::new()),
            config,
        )
        .unwrap();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("meshbuilder-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut session = Session::new(
            Surface::Automation,
            [
                Permission::Edit,
                Permission::Read,
                Permission::FileRead,
                Permission::FileWrite,
            ],
        );
        session.roots = Roots::new([&dir], [&dir]).unwrap();
        Self {
            document,
            commands: registry().unwrap(),
            session,
            dir,
            seed: 0,
        }
    }

    pub fn invoke(&mut self, command: &str, params: Value) -> Result<Value> {
        self.seed += 1;
        let invocation = Invocation {
            seed: self.seed,
            ..Invocation::new(command, params)
        };
        Invoker::new(&self.commands)
            .invoke(&self.document, &self.session, invocation)
            .map(|outcome| outcome.value)
    }

    pub fn run(&mut self, command: &str, params: Value) -> Value {
        self.invoke(command, params).unwrap()
    }

    /// The code of the error `command` fails with.
    pub fn code(&mut self, command: &str, params: Value) -> &'static str {
        self.invoke(command, params).unwrap_err().code()
    }

    pub fn snapshot(&self) -> Snapshot {
        self.document.snapshot()
    }

    /// The mesh of the object `object` without its modifiers.
    pub fn mesh(&self, object: &Value) -> Arc<PolyMesh> {
        let mesh = scene::mesh_of(&self.snapshot(), id(object), &Limits::DEFAULT);
        mesh.unwrap().unwrap()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn id(value: &Value) -> ObjectId {
    value.as_str().unwrap().parse().unwrap()
}
