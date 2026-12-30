//! Colours. Each film has its own, so they aren't those of the theme.

use rndr_core::Color;

/// A colour as in a paint box: `0xRRGGBB`.
pub const fn ink(hex: u32) -> Color {
    Color::rgb(part(hex, 16), part(hex, 8), part(hex, 0))
}

const fn part(hex: u32, shift: u32) -> f32 {
    ((hex >> shift) & 0xff) as f32 / 255.0
}

/// Around the names of the programme, and between them.
pub const MARGIN: f32 = 48.0;
pub const LINES: f32 = 10.0;
/// Between the posters, and between one and its name.
pub const APART: f32 = 14.0;
pub const UNDER: f32 = 6.0;
/// The corners of a poster.
pub const ROUND: f32 = 10.0;

/// Between what is in the apps of Interface, from the smallest to the edge of an app.
pub const TIGHT: f32 = 3.0;
pub const NEAR: f32 = 8.0;
pub const ROOM: f32 = 12.0;
pub const WIDE: f32 = 17.0;
pub const EDGE: f32 = 21.0;
