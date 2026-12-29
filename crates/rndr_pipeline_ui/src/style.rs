//! Semantic dark-studio color palette, spacing, padding, corner-radius, and 3D
//! look-dev viewport lighting tokens for the RNDR Material Studio & Finish
//! Review workstation.
//!
//! All literal [`rndr_core::Color`] values, corner radii, and layout spacing
//! constants live here so `preview.rs`, `studio.rs`, `main.rs`, and `lib.rs`
//! reference semantic tokens exclusively.

use rndr_core::Color;
use rndr_pipeline::LinearRgb;

/// Convert a linear PBR [`LinearRgb`] color into a display sRGB [`Color`]
/// suitable for UI material swatch chips.
#[inline]
pub(crate) fn linear_rgb_swatch(rgb: LinearRgb) -> Color {
    let encode = |c: f32| -> f32 {
        let clamped = if c.is_finite() {
            c.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if clamped <= 0.003_130_8 {
            clamped * 12.92
        } else {
            1.055 * clamped.powf(1.0 / 2.4) - 0.055
        }
    };
    Color::rgb(encode(rgb.r), encode(rgb.g), encode(rgb.b))
}

/// Dark-studio chrome palette, panel dimensions, spacing, padding, and corner
/// radius tokens.
pub(crate) mod studio {
    use rndr_core::Color;

    // Surface hierarchy (deep obsidian slate workstation).
    pub const BG_APP: Color = Color::rgb(0.039, 0.045, 0.062);
    pub const BG_PANEL: Color = Color::rgb(0.064, 0.076, 0.106);
    pub const BG_SURFACE: Color = Color::rgb(0.092, 0.109, 0.150);
    pub const BG_SURFACE_ACTIVE: Color = Color::rgb(0.116, 0.156, 0.228);
    pub const BG_CONTROL: Color = Color::rgb(0.118, 0.142, 0.194);
    pub const BG_STAGE_MATTE: Color = Color::rgb(0.022, 0.027, 0.038);
    pub const BG_MUTED_ROW: Color = Color::rgb(0.062, 0.070, 0.094);
    pub const BG_OUTLINER_ACTIVE: Color = Color::rgb(0.165, 0.295, 0.490);
    pub const BG_HUD_BAR: Color = Color::rgb(0.046, 0.058, 0.084);

    // Borders.
    pub const BORDER_SUBTLE: Color = Color::rgb(0.158, 0.188, 0.256);
    pub const BORDER_STRONG: Color = Color::rgb(0.248, 0.298, 0.402);
    pub const BORDER_ACTIVE: Color = Color::rgb(0.20, 0.80, 0.96);

    // Typography.
    pub const TEXT_PRIMARY: Color = Color::rgb(0.945, 0.960, 0.985);
    pub const TEXT_SECONDARY: Color = Color::rgb(0.640, 0.695, 0.790);
    pub const TEXT_MUTED: Color = Color::rgb(0.435, 0.490, 0.590);

    // Semantic accents.
    pub const CORAL: Color = Color::rgb(0.96, 0.30, 0.38);
    pub const CORAL_BG: Color = Color::rgb(0.30, 0.09, 0.13);
    pub const CYAN: Color = Color::rgb(0.18, 0.82, 0.96);
    pub const CYAN_BG: Color = Color::rgb(0.07, 0.23, 0.31);
    pub const BLUE: Color = Color::rgb(0.34, 0.62, 0.98);
    pub const BLUE_BG: Color = Color::rgb(0.12, 0.25, 0.45);
    pub const AMBER: Color = Color::rgb(0.98, 0.72, 0.22);
    pub const AMBER_BG: Color = Color::rgb(0.28, 0.20, 0.06);
    pub const VIOLET: Color = Color::rgb(0.68, 0.48, 0.98);
    pub const VIOLET_BG: Color = Color::rgb(0.20, 0.13, 0.32);
    pub const EMERALD: Color = Color::rgb(0.22, 0.84, 0.56);
    pub const EMERALD_BG: Color = Color::rgb(0.07, 0.25, 0.17);
    pub const SLATE_TAG_BG: Color = Color::rgb(0.105, 0.125, 0.168);

    // Opacity & patina progress bar tokens.
    pub const BAR_TRACK: Color = Color::rgb(0.048, 0.058, 0.082);
    pub const BAR_FILL_ACTIVE: Color = Color::rgb(0.18, 0.82, 0.96);
    pub const BAR_FILL_NORMAL: Color = Color::rgb(0.46, 0.56, 0.72);
    pub const BAR_FILL_MUTED: Color = Color::rgb(0.24, 0.28, 0.36);
    pub const PATINA_FILL: Color = Color::rgb(0.32, 0.62, 0.98);

    // Layout dimensions.
    pub const HEADER_HEIGHT: f32 = 46.0;
    pub const LEFT_PANEL_WIDTH: f32 = 280.0;
    pub const LEFT_OUTLINER_WIDTH: f32 = 300.0;
    pub const RIGHT_PANEL_WIDTH: f32 = 340.0;
    pub const FINISH_BOTTOM_HEIGHT: f32 = 242.0;
    pub const FINISH_THUMBS_WIDTH: f32 = 326.0;
    pub const VIEWPORT_HUD_HEIGHT: f32 = 28.0;
    pub const SHADERBALL_VIEW_SIZE: f32 = 312.0;
    pub const THUMB_VIEW_SIZE: f32 = 72.0;
    pub const MINI_THUMB_SIZE: f32 = 62.0;
    pub const SWATCH_SIZE: f32 = 14.0;
    pub const SWATCH_SMALL: f32 = 11.0;
    pub const DOT_SIZE: f32 = 8.0;
    pub const BUTTON_HEIGHT: f32 = 24.0;
    pub const SMALL_BUTTON_HEIGHT: f32 = 22.0;
    pub const BAR_HEIGHT: f32 = 4.0;
    pub const PATINA_BAR_HEIGHT: f32 = 6.0;
    pub const BORDER_THIN: f32 = 1.0;

    // Spacing / gap tokens.
    pub const GAP_XXS: f32 = 3.0;
    pub const GAP_XS: f32 = 4.0;
    pub const GAP_TIGHT: f32 = 5.0;
    pub const GAP_SM: f32 = 6.0;
    pub const GAP_MD: f32 = 8.0;

    // Padding tokens.
    pub const PAD_NONE: f32 = 0.0;
    pub const PAD_BEZEL: f32 = 3.0;
    pub const PAD_TIGHT: f32 = 4.0;
    pub const PAD_SM: f32 = 6.0;
    pub const PAD_CARD: f32 = 8.0;
    pub const PAD_PANEL: f32 = 10.0;
    pub const PAD_HEADER_X: f32 = 14.0;

    // Corner radius tokens.
    pub const RADIUS_BAR: f32 = 2.0;
    pub const RADIUS_XS: f32 = 3.0;
    pub const RADIUS_SM: f32 = 4.0;
    pub const RADIUS_DOT: f32 = 4.0;
    pub const RADIUS_MD: f32 = 6.0;
    pub const RADIUS_LG: f32 = 8.0;
}

/// Visual tokens for the vector [`rndr_paint::Canvas`] Material Node Graph and
/// Finish Review Shader Editor strip.
pub(crate) mod graph {
    use rndr_core::Color;

    // Canvas backdrop & dot grid.
    pub const CANVAS_BG: Color = Color::rgb(0.031, 0.037, 0.052);
    pub const GRID_DOT_MINOR: Color = Color::rgba(0.32, 0.39, 0.52, 0.24);
    pub const GRID_DOT_MAJOR: Color = Color::rgba(0.48, 0.58, 0.76, 0.38);
    pub const COLUMN_BAND_BG: Color = Color::rgba(0.075, 0.092, 0.130, 0.36);
    pub const COLUMN_HEADER_TEXT: Color = Color::rgba(0.62, 0.70, 0.84, 0.72);

    // Node card chrome.
    pub const CARD_SHADOW: Color = Color::rgba(0.005, 0.008, 0.014, 0.58);
    pub const CARD_BODY: Color = Color::rgb(0.074, 0.088, 0.124);
    pub const CARD_BODY_SELECTED: Color = Color::rgb(0.098, 0.124, 0.178);
    pub const CARD_BODY_MUTED: Color = Color::rgb(0.055, 0.062, 0.084);
    pub const CARD_BORDER: Color = Color::rgb(0.185, 0.224, 0.305);
    pub const CARD_BORDER_SELECTED: Color = Color::rgb(0.22, 0.84, 0.98);
    pub const CARD_GLOW_SELECTED: Color = Color::rgba(0.20, 0.82, 0.98, 0.24);
    pub const CARD_BORDER_MUTED: Color = Color::rgb(0.130, 0.150, 0.198);

    // Category header bars.
    pub const HDR_GEOMETRY: Color = Color::rgb(0.08, 0.28, 0.38);
    pub const HDR_SMART_MASK: Color = Color::rgb(0.34, 0.23, 0.07);
    pub const HDR_SURFACE: Color = Color::rgb(0.09, 0.29, 0.21);
    pub const HDR_BLEND: Color = Color::rgb(0.23, 0.14, 0.38);
    pub const HDR_OUTPUT: Color = Color::rgb(0.10, 0.35, 0.28);
    pub const HDR_MUTED: Color = Color::rgb(0.11, 0.13, 0.17);

    // Category accent stripes.
    pub const ACCENT_GEOMETRY: Color = Color::rgb(0.18, 0.82, 0.96);
    pub const ACCENT_SMART_MASK: Color = Color::rgb(0.98, 0.72, 0.22);
    pub const ACCENT_SURFACE: Color = Color::rgb(0.22, 0.86, 0.58);
    pub const ACCENT_BLEND: Color = Color::rgb(0.70, 0.50, 0.98);
    pub const ACCENT_OUTPUT: Color = Color::rgb(0.28, 0.94, 0.68);
    pub const ACCENT_MUTED: Color = Color::rgb(0.36, 0.40, 0.48);

    // Typed port & wire colors.
    pub const PORT_GEOMETRY: Color = Color::rgb(0.20, 0.84, 0.98);
    pub const PORT_MASK: Color = Color::rgb(0.98, 0.74, 0.24);
    pub const PORT_COLOR: Color = Color::rgb(0.96, 0.42, 0.52);
    pub const PORT_SCALAR: Color = Color::rgb(0.28, 0.88, 0.62);
    pub const PORT_CORE: Color = Color::rgb(0.045, 0.055, 0.078);

    // Wire glow & disabled wire variants.
    pub const WIRE_GLOW_GEOMETRY: Color = Color::rgba(0.20, 0.84, 0.98, 0.22);
    pub const WIRE_GLOW_MASK: Color = Color::rgba(0.98, 0.74, 0.24, 0.22);
    pub const WIRE_GLOW_COLOR: Color = Color::rgba(0.96, 0.42, 0.52, 0.22);
    pub const WIRE_GLOW_SCALAR: Color = Color::rgba(0.28, 0.88, 0.62, 0.22);
    pub const WIRE_MUTED: Color = Color::rgba(0.34, 0.39, 0.48, 0.38);

    // Node card typography.
    pub const TEXT_TITLE: Color = Color::rgb(0.95, 0.97, 0.99);
    pub const TEXT_SUBTITLE: Color = Color::rgb(0.66, 0.72, 0.82);
    pub const TEXT_PORT: Color = Color::rgb(0.74, 0.80, 0.89);
    pub const TEXT_MUTED: Color = Color::rgb(0.44, 0.49, 0.58);

    // Canvas geometry metrics.
    pub const NODE_CORNER: f32 = 6.0;
    pub const SWATCH_CORNER: f32 = 3.0;
    pub const HEADER_HEIGHT: f32 = 22.0;
    pub const PORT_DOT_R: f32 = 4.2;
    pub const GRID_STEP: f32 = 22.0;
    pub const GRID_DOT_R: f32 = 1.05;
    pub const GRID_MAJOR_DOT_R: f32 = 1.6;
    pub const CANVAS_FIT_MARGIN: f32 = 20.0;
}

/// 3D Vulkan Finish Review look-dev studio sky, lights, and neutral PBR
/// material base factors.
pub(crate) mod viewport3d {
    use rndr_core::Color;

    // Neutral white base factor so baked PBR albedo map controls 100% of color.
    pub const MATERIAL_WHITE: Color = Color::rgb(1.0, 1.0, 1.0);
    // Dark graphite gunmetal for mechanical secondary collars/optics.
    pub const GRAPHITE_TRIM: Color = Color::rgb(0.18, 0.20, 0.24);
    // Cyan sensor optic glow accent.
    pub const SENSOR_GLOW: Color = Color::rgb(0.24, 0.88, 1.0);

    // Daylight-blue look-dev studio backdrop for hard-surface AXLE_07 review.
    pub const MECH_SKY_TOP: Color = Color::rgb(0.36, 0.47, 0.64);
    pub const MECH_SKY_HORIZON: Color = Color::rgb(0.48, 0.58, 0.73);
    pub const MECH_SKY_GROUND: Color = Color::rgb(0.24, 0.29, 0.37);

    // Moody slate-blue gallery backdrop for sculpted Ossified Brute review.
    pub const BRUTE_SKY_TOP: Color = Color::rgb(0.16, 0.20, 0.27);
    pub const BRUTE_SKY_HORIZON: Color = Color::rgb(0.26, 0.31, 0.39);
    pub const BRUTE_SKY_GROUND: Color = Color::rgb(0.11, 0.13, 0.17);

    // 3-point look-dev lighting rig.
    pub const KEY_SUN: Color = Color::rgb(0.98, 0.98, 1.0);
    pub const KEY_SPOT: Color = Color::rgb(0.96, 0.97, 1.0);
    pub const WARM_BOUNCE: Color = Color::rgb(1.0, 0.84, 0.66);
    pub const COOL_RIM: Color = Color::rgb(0.55, 0.80, 1.0);
    pub const FRONT_FILL: Color = Color::rgb(0.84, 0.90, 0.98);

    // Subtle matte turntable disc underneath hero look-dev asset.
    pub const TURNTABLE_DECK: Color = Color::rgb(0.18, 0.22, 0.29);
}
