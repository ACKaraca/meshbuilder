//! The scene and polygon mesh model of MeshBuilder.
//!
//! A document holds scene objects ([`scene::OBJECT`]) and the mesh data they draw
//! ([`scene::MESH`]). An object has a name, a placement relative to its parent (the header
//! owner) and at most one mesh; several objects may share one mesh. A mesh is a parametric
//! primitive ([`primitive::Primitive`]) or an edited [`PolyMesh`].
//!
//! Vertices and faces carry identifiers derived from the operation that made them
//! ([`identity`]), so an edit that leaves a face alone leaves its identifier alone.
//!
//! Lengths are meters, angles radians and Z points up. Nothing here depends on a window, a GPU
//! or a file format.

pub mod error;
pub mod identity;
pub mod mesh;
pub mod ops;
pub mod primitive;
pub mod scene;
pub mod topology;
pub mod transform;

pub use identity::ComponentId;
pub use mesh::PolyMesh;
