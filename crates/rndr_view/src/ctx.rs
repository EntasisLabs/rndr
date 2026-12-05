//! Borrowed world, diagnostics, and stable [`rndr_ui::UiId`]s for one projection.

use std::collections::HashMap;

use rndr_core::{Entity, World};
use rndr_ui::controls::HostIntent;
use rndr_ui::UiId;

use crate::error::Diagnostic;
use crate::node::ViewNode;

/// Root and the slot children are parented under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Projected {
    /// Widget root.
    pub root: Entity,
    /// Where child elements are mounted. Equal to `root` when the element has no slot.
    pub content: Entity,
}

/// Context passed to every adapter call.
pub struct ProjectCtx<'a> {
    /// World the widget is mounted in.
    pub world: &'a mut World,
    /// Warnings from this call. Fatal problems are returned as [`crate::ViewError`].
    pub diagnostics: &'a mut Vec<Diagnostic>,
    ids: &'a mut HashMap<String, u64>,
    next_id: &'a mut u64,
    /// Intent placed on a `Button` mounted during this call.
    pub button_intent: HostIntent,
}

impl<'a> ProjectCtx<'a> {
    /// Build a context. `ids` and `next_id` keep [`UiId`]s stable across updates.
    pub fn new(
        world: &'a mut World,
        diagnostics: &'a mut Vec<Diagnostic>,
        ids: &'a mut HashMap<String, u64>,
        next_id: &'a mut u64,
        button_intent: HostIntent,
    ) -> Self {
        Self {
            world,
            diagnostics,
            ids,
            next_id,
            button_intent,
        }
    }

    /// Parent-scoped id for `key`. The same key returns the same id.
    pub fn ui_id(&mut self, key: &str) -> UiId {
        let id = *self.ids.entry(key.to_string()).or_insert_with(|| {
            let id = *self.next_id;
            *self.next_id = id.saturating_add(1);
            id
        });
        UiId(id)
    }
}

/// Project function stored on an adapter.
pub type ProjectFn =
    fn(&mut ProjectCtx<'_>, Entity, &dyn ViewNode) -> Result<Projected, crate::error::ViewError>;

/// In-place update for the same key and the same element kind.
pub type UpdateFn =
    fn(&mut ProjectCtx<'_>, Entity, &dyn ViewNode) -> Result<(), crate::error::ViewError>;

/// Cleanup before the host despawns `entity`.
pub type EvictFn = fn(&mut ProjectCtx<'_>, Entity);
