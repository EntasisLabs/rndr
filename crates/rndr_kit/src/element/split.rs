//! `Split`: two panes and the sash between them.

use std::rc::Rc;

use super::{Element, IntoText, Send};
use crate::tree::{Content, IntoView, Slot, View};

/// Two panes side by side, or one above the other, with a sash between
/// them that the user drags or moves with the arrow keys. It holds exactly
/// two children, the leading pane first, and fills the space it is given.
///
/// `ratio` is the leading pane's share. The user can move the sash without
/// `on_resize`; with it, the app hears each new share and can keep it.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Resize(f64) }
///
/// #[view]
/// fn panes(share: f64) -> View<Act> {
///     Split {
///         ratio: share,
///         min: 160,
///         on_resize: Resize,
///         list: Text("Messages"),
///         detail: Text("Hello"),
///     }
/// }
/// assert!(panes(0.3).find("detail").is_some());
/// ```
#[derive(Clone)]
pub struct Split<Action> {
    pub(crate) label: String,
    pub(crate) ratio: f64,
    pub(crate) vertical: bool,
    pub(crate) min: f32,
    pub(crate) on_resize: Option<Send<f64, Action>>,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Split<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Split<Action> {
    /// Side by side, halved, each pane at least 48 points, and named
    /// "Resize panes" for assistive tech.
    pub fn new() -> Self {
        Self {
            label: "Resize panes".into(),
            ratio: 0.5,
            vertical: false,
            min: 48.0,
            on_resize: None,
            slots: Vec::new(),
        }
    }
    /// The name assistive tech gives the sash.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// The leading pane's share, from 0 to 1. A double-click on the sash
    /// returns to it.
    pub fn ratio(mut self, ratio: impl Into<f64>) -> Self {
        self.ratio = ratio.into();
        self
    }
    /// One pane above the other, rather than side by side.
    pub fn vertical(mut self, vertical: bool) -> Self {
        self.vertical = vertical;
        self
    }
    /// The smallest either pane gets, in points.
    pub fn min(mut self, points: f32) -> Self {
        self.min = points;
        self
    }
    /// Sent with the leading pane's new share when the user moves the sash,
    /// and when the minimums change the share the app asked for.
    pub fn on_resize(mut self, send: impl Fn(f64) -> Action + 'static) -> Self {
        self.on_resize = Some(Rc::new(send));
        self
    }
    /// Append a pane under a name that is unique in this split.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a pane when there is one. A split without two is refused
    /// when it is mounted.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action> IntoView<Action> for Split<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Split(self))
    }
}
