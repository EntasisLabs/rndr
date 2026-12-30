//! Short films made with rndr. Every frame is drawn as you watch, and everything in
//! them is made here, in code: the shapes, the materials, the music.
//!
//! `cargo run --release -p rndr_demo` opens the cinema.
#![deny(missing_docs)]

mod cinema;
mod film;
mod films;
mod making;
mod projector;
mod score;
mod speakers;
mod style;
mod tape;
#[cfg(test)]
mod tests;

pub use cinema::{shell, Act, Cinema};
pub use film::{Film, Frame, Title};
pub use films::PROGRAMME;
pub use projector::Projector;
pub use score::Score;
pub use tape::{film, still, Cut};
