//! Points and curves in 3D that a person can travel through: turn a sphere of
//! light, scroll through its surface, follow a strand to one point on it, and
//! come back out the same way.
//!
//! The host supplies a [`Scene`] of [`Point`]s and [`Strand`]s under its own
//! ids, a [`Route`] for the camera, and what choosing a point means. This
//! crate does the rest: projection, picking, focus, keyboard, assistive
//! technology and, with the `gpu` feature, drawing.
//!
//! ```
//! use rndr_core::{Color, Sim};
//! use rndr_space::{Point, Route, Scene, SpacePlugin, SpaceView, Strand};
//!
//! let scene = Scene::new(
//!     [Strand::new("tide", [[-0.8, 0.2, 0.0], [0.0, 0.0, 0.1], [0.8, -0.2, 0.0]])
//!         .color(Color::rgb(1.0, 0.37, 0.2))],
//!     [
//!         Point::on("survey", "tide", 1.0).named("Morning survey"),
//!         Point::on("notes", "tide", 1.6).named("Field notes"),
//!     ],
//! )?;
//!
//! let mut sim = Sim::new();
//! sim.app.add_plugin(SpacePlugin); // and gpu::SpaceRenderer to draw it
//! let route = Route::suiting(&scene);
//! let space = SpaceView::spawn(sim.world(), "Field notes", scene, route);
//!
//! // Later, in a system: a click, Enter and a screen reader all end up here.
//! let view = sim.world().get_mut::<SpaceView>(space.view).unwrap();
//! view.choose("survey");
//! assert_eq!(view.take_chosen(), ["survey"]);
//! # Ok::<(), rndr_space::SceneError>(())
//! ```
//!
//! # Layers
//!
//! Each layer works without the ones after it:
//!
//! - [`Scene`] is checked data. [`Camera`] and its [`Projection`] are math.
//! - [`Frame`] is a scene through a camera in a slot, from a [`Shot`]: where
//!   every point shows and what is under the pointer.
//! - [`Travel`] moves between the two ends of a [`Route`] and up to a point,
//!   and gives the [`Shot`] for each moment.
//! - [`SpaceView`] is all of it as a component, with input.
//! - `gpu::SpaceRenderer` draws each view's latest frame.
//!
//! None but the last touches a GPU, and the default features leave it out.
#![deny(missing_docs)]

mod camera;
mod curve;
mod frame;
#[cfg(feature = "gpu")]
pub mod gpu;
mod scene;
mod travel;
mod view;

pub use camera::{Camera, Projected, Projection, NEAR};
pub use frame::{Frame, Seen, Shot, REACH};
pub use scene::{Backdrop, Id, Point, Scene, SceneError, Shell, Strand, MAX_FIBERS};
pub use travel::{Level, Route, Travel};
pub use view::{Picture, Space, SpacePlugin, SpaceView, Tag};

/// Runs the README's example as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
