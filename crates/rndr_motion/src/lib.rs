//! 3D scenes whose surfaces are live 2D canvases.
//!
//! [`Scene3d`] is plain data: a camera, a light, and cubes. Any face of a cube
//! can carry a [`FaceCanvas`], which is an ordinary recorded
//! [`rndr_paint::Canvas`]. [`Scene3d::pick`] goes the other way, from a point
//! in the viewport to a point on that canvas, so a face can be drawn on.
//!
//! With the `viewport` feature, [`Viewport`] draws a scene at an
//! [`EffectSlot`](rndr_core::EffectSlot), in a window or a headless export.
//!
//! ```
//! use rndr_motion::{Cube, Face, Scene3d};
//!
//! let mut scene = Scene3d::default();
//! scene.cubes.push(Cube::default());
//! scene.camera.yaw = 0.0;
//! scene.camera.pitch = 0.0;
//! let hit = scene.pick([0.5, 0.5], 1.0).unwrap();
//! assert_eq!(hit.face, Face::Front);
//! assert!((hit.uv[0] - 0.5).abs() < 1e-5);
//! ```
#![deny(missing_docs)]

mod scene;
#[cfg(feature = "viewport")]
mod viewport;

pub use glam;
pub use scene::{Cube, Face, FaceCanvas, Hit, Light, OrbitCamera, Scene3d};
#[cfg(feature = "viewport")]
pub use viewport::{SharedScene, Viewport};
