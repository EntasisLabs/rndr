//! `Avatar`, `Avatars`, `Conversation` and `Message`: people, and what
//! they said to each other.

use rndr_ui::AvatarStatus;

use super::{Element, ImageSource, IntoImage, IntoText};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// A person or agent as a circle with their initials, tinted by their name
/// so they keep one colour everywhere, with an optional photo over it and a
/// dot for their presence. It takes no input; the name is what assistive
/// tech reads, with the presence.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn me() -> View<()> {
///     Avatar("Ada Lovelace", size = 40, status = Online)
/// }
/// # let _ = me();
/// ```
#[derive(Clone)]
pub struct Avatar {
    pub(crate) name: String,
    pub(crate) size: f32,
    pub(crate) image: Option<ImageSource>,
    pub(crate) status: Option<AvatarStatus>,
}
impl Avatar {
    /// Initials only, 32 points across.
    pub fn new(name: impl IntoText) -> Self {
        Self {
            name: name.into_text(),
            size: 32.0,
            image: None,
            status: None,
        }
    }
    /// How far across it is.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// A photo over the initials, once it has loaded.
    pub fn image(mut self, image: impl IntoImage) -> Self {
        self.image = Some(image.into_image());
        self
    }
    /// A dot for whether they are around.
    pub fn status(mut self, status: AvatarStatus) -> Self {
        self.status = Some(status);
        self
    }
}
impl<Action> IntoView<Action> for Avatar {
    fn into_view(self) -> View<Action> {
        View::new(Element::Avatar(self))
    }
}

/// `Avatar`s overlapping left to right, up to `max` of them, then a "+3"
/// for the rest. It reads as "Ana, Ben and 3 others". Each face is `size`
/// across, whatever its own size says.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn here(names: &[&'static str]) -> View<()> {
///     Avatars {
///         max: 3,
///         people: for name in names {
///             Avatar(*name, key = *name)
///         },
///     }
/// }
/// # let _ = here(&["Ana", "Ben", "Cy", "Di"]);
/// ```
#[derive(Clone)]
pub struct Avatars<Action> {
    pub(crate) max: usize,
    pub(crate) size: f32,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Avatars<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Avatars<Action> {
    /// Up to four faces, 28 points across.
    pub fn new() -> Self {
        Self {
            max: 4,
            size: 28.0,
            slots: Vec::new(),
        }
    }
    /// The most faces shown before "+N".
    pub fn max(mut self, faces: f32) -> Self {
        self.max = faces.max(1.0) as usize;
        self
    }
    /// How far across each face is.
    pub fn size(mut self, points: f32) -> Self {
        self.size = points;
        self
    }
    /// Add an avatar under `name`.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Add one when it is `Some`.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Add keyed avatars, one per row.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Avatars<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Avatars(self))
    }
}

/// Messages between people, oldest first, as bubbles that fit their text:
/// the reader's own on the right in the accent colour, others' on the left.
/// Messages one person sent close together form a run with one time under
/// it, and each new day gets a heading. It stays at the newest message as
/// they arrive, until the reader scrolls up, and then offers a way back.
///
/// It holds `Message`s, keyed: their keys tell them apart, so give each a
/// key that stays with it.
///
/// ```
/// # use rndr_kit::{view, View};
/// struct Said { id: u64, mine: bool, who: &'static str, text: &'static str, at: i64 }
///
/// #[view]
/// fn thread(said: &[Said]) -> View<()> {
///     Conversation {
///         label: "Chat with Ana",
///         messages: for m in said {
///             Message(m.text, key = m.id, own = m.mine, sender = m.who, at = m.at, time = "9:41")
///         },
///     }
/// }
/// # let _ = thread(&[Said { id: 1, mine: false, who: "Ana", text: "Hi!", at: 0 }]);
/// ```
#[derive(Clone)]
pub struct Conversation<Action> {
    pub(crate) label: String,
    pub(crate) names: bool,
    pub(crate) max_width: f32,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Conversation<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Conversation<Action> {
    /// No messages, between two people, at most 760 points wide.
    pub fn new() -> Self {
        Self {
            label: "Conversation".into(),
            names: false,
            max_width: 760.0,
            slots: Vec::new(),
        }
    }
    /// Its accessible name.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// Show who is talking above each run from someone else, for a group.
    pub fn names(mut self, names: bool) -> Self {
        self.names = names;
        self
    }
    /// The widest the column of messages gets; it centres in a wider space.
    pub fn max_width(mut self, points: f32) -> Self {
        self.max_width = points;
        self
    }
    /// Add a message under `name`.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Add one when it is `Some`.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Add keyed messages, oldest first.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Conversation<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Conversation(self))
    }
}

/// One message in a `Conversation`.
#[derive(Clone)]
pub struct Message {
    pub(crate) text: String,
    pub(crate) own: bool,
    pub(crate) sender: String,
    pub(crate) at: i64,
    pub(crate) day: String,
    pub(crate) time: String,
}
impl Message {
    /// Someone else's message.
    pub fn new(text: impl IntoText) -> Self {
        Self {
            text: text.into_text(),
            own: false,
            sender: String::new(),
            at: 0,
            day: String::new(),
            time: String::new(),
        }
    }
    /// The reader sent it.
    pub fn own(mut self, own: bool) -> Self {
        self.own = own;
        self
    }
    /// Who sent it, as the conversation shows and reads them.
    pub fn sender(mut self, name: impl IntoText) -> Self {
        self.sender = name.into_text();
        self
    }
    /// When it was sent, in seconds since any fixed moment: messages a few
    /// minutes apart from one person form a run.
    pub fn at(mut self, seconds: i64) -> Self {
        self.at = seconds;
        self
    }
    /// The day it was sent, as the heading over that day's messages says it.
    pub fn day(mut self, day: impl IntoText) -> Self {
        self.day = day.into_text();
        self
    }
    /// The time it was sent, under the run it ends.
    pub fn time(mut self, time: impl IntoText) -> Self {
        self.time = time.into_text();
        self
    }
}
impl<Action> IntoView<Action> for Message {
    fn into_view(self) -> View<Action> {
        View::new(Element::Message(self))
    }
}
