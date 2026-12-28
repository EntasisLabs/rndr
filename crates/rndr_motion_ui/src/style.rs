//! Spacing, in points. Everything in the editor uses one of these.

/// Between things that belong together, such as tools or list rows.
#[cfg(feature = "editor")]
pub const TIGHT: f32 = 2.0;
/// Between a label and its field.
pub const SMALL: f32 = 4.0;
/// Between controls in a bar, and around them.
pub const BAR: f32 = 7.0;
/// Between groups in a panel, and around them.
pub const PANEL: f32 = 11.0;
/// Between sections of a panel.
#[cfg(feature = "editor")]
pub const GROUP: f32 = 14.0;
/// Between sections that have no lines or titles to tell them apart.
#[cfg(feature = "editor")]
pub const WIDE: f32 = 18.0;
/// Inside a card that stands alone in the middle, and between what does.
pub const CARD: f32 = 28.0;

/// What a picture that can be clicked is on.
#[cfg(feature = "editor")]
pub fn card(world: &rndr_core::World, canvas: &mut rndr_paint::Canvas, size: [f32; 2]) {
    use rndr_paint::{FillRule, Path};
    let theme = world
        .resource::<rndr_ui::UiTheme>()
        .cloned()
        .unwrap_or_default();
    let all = rndr_core::Rect {
        x: 0.0,
        y: 0.0,
        w: size[0],
        h: size[1],
    };
    let color = theme.color(rndr_ui::Token::Raised);
    canvas.fill(Path::round_rect(all, 6.0), color, FillRule::NonZero);
}
