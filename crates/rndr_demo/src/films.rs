//! What is on.

use crate::film::Title;

mod after_rain;
mod first_light;
mod interface;
mod movement;
mod paper_sea;
mod stardust;

/// Every film, in the order they show.
pub const PROGRAMME: &[Title] = &[
    first_light::TITLE,
    movement::TITLE,
    after_rain::TITLE,
    interface::TITLE,
    paper_sea::TITLE,
    stardust::TITLE,
];
