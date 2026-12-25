//! A combo box over `rndr_ui`'s: a field that filters a list of choices.

use std::rc::Rc;

use rndr_core::{ControlDisabled, Entity, World};
use rndr_ui::collections::ItemId;
use rndr_ui::desktop::{ComboBox as UiCombo, ComboBoxHandle, ComboOption};
use rndr_ui::palette::PaletteProps;
use rndr_ui::{UiError, UiId};

use super::{Route, Tree};
use crate::element::{Combo, Send};

/// The `rndr_ui` combo box a kit `ComboBox` mounted, on its root, for the
/// harness to reach its list.
#[derive(Clone, Copy)]
pub(crate) struct ComboOf(pub ComboBoxHandle);
impl rndr_core::Component for ComboOf {}

/// What a combo box sends. Kept on both its root, which reports picks, and
/// its field, which reports text.
#[derive(Clone)]
pub(crate) struct ComboRoute<A> {
    pub change: Option<Send<usize, Option<A>>>,
    pub text: Option<Send<String, A>>,
    pub submit: Option<Send<String, A>>,
    pub labels: Rc<[String]>,
}

impl<A> ComboRoute<A> {
    /// What picking the option at `index` sends: its value, or for a box
    /// that only takes text, its label as text.
    pub fn pick(&self, index: usize) -> Option<A> {
        match (&self.change, &self.text) {
            (Some(send), _) => send(index),
            (None, Some(send)) => Some(send(self.labels.get(index)?.clone())),
            (None, None) => None,
        }
    }
}

impl<A: Clone + 'static> Tree<A> {
    pub(super) fn combo_box(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        combo: Combo<A>,
    ) -> Result<Entity, UiError> {
        if combo.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let live = combo.live();
        let mut props = PaletteProps::new(combo.label);
        // rndr_ui's "Type to filter" when the view gives none.
        if !combo.placeholder.trim().is_empty() {
            props.placeholder = combo.placeholder;
        }
        props.width = combo.width;
        // Up to seven rows at once; the rest scroll.
        props.list_height = props.row_height * combo.labels.len().clamp(1, 7) as f32;
        let options: Vec<ComboOption> = (0..)
            .zip(&combo.labels)
            .map(|(index, label)| ComboOption::new(index, label))
            .collect();
        let handle = UiCombo::mount(world, parent, id, props, &options)?;
        world.insert(handle.root, ComboOf(handle));
        // The field's own description is rndr_ui's, so the note goes there.
        handle.set_description(world, &combo.note.said())?;
        self.targets.insert(handle.root, handle.field);
        if live {
            world.remove::<ControlDisabled>(handle.root);
        } else {
            world.insert(handle.root, ControlDisabled);
            handle.close(world);
        }
        // The app's choice, unless the box only takes text: then a pick is
        // text, and the field keeps it.
        let picks = combo.on_change.is_some() || combo.on_text.is_none();
        let want = combo.selected.map(|index| ItemId(index as u64));
        let had = handle.selected(world);
        if picks && had != want {
            let draft = handle.text(world).unwrap_or_default();
            let shown = had.and_then(|id| combo.labels.get(id.0 as usize));
            handle.set_selected(world, want)?;
            // Clearing the choice keeps what the user has typed since.
            if want.is_none() && !draft.is_empty() && shown != Some(&draft) {
                rndr_core::replace_field_text(world, handle.field, &draft);
            }
        }
        // In a form, Enter sends the form's submit unless the box has its own.
        let submit = match (combo.on_submit, &mut self.form) {
            (Some(own), _) => Some(own),
            (None, Some(form)) => {
                form.triggers.push(handle.field);
                let action = form.submit.clone();
                Some(Rc::new(move |_: String| action.clone()) as Send<String, A>)
            }
            (None, None) => None,
        };
        if combo.enabled {
            let route = ComboRoute {
                change: combo.on_change,
                text: combo.on_text,
                submit,
                labels: combo.labels.into(),
            };
            self.routes
                .insert(handle.field, Route::Combo(route.clone()));
            self.routes.insert(handle.root, Route::Combo(route));
        }
        Ok(handle.root)
    }
}
