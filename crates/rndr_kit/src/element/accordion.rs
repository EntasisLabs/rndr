//! `Accordion` and `AccordionSection`: titled sections that open and close.

use std::rc::Rc;

use rndr_core::{Items, Justify, Size};

use super::{Element, IntoText, Send, Stack};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// Titled sections stacked top to bottom, each a header that opens and
/// closes the body under it. Each child is an [`AccordionSection`], named
/// or from a keyed `for`; a section's path names its header, which a press
/// toggles, and its children are under it.
///
/// A closed body stays mounted, so what is in it, a half-typed field say,
/// is there when it opens again. With `single`, opening one section closes
/// the others, and each that closes sends its `on_toggle(false)` before
/// the opened one sends `on_toggle(true)`.
///
/// Whether a section is open is the accordion's, like a switch's state:
/// a click on its header opens or closes it and sends its `on_toggle`.
/// Give a section `open` to say whether it starts open; a new `open` opens
/// or closes it again, and the same one leaves the user's choice alone.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Toggle(&'static str, bool) }
///
/// #[view]
/// fn faq() -> View<Act> {
///     Accordion {
///         single: true,
///         ship: AccordionSection {
///             title: "When does it ship?",
///             open: true,
///             on_toggle: Toggle("ship"),
///             answer: Text("Within two days."),
///         },
///         back: AccordionSection {
///             title: "Can I send it back?",
///             on_toggle: Toggle("back"),
///             answer: Text("Within thirty days."),
///         },
///     }
/// }
/// # let _ = faq();
/// ```
#[derive(Clone)]
pub struct Accordion<Action> {
    pub(crate) single: bool,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Accordion<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Accordion<Action> {
    /// No sections yet; any number may be open.
    pub fn new() -> Self {
        Self {
            single: false,
            slots: Vec::new(),
        }
    }
    /// Opening a section closes the others.
    pub fn single(mut self, single: bool) -> Self {
        self.single = single;
        self
    }
    /// Append an [`AccordionSection`] under a name that is unique in this
    /// accordion.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append an [`AccordionSection`] when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed [`AccordionSection`]s.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Accordion<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Accordion(self))
    }
}

/// One section of an [`Accordion`]: its title, whether it is open, and
/// what its body shows, top to bottom.
#[derive(Clone)]
pub struct AccordionSection<Action> {
    pub(crate) title: String,
    pub(crate) open: Option<bool>,
    pub(crate) on_toggle: Option<Send<bool, Action>>,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Default for AccordionSection<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> AccordionSection<Action> {
    /// A closed section with no title yet.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            open: None,
            on_toggle: None,
            stack: Stack {
                gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                padding: 0.0, // design-lint: No spacing until the app sets a prop.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Hug,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
        }
    }
    /// What its header says, and its name for assistive tech.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Whether the app has it open. It starts that way; a new value opens
    /// or closes it, and the same one leaves the user's choice alone.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }
    /// Sent with whether it is now open when the user opens or closes it.
    pub fn on_toggle(mut self, send: impl Fn(bool) -> Action + 'static) -> Self {
        self.on_toggle = Some(Rc::new(send));
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Space inside the body's edges, in points.
    pub fn padding(mut self, points: f32) -> Self {
        self.stack.padding = points;
        self
    }
    /// Append a child under a name that is unique in this section.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for AccordionSection<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::AccordionSection(self))
    }
}
