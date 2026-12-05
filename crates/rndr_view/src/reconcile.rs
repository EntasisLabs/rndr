//! Reconcile a [`ViewNode`] tree onto mounted widgets.

use std::collections::{HashMap, HashSet};

use rndr_core::{despawn, Children, Entity, Parent, World};
use rndr_ui::controls::HostIntent;

use crate::ctx::ProjectCtx;
use crate::error::{Diagnostic, ViewError};
use crate::events::RoutedEvent;
use crate::node::ViewNode;
use crate::{adapters, ElementAdapter};

/// One mounted element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// Node key.
    pub key: String,
    /// Element name.
    pub kind: String,
    /// Widget root.
    pub root: Entity,
    /// Child slot. Equal to `root` for leaves and for [`crate`] elements whose children sit on the root.
    pub content: Entity,
}

/// Mounted keys, stable [`rndr_ui::UiId`]s, and diagnostics for one host slot.
pub struct ViewBindings {
    entries: HashMap<String, Binding>,
    ids: HashMap<String, u64>,
    next_id: u64,
    commands: HashMap<String, u64>,
    diagnostics: Vec<Diagnostic>,
}

impl Default for ViewBindings {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewBindings {
    /// Empty bindings. The first id issued is 1.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            ids: HashMap::new(),
            next_id: 1,
            commands: HashMap::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Command token placed on the `Button` at `key`.
    ///
    /// The host still matches a click by the button entity. The token is what
    /// [`rndr_ui::controls::host_intent`] reads back from the action intent.
    pub fn set_command(&mut self, key: impl Into<String>, token: u64) {
        self.commands.insert(key.into(), token);
    }

    /// Warnings from the latest [`Self::sync`]. Fatal errors are returned and also listed here.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Binding for `key`, when this set mounted it.
    pub fn get(&self, key: &str) -> Option<&Binding> {
        self.entries.get(key)
    }

    /// Project or update `node` under `parent`, then drop keys that disappeared.
    ///
    /// Install [`rndr_ui::UiPlugin`] before the first sync so styles, switches,
    /// and sliders run. The same key and kind updates in place. A kind change
    /// evicts the old widget and projects a new one.
    pub fn sync(
        &mut self,
        world: &mut World,
        parent: Entity,
        node: &dyn ViewNode,
    ) -> Result<Entity, ViewError> {
        self.diagnostics.clear();
        let mut seen = HashSet::new();
        let root = self.sync_node(world, parent, node, &mut seen);
        if let Err(err) = &root {
            self.diagnostics.push(err.diagnostic.clone());
            return root;
        }
        self.evict_unseen(world, &seen);
        root
    }

    fn sync_node(
        &mut self,
        world: &mut World,
        parent: Entity,
        node: &dyn ViewNode,
        seen: &mut HashSet<String>,
    ) -> Result<Entity, ViewError> {
        let key = node.key().to_string();
        if key.is_empty() {
            return Err(ViewError::plain(node.kind(), "", "the node key is empty"));
        }
        if !seen.insert(key.clone()) {
            return Err(ViewError::plain(
                node.kind(),
                &key,
                format!("key '{key}' is used more than once in this tree"),
            ));
        }
        let kind = node.kind().to_string();
        let Some(adapter) = adapters().get(&kind) else {
            let names = adapters()
                .iter()
                .map(|adapter| adapter.catalog.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ViewError::plain(
                &kind,
                &key,
                format!(
                    "unknown element '{kind}' in catalog '{}'. Known elements: {names}",
                    adapters().catalog().name()
                ),
            ));
        };

        let binding = if let Some(existing) = self.entries.get(&key).cloned() {
            if !world.is_alive(existing.root) || existing.kind != kind {
                if world.is_alive(existing.root) {
                    self.fire_evict(world, &existing, adapter_for(&existing.kind));
                }
                self.entries.remove(&key);
                self.project_node(world, parent, node, adapter)?
            } else {
                self.update_node(world, node, adapter, &existing)?;
                existing
            }
        } else {
            self.project_node(world, parent, node, adapter)?
        };

        if adapter.catalog.children {
            let mut order = Vec::new();
            for index in 0..node.child_count() {
                let mut outcome = None;
                node.with_child(index, &mut |child| {
                    outcome = Some(self.sync_node(world, binding.content, child, seen));
                });
                let child = outcome.ok_or_else(|| {
                    ViewError::plain(&kind, &key, format!("child {index} is missing"))
                })??;
                order.push(child);
            }
            order_children(world, binding.content, &order);
        } else if node.child_count() > 0 {
            self.diagnostics.push(
                ViewError::plain(
                    &kind,
                    &key,
                    format!(
                        "{kind} does not take children; {} nested nodes were left unmounted",
                        node.child_count()
                    ),
                )
                .diagnostic,
            );
        }
        let root = binding.root;
        self.entries.insert(key, binding);
        Ok(root)
    }

    fn project_node(
        &mut self,
        world: &mut World,
        parent: Entity,
        node: &dyn ViewNode,
        adapter: &ElementAdapter,
    ) -> Result<Binding, ViewError> {
        let projected = {
            let mut ctx = self.ctx(world, node.key());
            (adapter.project)(&mut ctx, parent, node)?
        };
        Ok(Binding {
            key: node.key().to_string(),
            kind: adapter.catalog.name.clone(),
            root: projected.root,
            content: projected.content,
        })
    }

    fn update_node(
        &mut self,
        world: &mut World,
        node: &dyn ViewNode,
        adapter: &ElementAdapter,
        existing: &Binding,
    ) -> Result<(), ViewError> {
        let mut ctx = self.ctx(world, node.key());
        (adapter.update)(&mut ctx, existing.root, node)
    }

    fn ctx<'a>(&'a mut self, world: &'a mut World, key: &str) -> ProjectCtx<'a> {
        let token = self.commands.get(key).copied().unwrap_or(0);
        ProjectCtx::new(
            world,
            &mut self.diagnostics,
            &mut self.ids,
            &mut self.next_id,
            HostIntent::Command(token),
        )
    }

    fn fire_evict(
        &mut self,
        world: &mut World,
        binding: &Binding,
        adapter: Option<&ElementAdapter>,
    ) {
        if let Some(adapter) = adapter {
            if world.is_alive(binding.root) {
                let mut ctx = self.ctx(world, &binding.key);
                (adapter.on_evict)(&mut ctx, binding.root);
            }
        }
        if world.is_alive(binding.root) {
            despawn(world, binding.root);
        }
    }

    fn evict_unseen(&mut self, world: &mut World, seen: &HashSet<String>) {
        let mut stale: Vec<Binding> = self
            .entries
            .iter()
            .filter(|(key, _)| !seen.contains(key.as_str()))
            .map(|(_, binding)| binding.clone())
            .collect();
        for binding in &stale {
            self.entries.remove(&binding.key);
        }
        while !stale.is_empty() {
            let index = stale.iter().position(|binding| {
                !stale.iter().any(|other| {
                    other.key != binding.key && ancestor(world, binding.root, other.root)
                })
            });
            let Some(index) = index else {
                break;
            };
            let binding = stale.swap_remove(index);
            let adapter = adapter_for(&binding.kind);
            self.fire_evict(world, &binding, adapter);
        }
        for binding in stale {
            if world.is_alive(binding.root) {
                despawn(world, binding.root);
            }
        }
    }
}

fn adapter_for(kind: &str) -> Option<&'static ElementAdapter> {
    adapters().get(kind)
}

fn ancestor(world: &World, parent: Entity, mut node: Entity) -> bool {
    let mut guard = 0;
    while guard < 64 {
        guard += 1;
        if node == parent {
            return true;
        }
        let Some(next) = world.get::<Parent>(node).map(|link| link.entity) else {
            return false;
        };
        if !world.is_alive(next) {
            return false;
        }
        node = next;
    }
    false
}

fn order_children(world: &mut World, parent: Entity, order: &[Entity]) {
    let Some(children) = world.get_mut::<Children>(parent) else {
        return;
    };
    let mut next = Vec::with_capacity(children.list.len());
    for entity in order {
        if children.list.contains(entity) && !next.contains(entity) {
            next.push(*entity);
        }
    }
    for entity in children.list.iter().copied() {
        if !next.contains(&entity) {
            next.push(entity);
        }
    }
    children.list = next;
}

/// Events currently queued for every registered adapter.
pub fn drain_events(world: &World) -> Vec<RoutedEvent> {
    adapters().drain_events(world)
}
