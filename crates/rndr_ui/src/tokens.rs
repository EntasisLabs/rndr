//! Logical-point design tokens. Explicit settings; [`UiTheme::follow_system`]
//! opts into the desktop's light/dark preference.
use rndr_core::{Color, SystemAppearance, TextStyle};

/// Explicit appearance. [`UiTheme::follow_system`] picks it from the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    /// Light surfaces.
    #[default]
    Light,
    /// Dark surfaces.
    Dark,
}
/// Increased contrast is a distinct palette, not an accent tweak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contrast {
    /// Standard palette.
    #[default]
    Standard,
    /// Opaque high-contrast palette.
    High,
}
/// Density affects spacing/targets, not font size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// 32-point minimum targets.
    #[default]
    Comfortable,
    /// Explicit 28-point minimum targets.
    Compact,
}
/// How floating surfaces cast shadows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceLighting {
    /// Fixed, straight-down shadows authored per elevation.
    #[default]
    Authored,
    /// Floating surfaces get a height (`rndr_core::light::Elevation`) and
    /// cast key and contact shadows away from the scene light, like any other
    /// lit node. High contrast keeps the authored shadows.
    Scene,
}
/// Explicit user settings. UI and reading text scales are independent.
#[derive(Clone, Debug, PartialEq)]
pub struct UiTheme {
    /// Explicit light/dark choice.
    pub appearance: Appearance,
    /// Explicit contrast mode.
    pub contrast: Contrast,
    /// Spacing/target density only.
    pub density: Density,
    /// UI text scale (finite values clamped to 0.5–4, otherwise 1).
    pub text_scale: f32,
    /// Reading/code text scale, independent of UI chrome.
    pub reading_scale: f32,
    /// UI family request: bundled Inter with the desktop Parley engine.
    /// Headless/no-Parley builds retain the deterministic bitmap fallback.
    pub ui_family: String,
    /// Reading font request; no native font verification is implied.
    pub reading_family: String,
    /// Monospace request. Actual fallback depends on the installed text engine.
    pub code_family: String,
    /// Per-role metrics before text scale. Roles and scale semantics are fixed;
    /// an application may supply its own sizes, line heights and weights.
    pub ramp: TypeRamp,
    /// Standard-contrast colors per appearance. Token roles are fixed; an
    /// application may supply its own colors. High contrast ignores it.
    pub palette: ColorPalette,
    /// Authored or scene-lit shadows for floating surfaces.
    pub lighting: SurfaceLighting,
}
impl Default for UiTheme {
    fn default() -> Self {
        Self {
            appearance: Appearance::Light,
            contrast: Contrast::Standard,
            density: Density::Comfortable,
            text_scale: 1.0,
            reading_scale: 1.0,
            ui_family: "Inter".into(),
            reading_family: "Inter".into(),
            code_family: "monospace".into(),
            ramp: TypeRamp::default(),
            palette: ColorPalette::default(),
            lighting: SurfaceLighting::Authored,
        }
    }
}
/// Semantic color keys. Only documented foreground/background pairs are guaranteed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// Window canvas.
    Canvas,
    /// Navigation plane.
    Navigation,
    /// Reading content.
    Content,
    /// Raised group.
    Raised,
    /// Overlay plane.
    Overlay,
    /// Frosted navigation or sidebar. Translucent in standard contrast.
    Glass,
    /// Frosted reading surface. More transparent than [`Self::Glass`].
    Material,
    /// Frosted inspector or side panel.
    Panel,
    /// Quiet inline code background; use Text ink.
    CodeFill,
    /// Low-chroma document highlight; use Text ink.
    Highlight,
    /// Writer-selected red ink.
    HueRed,
    /// Writer-selected orange ink.
    HueOrange,
    /// Writer-selected yellow ink.
    HueYellow,
    /// Writer-selected green ink.
    HueGreen,
    /// Writer-selected blue ink (not the application accent).
    HueBlue,
    /// Writer-selected purple ink.
    HuePurple,
    /// Writer-selected pink ink.
    HuePink,
    /// Main text.
    Text,
    /// Secondary text.
    Secondary,
    /// Third text tier, below [`Self::Secondary`]: metadata and captions.
    Tertiary,
    /// Fourth text tier: hints and timestamps that should recede.
    Quiet,
    /// Faintest text tier, still at least 3:1: decorative glyphs and dividers in text.
    Faint,
    /// Hyperlink text on reading surfaces.
    Link,
    /// Inactive text (not used to convey available action).
    Disabled,
    /// Text on accent/hover/pressed.
    OnAccent,
    /// Decorative separator, not sole control boundary.
    SubtleStroke,
    /// Required boundary.
    StrongStroke,
    /// Independent focus indicator.
    Focus,
    /// Action fill.
    Accent,
    /// Action hover fill.
    Hover,
    /// Action pressed fill.
    Pressed,
    /// Neutral non-primary hover surface; pair with Text.
    ControlHover,
    /// Neutral non-primary pressed surface; pair with Text.
    ControlPressed,
    /// Selected surface; pair with Text.
    Selected,
    /// Informational foreground.
    InfoText,
    /// Informational surface.
    InfoFill,
    /// Informational boundary.
    InfoStroke,
    /// Success foreground.
    SuccessText,
    /// Success surface.
    SuccessFill,
    /// Success boundary.
    SuccessStroke,
    /// Warning foreground.
    WarningText,
    /// Warning surface.
    WarningFill,
    /// Warning boundary.
    WarningStroke,
    /// Danger foreground.
    DangerText,
    /// Danger surface.
    DangerFill,
    /// Danger boundary.
    DangerStroke,
}
fn hex(v: u32) -> Color {
    Color::rgb(
        ((v >> 16) & 255) as f32 / 255.0,
        ((v >> 8) & 255) as f32 / 255.0,
        (v & 255) as f32 / 255.0,
    )
}
/// Every token, in declaration order. Indexes [`ColorPalette`].
const TOKENS: [Token; 46] = {
    use Token::*;
    [
        Canvas,
        Navigation,
        Content,
        Raised,
        Overlay,
        Glass,
        Material,
        Panel,
        CodeFill,
        Highlight,
        HueRed,
        HueOrange,
        HueYellow,
        HueGreen,
        HueBlue,
        HuePurple,
        HuePink,
        Text,
        Secondary,
        Tertiary,
        Quiet,
        Faint,
        Link,
        Disabled,
        OnAccent,
        SubtleStroke,
        StrongStroke,
        Focus,
        Accent,
        Hover,
        Pressed,
        ControlHover,
        ControlPressed,
        Selected,
        InfoText,
        InfoFill,
        InfoStroke,
        SuccessText,
        SuccessFill,
        SuccessStroke,
        WarningText,
        WarningFill,
        WarningStroke,
        DangerText,
        DangerFill,
        DangerStroke,
    ]
};
/// Standard-contrast colors for every [`Token`] in both appearances.
///
/// The default is RNDR's palette. An application replaces colors by starting
/// from the default and setting the tokens it owns, so a palette is always
/// complete. Translucency is part of the color: RNDR's own `Glass`, `Material`
/// and `Panel` are translucent and every other default is opaque. Keep
/// documented foreground/background pairs readable; nothing here checks them.
/// [`Contrast::High`] keeps its own opaque palette and ignores this one.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPalette {
    light: [Color; TOKENS.len()],
    dark: [Color; TOKENS.len()],
}
impl Default for ColorPalette {
    fn default() -> Self {
        Self {
            light: TOKENS.map(|token| standard_color(false, token)),
            dark: TOKENS.map(|token| standard_color(true, token)),
        }
    }
}
impl ColorPalette {
    fn colors(&self, appearance: Appearance) -> &[Color; TOKENS.len()] {
        match appearance {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        }
    }
    /// The color for `token` in `appearance`.
    pub fn color(&self, appearance: Appearance, token: Token) -> Color {
        self.colors(appearance)[token as usize]
    }
    /// Replace the color for `token` in `appearance`.
    pub fn set(&mut self, appearance: Appearance, token: Token, color: Color) {
        let colors = match appearance {
            Appearance::Light => &mut self.light,
            Appearance::Dark => &mut self.dark,
        };
        colors[token as usize] = color;
    }
    /// This palette with `token` replaced in `appearance`.
    pub fn with(mut self, appearance: Appearance, token: Token, color: Color) -> Self {
        self.set(appearance, token, color);
        self
    }
}
/// RNDR's standard-contrast color for `token`.
fn standard_color(dark: bool, token: Token) -> Color {
    use Token::*;
    let mut color = hex(match (dark, token) {
        (false, Canvas) => 0xf4f5f7,
        (true, Canvas) => 0x17191d,
        (false, Navigation) => 0xecedf0,
        (true, Navigation) => 0x1c1e23,
        (false, Content | Raised | Overlay) => 0xffffff,
        (false, Glass) => 0xf4f6f8,
        (false, Material) => 0xffffff,
        (false, Panel) => 0xf7f8fa,
        (true, Content) => 0x202227,
        (true, Raised) => 0x272a30,
        (true, Overlay) => 0x2d3037,
        (true, Glass) => 0x12141a,
        (true, Material) => 0x1c1f24,
        (true, Panel) => 0x14171c,
        (false, CodeFill) => 0xe8ebf0,
        (true, CodeFill) => 0x30343d,
        (false, Highlight) => 0xefe8c8,
        (true, Highlight) => 0x3d3618,
        (false, HueRed) => 0xb3261e,
        (true, HueRed) => 0xff9a94,
        (false, HueOrange) => 0xa3470a,
        (true, HueOrange) => 0xffb27a,
        (false, HueYellow) => 0x7a5a00,
        (true, HueYellow) => 0xf2cf55,
        (false, HueGreen) => 0x1f6b36,
        (true, HueGreen) => 0x7fd69a,
        (false, HueBlue) => 0x1d5bb8,
        (true, HueBlue) => 0x8fbaff,
        (false, HuePurple) => 0x6b3fb3,
        (true, HuePurple) => 0xc6a4ff,
        (false, HuePink) => 0xb02a68,
        (true, HuePink) => 0xff9cc6,
        (false, Text) => 0x24272e,
        (true, Text) => 0xedeef2,
        (false, Disabled) => 0x9a9ca5,
        (true, Disabled) => 0x6b6f7a,
        (false, Secondary) => 0x60616a,
        (true, Secondary) => 0xb5b7c1,
        // Each tier stays below the one above it and at least 3:1 on
        // Canvas, Navigation, Content and Raised in its appearance.
        (false, Tertiary) => 0x696c70,
        (true, Tertiary) => 0x9fa0a4,
        (false, Quiet) => 0x76777c,
        (true, Quiet) => 0x8f9094,
        (false, Faint) => 0x87888c,
        (true, Faint) => 0x75777b,
        (false, OnAccent) => 0xffffff,
        (true, OnAccent) => 0x111216,
        (false, SubtleStroke) => 0xdfe1e6,
        (true, SubtleStroke) => 0x393d45,
        (false, StrongStroke) => 0x858993,
        (true, StrongStroke) => 0x8c929e,
        (false, Focus) => 0x005fcc,
        (true, Focus) => 0x91caff,
        (false, Accent | Link) => 0x345db3,
        (true, Accent | Link) => 0x9ebcff,
        (false, Hover) => 0x294e9c,
        (true, Hover) => 0xb4cbff,
        (false, Pressed) => 0x203f82,
        (true, Pressed) => 0xc8d9ff,
        (false, ControlHover) => 0xe8ebf0,
        (true, ControlHover) => 0x30343d,
        (false, ControlPressed) => 0xdce0e8,
        (true, ControlPressed) => 0x3b414c,
        (false, Selected) => 0xe7edfa,
        (true, Selected) => 0x303c55,
        (false, InfoText) => 0x004a87,
        (false, InfoFill) => 0xe9f3ff,
        (false, InfoStroke) => 0x0065a9,
        (true, InfoText) => 0xb8ddff,
        (true, InfoFill) => 0x142b40,
        (true, InfoStroke) => 0x78b9ec,
        (false, SuccessText) => 0x175c31,
        (false, SuccessFill) => 0xeaf6ed,
        (false, SuccessStroke) => 0x327044,
        (true, SuccessText) => 0xb9ebc7,
        (true, SuccessFill) => 0x172e21,
        (true, SuccessStroke) => 0x7dcd96,
        (false, WarningText) => 0x6b3b00,
        (false, WarningFill) => 0xfff3d6,
        (false, WarningStroke) => 0xa15c00,
        (true, WarningText) => 0xffe0a3,
        (true, WarningFill) => 0x332613,
        (true, WarningStroke) => 0xd8a44d,
        (false, DangerText) => 0x91252d,
        (false, DangerFill) => 0xffedef,
        (false, DangerStroke) => 0xb33540,
        (true, DangerText) => 0xffc3c8,
        (true, DangerFill) => 0x391c23,
        (true, DangerStroke) => 0xf3949e,
    });
    color.a = match token {
        Token::Glass => 0.94,
        Token::Material => 0.89,
        Token::Panel => 0.92,
        _ => 1.0,
    };
    color
}
impl UiTheme {
    /// This theme with the desktop's light/dark preference. A desktop with no
    /// preference keeps the current appearance.
    pub fn follow_system(mut self, system: &SystemAppearance) -> Self {
        if let Some(dark) = system.dark {
            self.appearance = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
        }
        self
    }
    /// Resolve a semantic color.
    ///
    /// [`Token::Glass`], [`Token::Material`], and [`Token::Panel`] are
    /// translucent in standard contrast and opaque in high contrast. Every
    /// other token is opaque. An explicit [`crate::UiColor::Explicit`] is not
    /// rewritten here.
    pub fn color(&self, token: Token) -> Color {
        use Token::*;
        let dark = self.appearance == Appearance::Dark;
        if self.contrast == Contrast::High {
            return hex(match token {
                Canvas | Navigation | Content | Raised | Overlay | Glass | Material | Panel
                | Selected | InfoFill | SuccessFill | WarningFill | DangerFill | ControlHover
                | ControlPressed | CodeFill | Highlight => {
                    if dark {
                        0x000000
                    } else {
                        0xffffff
                    }
                }
                OnAccent => {
                    if dark {
                        0x000000
                    } else {
                        0xffffff
                    }
                }
                Accent | Hover | Pressed | Link => {
                    if dark {
                        0xffff00
                    } else {
                        0x003d8f
                    }
                }
                Focus => {
                    if dark {
                        0xffff00
                    } else {
                        0x003d8f
                    }
                }
                _ => {
                    if dark {
                        0xffffff
                    } else {
                        0x000000
                    }
                }
            });
        }
        self.palette.color(self.appearance, token)
    }
    /// Density-adjusted spacing; text sizes are unaffected by density.
    pub fn space(&self, space: Space) -> f32 {
        if self.density == Density::Comfortable {
            return space.points();
        }
        use Space::*;
        match space {
            Zero => 0.,
            X2 => 2.,
            X4 => 4.,
            X8 => 6.,
            X12 => 8.,
            X16 => 12.,
            X24 => 16.,
            X32 => 24.,
            X48 => 32.,
        }
    }
    /// Minimum target dimensions for future controls; grow further to fit content.
    pub fn target_min(&self) -> f32 {
        if self.density == Density::Compact {
            28.0
        } else {
            32.0
        }
    }
    /// Two-point focus indicator, independent of selection; A2 owns rendering.
    pub fn focus_width(&self) -> f32 {
        2.0
    }
    /// Contrasting separation/offset for a future two-color focus indicator.
    /// Accent fill alone is not a complete focus treatment.
    pub fn focus_gap(&self) -> f32 {
        2.0
    }
    /// Resolve a semantic type role using the current engine's family requests.
    pub fn typography(&self, role: Typography) -> TextStyle {
        let m = self.ramp.metrics(role);
        let scale = if role.is_reading() {
            self.reading_scale
        } else {
            self.text_scale
        };
        let scale = if scale.is_finite() {
            scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        TextStyle {
            size: m.size * scale,
            line_height: Some(m.line / m.size),
            weight: m.weight,
            letter_spacing: m.tracking * scale,
            family: if role == Typography::Code {
                self.code_family.clone()
            } else if role.is_reading() {
                self.reading_family.clone()
            } else {
                self.ui_family.clone()
            },
            ..TextStyle::default()
        }
    }
}
/// One role's unscaled metrics, in logical points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeMetrics {
    /// Em size.
    pub size: f32,
    /// Line box height.
    pub line: f32,
    /// Font weight, `400` regular.
    pub weight: u16,
    /// Extra advance between clusters.
    pub tracking: f32,
}
impl TypeMetrics {
    /// Untracked metrics.
    pub const fn new(size: f32, line: f32, weight: u16) -> Self {
        Self {
            size,
            line,
            weight,
            tracking: 0.0,
        }
    }
    /// The same metrics with cluster tracking.
    pub const fn tracking(self, tracking: f32) -> Self {
        Self { tracking, ..self }
    }
}
/// Metrics for every [`Typography`] role. The default is RNDR's ramp.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeRamp {
    /// [`Typography::Label`].
    pub label: TypeMetrics,
    /// [`Typography::Emphasis`].
    pub emphasis: TypeMetrics,
    /// [`Typography::Secondary`].
    pub secondary: TypeMetrics,
    /// [`Typography::Caption`].
    pub caption: TypeMetrics,
    /// [`Typography::Overline`].
    pub overline: TypeMetrics,
    /// [`Typography::Reading`].
    pub reading: TypeMetrics,
    /// [`Typography::Heading`].
    pub heading: TypeMetrics,
    /// [`Typography::Title`].
    pub title: TypeMetrics,
    /// [`Typography::Code`].
    pub code: TypeMetrics,
}
impl Default for TypeRamp {
    fn default() -> Self {
        Self {
            label: TypeMetrics::new(14.0, 20.0, 400),
            emphasis: TypeMetrics::new(13.0, 18.0, 600),
            secondary: TypeMetrics::new(12.0, 16.0, 400),
            caption: TypeMetrics::new(11.0, 14.0, 400),
            overline: TypeMetrics::new(11.0, 14.0, 600).tracking(0.6),
            reading: TypeMetrics::new(14.0, 22.0, 400),
            heading: TypeMetrics::new(18.0, 26.0, 600),
            title: TypeMetrics::new(22.0, 28.0, 600),
            code: TypeMetrics::new(13.0, 20.0, 400),
        }
    }
}
impl TypeRamp {
    /// Unscaled metrics for a role.
    pub fn metrics(&self, role: Typography) -> TypeMetrics {
        match role {
            Typography::Label => self.label,
            Typography::Emphasis => self.emphasis,
            Typography::Secondary => self.secondary,
            Typography::Caption => self.caption,
            Typography::Overline => self.overline,
            Typography::Reading => self.reading,
            Typography::Heading => self.heading,
            Typography::Title => self.title,
            Typography::Code => self.code,
        }
    }
}
/// Spacing in logical points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// No gap.
    Zero,
    /// Fine alignment.
    X2,
    /// Tight.
    X4,
    /// Small.
    X8,
    /// Medium-small.
    X12,
    /// Standard.
    X16,
    /// Group.
    X24,
    /// Section.
    X32,
    /// Large section.
    X48,
}
impl Space {
    /// Unscaled rhythm, before density.
    pub fn points(self) -> f32 {
        match self {
            Self::Zero => 0.0,
            Self::X2 => 2.0,
            Self::X4 => 4.0,
            Self::X8 => 8.0,
            Self::X12 => 12.0,
            Self::X16 => 16.0,
            Self::X24 => 24.0,
            Self::X32 => 32.0,
            Self::X48 => 48.0,
        }
    }
}
/// Logical geometry of a document tab's trailing accessory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TabMetrics;
impl TabMetrics {
    pub const ACCESSORY: f32 = 20.;
    pub const DOT: f32 = 6.;
    pub const PINNED: f32 = 36.;
}
/// Semantic type roles, not claims of platform heading accessibility support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typography {
    /// Chrome label.
    Label,
    /// Compact semibold section/callout label.
    Emphasis,
    /// Secondary label.
    Secondary,
    /// Compact metadata: timestamps, counts, status.
    Caption,
    /// Tracked semibold group heading. Letter case stays with the caller.
    Overline,
    /// Document reading.
    Reading,
    /// Subheading.
    Heading,
    /// Document title.
    Title,
    /// Monospace request.
    Code,
}
impl Typography {
    /// Scaled by the reading scale rather than the UI text scale.
    pub fn is_reading(self) -> bool {
        matches!(
            self,
            Self::Reading | Self::Heading | Self::Title | Self::Code
        )
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    /// Breaks the build when a token is added, so `TOKENS` is updated with it.
    fn declared(token: Token) {
        use Token::*;
        match token {
            Canvas | Navigation | Content | Raised | Overlay | Glass | Material | Panel
            | CodeFill | Highlight | HueRed | HueOrange | HueYellow | HueGreen | HueBlue
            | HuePurple | HuePink | Text | Secondary | Tertiary | Quiet | Faint | Link
            | Disabled | OnAccent | SubtleStroke | StrongStroke | Focus | Accent | Hover
            | Pressed | ControlHover | ControlPressed | Selected | InfoText | InfoFill
            | InfoStroke | SuccessText | SuccessFill | SuccessStroke | WarningText
            | WarningFill | WarningStroke | DangerText | DangerFill | DangerStroke => {}
        }
    }

    #[test]
    fn every_token_owns_its_own_palette_slot() {
        for (index, token) in TOKENS.into_iter().enumerate() {
            declared(token);
            assert_eq!(
                token as usize, index,
                "{token:?} is out of declaration order"
            );
        }
        assert_eq!(Token::DangerStroke as usize, TOKENS.len() - 1);
        let sentinel = Color::rgba(0.1, 0.2, 0.3, 0.4);
        for token in TOKENS {
            for appearance in [Appearance::Light, Appearance::Dark] {
                let palette = ColorPalette::default().with(appearance, token, sentinel);
                for other in TOKENS {
                    let expected = if other == token {
                        sentinel
                    } else {
                        standard_color(appearance == Appearance::Dark, other)
                    };
                    assert_eq!(palette.color(appearance, other), expected);
                }
            }
        }
    }
}
