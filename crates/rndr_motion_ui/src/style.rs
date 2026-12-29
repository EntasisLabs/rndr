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

/// Visual tokens for the interaction prompt and perspective-mode HUD overlay.
pub(crate) mod prompt_hud {
    use rndr_core::Color;

    pub const PILL_RADIUS: f32 = 12.0;
    pub const KEYCAP_RADIUS: f32 = 6.0;
    pub const PERSPECTIVE_RADIUS: f32 = 9.0;
    pub const DOT_GAP: f32 = super::BAR;

    pub const PILL_SHADOW: Color = Color::rgba(0.01, 0.02, 0.04, 0.42);
    pub const PILL_BG: Color = Color::rgba(0.06, 0.08, 0.13, 0.88);
    pub const PILL_BORDER: Color = Color::rgba(1.0, 1.0, 1.0, 0.20);
    pub const PILL_SPECULAR: Color = Color::rgba(1.0, 1.0, 1.0, 0.14);

    pub const KEYCAP_LIP: Color = Color::rgba(0.02, 0.03, 0.06, 0.65);
    pub const KEYCAP_BG: Color = Color::rgba(0.95, 0.97, 1.0, 0.96);
    pub const KEYCAP_BORDER: Color = Color::rgba(1.0, 1.0, 1.0, 0.65);
    pub const KEYCAP_INK: Color = Color::rgba(0.06, 0.08, 0.13, 1.0);

    pub const VERB_INK: Color = Color::rgba(0.97, 0.98, 1.0, 0.98);
    pub const LABEL_INK: Color = Color::rgba(0.76, 0.84, 0.95, 0.92);
    pub const PROGRESS_TRACK: Color = Color::rgba(1.0, 1.0, 1.0, 0.14);

    pub const PERSPECTIVE_BG: Color = Color::rgba(0.06, 0.08, 0.13, 0.80);
    pub const PERSPECTIVE_BORDER: Color = Color::rgba(1.0, 1.0, 1.0, 0.18);
    pub const PERSPECTIVE_INK: Color = Color::rgba(0.92, 0.95, 1.0, 0.94);
    pub const MINI_KEY_BG: Color = Color::rgba(1.0, 1.0, 1.0, 0.14);
    pub const MINI_KEY_BORDER: Color = Color::rgba(1.0, 1.0, 1.0, 0.30);
    pub const MINI_KEY_INK: Color = Color::rgba(0.96, 0.98, 1.0, 0.96);

    pub const FALLBACK_ACCENT: Color = Color::rgba(0.36, 0.78, 1.0, 0.95);
}
