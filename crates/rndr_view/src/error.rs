//! Fixable projection diagnostics. Adapters record these and keep going when a
//! value can be corrected. They return [`ViewError`] when a widget cannot be
//! mounted.

use crate::node::ViewNode;

/// One clear, fixable problem with a node or a prop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Element name (`Card`, `Switch`, …).
    pub element: String,
    /// Node key.
    pub key: String,
    /// Prop name, when the problem is a prop.
    pub prop: Option<String>,
    /// What to change.
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.prop {
            Some(prop) => write!(
                f,
                "{} key '{}': prop '{prop}': {}",
                self.element, self.key, self.message
            ),
            None => write!(f, "{} key '{}': {}", self.element, self.key, self.message),
        }
    }
}

/// A node that could not be projected or updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewError {
    /// The diagnostic a host can show.
    pub diagnostic: Diagnostic,
}

impl ViewError {
    pub(crate) fn at(node: &dyn ViewNode, prop: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            diagnostic: Diagnostic {
                element: node.kind().to_string(),
                key: node.key().to_string(),
                prop: prop.map(str::to_string),
                message: message.into(),
            },
        }
    }

    pub(crate) fn plain(element: &str, key: &str, message: impl Into<String>) -> Self {
        Self {
            diagnostic: Diagnostic {
                element: element.to_string(),
                key: key.to_string(),
                prop: None,
                message: message.into(),
            },
        }
    }
}

impl std::fmt::Display for ViewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.diagnostic)
    }
}

impl std::error::Error for ViewError {}
