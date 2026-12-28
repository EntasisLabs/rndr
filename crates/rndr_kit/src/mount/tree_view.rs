//! The outline tree: `rndr_ui`'s virtual tree, built from the view's nodes.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{Entity, Size, World};
use rndr_ui::tree::{NodeId, TreeNode as UiNode, TreeProps, VirtualTree};
use rndr_ui::{UiError, UiId};

use super::{join, Route, Tree};
use crate::element::Send;
use crate::element::{for_each_node, only_nodes, TreeNode, TreeNodeRef};

/// A node's id in its tree: its path below the tree, so a node keeps its
/// id, its row and its place in the open set while others come and go.
pub(crate) fn node_id(at: &str) -> NodeId {
    let mut hash = DefaultHasher::new();
    at.hash(&mut hash);
    NodeId(hash.finish())
}

/// Whether a branch is open, and the `open` the view last gave it.
#[derive(Clone, Copy)]
pub(super) struct Open {
    asked: bool,
    now: bool,
}

/// What a tree's events mean to the app.
#[derive(Clone)]
pub(crate) struct TreeRoute<A> {
    /// Each node's place in value order, and its path from the view's root.
    pub nodes: HashMap<NodeId, (usize, String)>,
    pub selected: Option<usize>,
    pub select: Option<Send<usize, Option<A>>>,
    pub activate: Option<Send<usize, Option<A>>>,
    pub moved: Option<Send<(usize, usize, crate::reorder::Place), Option<A>>>,
}

impl<A: Clone + 'static> Tree<A> {
    /// An outline at `path`. Branches the user opened stay open from one
    /// sync to the next; a branch whose `open` changed follows it.
    pub(super) fn tree_view(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        tree: TreeNode<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        if !tree.valid || !only_nodes(&tree.slots) || tree.label.trim().is_empty() || self.row {
            // A list row's tree would be rebuilt with every row: none there.
            return Err(UiError::InvalidProps);
        }
        let mut nodes = Vec::new();
        let mut expanded = Vec::new();
        let mut places = HashMap::new();
        let mut bad = false;
        for_each_node(&tree.slots, &mut |at, node, above| {
            let id = node_id(at);
            let full = join(path, at);
            let (label, icon, badge, enabled) = match &node {
                TreeNodeRef::Item(i) => (&i.label, i.icon, &i.badge, i.enabled),
                TreeNodeRef::Branch(b) => (&b.label, b.icon, &b.badge, b.enabled),
            };
            bad |= label.trim().is_empty();
            let mut row = UiNode::new(id.0, label.clone())
                .badge(badge.clone())
                .enabled(enabled);
            if let Some(icon) = icon {
                row = row.icon(icon);
            }
            if let Some(above) = above {
                row = row.child(node_id(above));
            }
            if let TreeNodeRef::Branch(branch) = &node {
                row = row.expandable(true);
                let was = self.old_open.remove(&full);
                let now = match was {
                    Some(was) if was.asked == branch.open => was.now,
                    _ => branch.open,
                };
                self.open.insert(
                    full.clone(),
                    Open {
                        asked: branch.open,
                        now,
                    },
                );
                if now {
                    expanded.push(id);
                }
            }
            places.insert(id, (places.len(), full));
            nodes.push(row);
        });
        if bad {
            return Err(UiError::InvalidProps);
        }
        let mut props = TreeProps::new(tree.label);
        if tree.on_move.is_some() {
            // Only a branch holds nodes; a TreeItem stays a leaf.
            props = props.with_reorder().nest_in_branches();
        }
        let handle = VirtualTree::mount(world, parent, id, props, &nodes, &expanded)?;
        if let Some(layout) = world.get_mut::<rndr_core::Layout>(handle.root) {
            layout.width = Size::Fill;
            layout.height = Size::Fill;
        }
        // The app's selection wins; the event it raises is not sent back.
        let wanted = tree
            .selected
            .and_then(|index| places.iter().find(|(_, (i, _))| *i == index))
            .map(|(id, _)| *id);
        if handle.selected(world) != wanted {
            let _ = handle.select(world, wanted);
        }
        let route = TreeRoute {
            nodes: places,
            selected: tree.selected,
            select: tree.on_select,
            activate: tree.on_activate,
            moved: tree.on_move,
        };
        self.routes.insert(handle.root, Route::Tree(route));
        Ok(handle.root)
    }

    /// The user opened or closed the branch at `path`.
    pub(crate) fn opened(&mut self, path: &str, now: bool) {
        if let Some(open) = self.open.get_mut(path) {
            open.now = now;
        }
    }
}
