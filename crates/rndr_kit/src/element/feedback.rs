//! `ProgressRing`, `Skeleton` and `RollingNumber`: progress, loading and
//! changing figures.

use rndr_core::Size;
use rndr_ui::Typography;

use super::{Element, IntoFraction, IntoText};
use crate::tree::{IntoView, View};

/// A ring that fills as a task goes on, or spins while it is busy: the
/// round [`Progress`](super::Progress), for small places such as a row or a
/// button's side.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn upload(done: Option<f32>) -> View<()> {
///     ProgressRing("Uploading", value = done, size = 28)
/// }
/// # let _ = upload(Some(0.4));
/// ```
#[derive(Clone)]
pub struct ProgressRing {
    pub(crate) label: String,
    pub(crate) value: Option<f32>,
    pub(crate) size: f32,
}
impl ProgressRing {
    /// A busy 24 point ring. `label` names the task for assistive tech.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            size: 24.0,
        }
    }
    /// The fraction done, `0..=1`; `None` spins.
    pub fn value(mut self, value: impl IntoFraction) -> Self {
        self.value = value.into_fraction();
        self
    }
    /// Its diameter in points.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
}
impl<Action> IntoView<Action> for ProgressRing {
    fn into_view(self) -> View<Action> {
        View::new(Element::ProgressRing(self))
    }
}

/// A shimmering block in place of content that is still loading: a line of
/// text, an avatar, a picture. It isn't read out, so say what is loading
/// elsewhere, for example with a `Spinner` or a heading.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn loading() -> View<()> {
///     Column {
///         gap: 8,
///         title: Skeleton(width = 180, height = 20),
///         line: Skeleton(),
///     }
/// }
/// # let _ = loading();
/// ```
#[derive(Clone)]
pub struct Skeleton {
    pub(crate) width: Size,
    pub(crate) height: f32,
}
impl Skeleton {
    /// A line as wide as its place and as tall as body text.
    pub fn new() -> Self {
        Self {
            width: Size::Fill,
            height: 14.0,
        }
    }
    /// `Fill`, or points. A skeleton has nothing in it to hug.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// Its height in points.
    pub fn height(mut self, points: f32) -> Self {
        self.height = points;
        self
    }
}
impl Default for Skeleton {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> IntoView<Action> for Skeleton {
    fn into_view(self) -> View<Action> {
        View::new(Element::Skeleton(self))
    }
}

/// A figure whose digits roll to their new value when it changes: a count,
/// a price, a percentage. Give it already formatted (`"1,284"`, `"$12.40"`,
/// `"98%"`); the digits roll and everything else stays put. It shows the
/// first figure as is, and rolls only on later changes.
///
/// ```
/// # use rndr_kit::{view, View, Typography};
/// #[view]
/// fn score(points: u32) -> View<()> {
///     RollingNumber("{points}", role = Typography::Title)
/// }
/// # let _ = score(42);
/// ```
#[derive(Clone)]
pub struct RollingNumber {
    pub(crate) text: String,
    pub(crate) role: Typography,
}
impl RollingNumber {
    /// `text` in reading type.
    pub fn new(text: impl IntoText) -> Self {
        Self {
            text: text.into_text(),
            role: Typography::Reading,
        }
    }
    /// The type it is set in.
    pub fn role(mut self, role: Typography) -> Self {
        self.role = role;
        self
    }
}
impl<Action> IntoView<Action> for RollingNumber {
    fn into_view(self) -> View<Action> {
        View::new(Element::RollingNumber(self))
    }
}
