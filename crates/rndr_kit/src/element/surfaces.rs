//! `Card`, `Callout`, `Sheet`, `Toolbar` and `IconButton`: surfaces that
//! hold other views, and a row of commands drawn as icons.

use rndr_core::{Icon, Items, Justify, Size};
use rndr_ui::controls::ButtonVariant;
use rndr_ui::sheet::SheetEdge;
use rndr_ui::Feedback;

use super::{Element, IntoText, Stack};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// A column for a surface's children, `gap` points apart.
fn body<Action>(gap: f32) -> Stack<Action> {
    Stack {
        gap,
        padding: 0.0, // design-lint: The surface's own frame pads it.
        align: Items::default(),
        justify: Justify::default(),
        width: Size::Fill,
        height: Size::Hug,
        instant: false,
        style: crate::style::Style::new(),
        slots: Vec::new(),
    }
}

/// `child`, `maybe` and `rows`, for a surface whose children are in `stack`.
macro_rules! children {
    ($name:ident, $what:literal) => {
        impl<Action> $name<Action> {
            #[doc = concat!("Append a child under a name that is unique in this ", $what, ".")]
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
        impl<Action> Default for $name<Action> {
            fn default() -> Self {
                Self::new()
            }
        }
        impl<Action> IntoView<Action> for $name<Action> {
            fn into_view(self) -> View<Action> {
                View::new(Element::$name(self))
            }
        }
    };
}

/// A raised panel that groups what is in it: a figure and its caption, a
/// summary, a form section. Its title, when it has one, heads its
/// children, which go top to bottom. It fills the width it is given, so
/// cards side by side in a `Row` share it. A card is not a button: put a
/// `Button` in it for something to press.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn revenue() -> View<()> {
///     Card {
///         title: "Revenue",
///         figure: Text("$48,200", role = Title),
///     }
/// }
/// assert_eq!(
///     revenue().outline(),
///     "Card \"Revenue\"\n  figure: Text \"$48,200\" role=Title\n"
/// );
/// ```
#[derive(Clone)]
pub struct Card<Action> {
    pub(crate) title: String,
    pub(crate) width: Size,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Card<Action> {
    /// A card with no title, filling the width.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            width: Size::Fill,
            stack: body(8.0), // design-lint: rndr_ui's own gap inside a card.
        }
    }
    /// Its heading. Empty shows none.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// `Fill`, `Hug`, or points.
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
}
children!(Card, "card");

/// A box that tells the user something: information, a success, a
/// warning or a danger. `tone` colours it, and its title starts with what
/// the tone means, `"Warning: "`, so it never relies on colour alone.
/// `text` is its message; children go under it. With `on_dismiss` it has
/// a close button at `{path}/dismiss`; the app takes it out of the view.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Hide }
///
/// #[view]
/// fn disk(shown: bool) -> View<Act> {
///     Column {
///         note: if shown {
///             Callout {
///                 tone: Warning,
///                 title: "Disk almost full",
///                 text: "Free some space to keep syncing.",
///                 on_dismiss: Hide,
///             }
///         },
///     }
/// }
/// assert!(matches!(disk(true).press("note/dismiss"), Some(Act::Hide)));
/// ```
#[derive(Clone)]
pub struct Callout<Action> {
    pub(crate) tone: Feedback,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) on_dismiss: Option<Action>,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Callout<Action> {
    /// An informational callout with no title yet. It needs one.
    pub fn new() -> Self {
        Self {
            tone: Feedback::Info,
            title: String::new(),
            text: String::new(),
            on_dismiss: None,
            stack: body(8.0), // design-lint: rndr_ui's own gap inside a callout.
        }
    }
    /// What it means: `Info`, `Success`, `Warning` or `Danger`.
    pub fn tone(mut self, tone: Feedback) -> Self {
        self.tone = tone;
        self
    }
    /// Its heading, after what the tone means.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Its message, under the title and before any children.
    pub fn text(mut self, text: impl IntoText) -> Self {
        self.text = text.into_text();
        self
    }
    /// Sent by its close button, which it has only with this.
    pub fn on_dismiss(mut self, action: Action) -> Self {
        self.on_dismiss = Some(action);
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
}
children!(Callout, "callout");

/// A panel that slides in from an edge of what it is in, over a dimmed
/// backdrop, while `open` is true, and slides out when it turns false. Its
/// title heads its children and names it for assistive tech. Escape while
/// it has focus, a press on the backdrop (`{path}/backdrop`), or dragging
/// it shut sends `on_close`; the app then sets `open` to false. Without
/// `on_close` it stays open until the app closes it.
///
/// It covers its parent, so put it in a container that fills the window,
/// such as the screen's top `Column`, and not in a `Scroll`.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Close }
///
/// #[view]
/// fn filters(open: bool) -> View<Act> {
///     Column {
///         height: Fill,
///         filters: Sheet {
///             title: "Filters",
///             open: open,
///             edge: Right,
///             on_close: Close,
///             only: Text("Only unread"),
///         },
///     }
/// }
/// assert!(matches!(filters(true).press("filters/backdrop"), Some(Act::Close)));
/// assert!(filters(false).press("filters/backdrop").is_none());
/// ```
#[derive(Clone)]
pub struct Sheet<Action> {
    pub(crate) title: String,
    pub(crate) open: bool,
    pub(crate) on_close: Option<Action>,
    pub(crate) edge: SheetEdge,
    pub(crate) size: f32,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Sheet<Action> {
    /// A closed sheet from the bottom, 320 points tall, with no title yet.
    /// It needs one.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            open: false,
            on_close: None,
            edge: SheetEdge::Bottom,
            size: 320.0,       // design-lint: A default the app overrides with `size`.
            stack: body(12.0), // design-lint: Room between a sheet's heading and children, as a dialog's.
        }
    }
    /// Its heading, and its name for assistive tech.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Whether it is out.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    /// Sent on Escape, a press on the backdrop, or a drag that shuts it.
    pub fn on_close(mut self, action: Action) -> Self {
        self.on_close = Some(action);
        self
    }
    /// The edge it comes from: `Bottom`, `Left` or `Right`.
    pub fn edge(mut self, edge: SheetEdge) -> Self {
        self.edge = edge;
        self
    }
    /// How far it comes out, in points: its height from the bottom, its
    /// width from a side.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
}
children!(Sheet, "sheet");

/// A row of commands, usually [`IconButton`]s, in the order written. It
/// stays one row while every button fits the width, and stacks them when
/// they don't, so none is hidden. `label` names it for assistive tech.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Add, Find }
///
/// #[view]
/// fn bar() -> View<Act> {
///     Toolbar {
///         label: "Rows",
///         add: IconButton(Plus, label = "Add row", on_press = Add),
///         find: IconButton(Search, label = "Find", keys = "Mod+F", on_press = Find),
///     }
/// }
/// assert!(matches!(bar().press("add"), Some(Act::Add)));
/// assert!(matches!(bar().shortcut("Mod+F"), Some(Act::Find)));
/// ```
#[derive(Clone)]
pub struct Toolbar<Action> {
    pub(crate) label: String,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Toolbar<Action> {
    /// A toolbar named "Commands".
    pub fn new() -> Self {
        Self {
            label: String::new(),
            stack: body(8.0), // design-lint: rndr_ui sets a toolbar's gap.
        }
    }
    /// Its name for assistive tech.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
}
children!(Toolbar, "toolbar");

/// A button drawn as an icon. `label` is required: it is the name
/// assistive tech reads and the tooltip it shows. In a [`Toolbar`] it is
/// one of the row's commands; anywhere else it is as wide as its icon.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn share() -> View<()> {
///     IconButton(Share2, label = "Share", enabled = false)
/// }
/// assert_eq!(share().outline(), "IconButton Share2 \"Share\" [disabled]\n");
/// ```
#[derive(Clone)]
pub struct IconButton<Action> {
    pub(crate) icon: Icon,
    pub(crate) label: String,
    pub(crate) variant: ButtonVariant,
    pub(crate) enabled: bool,
    pub(crate) tooltip: Option<String>,
    pub(crate) keys: Option<String>,
    pub(crate) on_press: Option<Action>,
}
impl<Action> IconButton<Action> {
    /// A button showing `icon`. It needs a `label`.
    pub fn new(icon: Icon) -> Self {
        Self {
            icon,
            label: String::new(),
            variant: ButtonVariant::Quiet,
            enabled: true,
            tooltip: None,
            keys: None,
            on_press: None,
        }
    }
    /// What it does, for assistive tech and its tooltip.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// Visual emphasis. It starts quiet; another one can show that what it
    /// switches is on.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
    /// Shown in place of the label while the pointer rests on it, such as to
    /// add the key that does the same.
    pub fn tooltip(mut self, text: impl IntoText) -> Self {
        self.tooltip = Some(text.into_text()).filter(|t| !t.trim().is_empty());
        self
    }
    /// Whether it can be pressed. A button with no `on_press` can't be.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Keys that press it, such as `"Mod+N"`, while it is on screen.
    pub fn keys(mut self, keys: impl IntoText) -> Self {
        self.keys = Some(keys.into_text());
        self
    }
    /// Sent when it is pressed.
    pub fn on_press(mut self, action: Action) -> Self {
        self.on_press = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for IconButton<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::IconButton(self))
    }
}
