//! `Sidebar`, its `SidebarSection`s and their `SidebarItem`s.

use std::any::Any;
use std::rc::Rc;

use rndr_core::Icon;

use super::{Element, IntoText, Send};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// The source list down the side of a window: a title, then rows the user
/// picks between, maybe under [`SidebarSection`] headings. Each row is a
/// [`SidebarItem`] with a label and a value; `selected` and `on_select`
/// speak in those values, like [`super::Tabs`]. It fills the height it is
/// given.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone, Copy, PartialEq)]
/// enum Place { Inbox, Sent }
/// #[derive(Clone)]
/// enum Act { Go(Place) }
///
/// #[view]
/// fn nav(now: Place) -> View<Act> {
///     Sidebar {
///         title: "Mail",
///         selected: now,
///         on_select: Go,
///         inbox: SidebarItem("Inbox", value = Place::Inbox, icon = Mail),
///         sent: SidebarItem("Sent", value = Place::Sent, icon = Send),
///     }
/// }
/// assert!(matches!(nav(Place::Inbox).choose("", "Sent"), Some(Act::Go(Place::Sent))));
/// ```
pub struct Sidebar<Action, T> {
    title: String,
    width: f32,
    selected: Option<T>,
    on_select: Option<Send<T, Action>>,
    slots: Vec<Slot<Action>>,
}
impl<Action, T> Default for Sidebar<Action, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action, T> Sidebar<Action, T> {
    /// No rows yet, titled "Navigation", 220 points wide.
    pub fn new() -> Self {
        Self {
            title: "Navigation".into(),
            width: 220.0,
            selected: None,
            on_select: None,
            slots: Vec::new(),
        }
    }
    /// What its header says, and the name assistive tech gives it.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Its width, in points.
    pub fn width(mut self, points: f32) -> Self {
        self.width = points;
        self
    }
    /// The value of the row the app shows as selected. Another value
    /// selects none.
    pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
        self.selected = value.into();
        self
    }
    /// Sent with the value of the row the user picked. Picking the
    /// selected row sends nothing.
    pub fn on_select(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(send));
        self
    }
    /// Append a [`SidebarItem`] or [`SidebarSection`] under a name that is
    /// unique in this sidebar.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a row or section when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append a keyed `for` of [`SidebarItem`]s.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        let content = Content::Rows(rows);
        self.slots.push(Slot { name, content });
        self
    }
}
impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action> for Sidebar<Action, T> {
    fn into_view(self) -> View<Action> {
        let mut values = Vec::new();
        let mut valid = true;
        for_each_item(&self.slots, &mut |_, item| {
            let value = item.value.as_ref().and_then(|v| v.downcast_ref::<T>());
            valid &= value.is_some();
            values.push(value.cloned());
        });
        let selected = self
            .selected
            .and_then(|now| values.iter().position(|v| v.as_ref() == Some(&now)));
        let on_select = self.on_select.map(|send| -> Send<usize, Option<Action>> {
            Rc::new(move |index| values.get(index).cloned().flatten().map(&*send))
        });
        View::new(Element::Sidebar(SidebarNode {
            title: self.title,
            width: self.width,
            selected,
            on_select,
            valid,
            slots: self.slots,
        }))
    }
}

/// A [`Sidebar`] once its values are put away: rows by place, in the order
/// [`for_each_item`] visits them.
#[derive(Clone)]
pub(crate) struct SidebarNode<Action> {
    pub title: String,
    pub width: f32,
    pub selected: Option<usize>,
    pub on_select: Option<Send<usize, Option<Action>>>,
    /// Every row is a [`SidebarItem`] whose value has the sidebar's type,
    /// and every section holds only rows.
    pub valid: bool,
    pub slots: Vec<Slot<Action>>,
}

/// Visit every [`SidebarItem`] in `slots`, sections included, with its path
/// below the sidebar. Anything else is skipped: the sidebar is refused when
/// it is mounted.
pub(crate) fn for_each_item<Action>(
    slots: &[Slot<Action>],
    visit: &mut dyn FnMut(String, &SidebarItem),
) {
    fn walk<Action>(
        slots: &[Slot<Action>],
        base: &str,
        visit: &mut dyn FnMut(String, &SidebarItem),
        nested: bool,
    ) {
        for slot in slots {
            let at = match base {
                "" => slot.name.to_string(),
                base => format!("{base}/{}", slot.name),
            };
            match &slot.content {
                Content::One(view) => match &view.element {
                    Element::SidebarItem(item) => visit(at, item),
                    Element::SidebarSection(section) if !nested => {
                        walk(&section.slots, &at, visit, true)
                    }
                    _ => {}
                },
                Content::Rows(rows) => {
                    for (key, view) in &rows.list {
                        if let Element::SidebarItem(item) = &view.element {
                            visit(format!("{at}/{key}"), item);
                        }
                    }
                }
            }
        }
    }
    walk(slots, "", visit, false);
}

/// Whether every child of a sidebar is a row, or a section of rows.
pub(crate) fn only_items<Action>(slots: &[Slot<Action>], nested: bool) -> bool {
    slots.iter().all(|slot| match &slot.content {
        Content::One(view) => match &view.element {
            Element::SidebarItem(_) => true,
            Element::SidebarSection(section) => !nested && only_items(&section.slots, true),
            _ => false,
        },
        Content::Rows(rows) => rows
            .list
            .iter()
            .all(|(_, view)| matches!(view.element, Element::SidebarItem(_))),
    })
}

/// Rows of a [`Sidebar`] under a heading.
#[derive(Clone)]
pub struct SidebarSection<Action> {
    pub(crate) title: String,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for SidebarSection<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> SidebarSection<Action> {
    /// No heading or rows yet.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            slots: Vec::new(),
        }
    }
    /// The heading over its rows. Without one, the rows only start a group.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// Append a [`SidebarItem`] under a name that is unique in this section.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a row when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append a keyed `for` of [`SidebarItem`]s.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        let content = Content::Rows(rows);
        self.slots.push(Slot { name, content });
        self
    }
}
impl<Action> IntoView<Action> for SidebarSection<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::SidebarSection(self))
    }
}

/// One row of a [`Sidebar`]: a label, an optional icon, and the value the
/// sidebar selects it by.
#[derive(Clone)]
pub struct SidebarItem {
    pub(crate) label: String,
    pub(crate) value: Option<Rc<dyn Any>>,
    pub(crate) icon: Option<Icon>,
    pub(crate) pinned: bool,
}
impl SidebarItem {
    /// A row that says `label`.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            icon: None,
            pinned: false,
        }
    }
    /// What [`Sidebar`] selects it by: the same type as its own.
    pub fn value<T: 'static>(mut self, value: T) -> Self {
        self.value = Some(Rc::new(value));
        self
    }
    /// The glyph before its label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Kept at the bottom of the sidebar, like Settings. Only a row that is
    /// not in a section can be pinned.
    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }
}
impl<Action> IntoView<Action> for SidebarItem {
    fn into_view(self) -> View<Action> {
        View::new(Element::SidebarItem(self))
    }
}
