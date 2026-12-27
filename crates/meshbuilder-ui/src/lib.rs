//! The interface of MeshBuilder on the components of `arc-ui` and `arc-app`: picking of vertices,
//! edges and faces ([`pick`], [`region`]), the handles that move them ([`gizmo`]) and the controller of the viewport and the command line that acts
//! on what is picked ([`interaction`]). The application wires them.

mod brush;
pub mod error;
mod focus;
pub mod form;
pub mod gizmo;
pub mod interaction;
pub mod live;
mod modifiers;
pub mod panels;
pub mod pick;
pub mod region;
pub mod sculpt;
mod selecting;
mod session;
pub mod shortcuts;
mod tooling;
