//! Documents in tabbed panes: the app says which are open, the kit keeps
//! where each one is.

use std::collections::{HashMap, HashSet};

use rndr_core::{events, set_parent, Entity, Focus, Layout, Parent, Size, World};
use rndr_ui::panes::{
    Pane, PaneId, PaneNode, PaneTree, Workspace as UiWorkspace, WorkspaceEvent, WorkspaceEventKind,
    WorkspaceHandle, WorkspaceProps,
};
use rndr_ui::tabs::{TabId, TabSpec};
use rndr_ui::{UiError, UiId};

use super::{retire, Node, Problem, Route, Slot, Tree};
use crate::element::{Document, Element, Send, Workspace};
use crate::tree::{Content, Key, View};

/// Where a workspace's documents are, kept from one sync to the next.
pub(super) struct Arrangement {
    /// The column the workspace sits in, which stays while it comes and goes.
    host: Entity,
    /// The workspace's own path.
    path: String,
    id: UiId,
    label: String,
    handle: Option<WorkspaceHandle>,
    /// `None` while no document is open.
    tree: Option<PaneTree>,
    active: PaneId,
    /// Each open document's tab, by its path.
    tabs: HashMap<String, TabId>,
    next_tab: u64,
    /// The `selected` the view last gave.
    asked: Option<Key>,
    /// The document shown in the active pane, as the app last heard it.
    shown: Option<Key>,
}

/// What a workspace sends, and which document each tab is.
#[derive(Clone)]
pub(crate) struct WorkspaceRoute<A> {
    path: String,
    keys: HashMap<TabId, Key>,
    select: Option<Send<Key, Option<A>>>,
    close: Option<Send<Key, Option<A>>>,
}

/// Every pane of `node`, to change in place.
fn each_pane(node: &mut PaneNode, f: &mut impl FnMut(&mut Pane)) {
    match node {
        PaneNode::Pane(pane) => f(pane),
        PaneNode::Split(split) => {
            each_pane(&mut split.first, f);
            each_pane(&mut split.second, f);
        }
    }
}

impl Arrangement {
    fn new(host: Entity, id: UiId) -> Self {
        Self {
            host,
            path: String::new(),
            id,
            label: String::new(),
            handle: None,
            tree: None,
            active: PaneId(1),
            tabs: HashMap::new(),
            next_tab: 1,
            asked: None,
            shown: None,
        }
    }

    /// The tab the active pane shows.
    fn shown_tab(&self) -> Option<TabId> {
        let tree = self.tree.as_ref()?;
        tree.pane(self.active).map(|pane| pane.selected)
    }

    /// Keep the active pane one that is still there: the one showing the
    /// document last shown, or the first.
    fn keep_active(&mut self, keys: &HashMap<TabId, Key>) {
        let Some(tree) = &self.tree else {
            return;
        };
        if tree.pane(self.active).is_some() {
            return;
        }
        let was = self
            .shown
            .as_ref()
            .and_then(|key| keys.iter().find(|(_, k)| *k == key).map(|(t, _)| *t));
        self.active = was
            .and_then(|tab| tree.pane_of(tab))
            .or_else(|| tree.panes().first().map(|pane| pane.id))
            .unwrap_or(PaneId(1));
    }

    fn draw(&mut self, world: &mut World) -> Result<WorkspaceHandle, UiError> {
        let tree = self.tree.as_ref().ok_or(UiError::InvalidProps)?;
        let props = WorkspaceProps::new(self.label.clone());
        let handle = UiWorkspace::mount(world, self.host, self.id, props, tree, self.active)?;
        self.handle = Some(handle);
        Ok(handle)
    }
}

/// A document's tab as `rndr_ui` takes it.
fn spec<A>(tab: TabId, doc: &Document<A>, closable: bool) -> TabSpec {
    let mut spec = TabSpec::new(tab.0, doc.label.clone())
        .dirty(doc.dirty)
        .closable(closable);
    if let Some(icon) = doc.icon {
        spec = spec.icon(icon);
    }
    spec
}

impl<A: Clone + 'static> Tree<A> {
    /// A workspace at `path`, under a column of its own. Documents keep
    /// their tabs, and their places, from one sync to the next.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn workspace(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        ws: Workspace<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        if ws.label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        // Every child is a document: a named one is keyed by its name.
        let mut docs: Vec<(String, Key, Document<A>)> = Vec::new();
        let mut seen = HashSet::new();
        let at = |name: &str| match path.as_str() {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        for slot in ws.slots {
            match slot.content {
                Content::One(view) => match view.element {
                    Element::Document(doc) => {
                        docs.push((at(slot.name), Key::Text(slot.name.into()), doc));
                    }
                    _ => return Err(UiError::InvalidProps),
                },
                Content::Rows(rows) => {
                    for (key, view) in rows.list {
                        let Element::Document(doc) = view.element else {
                            return Err(UiError::InvalidProps);
                        };
                        let doc_path = format!("{}/{key}", at(slot.name));
                        if !seen.insert(doc_path.clone()) {
                            // A repeated key would give two documents one tab.
                            self.problems.push(Problem {
                                path: doc_path,
                                error: UiError::IdentityConflict,
                            });
                            continue;
                        }
                        docs.push((doc_path, key, doc));
                    }
                }
            }
        }
        if docs.iter().any(|(_, _, doc)| doc.label.trim().is_empty()) {
            return Err(UiError::InvalidProps);
        }

        let host = match old {
            Some(host) => host,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let host = world.spawn((Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },));
                set_parent(world, host, parent);
                host
            }
        };
        let mut layout = self
            .old_layouts
            .remove(path.as_str())
            .filter(|layout| layout.host == host)
            .unwrap_or_else(|| Arrangement::new(host, id));
        layout.label = ws.label;
        layout.path = path.clone();

        // Documents that left the view close; their content goes first.
        let mut old_docs: HashMap<String, Node> = HashMap::new();
        for (_, slot) in std::mem::take(slots) {
            match slot {
                Slot::Rows(rows) => {
                    for (key, node) in rows {
                        old_docs.insert(key.to_string(), node);
                    }
                }
                Slot::One(node) => retire(world, node),
            }
        }
        let open: HashSet<&str> = docs.iter().map(|(p, _, _)| p.as_str()).collect();
        let gone: Vec<String> = layout
            .tabs
            .keys()
            .filter(|p| !open.contains(p.as_str()))
            .cloned()
            .collect();
        for doc_path in gone {
            if let Some(node) = old_docs.remove(&doc_path) {
                retire(world, node);
            }
            let tab = layout.tabs.remove(&doc_path);
            if let (Some(tab), Some(tree)) = (tab, &layout.tree) {
                // `None` only when it was the last tab of all.
                layout.tree = tree.close_tab(tab);
            }
        }
        if layout.tabs.is_empty() {
            layout.tree = None;
        }

        // New documents open beside the one shown, and are shown; when the
        // workspace starts with several, the first is.
        let fresh = layout.tree.is_none();
        let closable = ws.on_close.is_some();
        for (doc_path, _, doc) in &docs {
            if layout.tabs.contains_key(doc_path) {
                continue;
            }
            let tab = TabId(layout.next_tab);
            layout.next_tab += 1;
            layout.tabs.insert(doc_path.clone(), tab);
            let spec = spec(tab, doc, closable);
            match &mut layout.tree {
                None => {
                    layout.tree = PaneTree::single(vec![spec], tab);
                    layout.active = PaneId(1);
                }
                Some(tree) => {
                    let active = layout.active;
                    let active = if tree.pane(active).is_some() {
                        active
                    } else {
                        tree.panes()[0].id
                    };
                    layout.active = active;
                    each_pane(&mut tree.root, &mut |pane| {
                        if pane.id != active {
                            return;
                        }
                        if fresh {
                            pane.tabs.push(spec.clone());
                            return;
                        }
                        let after = pane.tabs.iter().position(|t| t.id == pane.selected);
                        let at = after.map_or(pane.tabs.len(), |i| i + 1);
                        pane.tabs.insert(at, spec.clone());
                        pane.selected = tab;
                    });
                }
            }
        }
        // Labels, marks and whether tabs close follow the view.
        let specs: HashMap<TabId, TabSpec> = docs
            .iter()
            .map(|(doc_path, _, doc)| {
                let tab = layout.tabs[doc_path];
                (tab, spec(tab, doc, closable))
            })
            .collect();
        if let Some(tree) = &mut layout.tree {
            each_pane(&mut tree.root, &mut |pane| {
                for tab in &mut pane.tabs {
                    if let Some(spec) = specs.get(&tab.id) {
                        *tab = spec.clone();
                    }
                }
            });
        }
        let keys: HashMap<TabId, Key> = docs
            .iter()
            .map(|(doc_path, key, _)| (layout.tabs[doc_path], key.clone()))
            .collect();
        // The app's `selected`, when it changed.
        if ws.selected != layout.asked {
            let tab = ws
                .selected
                .as_ref()
                .and_then(|want| docs.iter().find(|(_, key, _)| key == want))
                .map(|(doc_path, _, _)| layout.tabs[doc_path]);
            if let (Some(tab), Some(tree)) = (tab, &layout.tree) {
                if let Some(next) = tree.select(tab) {
                    layout.tree = Some(next);
                }
                if let Some(pane) = layout.tree.as_ref().and_then(|t| t.pane_of(tab)) {
                    layout.active = pane;
                }
            }
            layout.asked = ws.selected.clone();
        }
        layout.keep_active(&keys);
        layout.shown = layout.shown_tab().and_then(|tab| keys.get(&tab).cloned());

        if layout.tree.is_none() {
            // Nothing open: the workspace goes, and its column stays.
            for (_, node) in old_docs {
                retire(world, node);
            }
            if let Some(handle) = layout.handle.take() {
                let _ = handle.unmount(world);
            }
            self.layouts.insert(path.clone(), layout);
            return Ok(host);
        }
        let handle = layout.draw(world)?;

        let mut nodes = Vec::new();
        let base = path.len();
        for (doc_path, _, doc) in docs {
            let tab = layout.tabs[&doc_path];
            let view = handle.view(world, tab).ok_or(UiError::Stale)?;
            path.truncate(base);
            path.push_str(&doc_path[base..]);
            let previous = old_docs.remove(&doc_path);
            let body = View::new(Element::Column(doc.stack));
            if let Some(node) = self.node(world, view, previous, body, path, false) {
                nodes.push((Key::Text(doc_path.as_str().into()), node));
            }
        }
        path.truncate(base);
        self.name_tabs(world, &layout, handle);
        for (_, node) in old_docs {
            retire(world, node);
        }
        slots.push(("documents", Slot::Rows(nodes)));
        let route = WorkspaceRoute {
            path: path.clone(),
            keys,
            select: ws.on_select,
            close: ws.on_close,
        };
        self.routes.insert(handle.root, Route::Workspace(route));
        self.layouts.insert(path.clone(), layout);
        Ok(host)
    }

    /// Follow what the user did to each workspace this frame: keep the
    /// layout they made, and say which document they show or close.
    pub(crate) fn workspace_events(&mut self, world: &mut World) -> Vec<A> {
        let mut out = Vec::new();
        let happened: Vec<WorkspaceEvent> = events::<WorkspaceEvent>(world).to_vec();
        let mut touched: Vec<WorkspaceRoute<A>> = Vec::new();
        for event in happened {
            let Some(Route::Workspace(route)) = self.routes.get(&event.workspace) else {
                continue;
            };
            let route = route.clone();
            let Some(mut layout) = self.layouts.remove(&route.path) else {
                continue;
            };
            match event.kind {
                WorkspaceEventKind::Changed(tree) => {
                    layout.tree = Some(tree);
                    layout.keep_active(&route.keys);
                }
                WorkspaceEventKind::Activated { pane, tab } => {
                    if let Some(next) = layout.tree.as_ref().and_then(|t| t.select(tab)) {
                        layout.tree = Some(next);
                    }
                    if layout.tree.as_ref().is_some_and(|t| t.pane(pane).is_some()) {
                        layout.active = pane;
                    }
                }
                WorkspaceEventKind::CloseRequested { tab } => {
                    let key = route.keys.get(&tab).cloned();
                    let send = route.close.as_ref().zip(key);
                    out.extend(send.and_then(|(close, key)| close(key)));
                    self.layouts.insert(route.path.clone(), layout);
                    continue;
                }
            }
            // Drawn again at once, so a layout the app never hears about holds.
            if let Ok(handle) = layout.draw(world) {
                self.name_tabs(world, &layout, handle);
            }
            self.layouts.insert(route.path.clone(), layout);
            if !touched.iter().any(|t| t.path == route.path) {
                touched.push(route);
            }
        }
        // The pane with focus is the one in use, however focus got there.
        if let Some(route) = self.follow_focus(world) {
            if !touched.iter().any(|t| t.path == route.path) {
                touched.push(route);
            }
        }
        for route in touched {
            let Some(layout) = self.layouts.get_mut(&route.path) else {
                continue;
            };
            let shown = layout
                .shown_tab()
                .and_then(|tab| route.keys.get(&tab).cloned());
            if shown != layout.shown {
                layout.shown = shown.clone();
                let send = route.select.as_ref().zip(shown);
                out.extend(send.and_then(|(select, key)| select(key)));
            }
        }
        out
    }
}

impl<A: Clone + 'static> Tree<A> {
    /// Make the pane that holds focus the active one, when it is not.
    fn follow_focus(&mut self, world: &mut World) -> Option<WorkspaceRoute<A>> {
        let mut at = world.resource::<Focus>()?.entity?;
        let (path, tab) = loop {
            if let Some(owner) = self.doc_owners.get(&at) {
                break owner.clone();
            }
            at = world.get::<Parent>(at)?.entity;
        };
        let mut layout = self.layouts.remove(&path)?;
        let pane = layout.tree.as_ref().and_then(|tree| tree.pane_of(tab));
        let mut moved = false;
        if let Some(pane) = pane.filter(|pane| *pane != layout.active) {
            layout.active = pane;
            if let Ok(handle) = layout.draw(world) {
                self.name_tabs(world, &layout, handle);
            }
            moved = true;
        }
        self.layouts.insert(path.clone(), layout);
        let route = self.routes.values().find_map(|route| match route {
            Route::Workspace(route) if route.path == path => Some(route.clone()),
            _ => None,
        });
        route.filter(|_| moved)
    }
}

impl<A> Tree<A> {
    /// Name each document's tab by the document's path, which a press
    /// shows, and remember its content, after the tabs were drawn again.
    fn name_tabs(&mut self, world: &World, layout: &Arrangement, handle: WorkspaceHandle) {
        let Some(tree) = &layout.tree else {
            return;
        };
        self.doc_views.retain(|header, _| world.is_alive(*header));
        self.doc_owners.retain(|entity, _| world.is_alive(*entity));
        for (doc_path, tab) in &layout.tabs {
            let header = tree
                .pane_of(*tab)
                .and_then(|pane| handle.strip(world, pane))
                .and_then(|strip| strip.tab(world, *tab));
            if let (Some(header), Some(view)) = (header, handle.view(world, *tab)) {
                self.paths.insert(doc_path.clone(), header);
                self.doc_views.insert(header, view);
                self.doc_owners.insert(header, (layout.path.clone(), *tab));
                self.doc_owners.insert(view, (layout.path.clone(), *tab));
            }
        }
    }

    /// The content of the document whose tab is `header`.
    pub(crate) fn doc_view(&self, header: Entity) -> Option<Entity> {
        self.doc_views.get(&header).copied()
    }
}
