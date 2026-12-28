//! `FlipCard` and `SplitFlap`: content that turns over in perspective.

use super::{Element, IntoText};
use crate::tree::{Content, IntoView, Slot, View};

/// Which way a [`FlipCard`] turns over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlipAxis {
    /// About its vertical middle: the right edge goes away, as a card
    /// turned over on a table.
    #[default]
    Horizontal,
    /// About its horizontal middle: the top edge goes away, as a page of a
    /// flip chart.
    Vertical,
}

/// Two faces back to back. Give it a `front` and a `back` child; a new
/// `flipped` turns it over in perspective to show the other one, and the
/// same one again leaves it be. It starts the way `flipped` says, without
/// turning.
///
/// Only the side facing the viewer is there to use: the other side is out
/// of the tab order, the accessibility tree and hit testing, and its paths
/// press nothing. Focus in a side that turns away is let go. The card is as
/// big as the side it shows. Under reduced motion it turns over at once.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Turn }
///
/// #[view]
/// fn card(flipped: bool) -> View<Act> {
///     FlipCard {
///         flipped: flipped,
///         axis: Horizontal,
///         front: Button("Show answer", on_press = Turn),
///         back: Button("Back to the question", on_press = Turn),
///     }
/// }
/// # let _ = card(false);
/// ```
#[derive(Clone)]
pub struct FlipCard<Action> {
    pub(crate) flipped: bool,
    pub(crate) axis: FlipAxis,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for FlipCard<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> FlipCard<Action> {
    /// Showing its front, turning about its vertical middle.
    pub fn new() -> Self {
        Self {
            flipped: false,
            axis: FlipAxis::Horizontal,
            slots: Vec::new(),
        }
    }
    /// Whether it shows its back.
    pub fn flipped(mut self, flipped: bool) -> Self {
        self.flipped = flipped;
        self
    }
    /// Which way it turns over.
    pub fn axis(mut self, axis: FlipAxis) -> Self {
        self.axis = axis;
        self
    }
    /// Its `front` or `back`; any other name is refused when it is mounted.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Whether the side named `name` faces away, so is not there to use.
    pub(crate) fn away(&self, name: &str) -> bool {
        (name == "front") == self.flipped
    }
    /// Its `front` or `back`, when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
}
impl<Action> IntoView<Action> for FlipCard<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::FlipCard(self))
    }
}

/// The characters a [`SplitFlap`] with `cycle` rolls through, in order,
/// as on a departure board.
pub(crate) const DRUM: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
/// The most flips a cell makes on its way to a new character with `cycle`.
pub(crate) const MOST_STEPS: usize = 8;

/// A value shown as on a flip clock or a departure board: each character on
/// its own card, split across the middle. When the value changes, the top
/// half of each changed card folds down about the split, showing the new
/// top half, and the new bottom half lands over the old one, the cards one
/// after another from the left.
///
/// Give it already formatted, as `"09:41"` or `"GATE 12"`; figures share
/// one width. With `cycle`, a card rolls through the characters between the
/// old one and the new one (spaces, then letters, then figures), at most
/// eight of them, as a real board does. `cells` pads the value on the left
/// with blank cards to that many, so a shorter value keeps its place.
///
/// Assistive tech reads the whole value, as it is now. Under reduced
/// motion the cards change at once.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[view]
/// fn gate(gate: u32) -> View<()> {
///     SplitFlap("GATE {gate}", cycle = true, cells = 8)
/// }
/// # let _ = gate(12);
/// ```
#[derive(Clone)]
pub struct SplitFlap {
    pub(crate) value: String,
    pub(crate) cycle: bool,
    pub(crate) cells: usize,
}
impl SplitFlap {
    /// `value` on its cards, each going straight to its new character.
    pub fn new(value: impl IntoText) -> Self {
        Self {
            value: value.into_text(),
            cycle: false,
            cells: 0,
        }
    }
    /// Whether a card rolls through the characters in between.
    pub fn cycle(mut self, cycle: bool) -> Self {
        self.cycle = cycle;
        self
    }
    /// The fewest cards it shows; a shorter value gets blank ones on its
    /// left.
    pub fn cells(mut self, count: f32) -> Self {
        self.cells = if count.is_finite() && count > 0.0 {
            count.min(256.0) as usize
        } else {
            0
        };
        self
    }
    /// What the cards show, padded to `cells`.
    pub(crate) fn shown(&self) -> Vec<char> {
        let chars: Vec<char> = self.value.chars().collect();
        let pad = self.cells.saturating_sub(chars.len());
        std::iter::repeat_n(' ', pad).chain(chars).collect()
    }
}
impl<Action> IntoView<Action> for SplitFlap {
    fn into_view(self) -> View<Action> {
        View::new(Element::SplitFlap(self))
    }
}

/// The characters a card shows on its way from `from` to `to`, `to` last.
/// Without `cycle`, or when either is off the drum, that is `to` alone;
/// with it, the drum's characters between them, keeping the last
/// [`MOST_STEPS`] when the way round is longer.
pub(crate) fn steps(from: char, to: char, cycle: bool) -> Vec<char> {
    if from == to {
        return Vec::new();
    }
    let drum: Vec<char> = DRUM.chars().collect();
    let at = |c: char| drum.iter().position(|d| *d == c.to_ascii_uppercase());
    let (Some(a), Some(b), true) = (at(from), at(to), cycle) else {
        return vec![to];
    };
    let n = drum.len();
    let ahead = (b + n - a) % n;
    let mut out: Vec<char> = (1..ahead).map(|i| drum[(a + i) % n]).collect();
    out.push(to);
    let skip = out.len().saturating_sub(MOST_STEPS);
    out.drain(..skip);
    out
}

/// How a pushed page arrives over the one under it, and a popped one goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageTransition {
    /// It slides in from the trailing edge and fades.
    #[default]
    Slide,
    /// It turns in about its vertical middle, as a card turned over.
    Flip,
    /// It folds in from its leading edge, as a page of a book.
    Fold,
    /// It shows through slats that open across it.
    Blinds,
    /// It opens out from its middle in a circle.
    Iris,
    /// It fades in where it is.
    Fade,
}

#[cfg(test)]
mod tests {
    use super::{steps, MOST_STEPS};

    #[test]
    fn a_card_rolls_forward_round_the_drum_and_no_further_than_it_must() {
        assert_eq!(steps('A', 'D', true), vec!['B', 'C', 'D']);
        assert_eq!(steps('A', 'D', false), vec!['D']);
        assert_eq!(steps('a', 'C', true), vec!['B', 'C']);
        assert!(steps('7', '7', true).is_empty());
        // Round the end of the drum, by the shorter way forward only.
        let way = steps('9', 'B', true);
        assert_eq!(way, vec![' ', 'A', 'B']);
        // A long way keeps the last steps, ending on the new character.
        let long = steps('B', 'Z', true);
        assert_eq!(long.len(), MOST_STEPS);
        assert_eq!(long.last(), Some(&'Z'));
        assert_eq!(long[0], 'S');
        // Off the drum it goes straight there.
        assert_eq!(steps(':', 'A', true), vec!['A']);
    }
}
