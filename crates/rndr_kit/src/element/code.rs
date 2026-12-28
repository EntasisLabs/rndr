//! `CodeEditor` and `Diff`: source text to edit, and two texts compared.

use std::rc::Rc;

use rndr_core::Size;

use super::{Element, IntoText, Send};
use crate::tree::{IntoView, View};

/// Source text to edit, in a monospaced face with line numbers. It keeps
/// its own undo history (Mod+Z, Mod+Shift+Z), and its selection and scroll,
/// while the view changes around it. It fills the space it is given.
///
/// `value` is followed when it changes: a new value replaces the text and
/// starts the history afresh. `on_change` hears the whole text after each
/// edit, undo or redo; giving it back as `value` changes nothing. The label
/// is its accessible name.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Edit(String) }
///
/// #[view]
/// fn source(text: &str) -> View<Act> {
///     CodeEditor("main.rs", value = text, on_change = Edit)
/// }
/// # let _ = source("fn main() {}");
/// ```
#[derive(Clone)]
pub struct CodeEditor<Action> {
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) readonly: bool,
    pub(crate) gutter: bool,
    pub(crate) width: Size,
    pub(crate) height: Size,
    pub(crate) on_change: Option<Send<String, Action>>,
}
impl<Action> CodeEditor<Action> {
    /// An empty, editable editor with line numbers. The label is its
    /// accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: String::new(),
            readonly: false,
            gutter: true,
            width: Size::Fill,
            height: Size::Fill,
            on_change: None,
        }
    }
    /// The text. A value other than the last one given replaces it.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = value.into_text();
        self
    }
    /// The text can be read, selected and copied, but not changed.
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }
    /// Whether line numbers run down its side. They do unless this is false.
    pub fn gutter(mut self, gutter: bool) -> Self {
        self.gutter = gutter;
        self
    }
    /// Its width.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// Its height.
    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }
    /// Sent with the whole text after each change the user makes.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for CodeEditor<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::CodeEditor(self))
    }
}

/// Two versions of a text, compared line by line: removed lines in the
/// danger colour, added ones in the success colour, each numbered as it
/// was and as it is, with `context` unchanged lines around each change.
/// Each run of changes starts with a `@@ -1,3 +1,4 @@` heading. Only the
/// lines in view are drawn, so a long file costs what a short one does.
/// Alt+Down and Alt+Up, with focus in it, go to the next and previous
/// change. It fills the space it is given.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn changes(before: &str, after: &str) -> View<()> {
///     Diff("Changes", before = before, after = after, context = 2)
/// }
/// # let _ = changes("a\nb\n", "a\nc\n");
/// ```
#[derive(Clone)]
pub struct Diff {
    pub(crate) label: String,
    pub(crate) before: String,
    pub(crate) after: String,
    pub(crate) context: usize,
    pub(crate) empty: String,
}
impl Diff {
    /// No change yet, with three lines of context. The label is its
    /// accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            before: String::new(),
            after: String::new(),
            context: 3,
            empty: "No changes".into(),
        }
    }
    /// The text as it was.
    pub fn before(mut self, text: impl IntoText) -> Self {
        self.before = text.into_text();
        self
    }
    /// The text as it is.
    pub fn after(mut self, text: impl IntoText) -> Self {
        self.after = text.into_text();
        self
    }
    /// How many unchanged lines to show around each change.
    pub fn context(mut self, lines: f32) -> Self {
        self.context = lines.max(0.0) as usize;
        self
    }
    /// What it says when the two texts are the same.
    pub fn empty(mut self, text: impl IntoText) -> Self {
        self.empty = text.into_text();
        self
    }
}
impl<Action> IntoView<Action> for Diff {
    fn into_view(self) -> View<Action> {
        View::new(Element::Diff(self))
    }
}
