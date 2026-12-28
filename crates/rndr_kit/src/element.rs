//! Built-in elements. `#[view]` writes `Name(a, b = c)` as `Name::new(a).b(c)`.
//!
//! The macro keeps a table of these props so a typo gets a direct answer.
//! `tests/view.rs` uses every one, which fails if the two drift apart.

use std::borrow::Cow;
use std::rc::Rc;

use rndr_core::{Icon, Items, Justify, PointerButton, Size, World};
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
    Canvas(Canvas<Action>),
    Slider(Slider<Action>),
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
    pub instant: bool,
    pub scroll: bool,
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
                    instant: false,
                    scroll: false,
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
            /// Show and remove what is inside at once. Otherwise it fades, and
            /// keeps its place until it is gone. Use this for a panel that
            /// swaps its contents.
            pub fn instant(mut self, instant: bool) -> Self {
                self.0.instant = instant;
                self
            }
            /// Scroll when what is inside is higher than this. It needs a
            /// height of its own: `Fill`, or points.
            pub fn scroll(mut self, scroll: bool) -> Self {
                self.0.scroll = scroll;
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
    pub(crate) icon: Option<Icon>,
    pub(crate) only_icon: bool,
    pub(crate) hint: String,
    pub(crate) variant: ButtonVariant,
    pub(crate) enabled: bool,
    pub(crate) on_press: Option<Action>,
}
impl<Action> Button<Action> {
    /// An enabled secondary button.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            icon: None,
            only_icon: false,
            hint: String::new(),
            variant: ButtonVariant::Secondary,
            enabled: true,
            on_press: None,
        }
    }
    /// A picture before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Show the [icon](Self::icon) alone. The label shows when the pointer rests on
    /// it, unless there is a [`hint`](Self::hint), and is still its name for a script and
    /// a screen reader.
    pub fn only_icon(mut self, only: bool) -> Self {
        self.only_icon = only;
        self
    }
    /// Shown when the pointer rests on it, such as the key that does the same.
    pub fn hint(mut self, hint: impl IntoText) -> Self {
        self.hint = hint.into_text();
        self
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
    pub(crate) width: Size,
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
            width: Size::Fill,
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
    /// `Fill`, or points. A filling field stays at least 120 points wide.
    pub fn width(mut self, width: Size) -> Self {
        self.width = width;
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

/// A number between two others, set by dragging. The label is what a screen reader
/// calls it, and doesn't show.
#[derive(Clone)]
pub struct Slider<Action> {
    pub(crate) label: String,
    pub(crate) value: f32,
    pub(crate) min: f32,
    pub(crate) max: f32,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<f32, Action>>,
    pub(crate) on_release: Option<Action>,
}
impl<Action> Slider<Action> {
    /// A slider from 0 to 1, at 0.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: 0.0,
            min: 0.0,
            max: 1.0,
            enabled: true,
            on_change: None,
            on_release: None,
        }
    }
    /// The number the app has accepted.
    pub fn value(mut self, value: f32) -> Self {
        self.value = value;
        self
    }
    /// The number at the left end.
    pub fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }
    /// The number at the right end.
    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }
    /// A disabled slider can't be focused or changed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the number the user asked for, again and again in a drag.
    pub fn on_change(mut self, send: impl Fn(f32) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent when a drag that changed it ends, or right after a key did.
    pub fn on_release(mut self, action: Action) -> Self {
        self.on_release = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for Slider<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Slider(self))
    }
}

/// Paints a [`Canvas`] element. It gets the canvas's own coordinates, from its
/// top left, and its width and height.
pub(crate) type Draw = Rc<dyn Fn(&World, &mut rndr_paint::Canvas, [f32; 2])>;

/// A box the app paints, which can report the pointer.
///
/// This is for what no widget covers: a timeline, a graph, a 3D viewport. The
/// app draws it with [`rndr_paint::Canvas`] on every frame, over an optional
/// GPU effect.
#[derive(Clone)]
pub struct Canvas<Action> {
    pub(crate) label: String,
    pub(crate) draw: Option<Draw>,
    pub(crate) effect: Option<u64>,
    pub(crate) animated: bool,
    pub(crate) width: Size,
    pub(crate) height: Size,
    pub(crate) on_pointer: Option<Send<PointerEvent, Action>>,
}
impl<Action> Canvas<Action> {
    /// An empty box that fills its container. The label is its accessible name.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            draw: None,
            effect: None,
            animated: false,
            width: Size::Fill,
            height: Size::Fill,
            on_pointer: None,
        }
    }
    /// Paints the box from its top left, given its width and height.
    pub fn draw(
        mut self,
        draw: impl Fn(&World, &mut rndr_paint::Canvas, [f32; 2]) + 'static,
    ) -> Self {
        self.draw = Some(Rc::new(draw));
        self
    }
    /// The [`EffectSlot`](rndr_core::EffectSlot) id of a GPU effect to show
    /// under the drawing. Register it with the renderer.
    pub fn effect(mut self, id: u64) -> Self {
        self.effect = Some(id);
        self
    }
    /// Keep drawing frames while this is on screen, with an [`effect`](Self::effect).
    pub fn animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }
    /// `Fill`, `Hug` or points.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// `Fill`, `Hug` or points.
    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }
    /// Sent as the pointer moves over, drags or scrolls here. A drag that
    /// starts here keeps reporting outside, until the button is released.
    /// Scrolling here no longer scrolls what the canvas is in.
    pub fn on_pointer(mut self, send: impl Fn(PointerEvent) -> Action + 'static) -> Self {
        self.on_pointer = Some(Rc::new(send));
        self
    }
}
impl<Action> IntoView<Action> for Canvas<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Canvas(self))
    }
}

/// What the pointer did on a [`Canvas`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerEvent {
    /// What happened.
    pub kind: PointerKind,
    /// Where, from the canvas's top left.
    pub at: [f32; 2],
    /// The canvas's width and height.
    pub size: [f32; 2],
    /// The button held or released. Left while hovering or scrolling.
    pub button: PointerButton,
}

/// The kinds of [`PointerEvent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerKind {
    /// Moved with no button held.
    Hover,
    /// A button went down.
    Press,
    /// Moved with the button held.
    Drag,
    /// The button came up. Every press is followed by one release.
    Release,
    /// The wheel or trackpad moved the content by this much.
    Scroll([f32; 2]),
}
