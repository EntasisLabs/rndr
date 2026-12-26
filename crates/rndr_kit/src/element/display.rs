//! `Badge`, `Keybind` and `HoverCard`: small pieces that show, and a card
//! that tells more about what it sits on.

use rndr_ui::BadgeTone;

use super::{Element, IntoText};
use crate::tree::{Content, IntoView, Slot, View};

/// A short capsule label: a status, a count, a tag. `tone` gives it the
/// theme's colour for what it says; it reads as its text.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn unread(count: usize) -> View<()> {
///     Badge("{count} new", tone = Accent)
/// }
/// assert_eq!(unread(3).outline(), "Badge \"3 new\" tone=Accent\n");
/// ```
#[derive(Clone)]
pub struct Badge {
    pub(crate) text: String,
    pub(crate) tone: BadgeTone,
}
impl Badge {
    /// A quiet badge.
    pub fn new(text: impl IntoText) -> Self {
        Self {
            text: text.into_text(),
            tone: BadgeTone::Neutral,
        }
    }
    /// The colour of what it says: `Neutral`, `Accent`, `Info`, `Success`,
    /// `Warning` or `Danger`.
    pub fn tone(mut self, tone: BadgeTone) -> Self {
        self.tone = tone;
        self
    }
}
impl<Action> IntoView<Action> for Badge {
    fn into_view(self) -> View<Action> {
        View::new(Element::Badge(self))
    }
}

/// A keyboard shortcut drawn as one chip per key. It takes the keys as
/// `Button`'s `keys` does, `"Mod+K"` or a chord such as `"Mod+K Mod+S"`,
/// and shows them as menus do: `⌘ K` on macOS, `Ctrl K` elsewhere. A key
/// with no modifier, such as `"Escape"`, is fine here; it only shows. It
/// presses nothing: a `Shortcut` or a button's `keys` does that.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn hint() -> View<()> {
///     Keybind("Mod+Shift+P")
/// }
/// assert_eq!(hint().outline(), "Keybind \"Mod+Shift+P\"\n");
/// ```
#[derive(Clone)]
pub struct Keybind {
    pub(crate) keys: String,
}
impl Keybind {
    /// Chips for `keys`.
    pub fn new(keys: impl IntoText) -> Self {
        Self {
            keys: keys.into_text(),
        }
    }
}
impl<Action> IntoView<Action> for Keybind {
    fn into_view(self) -> View<Action> {
        View::new(Element::Keybind(self))
    }
}

/// More about something, in a card that floats beside it while the pointer
/// rests on it or it has keyboard focus. It holds exactly two children: the
/// target, which sits in the layout as it would without the card, and then
/// what the card shows.
///
/// The card opens after a short rest of the pointer, or at once when the
/// target gets focus, and goes when both leave, on Escape or on a press
/// elsewhere. It is for reading: put actions on the target or in a menu.
/// A target that takes focus itself, such as a button, keeps it; any other
/// is made focusable so the keyboard reaches the card too.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn person() -> View<()> {
///     HoverCard {
///         label: "Ada Lovelace",
///         who: Avatar("Ada Lovelace"),
///         card: Column {
///             gap: 4,
///             name: Text("Ada Lovelace", role = Title),
///             role: Text("Analyst", role = Secondary),
///         },
///     }
/// }
/// assert!(person().find("card/name").is_some());
/// ```
#[derive(Clone)]
pub struct HoverCard<Action> {
    pub(crate) label: String,
    pub(crate) width: f32,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for HoverCard<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> HoverCard<Action> {
    /// A 300-point card named "Details" for assistive tech.
    pub fn new() -> Self {
        Self {
            label: "Details".into(),
            width: 300.0, // design-lint: rndr_ui's hover card width.
            slots: Vec::new(),
        }
    }
    /// What the card is about, for assistive tech.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// The card's width in points.
    pub fn width(mut self, points: f32) -> Self {
        self.width = points;
        self
    }
    /// Append the target, then the card, under names unique in this card.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one. A card without two is refused
    /// when it is mounted.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action> IntoView<Action> for HoverCard<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::HoverCard(self))
    }
}
