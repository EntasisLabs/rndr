//! Badges, shortcut chips and hover cards over `rndr_ui`'s.

use std::collections::HashMap;

use rndr_core::{set_parent, Entity, Focusable, Layout, Semantics, Size, World};
use rndr_ui::{Badge as UiBadge, HoverCard as UiCard, Keybind as UiKeybind, UiError, UiId};

use super::{retire_slot, Slot, Tree};
use crate::element::{Badge, HoverCard, Keybind};
use crate::tree::{Content, View};

/// A hover card's floating card, and what it opens over, on its wrapper.
#[derive(Clone, Copy)]
struct CardOf {
    card: UiCard,
    anchor: Entity,
}
impl rndr_core::Component for CardOf {}

/// Whether `entity` takes keyboard focus of its own.
fn takes_focus(world: &World, entity: Entity) -> bool {
    world.has::<Focusable>(entity)
        || world.has::<rndr_core::Button>(entity)
        || world.has::<rndr_core::TextField>(entity)
        || world.has::<rndr_core::List>(entity)
}

/// Take the card off `wrapper`, as its node leaves.
pub(super) fn drop_card(world: &mut World, wrapper: Entity) {
    if let Some(CardOf { card, .. }) = world.get::<CardOf>(wrapper).copied() {
        world.remove::<CardOf>(wrapper);
        let _ = card.destroy(world);
    }
}

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn badge(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        badge: Badge,
    ) -> Result<Entity, UiError> {
        Ok(UiBadge::mount(world, parent, id, &badge.text, badge.tone)?.root)
    }

    /// Chips for the keys, as menus show them on this platform.
    pub(super) fn keybind(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        keys: Keybind,
    ) -> Result<Entity, UiError> {
        let strokes = crate::keys::read(&keys.keys).map_err(|_| UiError::InvalidProps)?;
        let chips = crate::keys::chips(&strokes, rndr_core::platform_of(world));
        let chips: Vec<&str> = chips.iter().map(String::as_str).collect();
        Ok(UiKeybind::mount(world, parent, id, &chips)?.root)
    }

    /// The target in a wrapper that hugs it, and the card's content in
    /// `rndr_ui`'s floating card. The node's path names what the card opens
    /// over: the target when it takes focus, or else the wrapper, made
    /// focusable so the keyboard reaches the card.
    pub(super) fn hover_card(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        slots: &mut Vec<(&'static str, Slot)>,
        card: HoverCard<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let parts: Vec<(&'static str, View<A>)> = card
            .slots
            .into_iter()
            .filter_map(|slot| match slot.content {
                Content::One(view) => Some((slot.name, *view)),
                Content::Rows(_) => None,
            })
            .collect();
        let width_ok = card.width.is_finite() && card.width > 0.0;
        if parts.len() != 2 || card.label.trim().is_empty() || !width_ok {
            return Err(UiError::InvalidProps);
        }
        let wrapper = match old {
            Some(wrapper) => wrapper,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let wrapper = world.spawn((Layout::column(),));
                set_parent(world, wrapper, parent);
                wrapper
            }
        };
        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let mut previous = |world: &mut World, name: &str| match old.remove(name) {
            Some(Slot::One(node)) => Some(node),
            Some(rows) => {
                retire_slot(world, rows);
                None
            }
            None => None,
        };
        let base = path.len();
        let at = |path: &mut String, name: &str| {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(name);
        };
        let mut parts = parts.into_iter();
        let (target_name, target_view) = parts.next().unwrap();
        let (card_name, card_view) = parts.next().unwrap();

        at(path, target_name);
        let before = previous(world, target_name);
        let target = self.node(world, wrapper, before, target_view, path, false);
        let focus = target
            .as_ref()
            .and_then(|_| self.paths.get(path.as_str()).copied())
            .filter(|e| takes_focus(world, *e));
        if let Some(node) = target {
            // The wrapper takes the room its target asks for.
            let asks = world.get::<Layout>(node.entity).copied();
            if let (Some(asks), Some(layout)) = (asks, world.get_mut::<Layout>(wrapper)) {
                layout.width = if asks.width == Size::Fill {
                    Size::Fill
                } else {
                    Size::Hug
                };
                layout.height = if asks.height == Size::Fill {
                    Size::Fill
                } else {
                    Size::Hug
                };
            }
            slots.push((target_name, Slot::One(node)));
        }
        let anchor = match focus {
            Some(entity) => {
                world.remove::<Focusable>(wrapper);
                entity
            }
            None => {
                world.insert(wrapper, Focusable);
                wrapper
            }
        };

        // A card opens over one anchor; a new anchor needs a new card, and
        // its content goes with the old one.
        let kept = world
            .get::<CardOf>(wrapper)
            .copied()
            .filter(|c| c.anchor == anchor && world.is_alive(c.card.root));
        let mut before = previous(world, card_name);
        let floating = match kept {
            Some(kept) => {
                if let Some(semantics) = world.get_mut::<Semantics>(kept.card.root) {
                    semantics.name = Some(card.label.clone());
                }
                kept.card
            }
            None => {
                drop_card(world, wrapper);
                before = None;
                let made = UiCard::new(world, anchor, &card.label)?;
                world.insert(wrapper, CardOf { card: made, anchor });
                made
            }
        };
        if let Some(layout) = world.get_mut::<Layout>(floating.root) {
            layout.width = Size::Px(card.width);
        }
        at(path, card_name);
        if let Some(node) = self.node(world, floating.root, before, card_view, path, false) {
            slots.push((card_name, Slot::One(node)));
        }
        path.truncate(base);
        for (_, gone) in old {
            retire_slot(world, gone);
        }
        self.targets.insert(wrapper, anchor);
        Ok(wrapper)
    }
}
