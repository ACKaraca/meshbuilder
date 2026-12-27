//! Every mesh tool with its default settings on shapes a person makes, with what a person picks.

#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use std::collections::{BTreeSet, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use arc_base::Limits;
use arc_base::math::Vector3;
use common::Env;
use meshbuilder_commands::combine::BOOLEAN;
use meshbuilder_commands::object::CREATE;
use meshbuilder_commands::tools::tools;
use meshbuilder_model::mesh::{newell, sides};
use meshbuilder_model::operation::{Selection, Takes};
use meshbuilder_model::{ComponentId, PolyMesh};
use serde_json::{Value, json};

const LIMITS: Limits = Limits::DEFAULT;

/// The tools that open a closed body by nature: they take faces away, loosen them or add some
/// that belong to no body.
const OPENING: [&str; 6] = [
    "delete",
    "rip",
    "separate",
    "extrude_edges",
    "duplicate_faces",
    "mirror",
];
/// The tools that press faces flat or fold them by nature.
const FLATTENING: [&str; 3] = ["align", "flatten", "merge"];
/// The tools whose result has edges of more than two faces, or of two that run the same way, by
/// nature.
const CROWDING: [&str; 2] = ["extrude_edges", "flip"];
/// The tools that only draw new edges on the surface or take some away: its area stays.
const DRAWING: [&str; 13] = [
    "subdivide",
    "insert_loop",
    "slice",
    "connect",
    "split_edges",
    "poke",
    "triangulate",
    "quadrangulate",
    "separate",
    "rip",
    "inset_faces",
    "shade",
    "mark_edges",
];
/// The tools that have nothing to do on these shapes, or nothing without settings.
const IDLE: [&str; 3] = ["knife", "make_consistent", "clean"];

/// The errors a person can act on without knowing how a mesh is stored.
const REFUSALS: [&str; 20] = [
    "mb.model.mesh_empty",
    "mb.model.merge_too_few",
    "mb.model.loop_unavailable",
    "mb.model.uv_missing",
    "mb.model.edge_shared",
    "mb.model.bevel_border",
    "mb.model.bridge_loops",
    "mb.model.no_hole",
    "mb.model.slice_misses",
    "mb.model.knife_points",
    "mb.model.nothing_to_change",
    "mb.model.already_round",
    "mb.model.dissolve_unavailable",
    "mb.model.rip_unavailable",
    "mb.model.spin_unavailable",
    "mb.model.connect_unavailable",
    "mb.model.slide_unavailable",
    "mb.cmd.no_faces",
    "mb.cmd.no_edges",
    "mb.cmd.nothing_named",
];

/// `mesh` after the tool `name` with these settings.
fn after(mesh: &PolyMesh, name: &str, settings: &Value, picked: &Selection) -> PolyMesh {
    let command = format!("meshbuilder.mesh.{name}");
    let tool = tools().into_iter().find(|t| t.command == command).unwrap();
    tool.preview(settings, mesh, picked, 77, &LIMITS)
        .unwrap()
        .mesh
}

fn face_at(mesh: &PolyMesh, way: [f64; 3]) -> Selection {
    let faces = mesh.faces().iter().filter(|(_, c)| {
        let normal = newell(&mesh.corner_positions(c)).unwrap();
        normal.dot(&Vector3::from(way)) > 0.999
    });
    Selection::of_faces(faces.map(|(id, _)| *id))
}

/// Shapes as they are after the first minutes of modeling.
fn meshes() -> Vec<(&'static str, Arc<PolyMesh>)> {
    let mut env = Env::new();
    let mut shape = |params: Value| {
        let made = env.run(CREATE, params);
        (env.mesh(&made["id"]), made["id"].clone())
    };
    let (cube, _) = shape(json!({"shape": "box"}));
    let (cylinder, _) = shape(json!({"shape": "cylinder", "segments": 7}));
    let (sphere, _) = shape(json!({"shape": "sphere", "segments": 8, "rings": 4}));
    let (grid, _) = shape(json!({"shape": "grid", "settings": {"columns": 4, "rows": 3}}));
    let (torus, _) = shape(json!({"shape": "torus", "settings": {"segments": 8, "sides": 5}}));
    let (_, one) = shape(json!({"shape": "box"}));
    let (_, two) = shape(json!({"shape": "box", "position": [0.4, 0.3, 0.5]}));
    env.run(
        BOOLEAN,
        json!({"operation": "difference", "id": one, "objects": [two]}),
    );
    let boolean = env.mesh(&one);

    let top = |mesh: &PolyMesh| face_at(mesh, [0.0, 0.0, 1.0]);
    let tower = after(&cube, "extrude_faces", &json!({}), &top(&cube));
    let tower = after(&tower, "inset_faces", &json!({}), &top(&tower));
    let side = face_at(&tower, [1.0, 0.0, 0.0]);
    let tower = after(&tower, "bevel", &json!({"segments": 2}), &side);

    // An L: a slab whose one quarter is cut off, and whose flat sides are one face each.
    let points = [[0, 0], [2, 0], [2, 1], [1, 1], [1, 2], [0, 2]];
    let points = points.map(|[x, y]| [f64::from(x), f64::from(y), 0.0]);
    let points = points.map(|[x, y, z]| [x - 0.7, y - 0.6, z]);
    let ids = (1..).map(ComponentId);
    let points = ids.zip(points.map(Into::into)).collect();
    let flat = PolyMesh::new(points, vec![(ComponentId(9), (0..6).collect())], &LIMITS).unwrap();
    let ell = after(
        &flat,
        "solidify",
        &json!({"thickness": 0.5}),
        &Selection::default(),
    );
    let ell = after(&ell, "unwrap", &json!({}), &Selection::default());
    let cup = after(&cube, "delete", &json!({}), &top(&cube));

    vec![
        ("cup", cup.into()),
        ("box", cube),
        ("cylinder", cylinder),
        ("sphere", sphere),
        ("grid", grid),
        ("torus", torus),
        ("tower", tower.into()),
        ("boolean", boolean),
        ("ell", ell.into()),
    ]
}

/// What a person picks for a tool that takes `takes`: one component, two that touch, two that do
/// not, and all.
fn picks(mesh: &PolyMesh, takes: Takes) -> Vec<(&'static str, Selection)> {
    let id = |v: u32| mesh.vertices()[v as usize].0;
    let faces: Vec<ComponentId> = mesh.faces().iter().map(|(id, _)| *id).collect();
    let edges = mesh.edges().all;
    let edge = |e: &[u32; 2]| e.map(id);
    let beside = |f: usize| {
        let ring: HashSet<[u32; 2]> = sides(&mesh.faces()[f].1).map(|[a, b]| [b, a]).collect();
        let mut others = mesh.faces().iter();
        others.position(|(_, c)| sides(c).any(|side| ring.contains(&side)))
    };
    let mut out = Vec::new();
    let (first, last) = (0, faces.len() - 1);
    if matches!(takes, Takes::Faces | Takes::Any | Takes::Edges) {
        out.push(("face", Selection::of_faces([faces[first]])));
        out.push(("last face", Selection::of_faces([faces[last]])));
        let two = [Some(first), beside(first)].into_iter().flatten();
        out.push(("two faces", Selection::of_faces(two.map(|f| faces[f]))));
        out.push((
            "two ends",
            Selection::of_faces(faces.iter().copied().take(2)),
        ));
        out.push(("all faces", Selection::of_faces(faces.iter().copied())));
    }
    if matches!(takes, Takes::Edges | Takes::Any | Takes::Vertices) {
        for (name, at) in [("edge", 0), ("inner edge", edges.len() / 2)] {
            out.push((name, Selection::of_edges([edge(&edges[at])])));
        }
        let [_, b] = edges[0];
        let next = edges.iter().find(|e| **e != edges[0] && e.contains(&b));
        let two = [Some(&edges[0]), next].into_iter().flatten();
        out.push(("two edges", Selection::of_edges(two.map(edge))));
        let far = [&edges[0], &edges[edges.len() - 1]];
        out.push(("far edges", Selection::of_edges(far.map(edge))));
        out.push(("all edges", Selection::of_edges(edges.iter().map(edge))));
    }
    if matches!(takes, Takes::Vertices | Takes::Any) {
        for (name, face) in [("vertex", first), ("last vertex", last)] {
            out.push((name, Selection::of_vertices([id(mesh.faces()[face].1[0])])));
        }
        for (name, face) in [("corners", first), ("other corners", last)] {
            let ring = &mesh.faces()[face].1;
            // Pairs of corners of a face that are no neighbors, one after the other.
            for i in 0..ring.len().min(3) {
                for j in i + 2..ring.len() {
                    out.push((name, Selection::of_vertices([id(ring[i]), id(ring[j])])));
                }
            }
        }
        let every = mesh.vertices().iter().map(|(id, _)| *id);
        out.push(("all vertices", Selection::of_vertices(every)));
    }
    out
}

fn area(mesh: &PolyMesh) -> f64 {
    let triangles = mesh.faces().iter();
    let triangles = triangles.flat_map(|(_, c)| mesh.triangulate_face(c));
    let areas = triangles.map(|t| {
        let p = mesh.corner_positions(&t);
        (p[1] - p[0]).cross(&(p[2] - p[0])).norm() / 2.0
    });
    areas.sum()
}

/// What a tool must not make more of: open edges, edges of more than two faces or of two that run
/// the same way, and faces without area.
fn faults(mesh: &PolyMesh) -> [usize; 3] {
    let edges = mesh.edges();
    let mut seen = HashSet::new();
    let every = mesh.faces().iter().flat_map(|(_, c)| sides(c));
    let twice = every.filter(|side| !seen.insert(*side)).count();
    let flat = mesh.faces().iter();
    let flat = flat.filter(|(_, c)| newell(&mesh.corner_positions(c)).is_none());
    [edges.border, twice, flat.count()]
}

#[test]
fn every_tool_keeps_every_shape_in_order() {
    let mut problems = BTreeSet::new();
    let mut worked = BTreeSet::new();
    for (shape, mesh) in meshes() {
        let before = faults(&mesh);
        assert_eq!((before[1], before[2]), (0, 0), "{shape}");
        assert_eq!(before[0] == 0, !["grid", "cup"].contains(&shape), "{shape}");
        for tool in tools() {
            let name = tool.command.trim_start_matches("meshbuilder.mesh.");
            let mut picks = picks(&mesh, tool.takes);
            if tool.whole {
                picks.push(("nothing", Selection::default()));
            }
            for (what, picked) in picks {
                let case = format!("{name} on {shape} with {what}");
                let run = || tool.preview(&tool.defaults, &mesh, &picked, 5, &LIMITS);
                let Ok(result) = catch_unwind(AssertUnwindSafe(run)) else {
                    problems.insert(format!("{case}: panic"));
                    continue;
                };
                let out = match result {
                    Ok(out) => out,
                    Err(error) => {
                        if !REFUSALS.contains(&error.code()) {
                            problems.insert(format!("{case}: {}", error.code()));
                        }
                        continue;
                    }
                };
                worked.insert(name.to_owned());
                let (vertices, faces) = (out.mesh.vertices(), out.mesh.faces());
                let checked = PolyMesh::new(vertices.to_vec(), faces.to_vec(), &LIMITS);
                if checked.is_err() || out.picked.check(&out.mesh).is_err() {
                    problems.insert(format!("{case}: not valid"));
                }
                let [open, crowded, flat] = faults(&out.mesh);
                if before[0] == 0 && open > 0 && !OPENING.contains(&name)
                    || crowded > 0 && !CROWDING.contains(&name)
                    || flat > 0 && !FLATTENING.contains(&name)
                {
                    problems.insert(format!(
                        "{case}: open {open}, crowded {crowded}, flat {flat}"
                    ));
                }
                let (now, then) = (area(&out.mesh), area(&mesh));
                // The rounded corners of the tower are not flat, so there every edge changes it.
                if shape != "tower" && DRAWING.contains(&name) && (now - then).abs() > 1e-9 {
                    problems.insert(format!("{case}: area {now} instead of {then}"));
                }
            }
        }
    }
    for tool in tools() {
        let name = tool.command.trim_start_matches("meshbuilder.mesh.");
        if worked.contains(name) == IDLE.contains(&name) {
            problems.insert(format!("{name}: wrong in the list of idle tools"));
        }
    }
    let problems: Vec<String> = problems.into_iter().collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
