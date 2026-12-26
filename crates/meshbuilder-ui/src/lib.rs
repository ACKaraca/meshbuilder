//! The interface of MeshBuilder on the components of `arc-ui` and `arc-app`: picking of vertices,
//! edges and faces ([`pick`]) and the controller of the viewport and the command line that acts
//! on what is picked ([`interaction`]). The application wires them.

pub mod error;
pub mod interaction;
pub mod pick;
