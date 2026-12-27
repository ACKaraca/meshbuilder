//! Pictures through the binary. They need a graphics adapter (on Linux `mesa-vulkan-drivers`) and
//! are skipped without one; the refused calls are not.

#![allow(clippy::unwrap_used, reason = "test code")]

use std::path::PathBuf;
use std::process::{Command, Output};

use image::Rgba;
use serde_json::{Value, json};

struct Cli {
    dir: PathBuf,
}

impl Cli {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("meshbuilder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn call(&self, subcommand: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_meshbuilder-cli"))
            .arg(subcommand)
            .arg(self.dir.join("scene.meshb"))
            .args(args)
            .current_dir(&self.dir)
            .output()
            .unwrap()
    }

    /// Runs a command on the document and saves it; the identifier it returns.
    fn run(&self, command: &str, params: &Value) -> Value {
        let params = params.to_string();
        let root = self.dir.to_string_lossy();
        let mut args = vec!["--save", "--allow-edit", "--write-root", &root];
        args.extend(["--command", command, "--params", &params]);
        if !self.dir.join("scene.meshb").exists() {
            args.push("--create");
        }
        let output = self.call("run", &args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{command}: {error}");
        let out: Value = serde_json::from_slice(&output.stdout).unwrap();
        out["value"]["id"].clone()
    }

    /// Draws; `false` without a graphics adapter.
    #[allow(clippy::print_stderr, reason = "a skipped test says so")]
    fn draw(&self, subcommand: &str, args: &[&str]) -> bool {
        let output = self.call(subcommand, args);
        let error = String::from_utf8_lossy(&output.stderr);
        if error.contains("gpu.adapter.not_found") {
            eprintln!("skipped: no graphics adapter");
            return false;
        }
        assert!(output.status.success(), "{error}");
        true
    }

    fn pixel(&self, name: &str, x: u32, y: u32) -> [u8; 4] {
        let picture = image::open(self.dir.join(name)).unwrap().to_rgba8();
        let Rgba(pixel) = *picture.get_pixel(x, y);
        pixel
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_scene_is_drawn_with_its_camera_materials_and_animation() {
    let cli = Cli::new("render");
    let cube = cli.run("meshbuilder.primitive.create", &json!({"shape": "box"}));
    let red = cli.run(
        "meshbuilder.material.create",
        &json!({"settings": {"color": [1, 0, 0]}}),
    );
    cli.run(
        "meshbuilder.material.assign",
        &json!({"material": red, "objects": [cube]}),
    );
    // From the front, 4 m high: the cube of 1 m fills the middle quarter of the picture.
    cli.run(
        "meshbuilder.camera.create",
        &json!({"position": [0, -10, 0], "settings": {"kind": "parallel", "height": 4}}),
    );
    cli.run(
        "meshbuilder.scene.set",
        &json!({"settings": {"start": 1, "end": 3, "width": 120, "height": 80,
                             "background": [0, 0, 1]}}),
    );
    // One meter to the right with every frame.
    for (frame, x) in [(1, 0), (3, 2)] {
        cli.run(
            "meshbuilder.animation.key_value",
            &json!({"id": cube, "channel": "translation_x", "frame": frame, "value": x,
                    "interpolation": "linear"}),
        );
    }
    if !cli.draw("render", &["--output", "one.png"]) {
        return;
    }
    let size = image::image_dimensions(cli.dir.join("one.png")).unwrap();
    assert_eq!(size, (120, 80));
    let is_red = |[r, g, b, a]: [u8; 4]| r > 80 && g < 20 && b < 20 && a == 255;
    assert!(is_red(cli.pixel("one.png", 60, 40)));
    // The edges of the cube are where they should be.
    assert!(is_red(cli.pixel("one.png", 51, 31)));
    for (x, y) in [(48, 40), (71, 40), (60, 28), (60, 51)] {
        assert_eq!(cli.pixel("one.png", x, y), [0, 0, 255, 255], "{x} {y}");
    }

    assert!(cli.draw("render-sequence", &["--output", "f-###.png"]));
    for (frame, x) in [(1, 60), (2, 80), (3, 100)] {
        let name = format!("f-{frame:03}.png");
        for at in [60, 80, 100] {
            assert_eq!(is_red(cli.pixel(&name, at, 40)), at == x, "{name} {at}");
        }
    }
    assert!(!cli.dir.join("f-000.png").exists() && !cli.dir.join("f-004.png").exists());

    // Half opaque in front of nothing, then in front of a green wall.
    cli.run(
        "meshbuilder.material.set",
        &json!({"id": red, "settings": {"opacity": 0.5}}),
    );
    cli.run(
        "meshbuilder.scene.set",
        &json!({"settings": {"transparent": true}}),
    );
    let args = [
        "--output",
        "clear.png",
        "--frame",
        "1",
        "--width",
        "60",
        "--height",
        "40",
    ];
    assert!(cli.draw("render", &args));
    assert_eq!(cli.pixel("clear.png", 5, 5)[3], 0);
    let [r, g, b, a] = cli.pixel("clear.png", 30, 20);
    assert!(r > 80 && g < 20 && b < 20, "{r} {g} {b}");
    assert!((100..=200).contains(&a), "{a}");
    let wall = cli.run(
        "meshbuilder.primitive.create",
        &json!({"shape": "box", "position": [0, 3, 0], "width": 3}),
    );
    let green = cli.run(
        "meshbuilder.material.create",
        &json!({"settings": {"color": [0, 1, 0]}}),
    );
    cli.run(
        "meshbuilder.material.assign",
        &json!({"material": green, "objects": [wall]}),
    );
    assert!(cli.draw("render", &args));
    let [r, g, b, a] = cli.pixel("clear.png", 30, 20);
    assert!(r > 60 && g > 60 && b < 20 && a > 250, "{r} {g} {b} {a}");
}

#[test]
fn calls_that_cannot_work_write_nothing() {
    let cli = Cli::new("refused");
    cli.run("meshbuilder.primitive.create", &json!({"shape": "box"}));
    let root = cli.dir.join("inside");
    std::fs::create_dir(&root).unwrap();
    for (subcommand, args) in [
        ("render", &["--frame", "1"] as &[&str]),
        ("render", &["--output", "a.png", "--width", "0"]),
        ("render", &["--output", "a.png", "--width", "100000"]),
        ("render", &["--output", "a.png", "--start", "1"]),
        ("render-sequence", &["--output", "a.png"]),
        (
            "render-sequence",
            &["--output", "a-#.png", "--start", "5", "--end", "4"],
        ),
    ] {
        let output = cli.call(subcommand, args);
        assert!(!output.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("cmd.cli.usage"), "{args:?}: {error}");
    }
    let output = cli.call("render", &["--output", "a.png", "--write-root", "inside"]);
    assert!(!output.status.success());
    let files = std::fs::read_dir(&cli.dir).unwrap().flatten();
    let pictures = files.filter(|f| f.path().extension().is_some_and(|e| e == "png"));
    assert_eq!(pictures.count(), 0);
}
