//! Edits expressed as data, applied all-or-nothing.

use crate::error::{invalid, Result};
use crate::schema::{Document, Node};
use crate::validate::validate_document;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Inserts the node at the front of the paint order, or replaces the
    /// node with the same id in place.
    PutNode {
        node: Box<Node>,
    },
    /// Removes the node and all of its descendants.
    RemoveNode {
        id: String,
    },
    /// Sets the paint order; `ids` lists every node exactly once.
    Reorder {
        ids: Vec<String>,
    },
    SetBackground {
        color: String,
    },
    Rename {
        title: String,
    },
    Pin {
        pinned: bool,
    },
    /// Sets the board's pages (see [`crate::pages`]): adds, renames and
    /// reorders them. A page left out is removed with everything on it. A
    /// scene with pages keeps at least one.
    SetPages {
        pages: Vec<crate::schema::Page>,
    },
}

impl Operation {
    pub fn put(node: Node) -> Self {
        Operation::PutNode {
            node: Box::new(node),
        }
    }

    pub fn remove(id: impl Into<String>) -> Self {
        Operation::RemoveNode { id: id.into() }
    }
}

/// A labelled batch of operations made against a known revision. Its id
/// makes retries idempotent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Transaction {
    pub id: String,
    pub expected_revision: u64,
    /// Undo-menu label, for example "Move".
    pub label: String,
    pub operations: Vec<Operation>,
}

/// An undo, or a redo when `redo` is set, against a known revision. Like a
/// transaction, its id makes retries idempotent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HistoryRequest {
    pub id: String,
    pub expected_revision: u64,
    pub redo: bool,
}

pub const MAX_OPERATIONS: usize = 1000;

/// Applies `ops` to a copy of `doc` and validates the result. The revision
/// and timestamps are left for the caller to advance.
pub fn apply_operations(doc: &Document, ops: &[Operation]) -> Result<Document> {
    let next = preview_operations(doc, ops)?;
    validate_document(&next)?;
    Ok(next)
}

/// [`apply_operations`] without validating the result, for drafts and
/// previews drawn while a gesture is in progress, where validating the whole
/// scene every frame would cost more than the frame. Operations that do not
/// apply (an unknown node to remove, a partial reorder) still fail. The
/// result carries no authority: saving it goes through a store, which
/// validates.
pub fn preview_operations(doc: &Document, ops: &[Operation]) -> Result<Document> {
    if ops.is_empty() || ops.len() > MAX_OPERATIONS {
        return Err(invalid("transaction must contain 1-1000 operations"));
    }
    let mut next = doc.clone();
    let mut cascaded = BTreeSet::new();
    // Positions by id, rebuilt after removals and reorders.
    let positions = |nodes: &[crate::schema::Node]| -> std::collections::HashMap<String, usize> {
        nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect()
    };
    let mut at = positions(&next.scene.nodes);
    for op in ops {
        match op {
            Operation::PutNode { node } => match at.get(&node.id) {
                Some(&i) => next.scene.nodes[i] = (**node).clone(),
                None => {
                    at.insert(node.id.clone(), next.scene.nodes.len());
                    next.scene.nodes.push((**node).clone());
                }
            },
            Operation::RemoveNode { id } => {
                if !at.contains_key(id) {
                    // Explicit removals of descendants already cascaded away
                    // are accepted; a target that never existed is not.
                    if cascaded.contains(id) {
                        continue;
                    }
                    return Err(invalid("removed node does not exist"));
                }
                let removed = crate::geometry::descendants(&next.scene.nodes, [id.as_str()]);
                cascaded.extend(removed.iter().filter(|t| *t != id).cloned());
                next.scene.nodes.retain(|node| !removed.contains(&node.id));
                at = positions(&next.scene.nodes);
            }
            Operation::Reorder { ids } => {
                let mut by_id: BTreeMap<_, _> = next
                    .scene
                    .nodes
                    .drain(..)
                    .map(|n| (n.id.clone(), n))
                    .collect();
                if ids.len() != by_id.len() {
                    return Err(invalid("reorder must include every node"));
                }
                for id in ids {
                    next.scene.nodes.push(
                        by_id
                            .remove(id)
                            .ok_or_else(|| invalid("reorder contains duplicate or unknown id"))?,
                    );
                }
                at = positions(&next.scene.nodes);
            }
            Operation::SetBackground { color } => next.scene.background = color.clone(),
            Operation::Rename { title } => next.title = title.clone(),
            Operation::Pin { pinned } => next.pinned = *pinned,
            Operation::SetPages { pages } => {
                if pages.is_empty() && !next.scene.pages.is_empty() {
                    return Err(invalid("a scene with pages keeps at least one"));
                }
                let kept: BTreeSet<&str> = pages.iter().map(|p| p.id.as_str()).collect();
                let removed: BTreeSet<&str> = next
                    .scene
                    .pages
                    .iter()
                    .map(|p| p.id.as_str())
                    .filter(|id| !kept.contains(id))
                    .collect();
                let gone =
                    crate::pages::nodes_on_removed(&next.scene.pages, &next.scene.nodes, &removed);
                // Roots on the old first page name no page; when that page
                // stays but is no longer first, they name it.
                let old_first = next.scene.pages.first().map(|p| p.id.clone());
                let new_first = pages.first().map(|p| p.id.as_str());
                if let Some(old_first) = old_first.filter(|f| Some(f.as_str()) != new_first) {
                    if kept.contains(old_first.as_str()) {
                        for node in next
                            .scene
                            .nodes
                            .iter_mut()
                            .filter(|n| n.parent_id.is_none() && n.page.is_none())
                        {
                            node.page = Some(old_first.clone());
                        }
                    }
                }
                cascaded.extend(gone.iter().cloned());
                next.scene.nodes.retain(|n| !gone.contains(&n.id));
                next.scene.pages = pages.clone();
                at = positions(&next.scene.nodes);
            }
        }
    }
    Ok(next)
}
