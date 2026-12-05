//! Registered adapters and the catalog they share.

use std::sync::OnceLock;

use rndr_core::World;

use crate::catalog::ElementCatalog;
use crate::ctx::{EvictFn, ProjectFn, UpdateFn};
use crate::elements::BEHAVIORS;
use crate::events::{EventRoute, RoutedEvent};

/// One element: its catalog record and the functions that mount it.
pub struct ElementAdapter {
    /// Name, role, props, events, and child policy from the catalog document.
    pub catalog: crate::catalog::CatalogElement,
    /// Create the widget under `parent`.
    pub project: ProjectFn,
    /// Update the widget at `entity` in place. The key and kind are unchanged.
    pub update: UpdateFn,
    /// rndr event type to catalog event plus payload.
    pub events: Vec<EventRoute>,
    /// Release side state before the entity is despawned.
    pub on_evict: EvictFn,
}

/// Every v0 adapter, in catalog order.
pub struct AdapterSet {
    catalog: ElementCatalog,
    adapters: Vec<ElementAdapter>,
}

impl AdapterSet {
    /// Catalog document covering every adapter in this set.
    pub fn catalog(&self) -> &ElementCatalog {
        &self.catalog
    }

    /// Adapter for element `name`.
    pub fn get(&self, name: &str) -> Option<&ElementAdapter> {
        self.adapters
            .iter()
            .find(|adapter| adapter.catalog.name == name)
    }

    /// Adapters in catalog order.
    pub fn iter(&self) -> impl Iterator<Item = &ElementAdapter> {
        self.adapters.iter()
    }

    /// Drain every route. Action intents stay in the queue; call
    /// [`crate::route_action_intent`] after [`rndr_core::take_action_intents`].
    pub fn drain_events(&self, world: &World) -> Vec<RoutedEvent> {
        let mut events = Vec::new();
        for adapter in &self.adapters {
            for route in &adapter.events {
                events.extend((route.drain)(world));
            }
        }
        events
    }
}

/// The v0 adapter bundle and its merged catalog.
pub fn adapters() -> &'static AdapterSet {
    static SET: OnceLock<AdapterSet> = OnceLock::new();
    SET.get_or_init(|| {
        let catalog = ElementCatalog::parse(crate::catalog_json())
            .expect("rndr_view v0 catalog document is valid");
        if catalog.elements().len() != BEHAVIORS.len() {
            panic!(
                "catalog has {} elements and the adapter table has {}",
                catalog.elements().len(),
                BEHAVIORS.len()
            );
        }
        let mut adapters = Vec::with_capacity(catalog.elements().len());
        for (element, behavior) in catalog.elements().iter().zip(BEHAVIORS.iter()) {
            if element.name != behavior.name {
                panic!(
                    "catalog element '{}' does not match adapter '{}'",
                    element.name, behavior.name
                );
            }
            adapters.push(ElementAdapter {
                catalog: element.clone(),
                project: behavior.project,
                update: behavior.update,
                events: behavior.events.to_vec(),
                on_evict: behavior.on_evict,
            });
        }
        AdapterSet { catalog, adapters }
    })
}

/// Reject a catalog event that has no route.
#[cfg(test)]
fn adapter_agreement() -> Result<(), crate::error::ViewError> {
    let set = adapters();
    for adapter in set.iter() {
        let names: Vec<_> = adapter.events.iter().map(|route| route.event).collect();
        for event in &adapter.catalog.events {
            if !names.contains(&event.name.as_str()) {
                return Err(crate::error::ViewError::plain(
                    &adapter.catalog.name,
                    "",
                    format!("catalog event '{}' has no route", event.name),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_event_has_a_route() {
        adapter_agreement().unwrap();
        let set = adapters();
        assert_eq!(set.catalog().name(), crate::CATALOG_NAME);
        assert!(set.get("Switch").unwrap().catalog.interactive());
        assert!(set.get("Text").unwrap().events.is_empty());
        assert_eq!(set.get("Button").unwrap().events[0].event, "click");
    }
}
