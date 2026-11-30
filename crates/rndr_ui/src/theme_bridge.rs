//! Opt-in theme conversion at the UI -> core dependency boundary.
use crate::{Contrast, Token, Typography, UiTheme};
use rndr_core::{MarkdownTheme, Theme, World};

impl UiTheme {
    /// Map semantic tokens to every legacy core chrome color. Pure conversion:
    /// does not mutate a world or opt an application into future theme updates.
    /// Core's single radius cannot express per-component UI corner recipes.
    /// High-contrast Selected equals the content surface in semantic UI, which
    /// adds an independent selection indicator. Core's text selection has no
    /// such indicator: use a 35%-alpha Focus overlay there to remain visible.
    pub fn core_theme(&self) -> Theme {
        let c = |token| self.color(token);
        Theme {
            canvas: c(Token::Canvas),
            tree: c(Token::Navigation),
            seam: c(Token::SubtleStroke),
            pane: c(Token::Content),
            title: c(Token::Raised),
            body: c(Token::Raised),
            status: c(Token::ControlHover),
            child: c(Token::ControlHover),
            empty: c(Token::Content),
            text: c(Token::Text),
            caret: c(Token::Focus),
            selection: if self.contrast == Contrast::High {
                let focus = c(Token::Focus);
                focus.with_alpha(0.35)
            } else {
                c(Token::Selected)
            },
            dirty: c(Token::WarningText),
            radius: crate::Corner::FocusGap.points(),
        }
    }
    /// Default document chrome tokens. High-contrast themes keep structural
    /// boundaries strong; explicit per-editor overrides still win.
    pub fn structured_chrome_style(&self) -> rndr_core::structured_chrome::StructuredChromeStyle {
        use rndr_core::structured_chrome::StructuredChromeStyle;
        StructuredChromeStyle {
            border: Some(self.color(if self.contrast == Contrast::High {
                Token::StrongStroke
            } else {
                Token::SubtleStroke
            })),
            surface: Some(self.color(Token::Canvas)),
            header: Some(self.color(Token::ControlHover)),
            muted: Some(self.color(Token::Secondary)),
            accent: Some(self.color(Token::Focus)),
            radius: Some(self.radius(crate::RadiusRole::Control)),
        }
    }
    /// Map markdown accents as well as surfaces. Unlike the legacy default,
    /// links and code accents use the selected light/dark/high-contrast palette.
    pub fn markdown_theme(&self) -> MarkdownTheme {
        MarkdownTheme {
            surface: self.color(Token::Content),
            text: self.color(Token::Text),
            muted: self.color(Token::Secondary),
            link: self.color(Token::Link),
            code: self.color(Token::Text),
            code_bg: self.color(Token::Raised),
            inline_bg: self.color(Token::Raised),
            card_radius: self.radius(crate::RadiusRole::Card),
            callouts: [
                (Token::Raised, Token::StrongStroke, Token::Text),
                (Token::InfoFill, Token::InfoStroke, Token::InfoText),
                (Token::SuccessFill, Token::SuccessStroke, Token::SuccessText),
                (Token::WarningFill, Token::WarningStroke, Token::WarningText),
                (Token::DangerFill, Token::DangerStroke, Token::DangerText),
            ]
            .map(|(f, s, i)| (self.color(f), self.color(s), self.color(i))),
            quote: self.color(Token::StrongStroke),
            rule: self.color(Token::SubtleStroke),
            // Rules carry structure here, unlike the decorative thematic
            // break, so they take the stroke that holds up on light pages.
            grid: self.color(Token::StrongStroke),
            header: self.color(Token::Raised),
            accent: self.color(Token::Accent),
            on_accent: self.color(Token::OnAccent),
            keyword: self.color(Token::HuePurple),
            string: self.color(Token::HueGreen),
            number: self.color(Token::HueOrange),
            comment: self.color(Token::Secondary),
            type_name: self.color(Token::HueYellow),
            function: self.color(Token::HueBlue),
            meta: self.color(Token::HuePink),
            deleted: self.color(Token::HueRed),
        }
    }
}

/// Explicitly replace this world's `UiTheme`, core `Theme`, `MarkdownTheme`,
/// `StructuredChromeStyle` defaults and `TextStyle` (Reading role) in one call. Call again whenever
/// changing the UI theme, before the next frame. There is no watcher, plugin,
/// process-global setting, reverse dependency or implicit resource precedence.
/// Installing `UiPlugin` alone does NOT install this bridge.
///
/// Markdown/editor and core widgets that read these resources see the update on
/// their normal sync/draw. Existing per-entity colors/TextStyles remain explicit
/// overrides. Static colors copied onto host-owned entities (e.g. root fills)
/// are not restyled: update those explicitly, or use `UiStyle` token recipes.
/// Core has one default font family/scale, so UI/reading/code typography cannot
/// all be represented there; this bridge chooses Reading. Semantic controls
/// retain their own UI typography. Markdown's legacy monospace request remains.
/// Host must not hold references into the replaced resources across this call.
pub fn apply_theme_bridge(world: &mut World, theme: UiTheme) {
    world.insert_resource(theme.core_theme());
    world.insert_resource(theme.markdown_theme());
    world.insert_resource(theme.structured_chrome_style());
    world.insert_resource(theme.typography(Typography::Reading));
    world.insert_resource(theme);
}
