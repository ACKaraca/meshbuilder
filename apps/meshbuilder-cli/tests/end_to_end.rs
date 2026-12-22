//! The first workflow through the binary, one process per step: a box is created, one face is
//! extruded and inset, and the reopened document is exported as OBJ and STL.

#![allow(clippy::unwrap_used, reason = "test code")]

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

struct Cli {
    dir: PathBuf,
}

impl Cli {
    fn run(&self, flags: &[&str], command: &str, params: &Value) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_meshbuilder-cli"))
            .arg("run")
            .arg(self.dir.join("box.meshb"))
            .args(flags)
            .args(["--command", command, "--params", &params.to_string()])
            .arg("--write-root")
            .arg(&self.dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_box_is_modeled_saved_and_exported() {
    let dir = std::env::temp_dir().join(format!("meshbuilder-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cli = Cli { dir };
    let edit = ["--save", "--allow-edit"];

    let create = json!({"shape": "box", "width": "2 m"});
    let flags = ["--create", "--save", "--allow-edit"];
    let made = cli.run(&flags, "meshbuilder.primitive.create", &create);
    let id = &made["value"]["id"];

    let faces = |cli: &Cli| -> Vec<Value> {
        let listed = cli.run(&[], "meshbuilder.mesh.faces", &json!({"id": id}));
        listed["value"]["faces"].as_array().unwrap().clone()
    };
    let before = faces(&cli);
    assert_eq!(before.len(), 6);
    let top = before
        .iter()
        .find(|f| f["normal"][2].as_f64().unwrap() > 0.9)
        .unwrap();

    let extrude = json!({"id": id, "faces": [top["id"]], "distance": "50 cm"});
    cli.run(&edit, "meshbuilder.mesh.extrude_faces", &extrude);
    let inset = json!({"id": id, "faces": [top["id"]], "distance": 0.25});
    let edited = cli.run(&edit, "meshbuilder.mesh.inset_faces", &inset);
    assert_eq!(edited["value"]["faces"], 14);

    // The four sides and the bottom are the same faces at the same place.
    let after = faces(&cli);
    assert_eq!(after.len(), 14);
    for face in before.iter().filter(|f| f["id"] != top["id"]) {
        assert!(after.contains(face), "{face}");
    }

    for (name, start) in [("box.obj", None), ("box.stl", Some(84))] {
        let path = cli.dir.join(name);
        let exported = cli.run(
            &[],
            "meshbuilder.file.export_mesh",
            &json!({"path": path.to_str().unwrap()}),
        );
        // Fourteen quadrilaterals.
        assert_eq!(exported["value"]["triangles"], 28, "{exported}");
        let bytes = std::fs::read(&path).unwrap();
        match start {
            // Binary STL: a header of 84 bytes and 50 bytes for each triangle.
            Some(header) => assert_eq!(bytes.len(), header + 28 * 50),
            None => assert!(String::from_utf8(bytes).unwrap().contains("Box")),
        }
    }
}
