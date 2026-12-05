//! Catalog events decoded from typed rndr events.
//!
//! A host drains the world, matches each hit to a mounted entity, and turns
//! the catalog event plus payload into an action invocation. Controlled
//! widgets keep the host's value: a `change` event asks for a new value and
//! does not write the widget's model by itself. The next projection passes
//! the accepted value back in.

use rndr_core::{events, ActionIntent, Entity, World};
use rndr_ui::inputs::{SliderChange, SliderHandle};
use rndr_ui::selection::{SelectionChange, SelectionValue};
use rndr_ui::SwitchChanged;

/// A payload field whose type matches the catalog (`String`, `Int`, `Float`, `Bool`).
#[derive(Debug, Clone, PartialEq)]
pub enum PayloadValue {
    /// `String`.
    String(String),
    /// `Int`.
    Int(i64),
    /// `Float`.
    Float(f64),
    /// `Bool`.
    Bool(bool),
}

/// One named payload field.
#[derive(Debug, Clone, PartialEq)]
pub struct PayloadField {
    /// Catalog parameter name.
    pub name: &'static str,
    /// Value supplied by the widget event.
    pub value: PayloadValue,
}

/// A catalog event produced from one rndr event.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutedEvent {
    /// rndr event type name (`SwitchChanged`, `ActionIntent`, …).
    pub source: &'static str,
    /// Catalog event name (`change`, `click`, …).
    pub event: &'static str,
    /// Widget root the host mounted.
    pub entity: Entity,
    /// Payload fields in catalog order.
    pub payload: Vec<PayloadField>,
}

/// One rndr event type mapped onto a catalog event.
#[derive(Clone, Copy)]
pub struct EventRoute {
    /// rndr event type name.
    pub source: &'static str,
    /// Catalog event name.
    pub event: &'static str,
    /// Read the current frame's events. Does not consume action intents.
    pub drain: fn(&World) -> Vec<RoutedEvent>,
}

impl std::fmt::Debug for EventRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventRoute")
            .field("source", &self.source)
            .field("event", &self.event)
            .finish()
    }
}

pub(crate) fn drain_switch(world: &World) -> Vec<RoutedEvent> {
    events::<SwitchChanged>(world)
        .iter()
        .map(|event| RoutedEvent {
            source: "SwitchChanged",
            event: "change",
            entity: event.entity,
            payload: vec![PayloadField {
                name: "value",
                value: PayloadValue::Bool(event.checked),
            }],
        })
        .collect()
}

pub(crate) fn drain_checkbox(world: &World) -> Vec<RoutedEvent> {
    events::<SelectionChange>(world)
        .iter()
        .filter_map(|event| {
            let SelectionValue::Checked(checked) = event.value else {
                return None;
            };
            Some(RoutedEvent {
                source: "SelectionChange",
                event: "change",
                entity: event.control,
                payload: vec![PayloadField {
                    name: "value",
                    value: PayloadValue::Bool(checked),
                }],
            })
        })
        .collect()
}

pub(crate) fn drain_slider(world: &World) -> Vec<RoutedEvent> {
    events::<SliderChange>(world)
        .iter()
        .map(|event| RoutedEvent {
            source: "SliderChange",
            event: "change",
            entity: event.control,
            payload: vec![PayloadField {
                name: "value",
                value: PayloadValue::Float(event.value),
            }],
        })
        .collect()
}

pub(crate) fn drain_button(world: &World) -> Vec<RoutedEvent> {
    world
        .resource::<rndr_core::ActionIntents>()
        .map(|queue| queue.pending().iter().map(route_action_intent).collect())
        .unwrap_or_default()
}

/// Map a drained [`ActionIntent`] to a `Button` `click` with an empty payload.
///
/// The host tells buttons apart by [`RoutedEvent::entity`]. The command token
/// inside the intent stays the host's, set through
/// [`crate::ViewBindings::set_command`].
pub fn route_action_intent(intent: &ActionIntent) -> RoutedEvent {
    RoutedEvent {
        source: "ActionIntent",
        event: "click",
        entity: intent.entity,
        payload: Vec::new(),
    }
}

/// Read a slider's published value. `None` when `entity` is not a slider.
pub fn slider_value(world: &World, entity: Entity) -> Option<f64> {
    SliderHandle { root: entity }.value(world)
}
