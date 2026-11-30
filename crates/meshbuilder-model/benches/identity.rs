//! Memory and cost measurement for the component identity rule (OQ-02, ADR-0002).
//!
//! Runs once and prints a report; it is not a harness for repeated measurement.
//!
//! The reference mesh is a closed quad half-edge mesh in single precision, the shape the domain
//! model describes before attributes are added:
//!
//! - one position per vertex (12 bytes),
//! - one half-edge record per corner: origin, twin, next, face (16 bytes),
//! - one face record per face: first corner, corner count (8 bytes).
//!
//! For a closed quad mesh `V = F`, `E = 2F` and corners `= 4F`, so every structure is linear in the
//! face count and the ratios hold for any size. Bytes are the exact allocations of the vectors that
//! hold the data (capacity times element size), not a working-set estimate.
//!
//! Usage: `cargo bench -p meshbuilder-model --bench identity`
//! Set `MESHBUILDER_IDENTITY_FACES` to change the reference size.

use std::mem::size_of;
use std::time::Instant;

use meshbuilder_model::identity::{derive, Inputs, OperationId};
use meshbuilder_model::ComponentId;

const DEFAULT_FACES: usize = 1_000_000;
const BUDGET_PERCENT: f64 = 15.0;
/// Share of the components that a document with selection sets and recorded edits refers to.
const REFERENCED_PERCENT: usize = 1;

/// One corner of the mesh: origin vertex, twin half-edge, next half-edge, owning face.
#[derive(Clone, Copy, Default)]
struct HalfEdge {
    origin: u32,
    twin: u32,
    next: u32,
    face: u32,
}

/// One face: index of its first half-edge and its corner count.
#[derive(Clone, Copy, Default)]
struct Face {
    first_corner: u32,
    corners: u32,
}

fn main() {
    let faces = face_count();
    let vertices = faces;
    let edges = faces.saturating_mul(2);
    let corners = faces.saturating_mul(4);
    let components = vertices.saturating_add(edges).saturating_add(faces);

    let positions = vec![[0.0_f32; 3]; vertices];
    let mut half_edges = Vec::with_capacity(corners);
    for corner in 0..corners {
        half_edges.push(HalfEdge {
            origin: (corner % vertices) as u32,
            twin: ((corner ^ 1) % corners) as u32,
            next: ((corner + 1) % corners) as u32,
            face: (corner / 4) as u32,
        });
    }
    let mut face_records = Vec::with_capacity(faces);
    for face in 0..faces {
        face_records.push(Face {
            first_corner: (face * 4) as u32,
            corners: 4,
        });
    }

    let checksum = structure_checksum(&positions, &half_edges, &face_records);
    let position_bytes = allocated_bytes(&positions);
    let half_edge_bytes = allocated_bytes(&half_edges);
    let face_bytes = allocated_bytes(&face_records);
    let mesh_bytes = position_bytes + half_edge_bytes + face_bytes;
    let budget_bytes = (mesh_bytes as f64 * BUDGET_PERCENT / 100.0) as usize;

    println!("MeshBuilder component identity measurement (OQ-02, ADR-0002)");
    println!("reference mesh: closed quad half-edge mesh, {faces} faces, single precision");
    println!("  vertices    {vertices:>12}   positions        {position_bytes:>14} B");
    println!("  edges       {edges:>12}");
    println!("  half-edges  {corners:>12}   half-edge records{half_edge_bytes:>14} B");
    println!("  faces       {faces:>12}   face records     {face_bytes:>14} B");
    println!("  components  {components:>12}");
    println!("  structure checksum {checksum:016x}");
    println!("  baseline mesh bytes {mesh_bytes:>14} B");
    println!("  budget (15 %)       {budget_bytes:>14} B");
    println!();

    // Dense layout: one 64-bit identifier for every vertex, edge and face, held for the lifetime of
    // the geometry.
    let operation = OperationId::new(0x0f1e_2d3c_4b5a_6978_8796_a5b4_c3d2_e1f0);
    let mut vertex_ids = Vec::with_capacity(vertices);
    let mut edge_ids = Vec::with_capacity(edges);
    let mut face_ids = Vec::with_capacity(faces);
    let started = Instant::now();
    for ordinal in 0..vertices {
        vertex_ids.push(derive(operation, Inputs::none(), ordinal as u32));
    }
    for ordinal in 0..edges {
        edge_ids.push(derive(
            operation,
            Inputs::Ordered(&[ComponentId::new(ordinal as u64)]),
            ordinal as u32,
        ));
    }
    for ordinal in 0..faces {
        face_ids.push(derive(
            operation,
            Inputs::Ordered(&[
                ComponentId::new(ordinal as u64),
                ComponentId::new((ordinal as u64).wrapping_add(1)),
            ]),
            ordinal as u32,
        ));
    }
    let derivation_elapsed = started.elapsed();

    let dense_bytes =
        allocated_bytes(&vertex_ids) + allocated_bytes(&edge_ids) + allocated_bytes(&face_ids);
    println!("layout                                  bytes   % of mesh   against the budget");
    print_layout(
        "dense, one 64-bit per component",
        dense_bytes,
        mesh_bytes,
        budget_bytes,
    );
    drop(vertex_ids);
    drop(edge_ids);
    drop(face_ids);

    // Referenced layout: identifiers live in a side table for the components that a selection set,
    // recorded edit or override names, as a payload of slots and identifiers.
    let referenced = components.saturating_mul(REFERENCED_PERCENT) / 100;
    let referenced_operation = OperationId::new(0x2718_2818_2845_9045_2353_6028_7471_3535);
    let mut slots = Vec::with_capacity(referenced);
    let mut referenced_ids = Vec::with_capacity(referenced);
    for slot in 0..referenced {
        slots.push(slot as u32);
        referenced_ids.push(derive(referenced_operation, Inputs::none(), slot as u32));
    }
    let referenced_bytes = allocated_bytes(&slots) + allocated_bytes(&referenced_ids);
    print_layout(
        &format!("referenced only ({REFERENCED_PERCENT} % of components)"),
        referenced_bytes,
        mesh_bytes,
        budget_bytes,
    );
    drop(slots);
    drop(referenced_ids);

    let derived = vertices.saturating_add(edges).saturating_add(faces);
    let nanos = derivation_elapsed.as_nanos();
    let per_identifier = if derived > 0 {
        nanos as f64 / derived as f64
    } else {
        0.0
    };
    println!();
    println!(
        "derivation: {derived} identifiers in {:.3} ms ({per_identifier:.1} ns per identifier)",
        derivation_elapsed.as_secs_f64() * 1000.0
    );
    println!();

    println!("projection to 10,000,000 faces (every structure is linear in the face count):");
    let scale = 10_000_000.0 / faces as f64;
    println!(
        "  baseline mesh bytes {:>14} B",
        (mesh_bytes as f64 * scale) as u64
    );
    println!(
        "  dense identifiers   {:>14} B  {:>5.1} %",
        (dense_bytes as f64 * scale) as u64,
        percent(dense_bytes, mesh_bytes)
    );
    println!(
        "  referenced identifiers {:>11} B  {:>5.1} %",
        (referenced_bytes as f64 * scale) as u64,
        percent(referenced_bytes, mesh_bytes)
    );
    println!(
        "  budget (15 %)       {:>14} B",
        (budget_bytes as f64 * scale) as u64
    );
}

/// Reads every field so that the built structure is complete and cannot be optimised away.
fn structure_checksum(positions: &[[f32; 3]], half_edges: &[HalfEdge], faces: &[Face]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for position in positions {
        for axis in position {
            hash = hash.rotate_left(5) ^ u64::from(axis.to_bits());
        }
    }
    for half_edge in half_edges {
        hash = hash.rotate_left(5)
            ^ u64::from(half_edge.origin)
            ^ (u64::from(half_edge.twin) << 16)
            ^ (u64::from(half_edge.next) << 32)
            ^ (u64::from(half_edge.face) << 48);
    }
    for face in faces {
        hash = hash.rotate_left(5) ^ u64::from(face.first_corner) ^ (u64::from(face.corners) << 32);
    }
    hash
}

fn face_count() -> usize {
    match std::env::var("MESHBUILDER_IDENTITY_FACES") {
        Ok(value) => match value.trim().parse::<usize>() {
            Ok(count) if count > 0 => count,
            _ => DEFAULT_FACES,
        },
        Err(_) => DEFAULT_FACES,
    }
}

fn allocated_bytes<T>(items: &Vec<T>) -> usize {
    items.capacity() * size_of::<T>()
}

fn percent(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        100.0 * part as f64 / whole as f64
    }
}

fn print_layout(name: &str, bytes: usize, mesh_bytes: usize, budget_bytes: usize) {
    let verdict = if bytes <= budget_bytes {
        "within"
    } else {
        "over"
    };
    println!(
        "{name:<38} {bytes:>12} {percent:>9.1} % {verdict:>9} ({} B {verdict} the budget)",
        bytes.abs_diff(budget_bytes),
        percent = percent(bytes, mesh_bytes),
    );
}
