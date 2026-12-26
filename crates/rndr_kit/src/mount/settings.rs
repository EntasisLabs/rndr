//! Settings sections and rows, navigation rows and shortcut recorders over
//! `rndr_ui`'s.

use rndr_core::{
    set_parent, Absolute, Align, Component, ControlDisabled, Entity, Hidden, Icon, IgnorePointer,
    Items, Justify, Label, LabelBox, Layout, Semantics, Size, TextOverflow, World,
};
use rndr_ui::controls::{ButtonProps, HostIntent, NavigationMeta, NavigationRow as UiNavigation};
use rndr_ui::{
    SettingsRow as UiRow, SettingsSection as UiSection, ShortcutRecorder as UiRecorder, Space,
    Token, Typography, UiError, UiId, UiRecipe, UiStyle,
};

use super::{Kind, Route, Slot, Tree};
use crate::element::{Element, NavigationRow, SettingsRow, SettingsSection, ShortcutRecorder};
use crate::tree::View;

/// A navigation row's own trailing parts: its value and chevron, in a row
/// pinned to the trailing edge that lets presses through to the row.
#[derive(Clone, Copy)]
struct Trailing {
    value: Entity,
}
impl Component for Trailing {}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's settings section, with its children in a column in its
    /// body. The column shares the section's path.
    pub(super) fn settings_section(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        section: SettingsSection<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let handle = UiSection::mount(world, parent, id, &section.title, &section.detail)?;
        let body = View::new(Element::Column(section.stack));
        self.body(world, handle.content, slots, body, path);
        Ok(handle.root)
    }

    /// rndr_ui's settings row, with its controls side by side at its
    /// trailing edge. The row of controls shares the row's path.
    pub(super) fn settings_row(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        row: SettingsRow<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let handle = UiRow::mount(world, parent, id, &row.title, &row.detail)?;
        let body = View::new(Element::Row(row.stack));
        self.body(world, handle.content, slots, body, path);
        // The row's title names a switch in it, so the switch's own label
        // would say it twice; the switch keeps it as its accessible name.
        for (_, slot) in slots.iter() {
            let Slot::One(body) = slot else { continue };
            for (_, control) in &body.slots {
                if let Slot::One(node) = control {
                    if node.kind == Kind::Switch {
                        bare_switch(world, node.entity);
                    }
                }
            }
        }
        Ok(handle.root)
    }

    /// Mount `body` in `content`, in place of last sync's.
    fn body(
        &mut self,
        world: &mut World,
        content: Entity,
        slots: &mut Vec<(&'static str, Slot)>,
        body: View<A>,
        path: &mut String,
    ) {
        let previous = match slots.pop() {
            Some((_, Slot::One(node))) => Some(node),
            _ => None,
        };
        if let Some(node) = self.node(world, content, previous, body, path, false) {
            slots.push(("", Slot::One(node)));
        }
    }

    /// rndr_ui's navigation row, with the value and a chevron at its
    /// trailing edge. A press sends `on_press`.
    pub(super) fn navigation_row(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        row: NavigationRow<A>,
    ) -> Result<Entity, UiError> {
        let mut props = ButtonProps::new(row.title.clone(), HostIntent::Command(id.0));
        props.enabled = row.enabled && row.on_press.is_some();
        let root = UiNavigation::mount(world, parent, id, props, NavigationMeta::default())?.root;
        let trailing = match world.get::<Trailing>(root).copied() {
            Some(trailing) => trailing,
            None => trailing(world, root),
        };
        let value = row.value.clone().unwrap_or_default();
        if let Some(label) = world.get_mut::<Label>(trailing.value) {
            if label.text != value {
                label.text = value.clone();
            }
        }
        if value.is_empty() {
            world.insert(trailing.value, Hidden);
        } else {
            world.remove::<Hidden>(trailing.value);
            // Heard with the title, as rndr_ui's own metadata is.
            if let Some(semantics) = world.get_mut::<Semantics>(root) {
                semantics.name = Some(format!("{}, {value}", row.title));
            }
        }
        if let Some(action) = row.on_press.filter(|_| row.enabled) {
            self.routes.insert(root, Route::Press(action));
        }
        Ok(root)
    }

    /// rndr_ui's shortcut recorder, showing `keys`. What it records goes to
    /// `on_change` as text; a clear goes to `on_clear`.
    pub(super) fn shortcut_recorder(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        rec: ShortcutRecorder<A>,
    ) -> Result<Entity, UiError> {
        // One step; keys that are only shown, so Shift+Enter is fine too.
        let value = match rec.keys.as_deref().map(crate::keys::read) {
            None => None,
            Some(Ok(strokes)) if strokes.len() == 1 => Some(strokes[0]),
            Some(_) => return Err(UiError::InvalidProps),
        };
        let root = UiRecorder::mount(world, parent, id, &rec.label, value)?.root;
        let enabled = rec.enabled && (rec.on_change.is_some() || rec.on_clear.is_some());
        if let Some(button) = world.get_mut::<rndr_core::Button>(root) {
            button.enabled = enabled;
        }
        if enabled {
            world.remove::<ControlDisabled>(root);
        } else {
            // Core takes focus from a disabled control, and rndr_ui stops
            // recording once its focus goes.
            world.insert(root, ControlDisabled);
        }
        if enabled {
            let route = Route::Recorder {
                keys: rec.keys,
                change: rec.on_change,
                clear: rec.on_clear,
            };
            self.routes.insert(root, route);
        }
        Ok(root)
    }
}

/// Hide the label of the kit switch in `row` and let the row hug the
/// switch.
fn bare_switch(world: &mut World, row: Entity) {
    let label = rndr_core::children_of(world, row)
        .into_iter()
        .find(|child| world.has::<Label>(*child));
    if let Some(label) = label {
        world.insert(label, Hidden);
    }
    if let Some(layout) = world.get_mut::<Layout>(row) {
        layout.width = Size::Hug;
    }
}

/// Spawn a navigation row's value and chevron in `root`.
fn trailing(world: &mut World, root: Entity) -> Trailing {
    // As far in as rndr_ui sets the title from the leading edge.
    let inset = Space::X8.points();
    let holder = world.spawn((
        Layout {
            width: Size::Hug,
            gap: Space::X4.points(),
            ..Layout::row()
        },
        Absolute {
            top: Some(0.0),    // design-lint: Pinned to the row's edges.
            bottom: Some(0.0), // design-lint: Pinned to the row's edges.
            right: Some(inset),
            left: None,
        },
        Align {
            justify: Justify::End,
            items: Items::Center,
        },
        IgnorePointer,
    ));
    set_parent(world, holder, root);
    let ink = |token: Token| {
        UiRecipe(UiStyle {
            foreground: Some(token.into()),
            typography: Some(Typography::Label),
            ..UiStyle::default()
        })
    };
    let value = world.spawn((
        Layout {
            width: Size::Hug,
            ..Layout::column()
        },
        Label::new("").overflow(TextOverflow::Visible),
        LabelBox::CONTENT,
        ink(Token::Secondary),
        IgnorePointer,
        Hidden,
    ));
    set_parent(world, value, holder);
    let chevron = world.spawn((
        Layout {
            width: Size::Hug,
            ..Layout::column()
        },
        Label::new(Icon::ChevronRight.scalar().to_string()),
        LabelBox::CONTENT,
        ink(Token::Secondary),
        IgnorePointer,
    ));
    set_parent(world, chevron, holder);
    let trailing = Trailing { value };
    world.insert(root, trailing);
    trailing
}
