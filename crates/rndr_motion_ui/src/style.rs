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

/// The colours of the looks a HUD can have.
pub(crate) mod hud {
    use rndr_core::Color;

    /// A colour that is written as on the web.
    const fn web(hex: u32) -> Color {
        Color::rgb(
            ((hex >> 16) & 255) as f32 / 255.0,
            ((hex >> 8) & 255) as f32 / 255.0,
            (hex & 255) as f32 / 255.0,
        )
    }

    /// What is written, and what matters less.
    pub const INK: [Color; 2] = [web(0xffffff), web(0xb9c4e2)];
    pub const SHADE: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);

    /// Neon signs at night.
    pub mod arcade {
        use super::{web, Color};
        pub const BACK: Color = Color::rgba(0.035, 0.035, 0.085, 0.80);
        pub const EDGE: Color = Color::rgba(1.0, 1.0, 1.0, 0.20);
        pub const HEALTH: [Color; 2] = [web(0x9dff6a), web(0x12d68a)];
        pub const LOW: [Color; 2] = [web(0xff7a59), web(0xff2350)];
        pub const FOE: [Color; 2] = [web(0xff5a7d), web(0xd3124f)];
        pub const LOST: Color = web(0xffe9b8);
        pub const POWER: [Color; 2] = [web(0x55e6ff), web(0x4b6bff)];
        pub const GOLD: Color = web(0xffc93c);
        pub const PLAYERS: [Color; 4] =
            [web(0x27d3ff), web(0xff4fa0), web(0xb6f23a), web(0xffa62e)];
    }

    /// Soft and light, and out of the way.
    pub mod clean {
        use super::{web, Color};
        pub const BACK: Color = Color::rgba(0.07, 0.08, 0.11, 0.66);
        pub const EDGE: Color = Color::rgba(1.0, 1.0, 1.0, 0.12);
        pub const HEALTH: [Color; 2] = [web(0x7bec95), web(0x34c96a)];
        pub const LOW: [Color; 2] = [web(0xff9a76), web(0xff5a4d)];
        pub const FOE: [Color; 2] = [web(0xff8a7a), web(0xf0524a)];
        pub const LOST: Color = web(0xffffff);
        pub const POWER: [Color; 2] = [web(0x86c5ff), web(0x4a8dff)];
        pub const GOLD: Color = web(0xffd257);
        pub const PLAYERS: [Color; 4] =
            [web(0x5aa8ff), web(0xff9f4a), web(0x6fdc8c), web(0xc78bff)];
    }

    /// Gold on dark wood.
    pub mod legend {
        use super::{web, Color};
        pub const INK: [Color; 2] = [web(0xf8edd0), web(0xc9b58a)];
        pub const BACK: Color = Color::rgba(0.085, 0.060, 0.045, 0.86);
        pub const EDGE: Color = web(0xb08a45);
        pub const HEALTH: [Color; 2] = [web(0xe4574a), web(0x96211f)];
        pub const LOW: [Color; 2] = [web(0xff8a3c), web(0xc22a12)];
        pub const FOE: [Color; 2] = [web(0xb668d8), web(0x5e2586)];
        pub const LOST: Color = web(0xf2d9a0);
        pub const POWER: [Color; 2] = [web(0x5f9cff), web(0x2646a0)];
        pub const GOLD: Color = web(0xf0c050);
        pub const PLAYERS: [Color; 4] =
            [web(0x4f9ad8), web(0xd8743c), web(0x74ad55), web(0xa877cf)];
    }

    /// Light on the glass of a helmet.
    pub mod visor {
        use super::{web, Color};
        pub const INK: [Color; 2] = [web(0xe6fbff), web(0x8fc3cf)];
        pub const BACK: Color = Color::rgba(0.015, 0.075, 0.095, 0.62);
        pub const EDGE: Color = Color::rgba(0.42, 0.93, 1.0, 0.42);
        pub const HEALTH: [Color; 2] = [web(0xa9f6ff), web(0x3fd2e8)];
        pub const LOW: [Color; 2] = [web(0xff8a5c), web(0xff3b30)];
        pub const FOE: [Color; 2] = [web(0xff6a5e), web(0xe02c22)];
        pub const LOST: Color = web(0xffffff);
        pub const POWER: [Color; 2] = [web(0x7deaff), web(0x1d9fc4)];
        pub const GOLD: Color = web(0xffb938);
        pub const PLAYERS: [Color; 4] =
            [web(0x5be7ff), web(0xffb938), web(0x9dff8a), web(0xff7ad1)];
    }

    /// Plums, honey and cream.
    pub mod cozy {
        use super::{web, Color};
        pub const INK: [Color; 2] = [web(0xfff6e6), web(0xe7cfc9)];
        pub const BACK: Color = Color::rgba(0.250, 0.150, 0.230, 0.84);
        pub const EDGE: Color = Color::rgba(1.0, 0.92, 0.82, 0.34);
        pub const HEALTH: [Color; 2] = [web(0xff9aa9), web(0xf0607c)];
        pub const LOW: [Color; 2] = [web(0xffb27a), web(0xff7043)];
        pub const FOE: [Color; 2] = [web(0xb59af0), web(0x8262cf)];
        pub const LOST: Color = web(0xfff0d8);
        pub const POWER: [Color; 2] = [web(0xa5e3c4), web(0x5dbd95)];
        pub const GOLD: Color = web(0xffcf6b);
        pub const PLAYERS: [Color; 4] =
            [web(0x7cc7ee), web(0xf793b0), web(0x9ad97c), web(0xf7b267)];
    }

    /// Something written on paper.
    pub mod paper {
        use super::{web, Color};
        pub const SHEET: [Color; 2] = [web(0xf6ecd2), web(0xe6d5ae)];
        pub const EDGE: Color = web(0xc2a878);
        pub const INK: Color = web(0x3a2a1c);
    }
}
