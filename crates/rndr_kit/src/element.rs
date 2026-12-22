//! Built-in elements. `#[view]` writes `Name(a, b = c)` as `Name::new(a).b(c)`.
//!
//! The macro keeps a table of these props so a typo gets a direct answer.
//! `tests/view.rs` uses every one, which fails if the two drift apart.

use std::borrow::Cow;
use std::rc::Rc;

use rndr_core::{Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::Typography;

use crate::style::{IntoStyle, Style};
use crate::tree::{Content, IntoView, Rows, Slot, View};

#[derive(Clone)]
pub(crate) enum Element<Action> {
    Column(Stack<Action>),
    Row(Stack<Action>),
    Text(Text),
    Button(Button<Action>),
    TextField(TextField<Action>),
    Checkbox(Checkbox<Action>),
}

impl<Action> Element<Action> {
    pub fn slots(&self) -> Option<&[Slot<Action>]> {
        match self {
            Self::Column(s) | Self::Row(s) => Some(&s.slots),
            _ => None,
        }
    }
}

/// Text for a label: `&str`, `String`, or a string with `{expressions}` in it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not text",
    label = "expected text",
    note = "put the value in a string, like `Text(\"{{self.count}}\")`"
)]
pub trait IntoText {
    /// The text.
    fn into_text(self) -> String;
}
macro_rules! text {
    ($($t:ty),*) => {$(
        impl IntoText for $t {
            fn into_text(self) -> String {
                self.into()
            }
        }
    )*};
}
text!(&str, &String, String, Cow<'_, str>);

#[derive(Clone)]
pub(crate) struct Stack<Action> {
    pub gap: f32,
    pub padding: f32,
    pub align: Items,
    pub justify: Justify,
    pub width: Size,
    pub height: Size,
    pub style: Style,
    pub slots: Vec<Slot<Action>>,
}

macro_rules! containers {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name<Action>(Stack<Action>);

        impl<Action> Default for $name<Action> {
            fn default() -> Self {
                Self::new()
            }
        }
        impl<Action> $name<Action> {
            /// Fills the width and hugs its children's height.
            pub fn new() -> Self {
                Self(Stack {
                    gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                    padding: 0.0, // design-lint: No spacing until the app sets a prop.
                    align: Items::default(),
                    justify: Justify::default(),
                    width: Size::Fill,
                    height: Size::Hug,
                    style: Style::new(),
                    slots: Vec::new(),
                })
            }
            /// Space between children, in points.
            pub fn gap(mut self, points: f32) -> Self {
                self.0.gap = points;
                self
            }
            /// Space inside the edges, in points.
            pub fn padding(mut self, points: f32) -> Self {
                self.0.padding = points;
                self
            }
            /// Where children sit across the stack.
            pub fn align(mut self, items: Items) -> Self {
                self.0.align = items;
                self
            }
            /// How leftover space is shared along the stack.
            pub fn justify(mut self, justify: Justify) -> Self {
                self.0.justify = justify;
                self
            }
            /// `Fill`, `Hug`, or points.
            pub fn width(mut self, size: Size) -> Self {
                self.0.width = size;
                self
            }
            /// `Fill`, `Hug`, or points.
            pub fn height(mut self, size: Size) -> Self {
                self.0.height = size;
                self
            }
            /// Appearance overrides.
            pub fn style(mut self, style: impl IntoStyle) -> Self {
                self.0.style = style.into_style();
                self
            }
            /// Append a child under a name that is unique in this container.
            pub fn child(self, name: &'static str, view: impl IntoView<Action>) -> Self {
                self.slot(name, Content::One(Box::new(view.into_view())))
            }
            /// Append a child when there is one.
            pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
                match view {
                    Some(view) => self.child(name, view),
                    None => self,
                }
            }
            /// Append keyed rows.
            pub fn rows(self, name: &'static str, rows: Rows<Action>) -> Self {
                self.slot(name, Content::Rows(rows))
            }
            fn slot(mut self, name: &'static str, content: Content<Action>) -> Self {
                self.0.slots.push(Slot { name, content });
                self
            }
        }
        impl<Action> IntoView<Action> for $name<Action> {
            fn into_view(self) -> View<Action> {
                View::new(Element::$name(self.0))
            }
        }
    )*};
}
containers!(
    /// Children from top to bottom.
    Column,
    /// Children side by side.
    Row
);

/// A run of text.
#[derive(Clone)]
pub struct Text {
    pub(crate) content: String,
    pub(crate) role: Option<Typography>,
    pub(crate) style: Style,
}
impl Text {
    /// Text in the default role.
    pub fn new(content: impl IntoText) -> Self {
        Self {
            content: content.into_text(),
            role: None,
            style: Style::new(),
        }
    }
    /// What the text is for. The theme decides how that looks.
    pub fn role(mut self, role: Typography) -> Self {
        self.role = Some(role);
        self
    }
    /// Appearance overrides.
    pub fn style(mut self, style: impl IntoStyle) -> Self {
        self.style = style.into_style();
        self
    }
}
impl<Action> IntoView<Action> for Text {
    fn into_view(self) -> View<Action> {
        View::new(Element::Text(self))
    }
}

/// A button.
#[derive(Clone)]
pub struct Button<Action> {
    pub(crate) label: String,
    pub(crate) variant: ButtonVariant,
    pub(crate) enabled: bool,
    pub(crate) on_press: Option<Action>,
}
impl<Action> Button<Action> {
    /// An enabled secondary button.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            variant: ButtonVariant::Secondary,
            enabled: true,
            on_press: None,
        }
    }
    /// Visual emphasis.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
    /// A disabled button can't be focused or pressed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent on click, Enter or Space.
    pub fn on_press(mut self, action: Action) -> Self {
        self.on_press = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for Button<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Button(self))
    }
}

/// Turns what a widget reports into an action.
pub(crate) type Send<T, Action> = Rc<dyn Fn(T) -> Action>;

/// A single line of editable text.
#[derive(Clone)]
pub struct TextField<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<String>,
    pub(crate) placeholder: String,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_submit: Option<Send<String, Action>>,
}
impl<Action> TextField<Action> {
    /// An empty field. The label is its accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            placeholder: String::new(),
            on_change: None,
            on_submit: None,
        }
    }
    /// The text the app has accepted. While it matches what is in the field,
    /// the field is left alone, so typing, the caret and IME composition are
    /// undisturbed. When it differs the field is replaced and the caret goes
    /// to the end. Without a value the app never writes the field.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// Shown while the field is empty.
    pub fn placeholder(mut self, text: impl IntoText) -> Self {
        self.placeholder = text.into_text();
        self
    }
    /// Sent with the new text after each edit.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent with the text on Enter.
    pub fn on_submit(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_submit = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for TextField<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::TextField(self))
    }
}

/// A labelled check box.
#[derive(Clone)]
pub struct Checkbox<Action> {
    pub(crate) label: String,
    pub(crate) checked: bool,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<bool, Action>>,
}
impl<Action> Checkbox<Action> {
    /// An unchecked box.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            checked: false,
            enabled: true,
            on_change: None,
        }
    }
    /// The state the app has accepted.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    /// A disabled box can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the state the user asked for.
    pub fn on_change(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for Checkbox<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Checkbox(self))
    }
}
