//! The command palette, and the commands it lists.

use std::collections::HashMap;

use rndr_core::{platform_of, Entity, Platform, World};
use rndr_ui::palette::{
    CommandPalette, PaletteCommand, PaletteHandle, PalettePlacement, PaletteProps,
};
use rndr_ui::{UiError, UiId};

use super::{item_id, join, point, Route, Tree};
use crate::element::{Element, Palette};
use crate::tree::{Content, Slot, View};

/// A section row's bit, which a command's id leaves clear.
const SECTION_BIT: u64 = 1 << 63;

/// One command a palette lists: a menu item, wherever it is.
pub(crate) struct Command<A> {
    pub id: u64,
    pub title: String,
    pub group: Option<String>,
    pub shortcut: String,
    pub action: Option<A>,
    /// Its keys and its path, for a palette's own items.
    pub keys: Option<(String, String)>,
}

/// The palette this sync mounted, finished once the whole view is in.
pub(super) struct Pending<A> {
    path: String,
    point: Entity,
    handle: PaletteHandle,
    menus: bool,
    commands: Vec<Command<A>>,
}

/// The palette's popup, which lives outside the view's tree.
#[derive(Clone, Copy)]
pub(crate) struct PaletteOf(pub PaletteHandle);
impl rndr_core::Component for PaletteOf {}

/// Where focus was when a palette opened, so it goes back there.
#[derive(Clone, Copy)]
pub(crate) struct FocusBefore(pub Option<Entity>);
impl rndr_core::Component for FocusBefore {}

impl<A: Clone + 'static> Tree<A> {
    /// A closed palette at `path`. Its commands are set once the view is
    /// mounted, so the menu bar's are among them wherever the bar is.
    pub(super) fn palette(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        palette: Palette<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if self.row || self.palette.is_some() {
            // One palette a window, and not one for each row of a list.
            return Err(UiError::IdentityConflict);
        }
        let platform = platform_of(world);
        let mut commands = Vec::new();
        collect(&palette.slots, path, None, true, platform, &mut commands)?;
        let point = old.unwrap_or_else(|| point(world, parent));
        // Core closes a popup whose anchor is clipped away; this one has a
        // point of room, which nothing paints.
        if let Some(layout) = world.get_mut::<rndr_core::Layout>(point) {
            layout.width = rndr_core::Size::Px(1.0);
            layout.height = rndr_core::Size::Px(1.0);
        }
        let mut props = PaletteProps::new("Commands");
        props.placeholder = palette.placeholder;
        props.placement = PalettePlacement::Centered;
        let handle = CommandPalette::mount(world, point, id, props)?;
        world.insert(point, PaletteOf(handle));
        self.want_keys(path, &palette.keys, point, None);
        // Typing into the palette is typing into its field.
        self.targets.insert(point, handle.field);
        self.palette = Some(Pending {
            path: path.to_string(),
            point,
            handle,
            menus: palette.menus,
            commands,
        });
        Ok(point)
    }

    /// Give the palette this sync mounted its commands: the menu bar's
    /// first, then its own.
    pub(super) fn finish_palette(&mut self, world: &mut World) {
        let bar = std::mem::take(&mut self.bar_commands);
        let Some(pending) = self.palette.take() else {
            return;
        };
        let mut commands = if pending.menus { bar } else { Vec::new() };
        commands.extend(pending.commands);
        let mut picks = HashMap::new();
        let mut shown = Vec::with_capacity(commands.len());
        for command in commands {
            let mut row = PaletteCommand::new(command.id, command.title);
            row.group = command.group;
            row.shortcut = command.shortcut;
            row.enabled = command.action.is_some();
            shown.push(row);
            if let Some((at, keys)) = command.keys.filter(|_| command.action.is_some()) {
                self.want_keys(&at, &keys, pending.point, Some(command.id));
            }
            if let Some(action) = command.action {
                picks.insert(command.id, action);
            }
        }
        if pending.handle.set_commands(world, &shown).is_err() {
            // Two items with one id: the same path twice cannot happen, so
            // only a hash collision gets here.
            self.problems.push(super::Problem {
                path: pending.path,
                error: UiError::IdentityConflict,
            });
            return;
        }
        let route = Route::Palette {
            handle: pending.handle,
            picks,
        };
        self.routes.insert(pending.point, route);
    }
}

/// Show `handle` and remember where focus was, to give it back.
pub(crate) fn open(world: &mut World, handle: PaletteHandle) -> bool {
    if handle.is_open(world) {
        return true;
    }
    let before = world.resource::<rndr_core::Focus>().and_then(|f| f.entity);
    let _ = handle.set_query(world, "");
    if !handle.open(world) {
        return false;
    }
    world.insert(handle.root, FocusBefore(before));
    true
}

/// Close `handle`, when it is open, and give focus back where it was.
pub(crate) fn close(world: &mut World, handle: PaletteHandle) {
    if handle.is_open(world) {
        handle.close(world);
    }
    give_back(world, handle.root);
}

/// After the palette `root` closed, focus what had it before it opened.
pub(crate) fn give_back(world: &mut World, root: Entity) {
    let before = world.get::<FocusBefore>(root).and_then(|b| b.0);
    world.remove::<FocusBefore>(root);
    match before.filter(|e| world.is_alive(*e)) {
        Some(entity) => {
            let _ = rndr_core::request_focus(world, entity);
        }
        None => {
            let _ = rndr_core::release_focus(world);
        }
    }
}

/// The commands in a menu's or palette's `slots`, which are at `path`.
/// `group` is what their row says they are under; `enabled` is false in a
/// disabled menu.
pub(crate) fn collect<A: Clone>(
    slots: &[Slot<A>],
    path: &str,
    group: Option<&str>,
    enabled: bool,
    platform: Platform,
    out: &mut Vec<Command<A>>,
) -> Result<(), UiError> {
    let mut heading: Option<String> = None;
    for slot in slots {
        let at = join(path, slot.name);
        let mut one = |view: &View<A>, at: &str| -> Result<(), UiError> {
            if let Element::Text(text) = &view.element {
                heading = Some(text.content.clone());
                return Ok(());
            }
            let under = heading.as_deref().map(|h| match group {
                Some(g) => format!("{g} › {h}"),
                None => h.to_string(),
            });
            let group = under.as_deref().or(group);
            command(view, at, group, enabled, platform, out)
        };
        match &slot.content {
            Content::One(view) => one(view, &at)?,
            Content::Rows(rows) => {
                for (key, view) in &rows.list {
                    one(view, &join(&at, &key.to_string()))?;
                }
            }
        }
    }
    Ok(())
}

fn command<A: Clone>(
    view: &View<A>,
    at: &str,
    group: Option<&str>,
    enabled: bool,
    platform: Platform,
    out: &mut Vec<Command<A>>,
) -> Result<(), UiError> {
    match &view.element {
        Element::MenuItem(item) => {
            if item.label.trim().is_empty() {
                return Err(UiError::InvalidProps);
            }
            let shortcut = match (&item.shortcut, &item.keys) {
                (Some(text), _) => text.clone(),
                (None, Some(keys)) => crate::keys::parse(keys)
                    .map(|strokes| crate::keys::shown(&strokes, platform))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            out.push(Command {
                id: item_id(at) & !SECTION_BIT,
                title: item.label.clone(),
                group: group.map(str::to_string),
                shortcut,
                action: item.on_pick.clone().filter(|_| item.enabled && enabled),
                keys: item.keys.clone().map(|k| (at.to_string(), k)),
            });
        }
        Element::Divider => {}
        Element::Menu(menu) => {
            if menu.label.trim().is_empty() {
                return Err(UiError::InvalidProps);
            }
            let inner = match group {
                Some(g) => format!("{g} › {}", menu.label),
                None => menu.label.clone(),
            };
            collect(
                &menu.slots,
                at,
                Some(&inner),
                enabled && menu.enabled,
                platform,
                out,
            )?;
        }
        _ => return Err(UiError::InvalidProps),
    }
    Ok(())
}
