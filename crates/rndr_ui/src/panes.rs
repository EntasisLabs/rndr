//! A tiled pane layout: [`PaneTree`] is the host's model, a tree of splits
//! with tabbed panes at the leaves, and [`Workspace`] draws it as nested
//! [`SplitSash`]es with a [`TabStrip`] per pane.
//!
//! The host owns the tree. Dragging a tab onto another pane, onto a pane's
//! edge, closing a tab or resizing a split arrives as
//! [`WorkspaceEventKind::Changed`] with the edit already applied; store it
//! and mount it, or ignore it to refuse. Edits are also plain functions on
//! [`PaneTree`] for keyboard commands, undo and tests.
//!
//! Each tab has one stable view entity ([`WorkspaceHandle::view`]): mount the
//! tab's content there once. When the tab moves to another pane or a new
//! split, that same entity moves with it, so a live session (a terminal, an
//! embedded view) is never torn down. Workspace events are published the
//! frame after the gesture that caused them.
use crate::drag::DropPlace;
use crate::lifecycle::{find_keyed_child, require_layout_parent};
use crate::split::{PaneFill, SplitSash, SplitSashChange, SplitSashHandle, SplitSashProps};
use crate::tabs::{
    reorder_tabs, transfer_tab, SplitDirection, TabId, TabSpec, TabStrip, TabStripEvent,
    TabStripEventKind, TabStripHandle, TabStripProps,
};
use crate::{UiError, UiId};
use rndr_core::*;

/// A tree's structure: (id, kind, depth) per node and tab.
type Shape = Vec<(u64, u8, u64)>;

/// A pane's identity in a [`PaneTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId(pub u64);
/// A split's identity in a [`PaneTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SplitId(pub u64);

/// A tabbed pane: at least one tab, one of them selected.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    /// Stable identity.
    pub id: PaneId,
    /// Tabs in order.
    pub tabs: Vec<TabSpec>,
    /// The tab shown.
    pub selected: TabId,
}

/// Two children side by side (`Axis::Row`) or stacked (`Axis::Column`).
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    /// Stable identity.
    pub id: SplitId,
    /// Row puts `first` on the left, column puts it on top.
    pub axis: Axis,
    /// `first`'s share of the space, `0..=1`.
    pub ratio: f64,
    /// Left or top child.
    pub first: Box<PaneNode>,
    /// Right or bottom child.
    pub second: Box<PaneNode>,
}

/// A node of a [`PaneTree`].
#[derive(Clone, Debug, PartialEq)]
pub enum PaneNode {
    /// A leaf.
    Pane(Pane),
    /// Two children.
    Split(Split),
}

/// A tiled layout of tabbed panes. Plain data: clone it, compare it, store
/// it. Every edit returns a new tree, or `None` when it would change nothing
/// or break the layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneTree {
    /// The top node.
    pub root: PaneNode,
    /// Next id handed to a new pane or split.
    pub next_id: u64,
}

impl PaneTree {
    /// One pane holding `tabs`, showing `selected`. `None` if `tabs` is
    /// empty, an id repeats, or `selected` is not among them.
    pub fn single(tabs: Vec<TabSpec>, selected: TabId) -> Option<Self> {
        let tree = Self {
            root: PaneNode::Pane(Pane {
                id: PaneId(1),
                tabs,
                selected,
            }),
            next_id: 2,
        };
        tree.is_valid().then_some(tree)
    }

    /// Every pane, left to right and top to bottom.
    pub fn panes(&self) -> Vec<&Pane> {
        fn walk<'a>(node: &'a PaneNode, out: &mut Vec<&'a Pane>) {
            match node {
                PaneNode::Pane(p) => out.push(p),
                PaneNode::Split(s) => {
                    walk(&s.first, out);
                    walk(&s.second, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    /// The pane with this id.
    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes().into_iter().find(|p| p.id == id)
    }

    /// The pane holding this tab.
    pub fn pane_of(&self, tab: TabId) -> Option<PaneId> {
        self.panes()
            .into_iter()
            .find(|p| p.tabs.iter().any(|t| t.id == tab))
            .map(|p| p.id)
    }

    /// The split with this id.
    pub fn split_node(&self, id: SplitId) -> Option<&Split> {
        fn find(node: &PaneNode, id: SplitId) -> Option<&Split> {
            match node {
                PaneNode::Pane(_) => None,
                PaneNode::Split(s) if s.id == id => Some(s),
                PaneNode::Split(s) => find(&s.first, id).or_else(|| find(&s.second, id)),
            }
        }
        find(&self.root, id)
    }

    /// Every tab id is unique, every pane has tabs and a selected tab among
    /// them, and every ratio is finite.
    pub fn is_valid(&self) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let mut ids = std::collections::BTreeSet::new();
        fn ratios(node: &PaneNode, ids: &mut std::collections::BTreeSet<u64>) -> bool {
            match node {
                PaneNode::Pane(p) => ids.insert(p.id.0),
                PaneNode::Split(s) => {
                    s.ratio.is_finite()
                        && ids.insert(s.id.0 | 1 << 63)
                        && ratios(&s.first, ids)
                        && ratios(&s.second, ids)
                }
            }
        }
        ratios(&self.root, &mut ids)
            && self.panes().iter().all(|p| {
                !p.tabs.is_empty()
                    && p.tabs.iter().any(|t| t.id == p.selected)
                    && p.tabs.iter().all(|t| seen.insert(t.id))
            })
    }

    fn map_panes(&self, f: &mut impl FnMut(&Pane) -> Option<Pane>) -> PaneNode {
        fn go(node: &PaneNode, f: &mut impl FnMut(&Pane) -> Option<Pane>) -> Option<PaneNode> {
            match node {
                PaneNode::Pane(p) => f(p).map(PaneNode::Pane),
                PaneNode::Split(s) => match (go(&s.first, f), go(&s.second, f)) {
                    (Some(a), Some(b)) => Some(PaneNode::Split(Split {
                        first: Box::new(a),
                        second: Box::new(b),
                        ..s.clone()
                    })),
                    // An emptied side collapses: its sibling takes the split's place.
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                },
            }
        }
        go(&self.root, f).unwrap_or_else(|| self.root.clone())
    }

    /// `tabs` with `tab` removed and the selection kept valid; `None` when
    /// the pane would be empty.
    fn without(pane: &Pane, tab: TabId) -> Option<Pane> {
        let index = pane.tabs.iter().position(|t| t.id == tab)?;
        let mut tabs = pane.tabs.clone();
        tabs.remove(index);
        if tabs.is_empty() {
            return None;
        }
        let selected = if pane.selected == tab {
            tabs[index.min(tabs.len() - 1)].id
        } else {
            pane.selected
        };
        Some(Pane {
            id: pane.id,
            tabs,
            selected,
        })
    }

    fn finish(&self, root: PaneNode, next_id: u64) -> Option<Self> {
        let tree = Self { root, next_id };
        (tree.is_valid() && tree != *self).then_some(tree)
    }

    /// Show `tab` in its pane.
    pub fn select(&self, tab: TabId) -> Option<Self> {
        let pane = self.pane_of(tab)?;
        let root = self.map_panes(&mut |p| {
            Some(if p.id == pane {
                Pane {
                    selected: tab,
                    ..p.clone()
                }
            } else {
                p.clone()
            })
        });
        self.finish(root, self.next_id)
    }

    /// Reorder `tab` before or after `target` in their pane.
    pub fn reorder(&self, tab: TabId, target: TabId, place: DropPlace) -> Option<Self> {
        let pane = self.pane_of(tab)?;
        let tabs = reorder_tabs(&self.pane(pane)?.tabs, tab, target, place)?;
        let root = self.map_panes(&mut |p| {
            Some(if p.id == pane {
                Pane {
                    tabs: tabs.clone(),
                    ..p.clone()
                }
            } else {
                p.clone()
            })
        });
        self.finish(root, self.next_id)
    }

    /// Move `tab` into pane `to`, before or after `target` (or at the end
    /// with no target), and show it there. Its old pane collapses if emptied.
    pub fn move_tab(
        &self,
        tab: TabId,
        to: PaneId,
        target: Option<TabId>,
        place: DropPlace,
    ) -> Option<Self> {
        let from = self.pane_of(tab)?;
        if from == to {
            return target.and_then(|t| self.reorder(tab, t, place));
        }
        let (_, dest) = transfer_tab(
            &self.pane(from)?.tabs,
            &self.pane(to)?.tabs,
            tab,
            target,
            place,
        )?;
        let root = self.map_panes(&mut |p| {
            if p.id == from {
                Self::without(p, tab)
            } else if p.id == to {
                Some(Pane {
                    tabs: dest.clone(),
                    selected: tab,
                    ..p.clone()
                })
            } else {
                Some(p.clone())
            }
        });
        self.finish(root, self.next_id)
    }

    /// Move `tab` into a new pane on `direction`'s side of pane `beside`,
    /// splitting it. Splitting a pane by its own only tab changes nothing.
    pub fn split(&self, tab: TabId, beside: PaneId, direction: SplitDirection) -> Option<Self> {
        let from = self.pane_of(tab)?;
        let moving = self.pane(from)?.tabs.iter().find(|t| t.id == tab)?.clone();
        if from == beside && self.pane(from)?.tabs.len() < 2 {
            return None;
        }
        let pane_id = PaneId(self.next_id);
        let split_id = SplitId(self.next_id + 1);
        let fresh = PaneNode::Pane(Pane {
            id: pane_id,
            tabs: vec![moving],
            selected: tab,
        });
        // Take the tab out first (collapsing its pane if emptied), then wrap
        // the target pane in a split with the new pane.
        let without = Self {
            root: self.map_panes(&mut |p| {
                if p.id == from {
                    Self::without(p, tab)
                } else {
                    Some(p.clone())
                }
            }),
            next_id: self.next_id,
        };
        without.pane(beside)?;
        let mut fresh = Some(fresh);
        let root = without.map_panes(&mut |p| Some(p.clone()));
        fn wrap(
            node: PaneNode,
            beside: PaneId,
            fresh: &mut Option<PaneNode>,
            split_id: SplitId,
            direction: SplitDirection,
        ) -> PaneNode {
            match node {
                PaneNode::Pane(p) if p.id == beside => {
                    let old = PaneNode::Pane(p);
                    let new = fresh.take().expect("one split");
                    let (first, second) = if direction.leading() {
                        (new, old)
                    } else {
                        (old, new)
                    };
                    PaneNode::Split(Split {
                        id: split_id,
                        axis: direction.axis(),
                        ratio: 0.5,
                        first: Box::new(first),
                        second: Box::new(second),
                    })
                }
                PaneNode::Split(s) => PaneNode::Split(Split {
                    first: Box::new(wrap(*s.first, beside, fresh, split_id, direction)),
                    second: Box::new(wrap(*s.second, beside, fresh, split_id, direction)),
                    ..s
                }),
                other => other,
            }
        }
        let root = wrap(root, beside, &mut fresh, split_id, direction);
        self.finish(root, self.next_id + 2)
    }

    /// Remove `tab`. An emptied pane collapses into its sibling. Closing the
    /// last tab of the last pane is refused.
    pub fn close_tab(&self, tab: TabId) -> Option<Self> {
        let from = self.pane_of(tab)?;
        if self.panes().len() == 1 && self.pane(from)?.tabs.len() == 1 {
            return None;
        }
        let root = self.map_panes(&mut |p| {
            if p.id == from {
                Self::without(p, tab)
            } else {
                Some(p.clone())
            }
        });
        self.finish(root, self.next_id)
    }

    /// Set split `split`'s ratio (clamped to `0.05..=0.95`).
    pub fn set_ratio(&self, split: SplitId, ratio: f64) -> Option<Self> {
        if !ratio.is_finite() {
            return None;
        }
        fn go(node: &PaneNode, split: SplitId, ratio: f64) -> PaneNode {
            match node {
                PaneNode::Split(s) => PaneNode::Split(Split {
                    ratio: if s.id == split { ratio } else { s.ratio },
                    first: Box::new(go(&s.first, split, ratio)),
                    second: Box::new(go(&s.second, split, ratio)),
                    ..s.clone()
                }),
                other => other.clone(),
            }
        }
        self.split_node(split)?;
        let root = go(&self.root, split, ratio.clamp(0.05, 0.95));
        self.finish(root, self.next_id)
    }

    /// The tree's structure without ratios, tab order or selection: equal
    /// shapes can be updated in place.
    fn shape(&self) -> Shape {
        fn go(node: &PaneNode, depth: u64, out: &mut Vec<(u64, u8, u64)>) {
            match node {
                PaneNode::Pane(p) => {
                    out.push((p.id.0, 0, depth));
                    for t in &p.tabs {
                        out.push((t.id.0, 1, depth));
                    }
                }
                PaneNode::Split(s) => {
                    out.push((s.id.0, if s.axis == Axis::Row { 2 } else { 3 }, depth));
                    go(&s.first, depth + 1, out);
                    go(&s.second, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        go(&self.root, 0, &mut out);
        out
    }
}

/// Workspace options.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceProps {
    /// Accessible name of the workspace.
    pub label: String,
    /// Fill behind every pane. `Transparent` lets glass or a backdrop show.
    pub fill: PaneFill,
    /// Hide a pane's tab bar while it has a single tab (a terminal-style tile).
    pub hide_single_tab: bool,
    /// Each pane's own face, such as glass material, with rounded corners.
    /// Tab strips go clear over it. `None` leaves panes to `fill`.
    pub pane_appearance: Option<crate::SurfaceAppearance>,
    /// Ratios every divider rests on after a drag; a flick skips past the
    /// nearest. Empty leaves dividers where they are let go.
    pub detents: Vec<f64>,
}
impl WorkspaceProps {
    /// Panes on the theme's content surface, tab bars always shown.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            fill: PaneFill::default(),
            hide_single_tab: false,
            pane_appearance: None,
            detents: Vec::new(),
        }
    }

    /// Dividers rest on `ratios` after a drag, such as `[0.25, 0.5, 0.75]`.
    pub fn detents(mut self, ratios: impl IntoIterator<Item = f64>) -> Self {
        self.detents = ratios.into_iter().filter(|r| r.is_finite()).collect();
        self
    }
}

/// What a [`Workspace`] reports.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceEventKind {
    /// A drag, split, reorder, selection or resize, already applied to the
    /// tree last mounted. Mount this tree to accept it.
    Changed(PaneTree),
    /// The user chose `tab` in `pane`, or moved focus to `pane`. Mount with
    /// `pane` active to follow.
    Activated {
        /// The pane.
        pane: PaneId,
        /// Its selected tab.
        tab: TabId,
    },
    /// The user asked to close `tab`. Apply [`PaneTree::close_tab`] when the
    /// host agrees (after saving, say).
    CloseRequested {
        /// The tab.
        tab: TabId,
    },
}

/// An event from a [`Workspace`], the frame after its gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceEvent {
    /// The workspace root.
    pub workspace: Entity,
    /// What happened.
    pub kind: WorkspaceEventKind,
}
impl Event for WorkspaceEvent {}

/// Retained workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceHandle {
    /// Stable layout root.
    pub root: Entity,
}

/// Draws a [`PaneTree`]: nested splits with a tab strip per pane.
pub struct Workspace;

#[derive(Clone, Copy)]
struct WsKey(UiId);
impl Component for WsKey {}

pub(crate) fn key_at(world: &World, entity: Entity) -> Option<UiId> {
    world.get::<WsKey>(entity).map(|k| k.0)
}

#[derive(Clone)]
enum Top {
    Pane(TabStripHandle),
    Split(SplitSashHandle),
}

#[derive(Clone)]
struct WsState {
    props: WorkspaceProps,
    /// Tree the host last mounted.
    tree: PaneTree,
    active: PaneId,
    maximized: Option<PaneId>,
    /// Shape drawn, including the maximize state.
    drawn: Option<(Shape, Option<PaneId>)>,
    top: Option<Top>,
    strips: Vec<(PaneId, TabStripHandle)>,
    sashes: Vec<(SplitId, SplitSashHandle)>,
    views: Vec<(TabId, Entity)>,
    stage: Entity,
    parking: Entity,
    cue: Entity,
}
impl Component for WsState {}

impl Workspace {
    /// Mount or reconcile by key. `active` must be a pane of `tree`.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: WorkspaceProps,
        tree: &PaneTree,
        active: PaneId,
    ) -> Result<WorkspaceHandle, UiError> {
        require_layout_parent(world, parent)?;
        if props.label.trim().is_empty() || !tree.is_valid() || tree.pane(active).is_none() {
            return Err(UiError::InvalidProps);
        }
        let root = match find_keyed_child(world, parent, id) {
            Some(root) if world.has::<WsState>(root) => root,
            Some(_) => return Err(UiError::IdentityConflict),
            None => {
                let root = world.spawn((
                    Layout {
                        width: Size::Fill,
                        height: Size::Fill,
                        ..Layout::column()
                    },
                    WsKey(id),
                ));
                set_parent(world, root, parent);
                let stage = world.spawn((Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },));
                set_parent(world, stage, root);
                let parking = world.spawn((Layout::column(), Hidden));
                set_parent(world, parking, root);
                let cue = world.spawn((
                    Layout {
                        width: Size::Px(0.0),
                        height: Size::Px(0.0),
                        ..Layout::column()
                    },
                    Absolute::default(),
                    IgnorePointer,
                    Hidden,
                ));
                set_parent(world, cue, root);
                world.insert(
                    root,
                    WsState {
                        props: props.clone(),
                        tree: tree.clone(),
                        active,
                        maximized: None,
                        drawn: None,
                        top: None,
                        strips: Vec::new(),
                        sashes: Vec::new(),
                        views: Vec::new(),
                        stage,
                        parking,
                        cue,
                    },
                );
                root
            }
        };
        let mut state = world.get::<WsState>(root).cloned().unwrap();
        state.props = props;
        state.tree = tree.clone();
        state.active = active;
        if state.maximized.is_some_and(|p| tree.pane(p).is_none()) {
            state.maximized = None;
        }
        render(world, root, &mut state)?;
        name_root(world, root, &state.props.label);
        world.insert(root, state);
        Ok(WorkspaceHandle { root })
    }
}

fn name_root(world: &mut World, root: Entity, label: &str) {
    world.insert(
        root,
        Semantics {
            name: Some(label.trim().to_string()),
            ..Default::default()
        },
    );
    world.insert(root, AccessMark(AccessRole::Group));
}

/// The tree on screen: the host's, or just the maximized pane.
fn shown(state: &WsState) -> PaneTree {
    match state.maximized.and_then(|p| state.tree.pane(p)) {
        Some(p) => PaneTree {
            root: PaneNode::Pane(p.clone()),
            next_id: state.tree.next_id,
        },
        None => state.tree.clone(),
    }
}

fn view_for(world: &mut World, state: &mut WsState, tab: TabId) -> Entity {
    if let Some((_, v)) = state.views.iter().find(|(t, _)| *t == tab) {
        return *v;
    }
    let v = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    set_parent(world, v, state.parking);
    state.views.push((tab, v));
    v
}

fn render(world: &mut World, _root: Entity, state: &mut WsState) -> Result<(), UiError> {
    let tree = shown(state);
    let key = (tree.shape(), state.maximized);
    let rebuild = state.drawn.as_ref() != Some(&key);
    // Views of tabs that are gone are dropped; the rest live on.
    let live: Vec<TabId> = state
        .tree
        .panes()
        .iter()
        .flat_map(|p| p.tabs.iter().map(|t| t.id))
        .collect();
    let (keep, gone): (Vec<_>, Vec<_>) = state
        .views
        .iter()
        .copied()
        .partition(|(t, _)| live.contains(t));
    for (_, v) in gone {
        forget_interaction_targets(world, &[v]);
        despawn(world, v);
    }
    state.views = keep;
    if rebuild {
        for (_, v) in state.views.clone() {
            set_parent(world, v, state.parking);
        }
        match state.top.take() {
            Some(Top::Pane(strip)) => {
                let _ = strip.unmount(world);
            }
            Some(Top::Split(sash)) => {
                let _ = sash.unmount(world);
            }
            None => {}
        }
        state.strips.clear();
        state.sashes.clear();
    }
    let top = draw(world, state, &tree.root, state.stage)?;
    state.top = Some(top);
    state.drawn = Some(key);
    // Views of tabs hidden by a maximized pane stay parked.
    Ok(())
}

fn draw(
    world: &mut World,
    state: &mut WsState,
    node: &PaneNode,
    parent: Entity,
) -> Result<Top, UiError> {
    match node {
        PaneNode::Pane(p) => {
            // Over glass or a clear fill, the strips stay clear so it shows.
            let translucent = state.props.pane_appearance.is_some()
                || match state.props.fill {
                    PaneFill::Transparent => true,
                    PaneFill::Theme(surface) => matches!(
                        surface,
                        crate::Surface::Glass | crate::Surface::Material | crate::Surface::Panel
                    ),
                };
            let props = TabStripProps::new(format!("Pane {}", p.id.0))
                .active(p.id == state.active)
                .translucent(translucent);
            let strip = TabStrip::mount(world, parent, UiId(p.id.0), props, &p.tabs, p.selected)?;
            for tab in &p.tabs {
                let view = view_for(world, state, tab.id);
                if let Some(panel) = strip.panel(world, tab.id) {
                    if world.get::<Parent>(view).map(|x| x.entity) != Some(panel) {
                        set_parent(world, view, panel);
                    }
                }
            }
            if let Some(bar) = world.get::<Parent>(strip.scroll).map(|x| x.entity) {
                if state.props.hide_single_tab && p.tabs.len() == 1 {
                    world.insert(bar, Hidden);
                } else {
                    world.remove::<Hidden>(bar);
                }
            }
            match &state.props.pane_appearance {
                Some(face) => {
                    world.insert(strip.root, *face);
                    world.insert(strip.root, Radius(14.0)); // design-lint: Glass pane strip corner, concentric with its panes.
                    world.insert(strip.root, CornerSmoothing::CONTINUOUS);
                }
                None => {
                    world.remove::<crate::SurfaceAppearance>(strip.root);
                    world.remove::<Radius>(strip.root);
                }
            }
            state.strips.retain(|(id, _)| *id != p.id);
            state.strips.push((p.id, strip));
            Ok(Top::Pane(strip))
        }
        PaneNode::Split(s) => {
            let props = SplitSashProps {
                axis: s.axis,
                leading_fill: state.props.fill,
                trailing_fill: state.props.fill,
                detents: state.props.detents.clone(),
                ..SplitSashProps::new(if s.axis == Axis::Row {
                    "Resize panes left and right"
                } else {
                    "Resize panes up and down"
                })
            };
            let sash = SplitSash::mount(world, parent, UiId(1 << 40 | s.id.0), props, s.ratio)?;
            state.sashes.retain(|(id, _)| *id != s.id);
            state.sashes.push((s.id, sash));
            draw(world, state, &s.first, sash.leading)?;
            draw(world, state, &s.second, sash.trailing)?;
            Ok(Top::Split(sash))
        }
    }
}

impl WorkspaceHandle {
    fn state(self, world: &World) -> Result<&WsState, UiError> {
        world.get::<WsState>(self.root).ok_or(UiError::Stale)
    }

    /// The stable content entity for `tab`: mount the tab's content here once.
    /// It moves with the tab between panes and splits.
    pub fn view(self, world: &World, tab: TabId) -> Option<Entity> {
        self.state(world)
            .ok()?
            .views
            .iter()
            .find(|(t, _)| *t == tab)
            .map(|(_, v)| *v)
    }

    /// The tab strip drawing `pane`, while it is on screen.
    pub fn strip(self, world: &World, pane: PaneId) -> Option<TabStripHandle> {
        self.state(world)
            .ok()?
            .strips
            .iter()
            .find(|(p, _)| *p == pane)
            .map(|(_, s)| *s)
    }

    /// The pane shown maximized, if any.
    pub fn maximized(self, world: &World) -> Option<PaneId> {
        self.state(world).ok()?.maximized
    }

    /// Fill the workspace with `pane`, or restore the layout if it already
    /// does. Other tabs' views are kept alive, hidden.
    pub fn toggle_maximize(self, world: &mut World, pane: PaneId) -> Result<(), UiError> {
        let mut state = self.state(world)?.clone();
        if state.tree.pane(pane).is_none() {
            return Err(UiError::InvalidProps);
        }
        state.maximized = if state.maximized == Some(pane) {
            None
        } else {
            Some(pane)
        };
        render(world, self.root, &mut state)?;
        world.insert(self.root, state);
        Ok(())
    }

    /// The nearest pane on `direction`'s side of the active pane, by laid-out
    /// geometry. Focuses its selected tab and reports it as
    /// [`WorkspaceEventKind::Activated`]; mount with it active to follow.
    pub fn focus_neighbor(self, world: &mut World, direction: SplitDirection) -> Option<PaneId> {
        let state = self.state(world).ok()?.clone();
        let rect_of = |pane: PaneId| -> Option<Rect> {
            let strip = state.strips.iter().find(|(p, _)| *p == pane)?.1;
            world.get::<Rect>(strip.root).copied()
        };
        let from = rect_of(state.active)?;
        let (fx, fy) = (from.x + from.w * 0.5, from.y + from.h * 0.5);
        let mut best: Option<(f32, PaneId)> = None;
        for (pane, _) in &state.strips {
            if *pane == state.active {
                continue;
            }
            let Some(r) = rect_of(*pane) else { continue };
            let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            let (ahead, across, overlap) = match direction {
                SplitDirection::Left => (
                    fx - cx,
                    (cy - fy).abs(),
                    r.y < from.y + from.h && from.y < r.y + r.h,
                ),
                SplitDirection::Right => (
                    cx - fx,
                    (cy - fy).abs(),
                    r.y < from.y + from.h && from.y < r.y + r.h,
                ),
                SplitDirection::Above => (
                    fy - cy,
                    (cx - fx).abs(),
                    r.x < from.x + from.w && from.x < r.x + r.w,
                ),
                SplitDirection::Below => (
                    cy - fy,
                    (cx - fx).abs(),
                    r.x < from.x + from.w && from.x < r.x + r.w,
                ),
            };
            if ahead <= 1.0 {
                continue;
            }
            // Prefer panes that share an edge band, then the closest.
            let score = ahead + across * 2.0 + if overlap { 0.0 } else { 10_000.0 };
            if best.is_none_or(|(b, _)| score < b) {
                best = Some((score, *pane));
            }
        }
        let (_, pane) = best?;
        let selected = state.tree.pane(pane)?.selected;
        let strip = state.strips.iter().find(|(p, _)| *p == pane)?.1;
        if let Some(tab) = strip.tab(world, selected) {
            request_focus(world, tab);
        }
        send(
            world,
            WorkspaceEvent {
                workspace: self.root,
                kind: WorkspaceEventKind::Activated {
                    pane,
                    tab: selected,
                },
            },
        );
        Some(pane)
    }

    /// Remove the workspace and every view.
    pub fn unmount(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        forget_interaction_targets(world, &[self.root]);
        despawn(world, self.root);
        Ok(())
    }
}

/// Turn strip and sash gestures into workspace events, and draw the drop cue.
pub(crate) fn sync(world: &mut World) {
    let strip_events: Vec<TabStripEvent> = events::<TabStripEvent>(world).to_vec();
    let sash_events: Vec<SplitSashChange> = events::<SplitSashChange>(world).to_vec();
    let theme = world
        .resource::<crate::UiTheme>()
        .cloned()
        .unwrap_or_default();
    for root in world.entities_with::<WsState>() {
        let state = world.get::<WsState>(root).cloned().unwrap();
        let pane_of_strip = |strip: Entity| {
            state
                .strips
                .iter()
                .find(|(_, s)| s.root == strip)
                .map(|(p, _)| *p)
        };
        let mut tree = state.tree.clone();
        let mut changed = false;
        let mut out = Vec::new();
        for e in &strip_events {
            let Some(pane) = pane_of_strip(e.strip) else {
                continue;
            };
            let next = match e.kind {
                TabStripEventKind::Activated(tab) => {
                    out.push(WorkspaceEventKind::Activated { pane, tab });
                    tree.select(tab)
                }
                TabStripEventKind::CloseRequested(tab) => {
                    out.push(WorkspaceEventKind::CloseRequested { tab });
                    None
                }
                TabStripEventKind::Reordered(m) => tree.reorder(m.id, m.target, m.place),
                TabStripEventKind::Moved(t) => {
                    pane_of_strip(t.to).and_then(|to| tree.move_tab(t.id, to, t.target, t.place))
                }
                TabStripEventKind::SplitRequested(r) => tree.split(r.id, pane, r.direction),
            };
            if let Some(next) = next {
                tree = next;
                changed = true;
            }
        }
        for e in &sash_events {
            let Some(split) = state
                .sashes
                .iter()
                .find(|(_, h)| h.sash == e.sash)
                .map(|(id, _)| *id)
            else {
                continue;
            };
            if let Some(next) = tree.set_ratio(split, e.ratio) {
                tree = next;
                changed = true;
            }
        }
        if changed {
            out.insert(0, WorkspaceEventKind::Changed(tree));
        }
        for kind in out {
            send(
                world,
                WorkspaceEvent {
                    workspace: root,
                    kind,
                },
            );
        }
        draw_cue(world, root, &state, &theme);
    }
}

/// While a tab is dragged over a pane, show where it would land: the half
/// on that side for an edge split, or the whole pane for a move.
fn draw_cue(world: &mut World, root: Entity, state: &WsState, theme: &crate::UiTheme) {
    let Some(origin) = world.get::<Rect>(root).copied() else {
        return;
    };
    let mut spot = None;
    for (_, strip) in &state.strips {
        let Some(cue) = world.get::<crate::drag::DropCue>(strip.body).copied() else {
            continue;
        };
        if !cue.accepted || cue.payload.kind != crate::tabs::TAB {
            continue;
        }
        let Some(r) = world.get::<Rect>(strip.root).copied() else {
            continue;
        };
        let half = |x: f32, y: f32, w: f32, h: f32| Rect { x, y, w, h };
        spot = Some(match cue.place {
            DropPlace::Edge(edge) => match SplitDirection::from_edge(edge) {
                SplitDirection::Left => half(r.x, r.y, r.w * 0.5, r.h),
                SplitDirection::Right => half(r.x + r.w * 0.5, r.y, r.w * 0.5, r.h),
                SplitDirection::Above => half(r.x, r.y, r.w, r.h * 0.5),
                SplitDirection::Below => half(r.x, r.y + r.h * 0.5, r.w, r.h * 0.5),
            },
            _ => r,
        });
    }
    let cue = state.cue;
    match spot {
        Some(r) => {
            let inset = 4.0;
            world.insert(
                cue,
                Layout {
                    width: Size::Px((r.w - inset * 2.0).max(0.0)),
                    height: Size::Px((r.h - inset * 2.0).max(0.0)),
                    ..Layout::column()
                },
            );
            world.insert(
                cue,
                Absolute {
                    left: Some(r.x - origin.x + inset),
                    top: Some(r.y - origin.y + inset),
                    ..Absolute::default()
                },
            );
            let accent = theme.color(crate::Token::Accent);
            world.insert(cue, accent.with_alpha(0.16));
            world.insert(
                cue,
                Border {
                    color: accent.with_alpha(0.65),
                    width: 2.0,
                },
            );
            world.insert(cue, Radius(crate::Corner::Overlay.points()));
            world.insert(cue, CornerSmoothing::CONTINUOUS);
            world.remove::<Hidden>(cue);
        }
        None => {
            world.insert(cue, Hidden);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> PaneTree {
        PaneTree::single(
            vec![
                TabSpec::new(1, "Shell"),
                TabSpec::new(2, "Logs"),
                TabSpec::new(3, "Notes"),
            ],
            TabId(1),
        )
        .unwrap()
    }

    #[test]
    fn single_refuses_bad_input() {
        assert!(PaneTree::single(vec![], TabId(1)).is_none());
        assert!(PaneTree::single(vec![TabSpec::new(1, "A")], TabId(2)).is_none());
        assert!(
            PaneTree::single(vec![TabSpec::new(1, "A"), TabSpec::new(1, "B")], TabId(1)).is_none()
        );
    }

    #[test]
    fn split_moves_a_tab_into_a_new_pane_on_that_side() {
        let t = tree();
        let s = t.split(TabId(2), PaneId(1), SplitDirection::Right).unwrap();
        let PaneNode::Split(split) = &s.root else {
            panic!("split root")
        };
        assert_eq!(split.axis, Axis::Row);
        let panes = s.panes();
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[0].id, PaneId(1));
        assert_eq!(panes[0].tabs.len(), 2);
        assert_eq!(panes[1].tabs[0].id, TabId(2));
        assert_eq!(panes[1].selected, TabId(2));
        // Left puts the new pane first.
        let left = t.split(TabId(2), PaneId(1), SplitDirection::Left).unwrap();
        assert_eq!(left.panes()[0].tabs[0].id, TabId(2));
        // Splitting a one-tab pane by its own tab changes nothing.
        let one = PaneTree::single(vec![TabSpec::new(1, "A")], TabId(1)).unwrap();
        assert!(one
            .split(TabId(1), PaneId(1), SplitDirection::Below)
            .is_none());
    }

    #[test]
    fn moving_the_last_tab_out_collapses_its_pane() {
        let t = tree()
            .split(TabId(2), PaneId(1), SplitDirection::Right)
            .unwrap();
        let right = t.pane_of(TabId(2)).unwrap();
        let back = t
            .move_tab(TabId(2), PaneId(1), Some(TabId(1)), DropPlace::After)
            .unwrap();
        assert!(matches!(back.root, PaneNode::Pane(_)), "split collapsed");
        assert!(back.pane(right).is_none());
        let p = back.pane(PaneId(1)).unwrap();
        assert_eq!(
            p.tabs.iter().map(|t| t.id.0).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(p.selected, TabId(2), "the moved tab is shown");
    }

    #[test]
    fn nested_splits_and_closing_collapse_upward() {
        let t = tree()
            .split(TabId(2), PaneId(1), SplitDirection::Right)
            .unwrap();
        let right = t.pane_of(TabId(2)).unwrap();
        let t = t.split(TabId(3), right, SplitDirection::Below).unwrap();
        assert_eq!(t.panes().len(), 3);
        // Close the bottom-right pane's only tab: it collapses into its sibling.
        let t2 = t.close_tab(TabId(3)).unwrap();
        assert_eq!(t2.panes().len(), 2);
        assert!(t2.is_valid());
        // Closing a selected tab selects a neighbour.
        let t3 = tree().close_tab(TabId(1)).unwrap();
        assert_eq!(t3.pane(PaneId(1)).unwrap().selected, TabId(2));
        // The last tab of the last pane stays.
        let one = PaneTree::single(vec![TabSpec::new(9, "Only")], TabId(9)).unwrap();
        assert!(one.close_tab(TabId(9)).is_none());
    }

    #[test]
    fn ratio_select_and_reorder_change_only_what_they_name() {
        let t = tree()
            .split(TabId(2), PaneId(1), SplitDirection::Below)
            .unwrap();
        let PaneNode::Split(s) = &t.root else {
            panic!()
        };
        let r = t.set_ratio(s.id, 0.99).unwrap();
        assert_eq!(r.split_node(s.id).unwrap().ratio, 0.95, "clamped");
        assert!(t.set_ratio(s.id, f64::NAN).is_none());
        assert!(t.set_ratio(SplitId(999), 0.3).is_none());
        assert_eq!(t.shape(), r.shape(), "a ratio keeps the shape");
        let sel = t.select(TabId(3)).unwrap();
        assert_eq!(sel.pane(PaneId(1)).unwrap().selected, TabId(3));
        assert!(t.select(TabId(1)).is_none(), "already shown");
        let re = t.reorder(TabId(3), TabId(1), DropPlace::Before).unwrap();
        assert_eq!(re.pane(PaneId(1)).unwrap().tabs[0].id, TabId(3));
        assert_ne!(t.shape(), re.shape(), "tab order is part of the shape");
    }
}
