//! `Tree`, its `TreeBranch`es and their `TreeItem`s.

use std::any::Any;
use std::rc::Rc;

use rndr_core::Icon;

use super::{Element, IntoText, Send};
use crate::reorder::{Place, TreeMove};
use crate::tree::{Content, IntoView, Rows, Slot, View};

/// An outline the user opens and closes: files and folders, say. Each
/// node is a [`TreeItem`], or a [`TreeBranch`] that holds more of them, and
/// has a label and a value; `selected`, `on_select` and `on_activate`
/// speak in those values, like [`super::Sidebar`]. Every value has to be
/// of one type, the one `selected` has: a bare `2` is an `i32`. It fills the room it is
/// given and scrolls, and only the rows on screen are built.
///
/// The arrow keys move between rows; Right and Left open and close
/// branches, and a click on a branch's disclosure does too. The tree
/// remembers which are open. A branch's `open` says
/// how it starts, and changing it opens or closes it.
///
/// With `on_move`, the user drags nodes before, after or into a branch, or
/// moves the focused one with Alt and the arrows, and the tree sends a
/// [`TreeMove`] for `handle` to apply to the app's own data.
///
/// ```
/// # use rndr_kit::{view, View};
/// #[derive(Clone)]
/// enum Act { Show(i32), Edit(i32) }
///
/// #[view]
/// fn files(now: i32) -> View<Act> {
///     Tree {
///         label: "Files",
///         selected: now,
///         on_select: Show,
///         on_activate: Edit,
///         src: TreeBranch {
///             label: "src",
///             value: 1,
///             open: true,
///             main: TreeItem("main.rs", value = 2, icon = File),
///         },
///         readme: TreeItem("README.md", value = 3, icon = File),
///     }
/// }
/// assert!(matches!(files(2).press("readme"), Some(Act::Show(3))));
/// ```
pub struct Tree<Action, T> {
    label: String,
    selected: Option<T>,
    on_select: Option<Send<T, Action>>,
    on_activate: Option<Send<T, Action>>,
    on_move: Option<Send<TreeMove<T>, Action>>,
    slots: Vec<Slot<Action>>,
}
impl<Action, T> Default for Tree<Action, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action, T> Tree<Action, T> {
    /// An empty tree. It needs a label.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            selected: None,
            on_select: None,
            on_activate: None,
            on_move: None,
            slots: Vec::new(),
        }
    }
    /// What assistive tech calls it. It is not drawn.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// The value of the node the app shows as selected. Another value
    /// selects none.
    pub fn selected(mut self, value: impl Into<Option<T>>) -> Self {
        self.selected = value.into();
        self
    }
    /// Sent with the value of the node the user selected, with a click or
    /// with Space once the arrow keys moved to it. Selecting the selected
    /// node sends nothing.
    pub fn on_select(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_select = Some(Rc::new(send));
        self
    }
    /// Sent with the value of the node the user pressed Enter on.
    pub fn on_activate(mut self, send: impl Fn(T) -> Action + 'static) -> Self {
        self.on_activate = Some(Rc::new(send));
        self
    }
    /// Lets the user drag nodes, and sends where one went. Alt+Up and
    /// Alt+Down move the focused node past its neighbour, Alt+Right into
    /// the branch above it and Alt+Left out of its branch. Nothing moves
    /// until `handle` changes the nodes.
    pub fn on_move(mut self, send: impl Fn(TreeMove<T>) -> Action + 'static) -> Self {
        self.on_move = Some(Rc::new(send));
        self
    }
    /// Append a node under a name that is unique among its siblings.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a node when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append a keyed `for` of nodes.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        let content = Content::Rows(rows);
        self.slots.push(Slot { name, content });
        self
    }
}
impl<Action: 'static, T: Clone + PartialEq + 'static> IntoView<Action> for Tree<Action, T> {
    fn into_view(self) -> View<Action> {
        let mut values = Vec::new();
        let mut valid = true;
        for_each_node(&self.slots, &mut |_, node, _| {
            let value = node.value().and_then(|v| v.downcast_ref::<T>());
            valid &= value.is_some();
            values.push(value.cloned());
        });
        let selected = self
            .selected
            .and_then(|now| values.iter().position(|v| v.as_ref() == Some(&now)));
        let values = Rc::new(values);
        let by_index = |send: Option<Send<T, Action>>| {
            let values = values.clone();
            send.map(|send| -> Send<usize, Option<Action>> {
                Rc::new(move |index| values.get(index).cloned().flatten().map(&*send))
            })
        };
        let on_move = self
            .on_move
            .map(|send| -> Send<(usize, usize, Place), Option<Action>> {
                let values = values.clone();
                Rc::new(move |(from, to, place)| {
                    let value = values.get(from).cloned().flatten()?;
                    let target = values.get(to).cloned().flatten()?;
                    Some(send(TreeMove {
                        value,
                        target,
                        place,
                    }))
                })
            });
        View::new(Element::Tree(TreeNode {
            label: self.label,
            selected,
            on_select: by_index(self.on_select),
            on_activate: by_index(self.on_activate),
            on_move,
            valid,
            slots: self.slots,
        }))
    }
}

/// A [`Tree`] once its values are put away: nodes by place, in the order
/// [`for_each_node`] visits them.
#[derive(Clone)]
pub(crate) struct TreeNode<Action> {
    pub label: String,
    pub selected: Option<usize>,
    pub on_select: Option<Send<usize, Option<Action>>>,
    pub on_activate: Option<Send<usize, Option<Action>>>,
    /// Sent with the moved node's place in value order, its target's, and
    /// where it went.
    pub on_move: Option<Send<(usize, usize, Place), Option<Action>>>,
    /// Every node has a value of the tree's type.
    pub valid: bool,
    pub slots: Vec<Slot<Action>>,
}

/// A node of a tree, whichever kind.
pub(crate) enum Node<'a, Action> {
    Item(&'a TreeItem),
    Branch(&'a TreeBranch<Action>),
}
impl<Action> Node<'_, Action> {
    pub fn value(&self) -> Option<&Rc<dyn Any>> {
        match self {
            Node::Item(item) => item.value.as_ref(),
            Node::Branch(branch) => branch.value.as_ref(),
        }
    }
}

/// What [`for_each_node`] calls with each node, its path, and its branch's.
pub(crate) type Visit<'v, Action> = dyn FnMut(&str, Node<'_, Action>, Option<&str>) + 'v;

/// Visit every node in `slots`, branches before what they hold, with its
/// path below the tree and the path of the branch it is in. Anything else
/// is skipped: [`only_nodes`] refuses it.
pub(crate) fn for_each_node<Action>(slots: &[Slot<Action>], visit: &mut Visit<'_, Action>) {
    fn walk<Action>(slots: &[Slot<Action>], base: Option<&str>, visit: &mut Visit<'_, Action>) {
        let join = |name: &str| match base {
            None => name.to_string(),
            Some(base) => format!("{base}/{name}"),
        };
        let mut one = |view: &View<Action>, at: String| match &view.element {
            Element::TreeItem(item) => visit(&at, Node::Item(item), base),
            Element::TreeBranch(branch) => {
                visit(&at, Node::Branch(branch), base);
                walk(&branch.slots, Some(&at), visit);
            }
            _ => {}
        };
        for slot in slots {
            let at = join(slot.name);
            match &slot.content {
                Content::One(view) => one(view, at),
                Content::Rows(rows) => {
                    for (key, view) in &rows.list {
                        one(view, format!("{at}/{key}"));
                    }
                }
            }
        }
    }
    walk(slots, None, visit);
}

/// Whether everything in `slots`, all the way down, is a tree node.
pub(crate) fn only_nodes<Action>(slots: &[Slot<Action>]) -> bool {
    let node = |view: &View<Action>| match &view.element {
        Element::TreeItem(_) => true,
        Element::TreeBranch(branch) => only_nodes(&branch.slots),
        _ => false,
    };
    slots.iter().all(|slot| match &slot.content {
        Content::One(view) => node(view),
        Content::Rows(rows) => rows.list.iter().all(|(_, view)| node(view)),
    })
}

/// A node of a [`Tree`] with no nodes in it: a label, maybe an icon and a
/// badge, and the value the tree selects it by.
#[derive(Clone)]
pub struct TreeItem {
    pub(crate) label: String,
    pub(crate) value: Option<Rc<dyn Any>>,
    pub(crate) icon: Option<Icon>,
    pub(crate) badge: String,
    pub(crate) enabled: bool,
}
impl TreeItem {
    /// A node that says `label`.
    pub fn new(label: impl IntoText) -> Self {
        Self {
            label: label.into_text(),
            value: None,
            icon: None,
            badge: String::new(),
            enabled: true,
        }
    }
    /// What [`Tree`] selects it by: the same type as its own.
    pub fn value<T: 'static>(mut self, value: T) -> Self {
        self.value = Some(Rc::new(value));
        self
    }
    /// The glyph before its label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Short text at the end of its row, such as a count.
    pub fn badge(mut self, text: impl IntoText) -> Self {
        self.badge = text.into_text();
        self
    }
    /// A disabled node shows but can't be selected or activated.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}
impl<Action> IntoView<Action> for TreeItem {
    fn into_view(self) -> View<Action> {
        View::new(Element::TreeItem(self))
    }
}

/// A node of a [`Tree`] that holds more nodes, which show while it is open.
/// It is selected by its value like any node.
#[derive(Clone)]
pub struct TreeBranch<Action> {
    pub(crate) label: String,
    pub(crate) value: Option<Rc<dyn Any>>,
    pub(crate) icon: Option<Icon>,
    pub(crate) badge: String,
    pub(crate) enabled: bool,
    pub(crate) open: bool,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Default for TreeBranch<Action> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Action> TreeBranch<Action> {
    /// A closed branch with no label or nodes yet.
    pub fn new() -> Self {
        Self {
            label: String::new(),
            value: None,
            icon: None,
            badge: String::new(),
            enabled: true,
            open: false,
            slots: Vec::new(),
        }
    }
    /// What its row says.
    pub fn label(mut self, label: impl IntoText) -> Self {
        self.label = label.into_text();
        self
    }
    /// What [`Tree`] selects it by: the same type as the other nodes'.
    pub fn value<T: 'static>(mut self, value: T) -> Self {
        self.value = Some(Rc::new(value));
        self
    }
    /// The glyph before its label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Short text at the end of its row, such as a count.
    pub fn badge(mut self, text: impl IntoText) -> Self {
        self.badge = text.into_text();
        self
    }
    /// A disabled branch shows, and opens, but can't be selected; nor can
    /// anything in it.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Whether it starts open. The user opens and closes it after that,
    /// and the tree remembers; a new value from the app opens or closes it.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    /// Append a node under a name that is unique in this branch.
    pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
        let content = Content::One(Box::new(view.into_view()));
        self.slots.push(Slot { name, content });
        self
    }
    /// Append a node when there is one.
    pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
        match view {
            Some(view) => self.child(name, view),
            None => self,
        }
    }
    /// Append a keyed `for` of nodes.
    pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
        let content = Content::Rows(rows);
        self.slots.push(Slot { name, content });
        self
    }
}
impl<Action> IntoView<Action> for TreeBranch<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::TreeBranch(self))
    }
}
