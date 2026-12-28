//! `SettingsSection`, `SettingsRow`, `NavigationRow` and `ShortcutRecorder`:
//! the parts of a preferences screen.

use std::rc::Rc;

use rndr_core::{Items, Justify, Size};

use super::{Element, IntoText, Send, Stack};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// A body with no spacing until the app sets it, `width` across.
fn body<Action>(width: Size, align: Items) -> Stack<Action> {
    Stack {
        gap: 0.0,     // design-lint: No spacing until the app sets a prop.
        padding: 0.0, // design-lint: No spacing until the app sets a prop.
        align,
        justify: Justify::default(),
        width,
        height: Size::Hug,
        instant: false,
        style: crate::style::Style::new(),
        slots: Vec::new(),
    }
}

/// A titled group of settings: a heading, an optional line under it, and
/// its children top to bottom, most often [`SettingsRow`]s, named or from a
/// keyed `for`. A row's path is under the section's: `general/sync`.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Sync(bool) }
///
/// #[view]
/// fn general(sync: bool) -> View<Act> {
///     SettingsSection {
///         title: "General",
///         detail: "How the app behaves.",
///         gap: 8,
///         sync: SettingsRow {
///             title: "Sync",
///             detail: "Keep notes the same on every device.",
///             control: Switch("Sync", checked = sync, on_change = Sync),
///         },
///     }
/// }
/// # let _ = general(true);
/// ```
#[derive(Clone)]
pub struct SettingsSection<Action> {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Default for SettingsSection<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> SettingsSection<Action> {
    /// A section with no title or rows yet.
    pub fn new() -> Self {
        Self {
            title: String::new(),
            detail: String::new(),
            stack: body(Size::Fill, Items::Stretch),
        }
    }
    /// Its heading, and its name for assistive tech.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// A line under the heading.
    pub fn detail(mut self, detail: impl IntoText) -> Self {
        self.detail = detail.into_text();
        self
    }
    /// Space between rows, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Append a child under a name that is unique in this section.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a child when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed rows.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for SettingsSection<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::SettingsSection(self))
    }
}

/// One setting: its title, an optional line under it, and its control at
/// the trailing edge. The children are the control, side by side: a
/// `Switch`, a `Select`, a `Button`, a [`ShortcutRecorder`], anything. Their
/// paths are under the row's: `general/sync/control`.
///
/// See [`SettingsSection`] for an example.
#[derive(Clone)]
pub struct SettingsRow<Action> {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Default for SettingsRow<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> SettingsRow<Action> {
    /// A row with no title or control yet.
    pub fn new() -> Self {
        let mut stack = body(Size::Hug, Items::Center);
        stack.gap = rndr_ui::Space::X8.points();
        Self {
            title: String::new(),
            detail: String::new(),
            stack,
        }
    }
    /// What it sets, and its name for assistive tech.
    pub fn title(mut self, title: impl IntoText) -> Self {
        self.title = title.into_text();
        self
    }
    /// A line under the title that says more.
    pub fn detail(mut self, detail: impl IntoText) -> Self {
        self.detail = detail.into_text();
        self
    }
    /// Append a control under a name that is unique in this row.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.stack.slots.push(Slot { name, content });
        self
    }
    /// Append a control when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed controls.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.stack.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for SettingsRow<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::SettingsRow(self))
    }
}

/// A row that goes somewhere: its title, an optional value at the trailing
/// edge and a chevron. A press, Enter or Space sends `on_press`; in
/// [`Pages`](crate::Pages) that is how a settings page pushes the page
/// under it. Assistive tech hears the title and the value.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone, Debug, PartialEq)]
/// enum Act { Open }
///
/// #[view]
/// fn row() -> View<Act> {
///     NavigationRow("Advanced", value = "3 changed", on_press = Open)
/// }
/// assert_eq!(row().press(""), Some(Act::Open));
/// ```
#[derive(Clone)]
pub struct NavigationRow<Action> {
    pub(crate) title: String,
    pub(crate) value: Option<String>,
    pub(crate) enabled: bool,
    pub(crate) on_press: Option<Action>,
}
impl<Action> NavigationRow<Action> {
    /// A row titled `title`.
    pub fn new(title: impl IntoText) -> Self {
        Self {
            title: title.into_text(),
            value: None,
            enabled: true,
            on_press: None,
        }
    }
    /// What it is set to now, shown before the chevron.
    pub fn value(mut self, value: impl IntoText) -> Self {
        self.value = Some(value.into_text());
        self
    }
    /// A disabled row can't be focused or pressed.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent when it is pressed.
    pub fn on_press(mut self, action: Action) -> Self {
        self.on_press = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for NavigationRow<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::NavigationRow(self))
    }
}

/// A field that records a keyboard shortcut. It shows `keys` as key caps,
/// or "Record shortcut" when there are none. A press, Enter or Space starts
/// recording; the next key with Mod, Ctrl, Alt or Cmd, or a lone F1 to F24,
/// is sent to `on_change` written the way [`Shortcut`](crate::Shortcut)
/// takes it, such as `"Mod+Shift+K"`. Escape stops without a change,
/// Backspace or Delete sends `on_clear`, and Tab or a click elsewhere stops.
/// While it records, the window's shortcuts stand down, so recording
/// `Mod+K` does not also run what `Mod+K` does.
///
/// The keys are the app's: keep them, and give them back as `keys`, often
/// to a `Shortcut` too. It records one step, not a chord.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Bind(String), Unbind }
///
/// #[view]
/// fn search_keys(keys: Option<&str>) -> View<Act> {
///     Column {
///         record: ShortcutRecorder(
///             "Search",
///             keys = keys,
///             on_change = Bind,
///             on_clear = Unbind,
///         ),
///         search: if let Some(keys) = keys {
///             Shortcut(keys)
///         },
///     }
/// }
/// # let _ = search_keys(Some("Mod+K"));
/// ```
#[derive(Clone)]
pub struct ShortcutRecorder<Action> {
    pub(crate) label: String,
    pub(crate) keys: Option<String>,
    pub(crate) enabled: bool,
    pub(crate) on_change: Option<Send<String, Action>>,
    pub(crate) on_clear: Option<Action>,
}
impl<Action> ShortcutRecorder<Action> {
    /// A recorder for what `label` names, such as "Toggle sidebar", with
    /// no keys yet.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            keys: None,
            enabled: true,
            on_change: None,
            on_clear: None,
        }
    }
    /// The keys it shows, such as `"Mod+K"`; `None` for none.
    pub fn keys(mut self, keys: impl IntoKeys) -> Self {
        self.keys = keys.into_keys();
        self
    }
    /// A disabled recorder can't be focused or record.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Sent with the keys the user recorded.
    pub fn on_change(mut self, send: impl Fn(String) -> Action + 'static) -> Self {
        self.on_change = Some(Rc::new(send));
        self
    }
    /// Sent when the user clears the keys with Backspace or Delete.
    pub fn on_clear(mut self, action: Action) -> Self {
        self.on_clear = Some(action);
        self
    }
}
impl<Action> IntoView<Action> for ShortcutRecorder<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::ShortcutRecorder(self))
    }
}

/// Keys for a [`ShortcutRecorder`]: text such as `"Mod+K"`, or an `Option`
/// of it for keys that may be unset.
pub trait IntoKeys {
    /// The keys, if any.
    fn into_keys(self) -> Option<String>;
}
impl IntoKeys for &str {
    fn into_keys(self) -> Option<String> {
        Some(self.to_string())
    }
}
impl IntoKeys for String {
    fn into_keys(self) -> Option<String> {
        Some(self)
    }
}
impl IntoKeys for &String {
    fn into_keys(self) -> Option<String> {
        Some(self.clone())
    }
}
impl<T: IntoKeys> IntoKeys for Option<T> {
    fn into_keys(self) -> Option<String> {
        self.and_then(IntoKeys::into_keys)
    }
}
