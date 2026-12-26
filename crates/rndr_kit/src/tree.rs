//! The typed tree a view returns.

use crate::effects::Cx;
use std::rc::Rc;

use crate::element::{Element, SidebarNode, TreeNode};

/// What is on screen, and which `Action` each event sends.
///
/// Build one with [`#[view]`](macro@crate::view). A path names a node by its
/// field names, with a row's key after the list's name:
/// `"toolbar/clear"`, `"results/42/open"`. The root is `""`.
#[derive(Clone)]
pub struct View<Action> {
    pub(crate) element: Element<Action>,
}

impl<Action> View<Action> {
    pub(crate) fn new(element: Element<Action>) -> Self {
        Self { element }
    }

    /// The node at `path`.
    pub fn find(&self, path: &str) -> Option<&Self> {
        let Some((name, rest)) = split(path) else {
            return Some(self);
        };
        // Only the side of a flip card facing the viewer is there.
        if let Element::FlipCard(card) = &self.element {
            if card.away(name) {
                return None;
            }
        }
        match &self
            .element
            .slots()?
            .iter()
            .find(|s| s.name == name)?
            .content
        {
            Content::One(view) => view.find(rest),
            Content::Rows(rows) => {
                // Only the top page of a back stack is on screen.
                let covered = match &self.element {
                    Element::Pages(_) => rows.list.len().saturating_sub(1),
                    _ => 0,
                };
                // A key can contain `/`, so match on the key and not on a split.
                rows.list[covered..].iter().find_map(|(key, view)| {
                    let after = rest.strip_prefix(key.to_string().as_str())?;
                    match after.strip_prefix('/') {
                        Some(inner) => view.find(inner),
                        None if after.is_empty() => Some(view),
                        None => None,
                    }
                })
            }
        }
    }

    /// Press the button at `path`, or pick the menu item there, and return
    /// its action. `None` when there is no such button or item, it or a menu
    /// it is in is disabled, or it sends nothing.
    pub fn press(&self, path: &str) -> Option<Action>
    where
        Action: Clone,
    {
        // A toast's undo button is `{toast}/undo`.
        if let Some(toast) = path.strip_suffix("undo").map(|p| p.trim_end_matches('/')) {
            if let Some(Element::Toast(t)) = self.find(toast).map(|v| &v.element) {
                return t.on_undo.clone().filter(|_| t.undo.is_some());
            }
        }
        // A table column's header is `{table}/{column}`.
        let (table, column) = path.rsplit_once('/').unwrap_or(("", path));
        if let Some(Element::Table(t)) = self.find(table).map(|v| &v.element) {
            if t.columns().any(|(name, _)| name == column) {
                return t.press_header(column);
            }
        }
        // A form's button is `{form}/submit`.
        if let Some(form) = path.strip_suffix("submit").map(|p| p.trim_end_matches('/')) {
            if let Some(Element::Form(f)) = self.find(form).map(|v| &v.element) {
                return f.on_submit.clone().filter(|_| f.has_button());
            }
        }
        // A search field's clear button is `{field}/clear`, and a find
        // bar's are `{bar}/clear`, `{bar}/previous`, `{bar}/next` and
        // `{bar}/close`.
        let (at, button) = path.rsplit_once('/').unwrap_or(("", path));
        match (self.find(at).map(|v| &v.element), button) {
            (Some(Element::SearchField(f)), "clear") => {
                let full = f.value.as_deref().is_some_and(|v| !v.is_empty());
                let send = f.on_change.as_ref().filter(|_| f.enabled && full)?;
                return Some(send(String::new()));
            }
            (Some(Element::FindBar(f)), "previous") => {
                return f.on_previous.clone().filter(|_| f.matches > 0);
            }
            (Some(Element::FindBar(f)), "next") => {
                return f.on_next.clone().filter(|_| f.matches > 0);
            }
            (Some(Element::FindBar(f)), "close") => return f.on_close.clone(),
            (Some(Element::FindBar(f)), "clear") => {
                let full = f.query.as_deref().is_some_and(|q| !q.is_empty());
                let send = f.on_change.as_ref().filter(|_| full)?;
                return Some(send(String::new()));
            }
            _ => {}
        }
        // A back stack's button is `{pages}/back`.
        if let Some(stack) = path.strip_suffix("back").map(|p| p.trim_end_matches('/')) {
            if let Some(Element::Pages(p)) = self.find(stack).map(|v| &v.element) {
                return p.on_back.clone().filter(|_| p.back_to().is_some());
            }
        }
        // A sheet's backdrop is `{sheet}/backdrop`; a callout's close
        // button is `{callout}/dismiss`.
        let (at, part) = path.rsplit_once('/').unwrap_or(("", path));
        match (self.find(at).map(|v| &v.element), part) {
            (Some(Element::Sheet(s)), "backdrop") => return s.on_close.clone().filter(|_| s.open),
            (Some(Element::Callout(c)), "dismiss") => return c.on_dismiss.clone(),
            _ => {}
        }
        match &self.find(path)?.element {
            Element::Button(b) if b.enabled => b.on_press.clone(),
            Element::IconButton(b) if b.enabled => b.on_press.clone(),
            Element::MenuItem(i) if i.enabled && self.opens(path) => i.on_pick.clone(),
            Element::NavigationRow(n) if n.enabled => n.on_press.clone(),
            Element::SidebarItem(_) => {
                let (bar, row) = self.sidebar_above(path)?;
                pick_row(bar, |at, _| at == row)
            }
            Element::TreeItem(_) | Element::TreeBranch(_) => {
                let (tree, node) = self.tree_above(path)?;
                pick_node(tree, node)
            }
            _ => None,
        }
    }

    /// The tree that `path` is a node of, and the node's path below it.
    pub(crate) fn tree_above<'a>(&self, path: &'a str) -> Option<(&TreeNode<Action>, &'a str)> {
        let mut end = path.rfind('/');
        while let Some(at) = end {
            if let Some(Element::Tree(t)) = self.find(&path[..at]).map(|v| &v.element) {
                return Some((t, &path[at + 1..]));
            }
            end = path[..at].rfind('/');
        }
        match &self.element {
            Element::Tree(t) => Some((t, path)),
            _ => None,
        }
    }

    /// The sidebar that `path` is a row of, and the row's path below it.
    fn sidebar_above<'a>(&self, path: &'a str) -> Option<(&SidebarNode<Action>, &'a str)> {
        let mut end = path.rfind('/');
        while let Some(at) = end {
            if let Some(Element::Sidebar(s)) = self.find(&path[..at]).map(|v| &v.element) {
                return Some((s, &path[at + 1..]));
            }
            end = path[..at].rfind('/');
        }
        match &self.element {
            Element::Sidebar(s) => Some((s, path)),
            _ => None,
        }
    }

    /// Press `keys`, such as `"Mod+S"`, and return what the button, menu
    /// item or [`Shortcut`](crate::Shortcut) bound to them sends. `None`
    /// when nothing enabled is bound to them, or they are not valid keys.
    pub fn shortcut(&self, keys: &str) -> Option<Action>
    where
        Action: Clone,
    {
        fn walk<A: Clone>(
            view: &View<A>,
            want: &[rndr_core::Keystroke],
            in_menu: bool,
            on: bool,
        ) -> Option<A> {
            let bound = |k: &Option<String>| {
                k.as_deref()
                    .and_then(|k| crate::keys::parse(k).ok())
                    .as_deref()
                    == Some(want)
            };
            let (hit, on) = match &view.element {
                Element::Button(b) if bound(&b.keys) && b.enabled => (b.on_press.clone(), on),
                Element::IconButton(b) if bound(&b.keys) && b.enabled => (b.on_press.clone(), on),
                Element::Shortcut(s) if s.enabled => {
                    let same = crate::keys::parse(&s.keys).ok().as_deref() == Some(want);
                    (s.on_press.clone().filter(|_| same), on)
                }
                Element::MenuItem(i) if in_menu && on && i.enabled && bound(&i.keys) => {
                    (i.on_pick.clone(), on)
                }
                Element::Menu(m) => (None, on && m.enabled),
                // Context menu items can't have keys.
                Element::ContextMenu(_) => return None,
                Element::Pages(p) if p.back_to().is_some() => {
                    let back = crate::keys::parse(crate::element::BACK_KEYS).ok();
                    (
                        p.on_back.clone().filter(|_| back.as_deref() == Some(want)),
                        on,
                    )
                }
                _ => (None, on),
            };
            if hit.is_some() {
                return hit;
            }
            let in_menu = in_menu || matches!(view.element, Element::Menu(_) | Element::Palette(_));
            view.element
                .slots()?
                .iter()
                .filter(|slot| match &view.element {
                    Element::FlipCard(card) => !card.away(slot.name),
                    _ => true,
                })
                .find_map(|slot| match &slot.content {
                    Content::One(v) => walk(v, want, in_menu, on),
                    Content::Rows(rows) => {
                        // Only the top page of a back stack takes keys.
                        let covered = match &view.element {
                            Element::Pages(_) => rows.list.len().saturating_sub(1),
                            _ => 0,
                        };
                        rows.list[covered..]
                            .iter()
                            .find_map(|(_, v)| walk(v, want, in_menu, on))
                    }
                })
        }
        let want = crate::keys::parse(keys).ok()?;
        walk(self, &want, false, true)
    }

    /// Whether every menu on the way to `path` can be opened.
    fn opens(&self, path: &str) -> bool {
        let mut at = String::new();
        for part in path.split('/') {
            match self.find(&at).map(|v| &v.element) {
                Some(Element::Menu(m)) if !m.enabled => return false,
                Some(Element::ContextMenu(m)) if !m.enabled => return false,
                _ => {}
            }
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
        }
        true
    }

    /// Type `text` into the field at `path` and return its action.
    pub fn input(&self, path: &str, text: impl Into<String>) -> Option<Action> {
        match &self.find(path)?.element {
            Element::TextField(f) => f.on_change.as_ref().map(|send| send(text.into())),
            Element::SearchField(f) if f.enabled => {
                f.on_change.as_ref().map(|send| send(text.into()))
            }
            Element::FindBar(f) => f.on_change.as_ref().map(|send| send(text.into())),
            Element::Composer(c) if c.enabled => c.on_change.as_ref().map(|send| send(text.into())),
            Element::TextArea(a) => a.on_change.as_ref().map(|send| send(text.into())),
            Element::ComboBox(c) if c.enabled => c.on_text.as_ref().map(|send| send(text.into())),
            _ => None,
        }
    }

    /// Press Enter in the field at `path` with `text` in it.
    pub fn submit(&self, path: &str, text: impl Into<String>) -> Option<Action> {
        match &self.find(path)?.element {
            Element::TextField(f) => f.on_submit.as_ref().map(|send| send(text.into())),
            Element::SearchField(f) if f.enabled => {
                f.on_submit.as_ref().map(|send| send(text.into()))
            }
            Element::ComboBox(c) if c.enabled => c.on_submit.as_ref().map(|send| send(text.into())),
            Element::Composer(c) if c.enabled => {
                let text = text.into();
                let send = c.on_submit.as_ref()?;
                (!text.trim().is_empty()).then(|| send(text))
            }
            _ => None,
        }
    }

    /// Close the dialog, toast or open sheet at `path`, as Escape would, or
    /// dismiss the callout there, and return its action.
    pub fn close(&self, path: &str) -> Option<Action>
    where
        Action: Clone,
    {
        match &self.find(path)?.element {
            Element::Dialog(d) => d.on_close.clone(),
            Element::Sheet(s) if s.open => s.on_close.clone(),
            Element::Callout(c) => c.on_dismiss.clone(),
            Element::Toast(t) => t.on_close.clone(),
            Element::FindBar(f) => f.on_close.clone(),
            _ => None,
        }
    }

    /// Set the checkbox or switch at `path` and return its action. `None` when disabled.
    pub fn check(&self, path: &str, checked: bool) -> Option<Action> {
        match &self.find(path)?.element {
            Element::Checkbox(c) if c.enabled => c.on_change.as_ref().map(|send| send(checked)),
            Element::Switch(s) if s.enabled => s.on_change.as_ref().map(|send| send(checked)),
            _ => None,
        }
    }

    /// Pick the option labelled `label` in the select, combo box, radio
    /// group or segmented control at `path`, the tab labelled `label` in the tabs
    /// there, or the row labelled `label` in the sidebar there, and return
    /// its action. `None` when disabled, when there is no such option, or
    /// when that tab or row is already selected.
    /// In a [`MultiSelect`](crate::MultiSelect), checks or unchecks it and
    /// returns the new set.
    pub fn choose(&self, path: &str, label: &str) -> Option<Action> {
        match &self.find(path)?.element {
            Element::Sidebar(bar) => pick_row(bar, |_, item| item.label == label),
            Element::Select(c) if c.enabled => {
                let index = c.labels.iter().position(|l| l == label)?;
                c.on_change.as_ref()?(index)
            }
            Element::MultiSelect(m) => m.toggle(label),
            Element::ComboBox(c) if c.enabled => {
                let index = c.labels.iter().position(|l| l == label)?;
                match (&c.on_change, &c.on_text) {
                    (Some(send), _) => send(index),
                    (None, Some(send)) => Some(send(label.to_string())),
                    (None, None) => None,
                }
            }
            Element::Tabs(t) if t.enabled && t.valid => {
                let index = t.slots.iter().position(|slot| match &slot.content {
                    Content::One(view) => {
                        matches!(&view.element, Element::Tab(tab) if tab.label == label)
                    }
                    Content::Rows(_) => false,
                })?;
                if index == t.selected.unwrap_or(0) {
                    return None;
                }
                t.on_select.as_ref()?(index)
            }
            _ => None,
        }
    }

    /// Move the slider at `path` to `value` and return its action. The value
    /// is clamped and snapped as the slider would. `None` when disabled.
    /// At a [`Split`](crate::Split), moves its sash to the share `value`.
    pub fn slide(&self, path: &str, value: f64) -> Option<Action> {
        match &self.find(path)?.element {
            Element::Split(s) => Some(s.on_resize.as_ref()?(value.clamp(0.0, 1.0))),
            Element::Slider(s) if s.enabled => {
                let send = s.on_change.as_ref()?;
                Some(send(crate::element::snap(s, value)?))
            }
            _ => None,
        }
    }
}

/// What picking the first row of `bar` that `wanted` accepts sends. `None`
/// when there is none, it is selected, or the sidebar sends nothing.
fn pick_row<Action>(
    bar: &SidebarNode<Action>,
    wanted: impl Fn(&str, &crate::element::SidebarItem) -> bool,
) -> Option<Action> {
    let (mut index, mut count) = (None, 0);
    crate::element::for_each_item(&bar.slots, &mut |at, item| {
        if index.is_none() && wanted(&at, item) {
            index = Some(count);
        }
        count += 1;
    });
    let index = index.filter(|&i| bar.valid && bar.selected != Some(i))?;
    bar.on_select.as_ref()?(index)
}

/// What selecting the node at `wanted` in `tree` sends: nothing when it,
/// or a branch it is in, is disabled, or it is already selected.
fn pick_node<Action>(tree: &TreeNode<Action>, wanted: &str) -> Option<Action> {
    use crate::element::TreeNodeRef;
    let (mut index, mut count) = (None, 0);
    let mut off: Vec<String> = Vec::new();
    crate::element::for_each_node(&tree.slots, &mut |at, node, above| {
        let enabled = match &node {
            TreeNodeRef::Item(i) => i.enabled,
            TreeNodeRef::Branch(b) => b.enabled,
        };
        let inside_off = above.is_some_and(|a| off.iter().any(|o| o == a));
        if !enabled || inside_off {
            off.push(at.to_string());
        }
        if index.is_none() && at == wanted && enabled && !inside_off {
            index = Some(count);
        }
        count += 1;
    });
    let index = index.filter(|&i| tree.valid && tree.selected != Some(i))?;
    tree.on_select.as_ref()?(index)
}

fn split(path: &str) -> Option<(&str, &str)> {
    (!path.is_empty()).then(|| path.split_once('/').unwrap_or((path, "")))
}

/// A named place in a container.
#[derive(Clone)]
pub(crate) struct Slot<Action> {
    pub name: &'static str,
    pub content: Content<Action>,
}

#[derive(Clone)]
pub(crate) enum Content<Action> {
    One(Box<View<Action>>),
    Rows(Rows<Action>),
}

/// Keyed views from a `for` in a view.
#[derive(Clone)]
pub struct Rows<Action> {
    pub(crate) list: Vec<(Key, View<Action>)>,
}

impl<Action> Rows<Action> {
    /// No rows.
    pub const fn new() -> Self {
        Self { list: Vec::new() }
    }
    /// Append a row. Keys must be unique within the list.
    pub fn push(&mut self, key: Key, view: View<Action>) {
        self.list.push((key, view));
    }
}
impl<Action> Default for Rows<Action> {
    fn default() -> Self {
        Self::new()
    }
}

/// Identity of a row, stable while the list around it changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// A number.
    Int(i128),
    /// Text, such as a UUID or a file path.
    Text(Rc<str>),
}
impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(n) => n.fmt(f),
            Self::Text(s) => s.fmt(f),
        }
    }
}

/// Something that identifies a row: a number, text, or your own id type.
///
/// ```
/// use rndr_kit::{IntoKey, Key};
///
/// #[derive(Clone, Copy)]
/// struct RecordId(u64);
/// impl IntoKey for RecordId {
///     fn into_key(self) -> Key {
///         self.0.into_key()
///     }
/// }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be a row key",
    label = "not a key",
    note = "a key is a number, text, or an id type that implements `rndr_kit::IntoKey`"
)]
pub trait IntoKey {
    /// The key.
    fn into_key(self) -> Key;
}
impl IntoKey for Key {
    fn into_key(self) -> Key {
        self
    }
}
macro_rules! int_keys {
    ($($int:ty),*) => {$(
        impl IntoKey for $int {
            fn into_key(self) -> Key {
                Key::Int(self as i128)
            }
        }
    )*};
}
int_keys!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
impl IntoKey for &str {
    fn into_key(self) -> Key {
        Key::Text(self.into())
    }
}
impl IntoKey for String {
    fn into_key(self) -> Key {
        Key::Text(self.into())
    }
}
impl<K: IntoKey + Clone> IntoKey for &K {
    fn into_key(self) -> Key {
        self.clone().into_key()
    }
}

/// A row key read back as the app's own id, such as in a list's
/// `on_select`. `None` when the key is of another kind.
///
/// ```
/// use rndr_kit::{FromKey, IntoKey, Key};
///
/// #[derive(Clone, Copy, Debug, PartialEq)]
/// struct RecordId(u64);
/// impl FromKey for RecordId {
///     fn from_key(key: &Key) -> Option<Self> {
///         u64::from_key(key).map(RecordId)
///     }
/// }
/// assert_eq!(RecordId::from_key(&7u64.into_key()), Some(RecordId(7)));
/// ```
pub trait FromKey: Sized {
    /// The id, when `key` holds one.
    fn from_key(key: &Key) -> Option<Self>;
}
impl FromKey for Key {
    fn from_key(key: &Key) -> Option<Self> {
        Some(key.clone())
    }
}
macro_rules! int_ids {
    ($($int:ty),*) => {$(
        impl FromKey for $int {
            fn from_key(key: &Key) -> Option<Self> {
                match key {
                    Key::Int(n) => <$int>::try_from(*n).ok(),
                    Key::Text(_) => None,
                }
            }
        }
    )*};
}
int_ids!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
impl FromKey for String {
    fn from_key(key: &Key) -> Option<Self> {
        match key {
            Key::Text(text) => Some(text.to_string()),
            Key::Int(_) => None,
        }
    }
}
impl FromKey for Rc<str> {
    fn from_key(key: &Key) -> Option<Self> {
        match key {
            Key::Text(text) => Some(text.clone()),
            Key::Int(_) => None,
        }
    }
}

/// Anything that can stand where an element does.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an element that sends `{Action}`",
    label = "not an element of this view",
    note = "use an element such as `Text(..)`, a `View<{Action}>`, or a type that implements `UiComponent<Action = {Action}>`"
)]
pub trait IntoView<Action> {
    /// The view.
    fn into_view(self) -> View<Action>;
}
impl<Action> IntoView<Action> for View<Action> {
    fn into_view(self) -> View<Action> {
        self
    }
}
impl<C: UiComponent> IntoView<C::Action> for C {
    fn into_view(self) -> View<C::Action> {
        self.view()
    }
}

/// A reusable piece of UI. Its fields are its props.
///
/// ```
/// use rndr_kit::{view, UiComponent, View};
///
/// struct Row2<'a, A> {
///     title: &'a str,
///     on_open: A,
/// }
///
/// impl<A: Clone> UiComponent for Row2<'_, A> {
///     type Action = A;
///
///     #[view]
///     fn view(&self) -> View<A> {
///         Row {
///             title: Text(self.title),
///             open: Button("Open", on_press = self.on_open.clone()),
///         }
///     }
/// }
///
/// #[derive(Clone, Debug, PartialEq)]
/// enum Act { Open(u32) }
///
/// #[view]
/// fn list(items: &[(u32, String)]) -> View<Act> {
///     Column {
///         rows: for (id, title) in items {
///             Row2 { key: id, title, on_open: Open(*id) }
///         },
///     }
/// }
/// assert_eq!(list(&[(7, "Seven".into())]).press("rows/7/open"), Some(Act::Open(7)));
/// ```
pub trait UiComponent {
    /// What this component sends.
    type Action;
    /// What is on screen for these props.
    fn view(&self) -> View<Self::Action>;
}

/// A screen that owns its state.
pub trait UiConsumer {
    /// Everything the user can do here.
    type Action;
    /// What is on screen for the current state.
    fn view(&self) -> View<Self::Action>;
    /// Change the state, and ask `cx` for work off the UI thread or for
    /// actions later. The view is described again afterwards; what `cx` was
    /// asked for comes back here as actions.
    fn handle(&mut self, action: Self::Action, cx: &mut Cx<Self>);
    /// Ask for what the screen needs before anyone acts, such as loading
    /// its data. Called once, when it is mounted. Nothing by default.
    fn start(&mut self, cx: &mut Cx<Self>) {
        let _ = cx;
    }
}
