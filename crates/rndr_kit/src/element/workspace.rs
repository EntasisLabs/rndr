//! `Workspace`: documents in tabbed panes the user splits and rearranges.

use std::rc::Rc;

use rndr_core::{Icon, Items, Justify, Size};

use super::{Element, IntoText, Send, Stack};
use crate::tree::{Content, FromKey, IntoKey, IntoView, Key, Rows, Slot, View};

/// Open documents, each a tab, in panes the user arranges: dragging a tab
/// onto a pane's edge splits it, onto another tab bar moves it there, and
/// along its own bar reorders it. The sashes between panes resize them. It
/// fills the space it is given.
///
/// Each child is a [`Document`], usually from a keyed `for`. The app owns
/// which documents are open; the workspace owns where each one is. A new
/// document opens beside the one shown and is shown; one that leaves the
/// view closes, and an emptied pane folds away. A document keeps its
/// content, and the state in it, when the user moves it to another pane.
///
/// `selected` and `on_select` speak in the documents' keys, like a
/// [`List`](crate::List)'s. `selected` is followed when it changes; the
/// user's choice holds in between. With `on_close`, each tab has a close
/// button, and Ctrl+W (Cmd+W on macOS) or Delete closes the focused one:
/// the app hears the key and closes the document by leaving it out, after
/// saving it, say. Without it, tabs can't be closed.
///
/// With no documents it shows nothing; put a placeholder beside it.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Show(u32), Close(u32) }
///
/// #[view]
/// fn editor(files: &[(u32, &'static str)], shown: Option<u32>) -> View<Act> {
///     Workspace {
///         selected: shown,
///         on_select: Show,
///         on_close: Close,
///         rows: for (id, name) in files {
///             Document {
///                 key: *id,
///                 label: *name,
///                 body: Text("Contents of {name}"),
///             }
///         }
///     }
/// }
/// # let _ = editor(&[(1, "main.rs")], Some(1));
/// ```
#[derive(Clone)]
pub struct Workspace<Action> {
    pub(crate) label: String,
    pub(crate) selected: Option<Key>,
    pub(crate) on_select: Option<Send<Key, Option<Action>>>,
    pub(crate) on_close: Option<Send<Key, Option<Action>>>,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for Workspace<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Workspace<Action> {
    /// No documents yet, named "Documents" for assistive tech.
    pub fn new() -> Self {
        Self {
            label: "Documents".into(),
            selected: None,
            on_select: None,
            on_close: None,
            slots: Vec::new(),
        }
    }
    /// The name assistive tech gives the workspace.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// The key of the document the app shows. The workspace shows it, in
    /// its pane, each time it changes.
    pub fn selected<K: IntoKey>(mut self, key: Option<K>) -> Self {
        self.selected = key.map(IntoKey::into_key);
        self
    }
    /// Sent with a document's key when the user shows it, by picking its
    /// tab or moving to its pane.
    pub fn on_select<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// Sent with a document's key when the user asks to close it. It stays
    /// open until the view leaves it out.
    pub fn on_close<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
        self.on_close = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
        self
    }
    /// Append a [`Document`] under a name that is unique in this
    /// workspace, which is also its key.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a [`Document`] when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append keyed [`Document`]s.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        self.slots.push(Slot {
            name,
            content: Content::Rows(rows),
        });
        self
    }
}
impl<Action> IntoView<Action> for Workspace<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Workspace(self))
    }
}

/// One open document of a [`Workspace`]: its tab's label, and what its
/// pane shows when it is selected, top to bottom.
#[derive(Clone)]
pub struct Document<Action> {
    pub(crate) label: String,
    pub(crate) icon: Option<Icon>,
    pub(crate) dirty: bool,
    pub(crate) stack: Stack<Action>,
}
impl<Action> Default for Document<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> Document<Action> {
    /// A document with no label yet, whose content fills its pane.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            icon: None,
            dirty: false,
            stack: Stack {
                gap: 0.0,     // design-lint: No spacing until the app sets a prop.
                padding: 0.0, // design-lint: No spacing until the app sets a prop.
                align: Items::default(),
                justify: Justify::default(),
                width: Size::Fill,
                height: Size::Fill,
                instant: false,
                style: crate::style::Style::new(),
                slots: Vec::new(),
            },
        }
    }
    /// What its tab says.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// A glyph before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Marks the tab as having unsaved changes, for the eye and for
    /// assistive tech.
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }
    /// Space between children, in points.
    pub fn gap(mut self, points: f32) -> Self {
        self.stack.gap = points;
        self
    }
    /// Space inside the pane's edges, in points.
    pub fn padding(mut self, points: f32) -> Self {
        self.stack.padding = points;
        self
    }
    /// Append a child under a name that is unique in this document.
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
impl<Action> IntoView<Action> for Document<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::Document(self))
    }
}
