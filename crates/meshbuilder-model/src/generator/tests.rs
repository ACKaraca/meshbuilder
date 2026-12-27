use super::*;
use crate::operation::{Angle, Length};
use crate::tools::testing::volume;
use std::f64::consts::PI;

fn mesh(generator: Generator) -> PolyMesh {
    generator.mesh(1, &Limits::STRICT).unwrap()
}

/// V - E + F.
fn euler(mesh: &PolyMesh) -> i64 {
    let edges = mesh.edges();
    assert_eq!((edges.border, edges.non_manifold), (0, 0), "not closed");
    let n = |v: usize| i64::try_from(v).unwrap();
    n(mesh.vertices().len()) - n(edges.all.len()) + n(mesh.faces().len())
}

/// Closed, facing out, with each side used once in each direction.
fn solid(generator: Generator, expected: f64, within: f64, characteristic: i64) {
    let mesh = mesh(generator.clone());
    assert_eq!(euler(&mesh), characteristic, "{generator:?}");
    let mut directed = std::collections::HashSet::new();
    for (_, corners) in mesh.faces() {
        for side in crate::mesh::sides(corners) {
            assert!(directed.insert(side), "{generator:?}: faces disagree");
        }
    }
    let found = volume(&mesh);
    assert!(
        (found - expected).abs() <= within * expected,
        "{generator:?}: {found} is not {expected}"
    );
}

#[test]
fn a_cone_is_closed_and_has_its_volume() {
    for top in [0.0, 0.25] {
        let cone = Cone {
            top_radius: Length(top),
            segments: 256,
            ..Cone::default()
        };
        let exact = PI / 3.0 * (0.25 + 0.5 * top + top * top);
        solid(Generator::Cone(cone), exact, 1e-3, 2);
    }
}

#[test]
fn every_solid_is_closed_faces_out_and_has_its_volume() {
    let torus = Torus {
        segments: 256,
        sides: 128,
        ..Torus::default()
    };
    solid(
        Generator::Torus(torus),
        2.0 * PI * PI * 0.375 / 64.0,
        2e-3,
        0,
    );
    let tube = Tube {
        segments: 256,
        ..Tube::default()
    };
    solid(Generator::Tube(tube), PI * (0.25 - 0.1225), 1e-3, 0);
    for height in [1.0, 0.5] {
        let capsule = Capsule {
            height: Length(height),
            segments: 128,
            rings: 64,
            ..Capsule::default()
        };
        let exact = PI / 16.0 * (height - 0.5) + 4.0 / 3.0 * PI / 64.0;
        solid(Generator::Capsule(capsule), exact, 2e-3, 2);
    }
    solid(Generator::Pyramid(Pyramid::default()), 1.0 / 3.0, 1e-12, 2);
    solid(Generator::Wedge(Wedge::default()), 0.5, 1e-12, 2);
    let ico = Icosphere {
        levels: 5,
        ..Icosphere::default()
    };
    solid(Generator::Icosphere(ico), PI / 6.0, 2e-3, 2);
    // Volumes of the regular solids with corners on a sphere of 0.5.
    for (kind, faces, exact) in [
        (
            PolyhedronKind::Tetrahedron,
            4,
            8.0 / (9.0 * 3f64.sqrt()) / 8.0 * 1.0,
        ),
        (PolyhedronKind::Octahedron, 8, 4.0 / 3.0 / 8.0),
        (PolyhedronKind::Dodecahedron, 12, 2.785_163_863 / 8.0),
        (PolyhedronKind::Icosahedron, 20, 2.536_150_710 / 8.0),
    ] {
        let shape = Polyhedron {
            kind,
            ..Polyhedron::default()
        };
        assert_eq!(
            mesh(Generator::Polyhedron(shape.clone())).faces().len(),
            faces
        );
        solid(Generator::Polyhedron(shape), exact, 1e-8, 2);
    }
    let sharp = RoundedBox {
        radius: Length(0.0),
        x_segments: 3,
        z_segments: 2,
        ..RoundedBox::default()
    };
    solid(Generator::RoundedBox(sharp), 1.0, 1e-12, 2);
    let round = RoundedBox {
        rounding: 24,
        ..RoundedBox::default()
    };
    // The inner box, its sides, its edges and the eight corners of a ball.
    let (a, r) = (0.8_f64, 0.1_f64);
    let exact = a * a * a + 6.0 * a * a * r + 3.0 * PI * r * r * a + 4.0 / 3.0 * PI * r * r * r;
    solid(Generator::RoundedBox(round), exact, 1e-3, 2);
    let ball = RoundedBox {
        radius: Length(0.5),
        rounding: 24,
        ..RoundedBox::default()
    };
    solid(Generator::RoundedBox(ball), PI / 6.0, 3e-3, 2);
    solid(Generator::Stairs(Stairs::default()), 0.6, 1e-12, 2);
    solid(
        Generator::Prism(Prism::default()),
        1.5 * 3f64.sqrt() / 4.0,
        1e-12,
        2,
    );
    // Each point is two triangles between the radii and the angle between them.
    let star = 5.0 * 0.5 * 0.2 * (PI / 5.0).sin() * 0.2;
    solid(Generator::Star(Star::default()), star, 1e-12, 2);
    let gear = mesh(Generator::Gear(Gear::default()));
    assert_eq!((gear.vertices().len(), euler(&gear)), (96, 2));
    let found = volume(&gear);
    assert!(found > PI * 0.16 * 0.2 * 0.95 && found < PI * 0.25 * 0.2);
}

#[test]
fn shapes_from_curves_are_closed_and_have_their_volume() {
    let fine = Spring {
        segments: 128,
        sides: 64,
        ..Spring::default()
    };
    // A wire of radius 0.05 along five turns that rise by 1.
    let length = 5.0 * ((2.0 * PI * 0.4_f64).powi(2) + 0.04).sqrt();
    solid(Generator::Spring(fine), PI * 0.0025 * length, 3e-3, 2);
    let spiral = mesh(Generator::Spiral(Spiral::default()));
    assert_eq!(euler(&spiral), 2);
    assert!(volume(&spiral) > 0.0);
    // A cylinder of radius 0.5 and height 1, and half of it.
    for (angle, part) in [(2.0 * PI, 1.0), (PI, 0.5)] {
        let lathe = Lathe {
            profile: vec![[0.5, -0.5], [0.5, 0.5]],
            angle: Angle(angle),
            steps: 256,
            caps: true,
        };
        solid(Generator::Lathe(lathe), PI / 4.0 * part, 1e-3, 2);
    }
    // A square ring from a closed profile.
    let ring = Lathe {
        profile: vec![[0.5, 0.0], [1.0, 0.0], [1.0, 0.5], [0.5, 0.5], [0.5, 0.0]],
        steps: 256,
        ..Lathe::default()
    };
    solid(Generator::Lathe(ring), PI * 0.75 * 0.5, 1e-3, 0);
    let open = Lathe {
        caps: false,
        ..Lathe::default()
    };
    assert_eq!(mesh(Generator::Lathe(open)).edges().border, 64);
    // A square of side 0.2 along a straight line, a right angle and a closed square.
    let square = vec![[-0.1, -0.1], [0.1, -0.1], [0.1, 0.1], [-0.1, 0.1]];
    for (path, closed, length, characteristic) in [
        (vec![[0.0, 0.0, 0.0], [0.0, 0.0, 2.0]], false, 2.0, 2),
        (
            vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            false,
            2.0,
            2,
        ),
        (
            vec![[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            true,
            4.0,
            0,
        ),
    ] {
        let sweep = Sweep {
            path,
            closed,
            smooth: false,
            profile: square.clone(),
            ..Sweep::default()
        };
        solid(Generator::Sweep(sweep), 0.04 * length, 1e-9, characteristic);
    }
    let curved = mesh(Generator::Sweep(Sweep::default()));
    assert_eq!(euler(&curved), 2);
    assert!(volume(&curved) > 0.0);
    let knot = Sweep {
        path: vec![
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.5],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, -0.5],
        ],
        closed: true,
        ..Sweep::default()
    };
    assert_eq!(euler(&mesh(Generator::Sweep(knot))), 0);
}

#[test]
fn a_grid_is_flat_and_faces_up() {
    let grid = Grid {
        columns: 3,
        rows: 2,
        ..Grid::default()
    };
    let mesh = mesh(Generator::Grid(grid));
    assert_eq!(
        (
            mesh.vertices().len(),
            mesh.faces().len(),
            mesh.edges().border
        ),
        (12, 6, 10)
    );
    for (_, corners) in mesh.faces() {
        let normal = crate::mesh::newell(&mesh.corner_positions(corners)).unwrap();
        assert!(normal.z > 0.999);
    }
}

#[test]
fn settings_out_of_range_are_refused() {
    let bad = [
        Generator::Cone(Cone {
            segments: 2,
            ..Cone::default()
        }),
        Generator::Torus(Torus {
            minor_radius: Length(1.0),
            ..Torus::default()
        }),
        Generator::Capsule(Capsule {
            height: Length(0.4),
            ..Capsule::default()
        }),
        Generator::RoundedBox(RoundedBox {
            radius: Length(0.6),
            ..RoundedBox::default()
        }),
        Generator::Spring(Spring {
            turns: 1e300,
            ..Spring::default()
        }),
        Generator::Lathe(Lathe {
            profile: vec![[0.5, 0.0], [0.0, 0.5], [0.5, 1.0]],
            ..Lathe::default()
        }),
        Generator::Lathe(Lathe {
            profile: vec![[0.5, 0.0]; 5000],
            ..Lathe::default()
        }),
        Generator::Sweep(Sweep {
            path: vec![[0.0; 3], [0.0; 3]],
            ..Sweep::default()
        }),
    ];
    for generator in bad {
        let error = generator.check().unwrap_err();
        assert_eq!(error.code(), "mb.model.setting_range", "{generator:?}");
    }
    let huge = Grid {
        columns: 2048,
        rows: 2048,
        ..Grid::default()
    };
    let error = Generator::Grid(huge).check().unwrap_err();
    assert_eq!(error.code(), "mb.model.limit_exceeded");
}

#[test]
fn every_default_builds_and_reads_back_from_its_text() {
    for name in [
        "cone",
        "torus",
        "tube",
        "capsule",
        "pyramid",
        "wedge",
        "icosphere",
        "polyhedron",
        "grid",
        "rounded_box",
        "spring",
        "spiral",
        "stairs",
        "gear",
        "star",
        "prism",
        "lathe",
        "sweep",
    ] {
        let generator: Generator =
            serde_json::from_value(serde_json::json!({ "shape": name })).unwrap();
        mesh(generator.clone());
        let text = serde_json::to_string(&generator).unwrap();
        assert_eq!(serde_json::from_str::<Generator>(&text).unwrap(), generator);
    }
}
