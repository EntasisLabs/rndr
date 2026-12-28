//! A [`List`](crate::List) on rndr_ui's virtual list. Its rows are described
//! with the rest of the view, but only the rows in view are mounted: each
//! one by its own small [`Tree`] when the list realizes it during layout.

use std::collections::HashMap;
use std::rc::Rc;

use rndr_core::{Entity, Parent, World};
use rndr_ui::collections::{Item, ItemId, RowSlot};

use crate::mount::{Problem, Route, Tree};
use crate::tree::{Key, View};

/// Every mounted list of one action type, by its root.
pub(crate) struct Lists<A> {
    pub states: HashMap<Entity, ListState<A>>,
    /// A list being mounted for the first time, under this parent, before
    /// rndr_ui has handed back its root.
    pub pending: Option<(Entity, ListState<A>)>,
    /// Bumped whenever any list is described again.
    pub generation: u64,
}
impl<A> Default for Lists<A> {
    fn default() -> Self {
        Self {
            states: HashMap::new(),
            pending: None,
            generation: 0,
        }
    }
}

pub(crate) struct ListState<A> {
    /// Where the rows are in the view: the list's path and its `for`'s name.
    pub path: String,
    pub rows: HashMap<ItemId, (Key, View<A>)>,
    pub generation: u64,
    pub realized: HashMap<ItemId, Realized<A>>,
}

pub(crate) struct Realized<A> {
    /// The row itself, which selects and is focused.
    pub root: Entity,
    /// What the row shows; rndr_ui replaces it when the row is recycled.
    pub content: Entity,
    pub key: Key,
    pub generation: u64,
    pub tree: Tree<A>,
}

impl<A: 'static> ListState<A> {
    pub fn new(path: String, rows: HashMap<ItemId, (Key, View<A>)>, generation: u64) -> Self {
        Self {
            path,
            rows,
            generation,
            realized: HashMap::new(),
        }
    }

    /// The realized row at `rest`, a key and maybe a path inside its row.
    fn find(&self, world: &World, rest: &str) -> Option<Entity> {
        self.realized.values().find_map(|row| {
            if !world.is_alive(row.content) {
                return None;
            }
            let after = rest.strip_prefix(row.key.to_string().as_str())?;
            match after.strip_prefix('/') {
                Some(inner) => row.tree.entity(inner),
                None if after.is_empty() => Some(row.root),
                None => None,
            }
        })
    }
}

/// A key's id in rndr_ui. Two keys that hash alike are refused as a repeat.
pub(crate) fn item_id(key: &Key) -> ItemId {
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(key, &mut hash);
    ItemId(std::hash::Hasher::finish(&hash))
}

/// The rows rndr_ui shows: one per key, named by what the row says.
pub(crate) fn items(rows: &[(Key, ItemId, String)]) -> Vec<Item> {
    rows.iter()
        .map(|(key, id, spoken)| {
            let name = if spoken.is_empty() {
                key.to_string()
            } else {
                spoken.clone()
            };
            Item {
                id: *id,
                name,
                enabled: true,
            }
        })
        .collect()
}

/// rndr_ui's row callback: put row `item` on screen, or bring it up to date.
pub(crate) fn compose<A: Clone + 'static>(world: &mut World, slot: RowSlot, item: &Item) {
    let Some(mut lists) = world.local_mut::<Lists<A>>().map(std::mem::take) else {
        return;
    };
    if let Some(root) = owner(world, &mut lists, slot.root) {
        let state = lists
            .states
            .get_mut(&root)
            .expect("owner returns a known list");
        if let Some((key, view)) = state.rows.get(&item.id).cloned() {
            let stale = state
                .realized
                .get(&item.id)
                .is_none_or(|row| row.content != slot.content);
            if stale {
                let row = Realized {
                    root: slot.root,
                    content: slot.content,
                    key: key.clone(),
                    generation: state.generation.wrapping_sub(1),
                    tree: Tree::row(),
                };
                state.realized.insert(item.id, row);
            }
            let row = state.realized.get_mut(&item.id).expect("inserted above");
            if row.generation != state.generation {
                row.key = key;
                row.generation = state.generation;
                row.tree.sync(world, slot.content, view);
            }
        }
    }
    // A list inside a row registers itself while the row is synced.
    if let Some(nested) = world.local_mut::<Lists<A>>().map(std::mem::take) {
        lists.states.extend(nested.states);
        lists.pending = lists.pending.or(nested.pending);
    }
    world.insert_local(lists);
}

/// The list that row `row` belongs to, adopting a pending one on its first
/// realization.
fn owner<A>(world: &World, lists: &mut Lists<A>, row: Entity) -> Option<Entity> {
    let mut at = row;
    for _ in 0..16 {
        if lists.states.contains_key(&at) {
            return Some(at);
        }
        let parent = world.get::<Parent>(at)?.entity;
        if lists.pending.as_ref().is_some_and(|(p, _)| *p == parent) {
            let (_, state) = lists.pending.take().expect("checked above");
            lists.states.insert(at, state);
            return Some(at);
        }
        at = parent;
    }
    None
}

/// The key of row `id` in the list whose root is `root`.
pub(crate) fn key<A: 'static>(world: &World, root: Entity, id: ItemId) -> Option<Key> {
    let state = world.local::<Lists<A>>()?.states.get(&root)?;
    state.rows.get(&id).map(|(key, _)| key.clone())
}

/// Every route inside realized rows.
pub(crate) fn routes<A: Clone + 'static>(world: &World) -> HashMap<Entity, Route<A>> {
    let mut out = HashMap::new();
    if let Some(lists) = world.local::<Lists<A>>() {
        for row in lists.states.values().flat_map(|s| s.realized.values()) {
            if world.is_alive(row.content) {
                out.extend(row.tree.routes.iter().map(|(e, r)| (*e, r.clone())));
            }
        }
    }
    out
}

/// The entity at `path` inside a realized row.
pub(crate) fn entity<A: 'static>(world: &World, path: &str) -> Option<Entity> {
    let lists = world.local::<Lists<A>>()?;
    lists.states.values().find_map(|state| {
        let rest = path.strip_prefix(state.path.as_str())?.strip_prefix('/')?;
        state.find(world, rest)
    })
}

/// Paths of every realized row and what is in it.
pub(crate) fn paths<A: 'static>(world: &World) -> Vec<String> {
    let mut out = Vec::new();
    let Some(lists) = world.local::<Lists<A>>() else {
        return out;
    };
    for state in lists.states.values() {
        for row in state
            .realized
            .values()
            .filter(|r| world.is_alive(r.content))
        {
            let base = format!("{}/{}", state.path, row.key);
            out.push(base.clone());
            out.extend(
                row.tree
                    .paths()
                    .filter(|p| !p.is_empty())
                    .map(|p| format!("{base}/{p}")),
            );
        }
    }
    out
}

/// What rows could not mount, with their full paths.
pub(crate) fn problems<A: 'static>(world: &World) -> Vec<Problem> {
    let mut out = Vec::new();
    let Some(lists) = world.local::<Lists<A>>() else {
        return out;
    };
    for state in lists.states.values() {
        for row in state
            .realized
            .values()
            .filter(|r| world.is_alive(r.content))
        {
            for problem in &row.tree.problems {
                let mut path = format!("{}/{}", state.path, row.key);
                if !problem.path.is_empty() {
                    path = format!("{path}/{}", problem.path);
                }
                out.push(Problem {
                    path,
                    error: problem.error,
                });
            }
        }
    }
    out
}

/// What a list sends, and what it showed when the event happened.
pub(crate) struct ListRoute<A> {
    pub select: Option<crate::element::Send<Key, Option<A>>>,
    pub activate: Option<crate::element::Send<Key, Option<A>>>,
    /// The selection the app gave; rndr_ui reports it back when it is set.
    pub selected: Option<ItemId>,
    /// A table's rows by id. A list looks its keys up in [`Lists`].
    pub keys: Option<Rc<HashMap<ItemId, Key>>>,
    /// A list's rows in order, and what a move sends: the moved key, the
    /// target's, where, and its positions before and after.
    pub moved: Option<(Rc<Vec<ItemId>>, MoveSend<A>)>,
}

pub(crate) type MoveSend<A> =
    crate::element::Send<(Key, Key, crate::reorder::Place, usize, usize), Option<A>>;
impl<A> Clone for ListRoute<A> {
    fn clone(&self) -> Self {
        Self {
            select: self.select.clone(),
            activate: self.activate.clone(),
            selected: self.selected,
            keys: self.keys.clone(),
            moved: self.moved.clone(),
        }
    }
}
