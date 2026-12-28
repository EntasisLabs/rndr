//! What a [`List`](crate::List) or [`Tree`](crate::Tree) sends when the
//! user drags a row to a new place, or moves it with Alt and the arrows.
//!
//! The view does not move anything itself: `handle` changes the app's own
//! data, and the next view shows the new order. A move the app ignores is
//! undone on screen.

/// Where a moved row goes, beside its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Just above the target, under the same parent.
    Before,
    /// Just below the target, under the same parent.
    After,
    /// Inside a tree's branch, as its last child. A list never sends it.
    Into,
}

/// A row of a [`List`](crate::List) that the user moved. `key` and `target`
/// are row keys, of the type the handler asks for, like `on_select`'s.
///
/// ```
/// use rndr_kit::{Move, Place};
///
/// let mut todo = vec!["milk", "eggs", "tea"];
/// // "tea" dragged above "milk".
/// let moved = Move { key: "tea", target: "milk", place: Place::Before, from: 2, to: 0 };
/// moved.apply(&mut todo);
/// assert_eq!(todo, ["tea", "milk", "eggs"]);
/// assert!(moved.apply_by_key(&mut todo, |s| *s), "a no-op is still found");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move<K> {
    /// The row that moved.
    pub key: K,
    /// The row it was dropped beside.
    pub target: K,
    /// [`Place::Before`] or [`Place::After`] the target.
    pub place: Place,
    /// Its position among the list's rows before the move.
    pub from: usize,
    /// Its position among them after the move.
    pub to: usize,
}

impl<K: PartialEq> Move<K> {
    /// Move the item at `from` to `to`, for a `Vec` the list shows whole
    /// and in order. A list of some of the items, filtered or sorted, uses
    /// [`Self::apply_by_key`] instead.
    pub fn apply<T>(&self, items: &mut Vec<T>) {
        if self.from < items.len() {
            let item = items.remove(self.from);
            items.insert(self.to.min(items.len()), item);
        }
    }

    /// Move the item whose key is `key` before or after the one whose key
    /// is `target`, wherever they are in `items`. `key` gives an item's row
    /// key. False, and `items` unchanged, when either is missing.
    pub fn apply_by_key<T>(&self, items: &mut Vec<T>, key: impl Fn(&T) -> K) -> bool {
        let Some(from) = items.iter().position(|item| key(item) == self.key) else {
            return false;
        };
        if !items.iter().any(|item| key(item) == self.target) {
            return false;
        }
        let item = items.remove(from);
        let at = items
            .iter()
            .position(|item| key(item) == self.target)
            .expect("checked above");
        let at = if self.place == Place::After {
            at + 1
        } else {
            at
        };
        items.insert(at, item);
        true
    }
}

/// A node of a [`Tree`](crate::Tree) that the user moved, by its value.
/// [`Place::Into`] puts it inside `target`, a branch, as its last child;
/// before and after keep the target's parent. The tree refuses a move into
/// a node's own subtree, or into a [`TreeItem`](crate::TreeItem).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeMove<T> {
    /// The node that moved.
    pub value: T,
    /// The node it was dropped on or beside.
    pub target: T,
    /// Where, beside or inside the target.
    pub place: Place,
}

pub(crate) fn place(place: rndr_ui::drag::DropPlace) -> Option<Place> {
    use rndr_ui::drag::DropPlace;
    match place {
        DropPlace::Before => Some(Place::Before),
        DropPlace::After => Some(Place::After),
        DropPlace::Inside => Some(Place::Into),
        DropPlace::Edge(_) => None,
    }
}

/// Where a row at `from` ends up when it goes `place` the row at `target`,
/// both positions in the order before the move.
pub(crate) fn landing(from: usize, target: usize, place: Place) -> usize {
    let target = if target > from { target - 1 } else { target };
    match place {
        Place::After => target + 1,
        Place::Before | Place::Into => target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_counts_the_row_taken_out() {
        // [a b c d]: a after c is [b c a d].
        assert_eq!(landing(0, 2, Place::After), 2);
        // d before b is [a d b c].
        assert_eq!(landing(3, 1, Place::Before), 1);
        // b before d is [a c b d].
        assert_eq!(landing(1, 3, Place::Before), 2);
        let mut v = vec!['a', 'b', 'c', 'd'];
        let to = landing(1, 3, Place::Before);
        Move {
            key: 'b',
            target: 'd',
            place: Place::Before,
            from: 1,
            to,
        }
        .apply(&mut v);
        assert_eq!(v, ['a', 'c', 'b', 'd']);
        let mut w = vec!['a', 'b', 'c', 'd'];
        let moved = Move {
            key: 'b',
            target: 'd',
            place: Place::Before,
            from: 0,
            to: 0,
        };
        assert!(moved.apply_by_key(&mut w, |c| *c));
        assert_eq!(w, v);
        assert!(!Move {
            key: 'x',
            ..moved.clone()
        }
        .apply_by_key(&mut w, |c| *c));
        assert!(!Move {
            target: 'x',
            ..moved
        }
        .apply_by_key(&mut w, |c| *c));
        assert_eq!(w, v);
    }
}
