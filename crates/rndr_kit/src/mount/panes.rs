//! A window's frame: the sidebar down its side and the split between panes.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{Axis, Entity, World};
use rndr_ui::controls::HostIntent;
use rndr_ui::desktop::{
    Sidebar as UiSidebar, SidebarItem as UiItem, SidebarProps, SidebarSection as UiSection,
};
use rndr_ui::split::{SplitSash, SplitSashProps};
use rndr_ui::{UiError, UiId};

use super::{retire_slot, Route, Slot, Tree};
use crate::element::{only_items, Element, SidebarItem, SidebarNode, Split};
use crate::tree::{Content, View};

/// A row's id in its sidebar: its path below the sidebar, so a row keeps
/// its id while the rows around it come and go.
fn row_id(at: &str) -> UiId {
    let mut hash = DefaultHasher::new();
    at.hash(&mut hash);
    UiId(hash.finish())
}

/// The sidebar's sections as `rndr_ui` takes them, building each row on the way.
struct Sections {
    sections: Vec<UiSection>,
    footer: Vec<UiItem>,
    /// Rows outside a section since the last one, which become a section
    /// with no heading.
    loose: Vec<UiItem>,
    /// Each row's id and path below the sidebar, in value order.
    rows: Vec<(UiId, String)>,
}

impl Sections {
    fn item(&mut self, at: String, item: SidebarItem, list: Option<&mut Vec<UiItem>>) {
        let id = row_id(&at);
        let mut row = UiItem::new(id, item.label, HostIntent::Command(id.0));
        if let Some(icon) = item.icon {
            row = row.icon(icon);
        }
        match list {
            Some(list) => list.push(row),
            None if item.pinned => self.footer.push(row),
            None => self.loose.push(row),
        }
        self.rows.push((id, at));
    }

    fn close_loose(&mut self) {
        if !self.loose.is_empty() {
            let rows = std::mem::take(&mut self.loose);
            self.sections.push(UiSection::new(rows));
        }
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// A source list. Its rows are `rndr_ui` navigation rows; picking one
    /// that is not selected sends what `on_select` makes of its place.
    pub(super) fn sidebar(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        bar: SidebarNode<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if !bar.valid || !only_items(&bar.slots, false) {
            return Err(UiError::InvalidProps);
        }
        let mut out = Sections {
            sections: Vec::new(),
            footer: Vec::new(),
            loose: Vec::new(),
            rows: Vec::new(),
        };
        // The same walk as `for_each_item`, which numbered the values.
        for slot in bar.slots {
            let name = slot.name;
            match slot.content {
                Content::One(view) => match view.element {
                    Element::SidebarItem(item) => out.item(name.to_string(), item, None),
                    Element::SidebarSection(section) => {
                        out.close_loose();
                        let mut rows = Vec::new();
                        for inner in section.slots {
                            let at = format!("{name}/{}", inner.name);
                            for (at, item) in items(at, inner.content) {
                                out.item(at, item, Some(&mut rows));
                            }
                        }
                        out.sections.push(match section.title.trim() {
                            "" => UiSection::new(rows),
                            _ => UiSection::titled(section.title, rows),
                        });
                    }
                    _ => return Err(UiError::InvalidProps),
                },
                rows => {
                    for (at, item) in items(name.to_string(), rows) {
                        out.item(at, item, None);
                    }
                }
            }
        }
        out.close_loose();

        let mut props = SidebarProps::new(bar.title);
        props.width = bar.width;
        props.selected = bar.selected.and_then(|i| out.rows.get(i)).map(|r| r.0);
        props.sections = out.sections;
        props.footer = out.footer;
        let handle = UiSidebar::mount(world, parent, id, props)?;
        for (index, (row_id, at)) in out.rows.into_iter().enumerate() {
            let Some(row) = handle.row(world, row_id)? else {
                continue;
            };
            let full = match path {
                "" => at,
                path => format!("{path}/{at}"),
            };
            self.paths.insert(full, row);
            let send = bar
                .on_select
                .as_ref()
                .filter(|_| bar.selected != Some(index));
            if let Some(action) = send.and_then(|send| send(index)) {
                self.routes.insert(row, Route::Press(action));
            }
        }
        Ok(handle.root)
    }

    /// Two panes and a sash. A path to the split names its sash, which
    /// takes `set` like a slider.
    pub(super) fn split(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        split: Split<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let panes: Vec<(&'static str, View<A>)> = split
            .slots
            .into_iter()
            .filter_map(|slot| match slot.content {
                Content::One(view) => Some((slot.name, *view)),
                Content::Rows(_) => None,
            })
            .collect();
        let ratio = split.ratio;
        if panes.len() != 2 || !(0.0..=1.0).contains(&ratio) {
            return Err(UiError::InvalidProps);
        }
        let mut props = SplitSashProps::new(split.label);
        props.axis = if split.vertical {
            Axis::Column
        } else {
            Axis::Row
        };
        props.min_leading = split.min;
        props.min_trailing = split.min;
        props.default_ratio = ratio;
        let handle = SplitSash::mount(world, parent, id, props, ratio)?;

        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let base = path.len();
        for ((name, view), pane) in panes.into_iter().zip([handle.leading, handle.trailing]) {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(name);
            let previous = match old.remove(name) {
                Some(Slot::One(node)) => Some(node),
                Some(rows) => {
                    retire_slot(world, rows);
                    None
                }
                None => None,
            };
            if let Some(node) = self.node(world, pane, previous, view, path, false) {
                slots.push((name, Slot::One(node)));
            }
        }
        path.truncate(base);
        for (_, gone) in old {
            retire_slot(world, gone);
        }
        if let Some(send) = split.on_resize {
            self.routes
                .insert(handle.sash, Route::Resize { send, ratio });
        }
        self.targets.insert(handle.root, handle.sash);
        Ok(handle.root)
    }
}

/// The rows in one slot of a sidebar or section, with their paths.
fn items<A>(at: String, content: Content<A>) -> Vec<(String, SidebarItem)> {
    let pick = |view: View<A>| match view.element {
        Element::SidebarItem(item) => Some(item),
        _ => None,
    };
    match content {
        Content::One(view) => pick(*view).map(|item| (at, item)).into_iter().collect(),
        Content::Rows(rows) => rows
            .list
            .into_iter()
            .filter_map(|(key, view)| pick(view).map(|item| (format!("{at}/{key}"), item)))
            .collect(),
    }
}
