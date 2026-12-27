//! The interface of MeshBuilder on the components of `arc-ui` and `arc-app`: picking of vertices,
//! edges and faces ([`pick`], [`region`]), the handles that move them ([`gizmo`]) and the controller of the viewport and the command line that acts
//! on what is picked ([`interaction`]). The application wires them.
//!
//! [`picture`] draws pictures of a document without a window, for the application and the CLI.

mod brush;
mod cutting;
pub mod error;
mod focus;
pub mod form;
pub mod gizmo;
pub mod interaction;
pub mod live;
pub mod materials;
mod modifiers;
pub mod panels;
pub mod pick;
pub mod picture;
mod playing;
pub mod region;
pub mod sculpt;
mod selecting;
mod session;
pub mod shade;
pub mod shortcuts;
pub mod timeline;
mod tooling;
