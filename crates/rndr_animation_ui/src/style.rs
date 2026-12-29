//! Semantic visual tokens for the anime cutscene studio UI, multi-track
//! timeline canvas, and built-in `Astral Eclipse` demo cutscene.

/// Dark-studio chrome palette, layout spacing, and corner-radius tokens.
pub(crate) mod studio {
    use rndr_core::Color;

    pub const BG_APP: Color = Color::rgb(0.043, 0.051, 0.071);
    pub const BG_PANEL: Color = Color::rgb(0.071, 0.086, 0.122);
    pub const BG_SURFACE: Color = Color::rgb(0.098, 0.122, 0.173);
    pub const BG_CONTROL: Color = Color::rgb(0.122, 0.153, 0.212);
    pub const BG_STAGE_MATTE: Color = Color::rgb(0.024, 0.029, 0.042);

    pub const BORDER_SUBTLE: Color = Color::rgb(0.165, 0.200, 0.275);
    pub const BORDER_STRONG: Color = Color::rgb(0.245, 0.300, 0.405);

    pub const TEXT_PRIMARY: Color = Color::rgb(0.937, 0.953, 0.980);
    pub const TEXT_SECONDARY: Color = Color::rgb(0.620, 0.675, 0.770);
    pub const TEXT_MUTED: Color = Color::rgb(0.435, 0.490, 0.590);

    pub const CRIMSON: Color = Color::rgb(0.96, 0.27, 0.37);
    pub const CYAN: Color = Color::rgb(0.18, 0.82, 0.96);
    pub const CYAN_BG: Color = Color::rgb(0.07, 0.24, 0.31);
    pub const AMBER: Color = Color::rgb(0.98, 0.72, 0.20);
    pub const AMBER_BG: Color = Color::rgb(0.28, 0.20, 0.06);
    pub const VIOLET: Color = Color::rgb(0.67, 0.46, 0.98);
    pub const VIOLET_BG: Color = Color::rgb(0.20, 0.13, 0.32);
    pub const EMERALD: Color = Color::rgb(0.22, 0.84, 0.54);
    pub const EMERALD_BG: Color = Color::rgb(0.07, 0.25, 0.17);

    /// Spacing between stacked cue-monitor lines.
    pub const GAP_XS: f32 = 4.0;
    /// Tight spacing for shot quick-jump tabs and telemetry card rows.
    pub const GAP_TIGHT: f32 = 5.0;
    /// Compact spacing between related toolbar or inspector controls.
    pub const GAP_SM: f32 = 6.0;
    /// Standard spacing between header groups, inspector sections, and transport groups.
    pub const GAP_MD: f32 = 8.0;
    /// Wide spacing across top-level header bar regions.
    pub const GAP_LG: f32 = 10.0;

    /// Corner radius for pills and buttons.
    pub const RADIUS_SM: f32 = 4.0;
    /// Corner radius for inspector cards.
    pub const RADIUS_MD: f32 = 5.0;
    /// Corner radius for the framed stage matte viewport.
    pub const RADIUS_LG: f32 = 6.0;
}

/// Color palette for the dark studio multi-track timeline canvas.
pub(crate) mod timeline {
    use rndr_core::Color;

    pub const BG: Color = Color::rgb(0.055, 0.067, 0.094);
    pub const HEADER_BG: Color = Color::rgb(0.075, 0.090, 0.125);
    pub const RULER_BG: Color = Color::rgb(0.086, 0.104, 0.145);
    pub const LANE_EVEN: Color = Color::rgb(0.064, 0.078, 0.110);
    pub const LANE_ODD: Color = Color::rgb(0.052, 0.063, 0.090);
    pub const GRID_MINOR: Color = Color::rgba(0.28, 0.34, 0.46, 0.22);
    pub const GRID_MAJOR: Color = Color::rgba(0.42, 0.50, 0.66, 0.34);
    pub const DIVIDER: Color = Color::rgb(0.165, 0.200, 0.275);
    pub const TEXT_PRIMARY: Color = Color::rgb(0.92, 0.94, 0.98);
    pub const TEXT_MUTED: Color = Color::rgb(0.56, 0.63, 0.74);
    pub const SHOT_META_TEXT: Color = Color::rgba(0.86, 0.90, 0.98, 0.78);
    pub const BADGE_BG: Color = Color::rgba(0.06, 0.08, 0.13, 0.94);

    pub const PLAYHEAD: Color = Color::rgb(0.96, 0.27, 0.37);
    pub const PLAYHEAD_GLOW: Color = Color::rgba(0.96, 0.27, 0.37, 0.22);
    pub const HOVER_LINE: Color = Color::rgba(0.82, 0.88, 0.98, 0.26);

    pub const HIT_STOP: Color = Color::rgb(0.98, 0.72, 0.20);
    pub const HIT_STOP_BORDER: Color = Color::rgb(1.0, 0.92, 0.65);
    pub const IMPACT_RED: Color = Color::rgb(0.98, 0.26, 0.32);
    pub const IMPACT_CORE: Color = Color::rgb(1.0, 0.98, 0.95);
    pub const SAKUGA_CYAN: Color = Color::rgb(0.18, 0.82, 0.96);
    pub const GPU_VIOLET: Color = Color::rgb(0.65, 0.42, 0.98);
    pub const SUBTITLE_TEAL: Color = Color::rgb(0.14, 0.68, 0.60);
    pub const SUBTITLE_BORDER: Color = Color::rgb(0.32, 0.88, 0.80);

    pub const TRANSITION_FADE: Color = Color::rgb(0.68, 0.78, 0.96);
    pub const TRANSITION_FLASH: Color = Color::rgb(1.0, 0.90, 0.50);
    pub const TRANSITION_IRIS: Color = Color::rgb(0.76, 0.62, 0.98);

    pub const CUE_BGM: Color = Color::rgb(0.38, 0.56, 0.98);
    pub const CUE_SFX: Color = Color::rgb(0.98, 0.52, 0.24);
    pub const CUE_VOICE: Color = Color::rgb(0.24, 0.84, 0.56);
    pub const CUE_AMBIENCE: Color = Color::rgb(0.34, 0.74, 0.82);
    pub const CUE_EVENT: Color = Color::rgb(0.96, 0.36, 0.78);

    pub const SHOT_COLORS: [Color; 5] = [
        Color::rgb(0.24, 0.38, 0.66),
        Color::rgb(0.54, 0.24, 0.46),
        Color::rgb(0.22, 0.48, 0.54),
        Color::rgb(0.46, 0.34, 0.64),
        Color::rgb(0.56, 0.36, 0.24),
    ];
}

/// Cel-art palette and sakuga geometry constants for the built-in
/// `Astral Eclipse` studio demo cutscene.
pub(crate) mod demo {
    use rndr_core::Color;

    // Shot stage backgrounds.
    pub const SHOT1_BG: Color = Color::rgb(0.04, 0.05, 0.11);
    pub const SHOT2_BG: Color = Color::rgb(0.09, 0.04, 0.12);
    pub const SHOT3_BG: Color = Color::rgb(0.05, 0.06, 0.13);

    // Sakuga speedlines, slash ribbon, and smear arc.
    pub const SPEEDLINE_PRIMARY: Color = Color::rgba(0.75, 0.94, 1.0, 0.85);
    pub const SPEEDLINE_ACCENT: Color = Color::rgba(1.0, 0.32, 0.48, 0.90);
    pub const SLASH_CORE: Color = Color::rgb(0.96, 0.99, 1.0);
    pub const SLASH_EDGE: Color = Color::rgb(0.16, 0.82, 1.0);
    pub const SMEAR_INNER_RADIUS: f32 = 135.0;
    pub const SMEAR_OUTER_RADIUS: f32 = 260.0;
    pub const SMEAR_BANDS: [Color; 3] = [
        Color::rgba(0.96, 0.24, 0.42, 0.30),
        Color::rgba(0.24, 0.84, 1.0, 0.46),
        Color::rgba(0.96, 0.98, 1.0, 0.65),
    ];
    pub const SMEAR_INK: Color = Color::rgb(0.06, 0.05, 0.12);

    // Sky, moon, and stars.
    pub const SKY_CRIMSON_TOP: Color = Color::rgb(0.16, 0.04, 0.14);
    pub const SKY_NIGHT_TOP: Color = Color::rgb(0.03, 0.05, 0.13);
    pub const SKY_CRIMSON_BOTTOM: Color = Color::rgb(0.32, 0.09, 0.19);
    pub const SKY_NIGHT_BOTTOM: Color = Color::rgb(0.12, 0.15, 0.30);
    pub const MOON_CRIMSON: Color = Color::rgb(1.0, 0.86, 0.82);
    pub const MOON_NIGHT: Color = Color::rgb(0.94, 0.97, 1.0);
    pub const MOON_HALO_CRIMSON: Color = Color::rgba(1.0, 0.28, 0.45, 0.42);
    pub const MOON_HALO_NIGHT: Color = Color::rgba(0.28, 0.72, 1.0, 0.34);
    pub const MOON_OUTLINE: Color = Color::rgba(0.18, 0.22, 0.38, 0.35);
    pub const STAR_FILL: Color = Color::rgba(0.92, 0.96, 1.0, 0.78);

    // Far shrine mountains & torii silhouette.
    pub const MOUNTAIN_FILL: Color = Color::rgb(0.08, 0.10, 0.19);
    pub const MOUNTAIN_OUTLINE: Color = Color::rgb(0.16, 0.22, 0.36);
    pub const TORII_FILL: Color = Color::rgb(0.16, 0.08, 0.16);
    pub const TORII_INK: Color = Color::rgb(0.05, 0.04, 0.09);

    // Mid-ground skyline & rooftop battle stage.
    pub const BUILDING_FILL: Color = Color::rgb(0.055, 0.070, 0.135);
    pub const BUILDING_OUTLINE: Color = Color::rgb(0.14, 0.20, 0.34);
    pub const WINDOW_GLOW_CYAN: Color = Color::rgba(0.18, 0.84, 1.0, 0.75);
    pub const WINDOW_GLOW_AMBER: Color = Color::rgba(1.0, 0.74, 0.26, 0.72);
    pub const ROOFTOP_FILL: Color = Color::rgb(0.07, 0.08, 0.14);
    pub const ROOFTOP_OUTLINE: Color = Color::rgb(0.24, 0.36, 0.58);

    // Foreground drifting embers.
    pub const EMBER_CRIMSON: Color = Color::rgba(1.0, 0.38, 0.54, 0.72);
    pub const EMBER_CYAN: Color = Color::rgba(0.26, 0.88, 1.0, 0.76);

    // Hero character rig, scarf, katana, and face.
    pub const SCARF_BANDS: [Color; 3] = [
        Color::rgb(0.92, 0.16, 0.30),
        Color::rgb(0.96, 0.24, 0.36),
        Color::rgb(0.76, 0.10, 0.24),
    ];
    pub const SCARF_INK: Color = Color::rgb(0.08, 0.04, 0.10);
    pub const HERO_INK: Color = Color::rgb(0.06, 0.05, 0.11);
    pub const HERO_LEG_FILL: Color = Color::rgb(0.12, 0.15, 0.25);
    pub const HERO_TORSO_FILL: Color = Color::rgb(0.16, 0.20, 0.34);
    pub const HERO_TORSO_SHADOW: Color = Color::rgba(0.06, 0.08, 0.16, 0.65);
    pub const HERO_TORSO_RIM: Color = Color::rgba(0.32, 0.86, 1.0, 0.72);
    pub const HERO_SASH_FILL: Color = Color::rgb(0.88, 0.18, 0.32);
    pub const HERO_ARM_FILL: Color = Color::rgb(0.18, 0.23, 0.38);
    pub const HERO_FOREARM_FILL: Color = Color::rgb(0.22, 0.27, 0.42);
    pub const KATANA_GUARD_FILL: Color = Color::rgb(0.96, 0.76, 0.26);
    pub const KATANA_BLADE_BASE: Color = Color::rgb(0.86, 0.96, 1.0);
    pub const KATANA_BLADE_MID: Color = Color::rgb(0.32, 0.88, 1.0);
    pub const KATANA_BLADE_TIP: Color = Color::rgb(0.96, 0.99, 1.0);
    pub const KATANA_BLADE_OUTLINE: Color = Color::rgb(0.08, 0.14, 0.24);
    pub const HERO_SKIN_FILL: Color = Color::rgb(0.99, 0.89, 0.84);
    pub const HERO_HAIR_FILL: Color = Color::rgb(0.11, 0.13, 0.24);
    pub const HERO_HAIR_RIM: Color = Color::rgba(0.30, 0.82, 1.0, 0.55);
    pub const HERO_EYE_COLOR: Color = Color::rgb(0.14, 0.68, 0.96);
    pub const HERO_IRIS_HIGHLIGHT: Color = Color::rgb(0.84, 0.98, 1.0);
}
