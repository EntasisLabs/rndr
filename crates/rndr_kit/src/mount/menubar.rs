//! The app's menu bar: native where the platform has one, drawn where not.

use std::collections::HashMap;
use std::rc::Rc;

use rndr_core::tray::{Item, Menu as CoreMenu};
use rndr_core::{app_menu, app_menu_support, platform_of, set_app_menu};
use rndr_core::{Entity, Items, Justify, Platform, Size, TrayItemId, World};
use rndr_ui::UiError;

use super::palette::{collect, Command};
use super::{item_id, join, point, Kind, Route, Slot, Tree};
use crate::element::{Element, MenuBar, Stack};
use crate::style::Style;
use crate::tree::{Content, View};

/// A native bar's item: its id there, and whether picking it sends anything.
#[derive(Clone, Copy)]
pub(crate) struct AppItem {
    pub id: TrayItemId,
    pub pickable: bool,
}

/// What building a native bar collects on the way.
struct Build<A> {
    platform: Platform,
    /// What each pickable item sends, by the id the keymap knows it by.
    picks: HashMap<u64, A>,
    /// The same, by its id in the native bar.
    native: HashMap<TrayItemId, A>,
    /// Each item's path below the bar.
    items: Vec<(String, AppItem)>,
    /// Items with keys: their path, their keys and their keymap id.
    keys: Vec<(String, String, u64)>,
}

impl<A: Clone + 'static> Tree<A> {
    /// The menu bar at `path`: given to the platform where it has a native
    /// one, and otherwise a row of quiet menus.
    pub(super) fn menu_bar(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        state: (&mut Style, &mut Vec<(&'static str, Slot)>),
        bar: MenuBar<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let platform = platform_of(world);
        // A palette lists the bar's items, wherever it is in the view.
        for slot in &bar.slots {
            if let Content::One(view) = &slot.content {
                if let Element::Menu(top) = &view.element {
                    let at = join(path, slot.name);
                    let mut found = Vec::new();
                    let group = Some(top.label.as_str());
                    if collect(&top.slots, &at, group, top.enabled, platform, &mut found).is_ok() {
                        // Their keys are the bar's to bind.
                        self.bar_commands
                            .extend(found.into_iter().map(|c| Command { keys: None, ..c }));
                    }
                }
            }
        }
        if app_menu_support(platform).is_none() {
            return self.drawn_bar(world, parent, old, state, bar, path);
        }
        let mut build = Build {
            platform,
            picks: HashMap::new(),
            native: HashMap::new(),
            items: Vec::new(),
            keys: Vec::new(),
        };
        let mut menu = CoreMenu::new();
        for (at, view) in menus(bar.slots)? {
            let Element::Menu(top) = view.element else {
                return Err(UiError::InvalidProps);
            };
            if top.label.trim().is_empty() {
                return Err(UiError::InvalidProps);
            }
            let mut result = Ok(());
            let id = menu.submenu(top.label, |inner| {
                result = fill(inner, &top.slots, &at, top.enabled, &mut build);
            });
            result?;
            if !top.enabled {
                menu.set_enabled(id, false);
            }
        }
        // Each sync builds the bar again; the platform hears only changes.
        if app_menu(world) != Some(&menu) {
            set_app_menu(world, menu);
        }
        let entity = old.unwrap_or_else(|| point(world, parent));
        for (at, keys, id) in build.keys {
            if build.picks.contains_key(&id) {
                self.want_keys(&join(path, &at), &keys, entity, Some(id));
            }
        }
        for (at, item) in build.items {
            self.app_items.insert(join(path, &at), item);
        }
        self.app_picks = build.native;
        self.app_bar = true;
        let route = Route::Menu {
            entries: Rc::from(Vec::new()),
            picks: build.picks,
        };
        self.routes.insert(entity, route);
        Ok(entity)
    }

    /// A row of the bar's menus, each a quiet button.
    fn drawn_bar(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        state: (&mut Style, &mut Vec<(&'static str, Slot)>),
        bar: MenuBar<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let mut slots = bar.slots;
        for slot in &mut slots {
            match &mut slot.content {
                Content::One(view) => match &mut view.element {
                    Element::Menu(menu) => menu.quiet = true,
                    _ => return Err(UiError::InvalidProps),
                },
                Content::Rows(_) => return Err(UiError::InvalidProps),
            }
        }
        let row = Stack {
            gap: 0.0,     // design-lint: Quiet menu buttons carry their own padding.
            padding: 0.0, // design-lint: The bar sits where the app puts it.
            align: Items::Center,
            justify: Justify::default(),
            width: Size::Fill,
            height: Size::Hug,
            instant: false,
            style: Style::new(),
            slots,
        };
        self.stack(world, parent, old, Kind::Row, state, row, path)
    }
}

/// The bar's children, which must all be menus, with their paths.
fn menus<A>(slots: Vec<crate::tree::Slot<A>>) -> Result<Vec<(String, View<A>)>, UiError> {
    slots
        .into_iter()
        .map(|slot| match slot.content {
            Content::One(view) => Ok((slot.name.to_string(), *view)),
            Content::Rows(_) => Err(UiError::InvalidProps),
        })
        .collect()
}

/// Add a menu's entries to `menu`. `at` is the menu's path below the bar.
fn fill<A: Clone>(
    menu: &mut CoreMenu,
    slots: &[crate::tree::Slot<A>],
    at: &str,
    enabled: bool,
    build: &mut Build<A>,
) -> Result<(), UiError> {
    for slot in slots {
        let here = join(at, slot.name);
        match &slot.content {
            Content::One(view) => entry(menu, view, &here, enabled, build)?,
            Content::Rows(rows) => {
                for (key, view) in &rows.list {
                    entry(menu, view, &join(&here, &key.to_string()), enabled, build)?;
                }
            }
        }
    }
    Ok(())
}

fn entry<A: Clone>(
    menu: &mut CoreMenu,
    view: &View<A>,
    at: &str,
    enabled: bool,
    build: &mut Build<A>,
) -> Result<(), UiError> {
    match &view.element {
        Element::MenuItem(item) => {
            if item.label.trim().is_empty() {
                return Err(UiError::InvalidProps);
            }
            let action = item.on_pick.clone().filter(|_| item.enabled && enabled);
            let mut row = Item::new(item.label.clone()).enabled(action.is_some());
            if let Some(checked) = item.checked {
                row = row.checked(checked);
            }
            // The native bar shows a chord it can parse beside the label,
            // and a chord of more than one stroke not at all.
            let strokes = item
                .keys
                .as_deref()
                .and_then(|k| crate::keys::parse(k).ok());
            match (&item.shortcut, strokes.as_deref()) {
                (Some(text), _) => row = row.shortcut(text.clone()),
                (None, Some([stroke])) => row = row.shortcut(stroke.label(build.platform)),
                _ => {}
            }
            let id = menu.add(row);
            let key = item_id(at);
            if let Some(keys) = &item.keys {
                build.keys.push((at.to_string(), keys.clone(), key));
            }
            let pickable = action.is_some();
            if let Some(action) = action {
                build.picks.insert(key, action.clone());
                build.native.insert(id, action);
            }
            build.items.push((at.to_string(), AppItem { id, pickable }));
        }
        Element::Divider => menu.separator(),
        // The native bar has no headings; a row that can't be picked says it.
        Element::Text(text) => {
            menu.add(Item::new(text.content.clone()).enabled(false));
        }
        Element::Menu(inner) => {
            if inner.label.trim().is_empty() {
                return Err(UiError::InvalidProps);
            }
            let open = enabled && inner.enabled;
            let mut result = Ok(());
            let id = menu.submenu(inner.label.clone(), |sub| {
                result = fill(sub, &inner.slots, at, open, build);
            });
            result?;
            if !inner.enabled {
                menu.set_enabled(id, false);
            }
        }
        _ => return Err(UiError::InvalidProps),
    }
    Ok(())
}
