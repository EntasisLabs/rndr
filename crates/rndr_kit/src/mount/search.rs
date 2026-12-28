//! Search fields, find bars and multiple choices over `rndr_ui`'s.

use std::collections::HashMap;
use std::rc::Rc;

use rndr_core::{
    send, set_parent, Align, ControlDisabled, Entity, Event, FieldTransaction, FieldTransactions,
    Icon, Items, Label, Layout, Size, World,
};
use rndr_ui::controls::{ButtonProps, ButtonVariant, HostIntent, IconButton};
use rndr_ui::desktop::{SearchField as UiSearch, SearchHandle};
use rndr_ui::selection::{MultiSelect as UiMulti, OptionId, SelectOption, SelectionProps};
use rndr_ui::{Space, Typography, UiError, UiId};

use super::accordion::join;
use super::{Route, Tree};
use crate::element::{FindBar, Multi, SearchField, Send};
use crate::tree::Key;

/// What a find bar's field sends: its query, Enter and Escape.
#[derive(Clone)]
pub(crate) struct FindRoute<A> {
    pub change: Option<Send<String, A>>,
    pub next: Option<A>,
    pub close: Option<A>,
}

/// Escape in a find bar's field, which asks to close the bar.
#[derive(Clone, Copy)]
pub(crate) struct FindCancel {
    pub field: Entity,
}
impl Event for FindCancel {}

/// The search field inside a find bar, on its field.
#[derive(Clone, Copy)]
struct FindField(SearchHandle);
impl rndr_core::Component for FindField {}

/// A find bar's parts that the kit made itself, on its root.
#[derive(Clone, Copy)]
struct FindParts {
    status: Entity,
}
impl rndr_core::Component for FindParts {}

/// The id each option of a multiple choice was given, by key, on its root:
/// `rndr_ui` tells options apart by id, so an option keeps its id while
/// the options around it change.
#[derive(Clone, Default)]
pub(crate) struct MultiIds {
    ids: HashMap<KeyId, u64>,
    next: u64,
}
impl rndr_core::Component for MultiIds {}
impl MultiIds {
    /// The id of the option keyed `key`, given a new one if it has none.
    fn of(&mut self, key: &Key) -> u64 {
        let key = KeyId::of(key);
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        let id = self.next;
        self.next += 1;
        self.ids.insert(key, id);
        id
    }
    /// The id of the option keyed `key`, if it has one.
    pub fn get(&self, key: &Key) -> Option<OptionId> {
        self.ids.get(&KeyId::of(key)).copied().map(OptionId)
    }
}

/// A [`Key`] that can be kept in the world, which holds no `Rc`.
#[derive(Clone, PartialEq, Eq, Hash)]
enum KeyId {
    Int(i128),
    Text(String),
}
impl KeyId {
    fn of(key: &Key) -> Self {
        match key {
            Key::Int(n) => Self::Int(*n),
            Key::Text(text) => Self::Text(text.to_string()),
        }
    }
}

/// What a multiple choice sends, and the key of each option by its id.
#[derive(Clone)]
pub(crate) struct MultiRoute<A> {
    pub send: Send<Vec<Key>, Option<A>>,
    pub keys: Rc<HashMap<u64, Key>>,
}
impl<A> MultiRoute<A> {
    /// What asking for the options `ids` sends.
    pub fn change(&self, ids: &[OptionId]) -> Option<A> {
        let set = ids.iter().filter_map(|id| self.keys.get(&id.0).cloned());
        (self.send)(set.collect())
    }
}

/// A find bar's field keeps rndr_ui's clear button in step, as rndr_ui's
/// own hook does, and asks to close on Escape.
fn find_transaction(world: &mut World, field: Entity, signal: FieldTransaction) {
    let Some(FindField(handle)) = world.get::<FindField>(field).copied() else {
        return;
    };
    match signal {
        FieldTransaction::Changed(text) => {
            // Already the field's text: only the clear button is updated.
            let _ = handle.set_query(world, &text);
        }
        FieldTransaction::Cancel => send(world, FindCancel { field }),
        _ => {}
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's search field. Its path names the field; `clear` under it
    /// names the clear button.
    pub(super) fn search_field(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        field: SearchField<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let handle = UiSearch::mount(world, parent, id, &field.label, &field.placeholder)?;
        if let Some(value) = &field.value {
            handle.set_query(world, value)?;
        }
        if field.enabled {
            world.remove::<ControlDisabled>(handle.root);
            // In a form, Enter sends the form's submit unless it has its own.
            let submit = match (field.on_submit, &mut self.form) {
                (Some(own), _) => Some(own),
                (None, Some(form)) => {
                    form.triggers.push(handle.field);
                    let action = form.submit.clone();
                    Some(Rc::new(move |_: String| action.clone()) as Send<String, A>)
                }
                (None, None) => None,
            };
            if field.on_change.is_some() || submit.is_some() {
                let route = Route::Field {
                    change: field.on_change,
                    submit,
                };
                self.routes.insert(handle.field, route);
            }
        } else {
            world.insert(handle.root, ControlDisabled);
        }
        self.targets.insert(handle.root, handle.field);
        self.paths.insert(join(path, "clear"), handle.clear);
        Ok(handle.root)
    }

    /// A row of rndr_ui's search field, the match status and icon buttons.
    /// Its path names the field; `clear`, `previous`, `next` and `close`
    /// under it name the buttons.
    pub(super) fn find_bar(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        bar: FindBar<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if bar.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let status = bar.status();
        let found = bar.matches > 0;
        let (root, parts) = match old.and_then(|e| Some((e, *world.get::<FindParts>(e)?))) {
            Some(mounted) => mounted,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let root = world.spawn((
                    Layout {
                        width: Size::Fill,
                        gap: Space::X4.points(),
                        ..Layout::row()
                    },
                    Align {
                        items: Items::Center,
                        ..Default::default()
                    },
                ));
                set_parent(world, root, parent);
                // The field first, so the status follows it.
                UiSearch::mount(world, root, UiId(1), &bar.label, "")?;
                let status = rndr_ui::text(world, root, "", Typography::Secondary)?;
                let parts = FindParts { status };
                world.insert(root, parts);
                (root, parts)
            }
        };
        let placeholder = match bar.placeholder.trim() {
            "" => "Find",
            _ => &bar.placeholder,
        };
        let search = UiSearch::mount(world, root, UiId(1), &bar.label, placeholder)?;
        if let Some(query) = &bar.query {
            search.set_query(world, query)?;
        }
        world.insert(search.field, FindField(search));
        world.insert(search.field, FieldTransactions(find_transaction));
        if let Some(label) = world.get_mut::<Label>(parts.status) {
            if label.text != status {
                label.text = status;
            }
        }
        super::hug(world, parts.status);
        let buttons = [
            (
                2,
                Icon::ChevronUp,
                "Previous match",
                "previous",
                bar.on_previous.clone().filter(|_| found),
            ),
            (
                3,
                Icon::ChevronDown,
                "Next match",
                "next",
                bar.on_next.clone().filter(|_| found),
            ),
            (4, Icon::X, "Close", "close", bar.on_close.clone()),
        ];
        for (n, icon, name, at, action) in buttons {
            let mut props = ButtonProps::new("", HostIntent::Command(n));
            props.variant = ButtonVariant::Quiet;
            props.enabled = action.is_some();
            let button = IconButton::icon(world, root, UiId(n), icon, name, props)?.root;
            super::hug(world, button);
            if let Some(action) = action {
                self.routes.insert(button, Route::Press(action));
            }
            self.paths.insert(join(path, at), button);
        }
        let route = FindRoute {
            change: bar.on_change,
            next: bar.on_next.filter(|_| found),
            close: bar.on_close,
        };
        self.routes.insert(search.field, Route::Find(route));
        self.paths.insert(join(path, "clear"), search.clear);
        self.targets.insert(root, search.field);
        Ok(root)
    }

    /// rndr_ui's multiple choice, its options given ids by key.
    pub(super) fn multi_select(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        multi: Multi<A>,
    ) -> Result<Entity, UiError> {
        let live = multi.live();
        let mut ids = old
            .and_then(|e| world.get::<MultiIds>(e).cloned())
            .unwrap_or_default();
        let mut props = SelectionProps::new(multi.label);
        props.enabled = live;
        props.description = multi.note.said();
        let mut options = Vec::with_capacity(multi.keys.len());
        let mut selected = Vec::new();
        let mut keys = HashMap::new();
        for ((key, label), on) in multi.keys.iter().zip(multi.labels).zip(&multi.selected) {
            let id = ids.of(key);
            options.push(SelectOption::new(id, label));
            if *on {
                selected.push(OptionId(id));
            }
            keys.insert(id, key.clone());
        }
        // Options that left are forgotten; one that comes back is new.
        ids.ids.retain(|_, id| keys.contains_key(id));
        let root = UiMulti::mount(world, parent, id, props, &options, &selected)?.root;
        // Full width down a column, like a select; its own width along a row.
        if super::in_row(world, parent)? {
            super::hug(world, root);
        }
        world.insert(root, ids);
        if let Some(send) = multi.on_change.filter(|_| live) {
            let route = MultiRoute {
                send,
                keys: Rc::new(keys),
            };
            self.routes.insert(root, Route::Multi(route));
        }
        Ok(root)
    }
}
