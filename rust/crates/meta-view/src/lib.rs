//! Drawing of molecules and picking of atoms, without any controls.
//!
//! Lengths are in ångström and in `f32`. On the screen, x points right, y up and z to the viewer.

mod camera;
mod draw;
mod scene;

pub use camera::Camera;
pub use draw::{FORMAT, Renderer, ViewError, picture};
pub use glam;
pub use image::RgbaImage;
pub use scene::{Ball, Look, Scene, Stick};
pub use wgpu;
