#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod level;

pub use level::Level;
pub use rndr_core::Color;
pub use rndr_motion::glam::Vec3;
pub use rndr_motion::{
    Edit, Look, Moment, Object, ObjectId, Phase, Play, PlayEvent, Project, Role, Score, Shape,
    SkyKind,
};
pub use rndr_motion_ui::{Piece, Player};

/// All that most games need, for `use rndr_game::prelude::*`.
pub mod prelude {
    pub use crate::{
        Color, Level, Moment, Object, ObjectId, Phase, Piece, PlayEvent, Player, Role, Shape,
        SkyKind, Vec3,
    };
}
