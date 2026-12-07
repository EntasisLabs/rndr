//! What a canvas painter draws that a person can point at, reach with the
//! keyboard and hear from a screen reader.
//!
//! A painter knows its shapes; the window knows only the slot. Each frame
//! the host lists what can be chosen as [`Item`]s, in view points relative
//! to the slot's top-left as [`crate::pan_zoom`] gives them, and asks:
//!
//! - [`hit`]: what is under the pointer, the nearest within each item's
//!   reach, with lower [`Item::rank`]s in front.
//! - [`navigate`]: what a key does among the named items, in their order.
//!   Arrows go to the nearest item that way, Home and End to the first and
//!   last, Enter and Space choose, and Escape asks to leave.
//! - [`publish`]: the named items, as list items on the slot for assistive
//!   technology, with the focused one marked.
//! - [`key_of`]: which item an assistive Click on a published id means.
//!
//! The host keeps what is focused and what choosing does; it gives the slot
//! [`rndr_core::Focusable`], a [`rndr_core::KeyNavigation`] that calls
//! [`navigate`], and an [`rndr_core::AccessOverlayActivate`] that calls
//! [`key_of`].
//!
//! ```
//! use rndr_paint::items::{self, Item, Nav, Shape};
//! use rndr_core::{KeyEvent, Modifiers, NamedKey};
//!
//! let list = [
//!     Item::new("a", Shape::circle([40.0, 40.0], 10.0)).named("Apples").reach(6.0),
//!     Item::new("b", Shape::circle([120.0, 40.0], 10.0)).named("Pears").reach(6.0),
//!     // Under the pointer, behind the others, but not on the keyboard.
//!     Item::new("bg", Shape::circle([80.0, 40.0], 80.0)).rank(1),
//! ];
//! assert_eq!(items::hit(&list, [44.0, 52.0]), Some("a"));
//! assert_eq!(items::hit(&list, [80.0, 40.0]), Some("bg"));
//! let right = KeyEvent::named(NamedKey::ArrowRight, Modifiers::default());
//! assert_eq!(items::navigate(&list, Some(&"a"), &right), Some(Nav::Focus("b")));
//! ```

use crate::pan_zoom;
use rndr_core::{
    allocate_access_overlay_id, AccessNode, AccessOverlay, AccessRole, Component, Entity, KeyEvent,
    LogicalKey, NamedKey, Rect, World,
};

/// Where an item is drawn, in view points relative to its slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A disc.
    Circle {
        /// Its middle.
        center: [f64; 2],
        /// Its radius.
        radius: f64,
    },
    /// An axis-aligned box.
    Rect {
        /// Its top-left corner.
        min: [f64; 2],
        /// Its bottom-right corner.
        max: [f64; 2],
    },
}

impl Shape {
    /// A disc of `radius` around `center`.
    pub fn circle(center: [f64; 2], radius: f64) -> Self {
        Self::Circle { center, radius }
    }

    /// Its middle.
    pub fn center(&self) -> [f64; 2] {
        match *self {
            Self::Circle { center, .. } => center,
            Self::Rect { min, max } => [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
        }
    }

    /// How far `p` is outside its edge; negative inside.
    pub fn gap(&self, p: [f64; 2]) -> f64 {
        match *self {
            Self::Circle { center, radius } => (p[0] - center[0]).hypot(p[1] - center[1]) - radius,
            Self::Rect { min, max } => {
                let dx = (min[0] - p[0]).max(p[0] - max[0]);
                let dy = (min[1] - p[1]).max(p[1] - max[1]);
                if dx > 0.0 || dy > 0.0 {
                    dx.max(0.0).hypot(dy.max(0.0))
                } else {
                    dx.max(dy)
                }
            }
        }
    }

    /// The box around it.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        match *self {
            Self::Circle { center, radius } => (
                [center[0] - radius, center[1] - radius],
                [center[0] + radius, center[1] + radius],
            ),
            Self::Rect { min, max } => (min, max),
        }
    }
}

/// Something drawn that can be chosen, under the key `K` the host knows it
/// by.
#[derive(Clone, Debug, PartialEq)]
pub struct Item<K> {
    /// What the host calls it.
    pub key: K,
    /// Where it is drawn.
    pub shape: Shape,
    /// What a screen reader says. Only named items are on the keyboard and
    /// published.
    pub name: Option<String>,
    /// How far outside its shape, in view points, the pointer still finds
    /// it. `None` leaves it out of [`hit`].
    pub reach: Option<f64>,
    /// Which comes first under the pointer: lower ranks are in front.
    pub rank: u8,
}

impl<K> Item<K> {
    /// An unnamed item the pointer finds exactly on its shape, in front.
    pub fn new(key: K, shape: Shape) -> Self {
        Self {
            key,
            shape,
            name: None,
            reach: Some(0.0),
            rank: 0,
        }
    }

    /// Named, so it is on the keyboard and published.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Found by the pointer up to `points` outside its shape.
    pub fn reach(mut self, points: f64) -> Self {
        self.reach = Some(points);
        self
    }

    /// Never found by the pointer.
    pub fn unpointed(mut self) -> Self {
        self.reach = None;
        self
    }

    /// Behind items of lower rank under the pointer.
    pub fn rank(mut self, rank: u8) -> Self {
        self.rank = rank;
        self
    }
}

/// What is under view point `at`: of the items within reach, the one of
/// lowest rank, then the one whose edge is nearest.
pub fn hit<K: Clone>(items: &[Item<K>], at: [f64; 2]) -> Option<K> {
    items
        .iter()
        .filter_map(|item| {
            let gap = item.shape.gap(at);
            (gap <= item.reach?).then_some((item, gap))
        })
        .min_by(|(a, x), (b, y)| a.rank.cmp(&b.rank).then(x.total_cmp(y)))
        .map(|(item, _)| item.key.clone())
}

/// What a key does among the named items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav<K> {
    /// Focus this item.
    Focus(K),
    /// Choose this item: Enter or Space on the focused one.
    Activate(K),
    /// Escape: leave, as the host means it.
    Leave,
    /// The key was taken and nothing changes, such as an arrow with nothing
    /// that way or a held Enter.
    Stay,
}

/// What `event` does among the named `items`, with `focused` focused.
/// `None` when the key isn't one of these, so the host can let it go on.
///
/// With nothing focused, or a focused item that's no longer named, an arrow
/// focuses the first. An arrow goes to the nearest item that way, preferring
/// those within about 60° of it and those straight ahead, and failing that
/// to the nearest anywhere that way. A repeat of a held Enter or Space does
/// nothing, so holding one doesn't choose again and again.
pub fn navigate<K: Clone + PartialEq>(
    items: &[Item<K>],
    focused: Option<&K>,
    event: &KeyEvent,
) -> Option<Nav<K>> {
    if event.released {
        return None;
    }
    let named: Vec<&Item<K>> = items.iter().filter(|item| item.name.is_some()).collect();
    let current = focused.and_then(|key| named.iter().find(|item| item.key == *key).copied());
    let direction = match &event.logical {
        LogicalKey::Named(NamedKey::ArrowLeft) => Some([-1.0, 0.0]),
        LogicalKey::Named(NamedKey::ArrowRight) => Some([1.0, 0.0]),
        LogicalKey::Named(NamedKey::ArrowUp) => Some([0.0, -1.0]),
        LogicalKey::Named(NamedKey::ArrowDown) => Some([0.0, 1.0]),
        _ => None,
    };
    let to = match (&event.logical, direction) {
        (_, Some(d)) => match current {
            Some(from) => toward(&named, from, d),
            None => named.first().copied(),
        },
        (LogicalKey::Named(NamedKey::Home), _) => named.first().copied(),
        (LogicalKey::Named(NamedKey::End), _) => named.last().copied(),
        (LogicalKey::Named(NamedKey::Enter | NamedKey::Space), _) => {
            let item = current?;
            return Some(if event.repeat {
                Nav::Stay
            } else {
                Nav::Activate(item.key.clone())
            });
        }
        (LogicalKey::Named(NamedKey::Escape), _) => return Some(Nav::Leave),
        _ => return None,
    };
    Some(match to {
        Some(item) if Some(item) != current => Nav::Focus(item.key.clone()),
        _ => Nav::Stay,
    })
}

/// The nearest of `named` from `from` in direction `d`.
fn toward<'a, K: PartialEq>(
    named: &[&'a Item<K>],
    from: &Item<K>,
    d: [f64; 2],
) -> Option<&'a Item<K>> {
    let [fx, fy] = from.shape.center();
    let ahead: Vec<(&Item<K>, f64, f64)> = named
        .iter()
        .filter(|item| item.key != from.key)
        .filter_map(|item| {
            let [x, y] = item.shape.center();
            let (dx, dy) = (x - fx, y - fy);
            let ahead = dx * d[0] + dy * d[1];
            let side = (dx * d[1] - dy * d[0]).abs();
            (ahead > 0.5).then_some((*item, ahead, side))
        })
        .collect();
    let nearest = |within: &dyn Fn(f64, f64) -> bool| {
        ahead
            .iter()
            .filter(|(_, a, s)| within(*a, *s))
            .min_by(|x, y| (x.1 + x.2 * 2.0).total_cmp(&(y.1 + y.2 * 2.0)))
            .map(|(item, _, _)| *item)
    };
    nearest(&|a, s| s <= a * 1.75).or_else(|| nearest(&|_, _| true))
}

/// Access ids for the items last published on a slot.
struct Published<K>(Vec<(K, u64)>);

impl<K: Send + Sync + 'static> Component for Published<K> {}

/// Publish the named `items` as list items on the slot whose
/// [`rndr_core::SurfaceSlot::id`] is `slot`, with `focused` focused and
/// selected, for assistive technology.
///
/// An item keeps its id while it stays in the list. One that leaves loses
/// it, so a Click queued for it is refused rather than landing on another.
pub fn publish<K: Clone + PartialEq + Send + Sync + 'static>(
    world: &mut World,
    slot: u64,
    items: &[Item<K>],
    focused: Option<&K>,
) {
    let Some(owner) = pan_zoom::slot_entity(world, slot) else {
        return;
    };
    let Some(rect) = world.get::<Rect>(owner).copied() else {
        return;
    };
    let mut ids = world
        .get::<Published<K>>(owner)
        .map(|published| published.0.clone())
        .unwrap_or_default();
    ids.retain(|(key, _)| {
        items
            .iter()
            .any(|item| item.name.is_some() && item.key == *key)
    });
    let mut nodes = Vec::new();
    for item in items {
        let Some(name) = &item.name else {
            continue;
        };
        let id = match ids.iter().find(|(key, _)| *key == item.key) {
            Some((_, id)) => *id,
            None => {
                let id = allocate_access_overlay_id(world);
                ids.push((item.key.clone(), id));
                id
            }
        };
        let (min, max) = item.shape.bounds();
        let on = focused == Some(&item.key);
        nodes.push(AccessNode {
            id,
            role: AccessRole::ListItem,
            name: name.clone(),
            value: String::new(),
            bounds: Rect {
                x: rect.x + min[0] as f32,
                y: rect.y + min[1] as f32,
                w: (max[0] - min[0]) as f32,
                h: (max[1] - min[1]) as f32,
            },
            children: Vec::new(),
            focusable: true,
            focused: on,
            selected: on,
            enabled: true,
            expanded: None,
            level: None,
        });
    }
    world.insert(owner, Published(ids));
    world.insert(owner, AccessOverlay { nodes });
}

/// The item an assistive Click on `id` means, from what was last published
/// on `owner`.
pub fn key_of<K: Clone + Send + Sync + 'static>(
    world: &World,
    owner: Entity,
    id: u64,
) -> Option<K> {
    world
        .get::<Published<K>>(owner)?
        .0
        .iter()
        .find(|(_, v)| *v == id)
        .map(|(key, _)| key.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: NamedKey) -> KeyEvent {
        KeyEvent::named(key, rndr_core::Modifiers::default())
    }

    fn dot(key: &'static str, x: f64, y: f64) -> Item<&'static str> {
        Item::new(key, Shape::circle([x, y], 8.0)).named(key)
    }

    #[test]
    fn the_pointer_finds_what_is_in_front_then_what_is_nearest() {
        let list = [
            dot("a", 0.0, 0.0).reach(6.0),
            dot("b", 20.0, 0.0).reach(6.0),
            Item::new("area", Shape::circle([10.0, 0.0], 100.0)).rank(2),
            Item::new("me", Shape::circle([0.0, 40.0], 10.0))
                .reach(6.0)
                .rank(1),
            Item::new("ghost", Shape::circle([60.0, 0.0], 10.0)).unpointed(),
        ];
        // Within both a's and b's reach: the nearer edge wins.
        assert_eq!(hit(&list, [9.0, 0.0]), Some("a"));
        assert_eq!(hit(&list, [11.0, 0.0]), Some("b"));
        // Out of both, inside the area.
        assert_eq!(hit(&list, [0.0, -20.0]), Some("area"));
        // Within me's reach, in front of the area behind it.
        assert_eq!(hit(&list, [0.0, 54.0]), Some("me"));
        // Unpointed: the area under it is found instead.
        assert_eq!(hit(&list, [60.0, 0.0]), Some("area"));
        assert_eq!(hit(&list, [300.0, 0.0]), None);
    }

    #[test]
    fn a_box_measures_its_gap_from_its_edges() {
        let shape = Shape::Rect {
            min: [0.0, 0.0],
            max: [10.0, 20.0],
        };
        assert_eq!(shape.gap([13.0, 24.0]), 5.0);
        assert_eq!(shape.gap([5.0, -2.0]), 2.0);
        assert_eq!(shape.gap([2.0, 10.0]), -2.0);
        assert_eq!(shape.center(), [5.0, 10.0]);
    }

    #[test]
    fn arrows_go_the_way_they_point_and_ends_go_to_the_ends() {
        //   a       b
        //       c
        //   d
        let list = [
            dot("a", 0.0, 0.0),
            dot("b", 100.0, 0.0),
            dot("c", 50.0, 40.0),
            dot("d", 0.0, 100.0),
            // Unnamed: never on the keyboard.
            Item::new("e", Shape::circle([30.0, 0.0], 8.0)),
        ];
        let go = |from: Option<&'static str>, key| navigate(&list, from.as_ref(), &press(key));
        assert_eq!(go(None, NamedKey::ArrowDown), Some(Nav::Focus("a")));
        assert_eq!(go(Some("a"), NamedKey::ArrowRight), Some(Nav::Focus("b")));
        assert_eq!(go(Some("a"), NamedKey::ArrowDown), Some(Nav::Focus("d")));
        assert_eq!(go(Some("b"), NamedKey::ArrowDown), Some(Nav::Focus("c")));
        assert_eq!(go(Some("c"), NamedKey::ArrowUp), Some(Nav::Focus("a")));
        // Straight ahead beats nearer but off to the side.
        assert_eq!(go(Some("b"), NamedKey::ArrowLeft), Some(Nav::Focus("a")));
        assert_eq!(go(Some("a"), NamedKey::ArrowLeft), Some(Nav::Stay));
        assert_eq!(go(Some("c"), NamedKey::End), Some(Nav::Focus("d")));
        assert_eq!(go(Some("c"), NamedKey::Home), Some(Nav::Focus("a")));
        assert_eq!(go(Some("a"), NamedKey::Home), Some(Nav::Stay));
        // Focus on something no longer named starts over.
        assert_eq!(go(Some("e"), NamedKey::ArrowRight), Some(Nav::Focus("a")));
    }

    #[test]
    fn with_nothing_near_the_way_an_arrow_points_it_takes_anything_that_way() {
        let list = [dot("x", 0.0, 0.0), dot("y", 10.0, 100.0)];
        let right = press(NamedKey::ArrowRight);
        assert_eq!(navigate(&list, Some(&"x"), &right), Some(Nav::Focus("y")));
        assert_eq!(navigate(&list, Some(&"y"), &right), Some(Nav::Stay));
    }

    #[test]
    fn enter_chooses_once_escape_leaves_and_other_keys_pass() {
        let list = [dot("a", 0.0, 0.0)];
        let enter = press(NamedKey::Enter);
        assert_eq!(
            navigate(&list, Some(&"a"), &enter),
            Some(Nav::Activate("a"))
        );
        assert_eq!(navigate(&list, None, &enter), None);
        let held = KeyEvent {
            repeat: true,
            ..press(NamedKey::Space)
        };
        assert_eq!(navigate(&list, Some(&"a"), &held), Some(Nav::Stay));
        let released = KeyEvent {
            released: true,
            ..enter.clone()
        };
        assert_eq!(navigate(&list, Some(&"a"), &released), None);
        assert_eq!(
            navigate(&list, None, &press(NamedKey::Escape)),
            Some(Nav::Leave)
        );
        assert_eq!(navigate(&list, Some(&"a"), &press(NamedKey::Tab)), None);
    }
}
