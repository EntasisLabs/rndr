//! Accordions over `rndr_ui`'s.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{set_parent, Component, Entity, Parent, World};
use rndr_ui::{Accordion as UiAccordion, AccordionSection as UiSection, UiError, UiId};

use super::{drop_now, Node, Problem, Route, Slot, Tree};
use crate::element::{Accordion, Element, Send};
use crate::tree::{Content, Key, View};

/// The `open` each section was last given, by its id; `None` for a
/// section the view leaves to the user.
#[derive(Clone)]
struct Asked(Vec<(UiId, Option<bool>)>);
impl Component for Asked {}

/// What an accordion's sections send.
#[derive(Clone)]
pub(crate) struct Toggles<A> {
    /// What each section's header sends, by its id.
    pub sends: HashMap<u64, Send<bool, A>>,
    /// Opening one closes the others.
    pub single: bool,
    /// The sections open when it was mounted, by id. In a single
    /// accordion, the ones rndr_ui closes without a word when another opens.
    pub open: Vec<u64>,
}

impl<A> Toggles<A> {
    /// What the user opening or closing `section` sends: in a single
    /// accordion, opening one first closes each other open section that
    /// sends, as rndr_ui did without saying.
    pub fn sent(&self, section: u64, open: bool) -> Vec<A> {
        let mut out = Vec::new();
        if self.single && open {
            for id in self.open.iter().filter(|id| **id != section) {
                out.extend(self.sends.get(id).map(|send| send(false)));
            }
        }
        out.extend(self.sends.get(&section).map(|send| send(open)));
        out
    }
}

/// A section's id in its accordion: its path there, hashed.
fn section_id(at: &str) -> UiId {
    let mut hash = DefaultHasher::new();
    at.hash(&mut hash);
    UiId(hash.finish())
}

/// Where a section's body was mounted last time.
enum Before {
    One(Node),
    Rows(HashMap<Key, Node>),
}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's accordion, with each section's body in its slot. A
    /// section's path names its header, which a press toggles; its
    /// children are under it.
    pub(super) fn accordion(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        accordion: Accordion<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        // Every child is a section: a named one by its name, a row by its
        // slot and key.
        let mut sections = Vec::new();
        let mut seen = HashSet::new();
        for slot in accordion.slots {
            match slot.content {
                Content::One(view) => {
                    let Element::AccordionSection(section) = view.element else {
                        return Err(UiError::InvalidProps);
                    };
                    seen.insert(slot.name.to_string());
                    sections.push((slot.name, None, slot.name.to_string(), section));
                }
                Content::Rows(rows) => {
                    for (key, view) in rows.list {
                        let Element::AccordionSection(section) = view.element else {
                            return Err(UiError::InvalidProps);
                        };
                        let at = format!("{}/{key}", slot.name);
                        if !seen.insert(at.clone()) {
                            // A repeated key would give two sections one header.
                            self.problems.push(Problem {
                                path: join(path, &at),
                                error: UiError::IdentityConflict,
                            });
                            continue;
                        }
                        sections.push((slot.name, Some(key), at, section));
                    }
                }
            }
        }
        let specs: Vec<UiSection> = sections
            .iter()
            .map(|(_, _, at, s)| UiSection::new(section_id(at), s.title.clone()))
            .collect();
        let open: Vec<UiId> = specs
            .iter()
            .zip(&sections)
            .filter(|(_, (_, _, _, s))| s.open == Some(true))
            .map(|(spec, _)| spec.id)
            .collect();
        let handle = UiAccordion::mount(world, parent, id, &specs, &open, accordion.single)?;

        // A new `open` moves its section; the same one leaves it be. A
        // section new to the accordion started as it was asked.
        let before = world
            .get::<Asked>(handle.root)
            .map(|a| a.0.clone())
            .unwrap_or_default();
        let mut asked = Vec::new();
        for (spec, (_, _, _, section)) in specs.iter().zip(&sections) {
            let last = before
                .iter()
                .find(|(id, _)| *id == spec.id)
                .map(|(_, o)| *o);
            if let (Some(last), Some(now)) = (last, section.open) {
                if last != Some(now) {
                    handle.set_open(world, spec.id, now)?;
                }
            }
            asked.push((spec.id, section.open));
        }
        world.insert(handle.root, Asked(asked));

        let mut old: HashMap<&'static str, Before> = HashMap::new();
        for (name, slot) in std::mem::take(slots) {
            let before = match slot {
                Slot::One(node) => Before::One(node),
                Slot::Rows(rows) => Before::Rows(rows.into_iter().collect()),
            };
            old.insert(name, before);
        }
        let mut sends = HashMap::new();
        let base = path.len();
        for (spec, (name, key, at, section)) in specs.iter().zip(sections) {
            let content = handle.content(world, spec.id)?;
            let previous = match key.as_ref() {
                None => match old.remove(name) {
                    Some(Before::One(node)) => Some(node),
                    Some(rows) => {
                        // Rows that became one section go at the end.
                        old.insert(name, rows);
                        None
                    }
                    None => None,
                },
                Some(key) => match old.get_mut(name) {
                    Some(Before::Rows(rows)) => rows.remove(key),
                    _ => None,
                },
            };
            if let Some(node) = &previous {
                // A rebuilt section let go of its body; it goes back in.
                if world.get::<Parent>(node.entity).map(|p| p.entity) != Some(content) {
                    set_parent(world, node.entity, content);
                }
            }
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(&at);
            if let Some(send) = section.on_toggle {
                sends.insert(spec.id.0, send);
            }
            let body = View::new(Element::Column(section.stack));
            if let Some(node) = self.node(world, content, previous, body, path, false) {
                match key {
                    None => slots.push((name, Slot::One(node))),
                    Some(key) => match slots.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, Slot::Rows(rows))) => rows.push((key, node)),
                        _ => slots.push((name, Slot::Rows(vec![(key, node)]))),
                    },
                }
            }
            if let Ok(header) = handle.header(world, spec.id) {
                self.paths.insert(path.clone(), header);
            }
        }
        path.truncate(base);
        // A section that left took its header with it; its body goes now.
        for (_, gone) in old {
            match gone {
                Before::One(node) => drop_now(world, node),
                Before::Rows(rows) => rows.into_values().for_each(|node| drop_now(world, node)),
            }
        }
        if !sends.is_empty() {
            let open = specs
                .iter()
                .filter(|spec| handle.is_open(world, spec.id) == Ok(true))
                .map(|spec| spec.id.0)
                .collect();
            let toggles = Toggles {
                sends,
                single: accordion.single,
                open,
            };
            self.routes.insert(handle.root, Route::Accordion(toggles));
        }
        Ok(handle.root)
    }
}

/// `name` under `path`.
pub(super) fn join(path: &str, name: &str) -> String {
    match path {
        "" => name.to_string(),
        path => format!("{path}/{name}"),
    }
}
