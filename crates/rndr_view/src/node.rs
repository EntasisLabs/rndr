//! Typed view node. Adapters read this, not `serde_json::Value`.
//!
//! [`ViewNode`] is the hot-path input. A Grapheme host implements it for a
//! borrowed evaluated node (`prim`, `key`, scalar props, children) and passes
//! `&dyn ViewNode` to [`crate::ViewBindings::sync`]. [`NodeTree`] is the owned
//! form used by tests and the gallery example.

use std::borrow::Cow;

/// One scalar prop value.
///
/// `Text` is a borrowed string. Numbers and bools stay typed so a `Float` prop
/// does not round-trip through JSON.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropSlot<'a> {
    /// JSON null / unit.
    Unit,
    /// `Bool`.
    Bool(bool),
    /// `Int`.
    Int(i64),
    /// `Float`.
    Float(f64),
    /// `String` or `Text`.
    Text(&'a str),
}

impl PropSlot<'_> {
    /// Display form of a scalar. Strings are unquoted.
    pub fn display(&self) -> Cow<'_, str> {
        match self {
            Self::Unit => Cow::Borrowed(""),
            Self::Bool(true) => Cow::Borrowed("true"),
            Self::Bool(false) => Cow::Borrowed("false"),
            Self::Int(value) => Cow::Owned(value.to_string()),
            Self::Float(value) => Cow::Owned(format_float(*value)),
            Self::Text(value) => Cow::Borrowed(value),
        }
    }
}

pub(crate) fn format_float(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

/// A node an adapter can project.
///
/// Implement this for a borrowed evaluated tree. `prop` and `for_props` borrow
/// from `self`, so a string intern table can hand out `&str` without copying.
pub trait ViewNode {
    /// Element name (`Card`, `Switch`, …).
    fn kind(&self) -> &str;
    /// Stable identity under the current projection. Empty is rejected.
    fn key(&self) -> &str;
    /// Prop `name`, when the node has one.
    fn prop<'a>(&'a self, name: &str) -> Option<PropSlot<'a>>;
    /// Visit each prop in insertion order.
    fn for_props<'a>(&'a self, visit: &mut dyn FnMut(&str, PropSlot<'a>));
    /// Child count in source order.
    fn child_count(&self) -> usize;
    /// Visit child `index` when it exists.
    fn with_child(&self, index: usize, visit: &mut dyn FnMut(&dyn ViewNode));
}

/// Owned prop stored on a [`NodeTree`].
#[derive(Debug, Clone, PartialEq)]
pub enum OwnedProp {
    /// Unit.
    Unit,
    /// `Bool`.
    Bool(bool),
    /// `Int`.
    Int(i64),
    /// `Float`.
    Float(f64),
    /// `String` or `Text`.
    Text(String),
}

impl OwnedProp {
    fn slot(&self) -> PropSlot<'_> {
        match self {
            Self::Unit => PropSlot::Unit,
            Self::Bool(value) => PropSlot::Bool(*value),
            Self::Int(value) => PropSlot::Int(*value),
            Self::Float(value) => PropSlot::Float(*value),
            Self::Text(value) => PropSlot::Text(value),
        }
    }
}

impl From<bool> for OwnedProp {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for OwnedProp {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for OwnedProp {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for OwnedProp {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for OwnedProp {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

/// Owned tree of [`ViewNode`]s.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeTree {
    /// Element name.
    pub kind: String,
    /// Stable key.
    pub key: String,
    /// Props in insertion order.
    pub props: Vec<(String, OwnedProp)>,
    /// Children in source order.
    pub children: Vec<NodeTree>,
}

impl NodeTree {
    /// A node with no props and no children.
    pub fn new(kind: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            key: key.into(),
            props: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Append a prop. Later props with the same name hide earlier ones on lookup.
    pub fn prop(mut self, name: impl Into<String>, value: impl Into<OwnedProp>) -> Self {
        self.props.push((name.into(), value.into()));
        self
    }

    /// Append a child.
    pub fn child(mut self, child: NodeTree) -> Self {
        self.children.push(child);
        self
    }
}

impl ViewNode for NodeTree {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn key(&self) -> &str {
        &self.key
    }

    fn prop<'a>(&'a self, name: &str) -> Option<PropSlot<'a>> {
        self.props
            .iter()
            .rev()
            .find(|(prop, _)| prop == name)
            .map(|(_, value)| value.slot())
    }

    fn for_props<'a>(&'a self, visit: &mut dyn FnMut(&str, PropSlot<'a>)) {
        for (name, value) in &self.props {
            visit(name, value.slot());
        }
    }

    fn child_count(&self) -> usize {
        self.children.len()
    }

    fn with_child(&self, index: usize, visit: &mut dyn FnMut(&dyn ViewNode)) {
        if let Some(child) = self.children.get(index) {
            visit(child);
        }
    }
}
