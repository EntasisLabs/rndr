#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod level;

pub use level::{Hand, Level};
pub use rndr_core::{Color, KeyCode};
pub use rndr_motion::glam::{Vec2, Vec3};
pub use rndr_motion::{
    Attack, Corner, Edit, Form, Happening, Look, Make, Moment, Object, ObjectId, Phase, Play,
    PlayEvent, Project, Question, Role, Score, Shape, Sketch, SketchError, SkyKind, Strength,
    Track,
};
#[cfg(not(target_arch = "wasm32"))]
pub use rndr_motion_ui::Rehearsal;
pub use rndr_motion_ui::{PadButton, Piece, Player, Stage};

#[doc = include_str!("../GUIDE.md")]
pub mod guide {}

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        Attack, Color, Hand, Happening, KeyCode, Level, Look, Moment, Object, ObjectId, PadButton,
        Phase, Piece, Play, PlayEvent, Player, Question, Role, Shape, SkyKind, Strength, Track,
        Vec3,
    };
}
