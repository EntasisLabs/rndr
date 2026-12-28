//! `Composer`: a message field with a round send button.

use std::rc::Rc;

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// A field to write a message in, with a round send button beside it, in
/// a capsule that grows to six lines as the draft does. Enter or the send
/// button sends `on_submit` with the draft and empties the field;
/// Shift+Enter starts a new line. A blank draft can't be sent.
///
/// `value` works as a [`TextField`](crate::TextField)'s does: while it
/// matches the field, typing is left alone; when it differs, the field
/// takes it. With a `value`, clear it in `on_submit`, or the sent draft
/// comes back.
///
/// Its path names the field, which takes typing; `{path}/send` names the
/// send button.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Draft(String), Send(String) }
///
/// #[view]
/// fn write(draft: &str) -> View<Act> {
///     Composer(
///         "Message",
///         value = draft,
///         placeholder = "Write to the room",
///         on_change = Draft,
///         on_submit = Send,
///     )
/// }
/// # let _ = write("");
/// ```
#[derive(Clone)]
pub struct Composer<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_submit: Option<Send<String, Action>>,
}
impl<Action> Composer<Action> {
    /// An empty composer. The label is the field's accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            placeholder: String::new(),
            enabled: true,
            on_change: None,
            on_submit: None,
        }
    }
    /// The draft the app has accepted. While it matches the field, the
    /// field is left alone; when it differs, the field takes it and the
    /// caret goes to the end. Without a value the app never writes it.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// Shown while the field is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// A disabled composer can't be focused, typed in or sent.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the new draft after each edit.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent with the draft, as typed, when the user sends it.
    pub fn on_submit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_submit = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for Composer<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Composer(self))
    }
}
