//! Appearance that can be named, stacked and overridden.

use rndr_ui::{Token, UiColor};

/// Appearance overrides. Unset fields keep the element's own look.
///
/// Name a style with a constant and stack others on top. Later ones win:
///
/// ```
/// use rndr_kit::{view, Style, Token, View};
///
/// const QUIET: Style = Style::new().color(Token::Secondary).size(13.0);
///
/// #[view]
/// fn note(text: &str) -> View<()> {
///     Text(text, style = [QUIET, Style { size: 11 }])
/// }
/// assert_eq!(note("hi").outline(), "Text \"hi\" color=Secondary size=11\n");
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub(crate) fill: Option<UiColor>,
    pub(crate) color: Option<UiColor>,
    pub(crate) size: Option<f32>,
    pub(crate) radius: Option<f32>,
    pub(crate) padding: Option<f32>,
    pub(crate) opacity: Option<f32>,
}

impl Style {
    /// Nothing overridden.
    pub const fn new() -> Self {
        Self {
            fill: None,
            color: None,
            size: None,
            radius: None,
            padding: None,
            opacity: None,
        }
    }
    /// Background from the theme.
    pub const fn fill(mut self, token: Token) -> Self {
        self.fill = Some(UiColor::Token(token));
        self
    }
    /// Text color from the theme.
    pub const fn color(mut self, token: Token) -> Self {
        self.color = Some(UiColor::Token(token));
        self
    }
    /// Font size in points.
    pub const fn size(mut self, points: f32) -> Self {
        self.size = Some(points);
        self
    }
    /// Corner radius in points.
    pub const fn radius(mut self, points: f32) -> Self {
        self.radius = Some(points);
        self
    }
    /// Space inside the edges, in points.
    pub const fn padding(mut self, points: f32) -> Self {
        self.padding = Some(points);
        self
    }
    /// `0.0` is invisible and `1.0` is solid.
    pub const fn opacity(mut self, amount: f32) -> Self {
        self.opacity = Some(amount);
        self
    }
    /// This style with every field `over` sets replaced.
    pub const fn with(self, over: Self) -> Self {
        macro_rules! pick {
            ($($field:ident),*) => {
                Self { $($field: if over.$field.is_some() { over.$field } else { self.$field }),* }
            };
        }
        pick!(fill, color, size, radius, padding, opacity)
    }
}

/// One [`Style`], or an array of them where later ones win.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a style",
    label = "expected a `Style` or an array of them",
    note = "write `style = Style {{ size: 14 }}` or `style = [NAMED, Style {{ size: 14 }}]`"
)]
pub trait IntoStyle {
    /// The combined style.
    fn into_style(self) -> Style;
}
impl IntoStyle for Style {
    fn into_style(self) -> Style {
        self
    }
}
impl<const N: usize> IntoStyle for [Style; N] {
    fn into_style(self) -> Style {
        self.into_iter().fold(Style::new(), Style::with)
    }
}
