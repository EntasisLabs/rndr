//! Semantic virtual list, sharing core Scroll geometry.
//! Uniform rows use `list_window`. Variable rows keep an integer anchor and
//! project it into the same `Scroll::offset`.
mod variable_geometry;
use super::{
    gesture, reconcile, CollectionEvent, CollectionEventKind, Item, ItemId, ListView, Membership,
    MembershipChange, RowSlot, SelectionMode, ViewProps,
};
use crate::{UiError, UiId};
use rndr_core::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};
use variable_geometry::{
    decide_window, ensure_visible, height_to_milli, heights_in_milli, mp_to_points, page_span,
    paint_error_mp, points_to_mp, prefix_sums, repair_anchor, WindowQuery,
};

/// Row renderer. Called for realized rows during layout; update children in place.
/// Row subtrees are ephemeral: on recycling they are destroyed before rebinding.
/// Keep application/editor state outside rows, keyed by ItemId. Nested controls
/// own focus/activation exclusively; their input never selects/activates the row.
pub type VirtualCompose = fn(&mut World, RowSlot, &Item);
/// Explicit optional command-palette behavior. Default semantic navigation never
/// selects and pointer activation never emits host Activated. Install on the root
/// only when the host intentionally wants these legacy palette conventions.
#[derive(Clone, Copy, Debug, Default)]
pub struct VirtualListPolicy {
    /// Pointer movement over passive row content changes the navigation key.
    pub hover_navigation: bool,
    /// Navigation (keyboard/hover) also selects. Off by default.
    pub selection_follows_navigation: bool,
    /// Two accepted row clicks within 400ms activate the stable key. Nested
    /// control clicks are excluded, as are cancelled drags/releases.
    pub double_click_activate: bool,
    /// External canonical focus owner for passive rows/viewport. Logical row
    /// navigation remains keyed here; embedded controls keep their own focus.
    /// When valid, rows and viewport leave Tab order (the owner participates).
    pub focus_owner: Option<Entity>,
}
impl Component for VirtualListPolicy {}
#[derive(Clone)]
struct VirtualView {
    key: UiId,
    props: ViewProps,
    items: Arc<[Item]>,
    indices: Arc<HashMap<ItemId, usize>>,
    stride: f32,
    viewport_height: f32,
    viewport_width: f32,
    compose: VirtualCompose,
    rows: BTreeMap<ItemId, RowSlot>,
    selected: Option<ItemId>,
    membership: Membership,
    active: Option<ItemId>,
    reported: Option<ItemId>,
    top: Entity,
    bottom: Entity,
    empty: Entity,
    pointer: Option<[f32; 2]>,
    last_click: Option<(ItemId, u64, u64)>,
    /// `None` keeps the uniform stride contract. `Some` is the variable-height path.
    variable: Option<VariableRows>,
}
impl Component for VirtualView {}

/// Supplied-height geometry. The anchor is the scroll identity; `projected`
/// is the last f32 paint offset written from it.
#[derive(Clone)]
struct VariableRows {
    heights: Arc<[i64]>,
    prefix: Arc<[i64]>,
    anchor: Option<ItemId>,
    remainder_mp: i64,
    projected: f32,
    /// Metadata, measurement, and jump own the anchor until the next realization.
    follow_anchor: bool,
}
#[derive(Clone, Copy)]
struct Owner {
    view: Entity,
    id: ItemId,
}
impl Component for Owner {}

/// Virtual list handle. Logical identity is stable; realized entities are not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualViewHandle {
    /// Core Scroll viewport; set height/width, but keep gap/padding zero.
    pub root: Entity,
}

/// Integer scroll identity of a [`ListView::mount_variable`] list.
///
/// The viewport's top edge sits `remainder_mp` milli-points into [`Self::id`].
/// One logical point is 1000 milli-points. A remainder equal to the row height
/// is the row's trailing edge and still names that id. Uniform
/// [`ListView::mount_virtual`] lists do not use this identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariableAnchor {
    /// Anchored row. Application state stays keyed by this id.
    pub id: ItemId,
    /// Non-negative milli-points from the top of [`Self::id`], at most that row's height.
    pub remainder_mp: i64,
}

enum RowMetric {
    Uniform(f32),
    Variable(Vec<i64>),
}
fn index_items(items: &[Item]) -> Result<HashMap<ItemId, usize>, UiError> {
    let mut indices = HashMap::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        if item.name.trim().is_empty() || indices.insert(item.id, i).is_some() {
            return Err(UiError::InvalidProps);
        }
    }
    Ok(indices)
}
impl ListView {
    /// Mount a uniform-height, viewport-bounded semantic list with no 1024-row
    /// limit. Metadata/index reconciliation is O(n); steady layout/row rendering
    /// is bounded by the visible window (not metadata count). Retained variable-height `mount` and TreeView are unchanged.
    /// Invalid input is rejected before mutation. Supports at most u32::MAX rows.
    pub fn mount_virtual(
        w: &mut World,
        parent: Entity,
        key: UiId,
        props: ViewProps,
        items: &[Item],
        row_height: f32,
        compose: VirtualCompose,
    ) -> Result<VirtualViewHandle, UiError> {
        if !w.is_alive(parent) || !w.has::<Layout>(parent) {
            return Err(UiError::Stale);
        }
        if props.name.trim().is_empty()
            || props.empty.trim().is_empty()
            || !row_height.is_finite()
            || row_height <= 0.0
            || items.len() > u32::MAX as usize
            || !(row_height * items.len() as f32).is_finite()
        {
            return Err(UiError::InvalidProps);
        }
        let indices = index_items(items)?;
        mount_prepared(
            w,
            parent,
            key,
            props,
            MountRequest {
                items,
                indices,
                metric: RowMetric::Uniform(row_height),
                compose,
            },
        )
    }

    /// Mount a variable-height list on the same [`VirtualViewHandle`] and Scroll
    /// viewport as [`Self::mount_virtual`]. There is no second list widget.
    ///
    /// `heights` is one finite, strictly positive point height per item. Heights
    /// convert to milli-points (1000 per point) and sum in an `i64` prefix.
    /// Scroll identity is a [`VariableAnchor`]: an [`ItemId`] plus a remainder
    /// inside that row. `Scroll::offset` stays the f32 paint projection.
    ///
    /// Remounting updates the prefix and keeps the anchor. A height or insertion
    /// above the anchor does not move it. Shrinking the anchored row clamps the
    /// remainder to the new height and keeps the id. Removing the id selects the
    /// next surviving id, then the previous, then the first row of a non-empty
    /// replacement, then a clear anchor when the list is empty. Reorder follows
    /// the id. Invalid heights, including a value that rounds below one
    /// milli-point, refuse before mutation. A uniform list on this key conflicts.
    pub fn mount_variable(
        w: &mut World,
        parent: Entity,
        key: UiId,
        props: ViewProps,
        items: &[Item],
        heights: &[f32],
        compose: VirtualCompose,
    ) -> Result<VirtualViewHandle, UiError> {
        if !w.is_alive(parent) || !w.has::<Layout>(parent) {
            return Err(UiError::Stale);
        }
        if props.name.trim().is_empty()
            || props.empty.trim().is_empty()
            || items.len() > u32::MAX as usize
            || heights.len() != items.len()
        {
            return Err(UiError::InvalidProps);
        }
        let heights = heights_in_milli(heights).ok_or(UiError::InvalidProps)?;
        let indices = index_items(items)?;
        mount_prepared(
            w,
            parent,
            key,
            props,
            MountRequest {
                items,
                indices,
                metric: RowMetric::Variable(heights),
                compose,
            },
        )
    }
}
struct MountRequest<'a> {
    items: &'a [Item],
    indices: HashMap<ItemId, usize>,
    metric: RowMetric,
    compose: VirtualCompose,
}
fn mount_prepared(
    w: &mut World,
    parent: Entity,
    key: UiId,
    props: ViewProps,
    request: MountRequest<'_>,
) -> Result<VirtualViewHandle, UiError> {
    let MountRequest {
        items,
        indices,
        metric,
        compose,
    } = request;
    let existing = children_of(w, parent).into_iter().find(|e| {
        super::key_at(w, *e)
            .or_else(|| crate::controls::key_at(w, *e))
            .or_else(|| crate::surfaces::key_at(w, *e))
            == Some(key)
    });
    let root = if let Some(e) = existing {
        if !w.has::<VirtualView>(e) {
            return Err(UiError::IdentityConflict);
        }
        validate(w, e)?;
        let variable_now = w
            .get::<VirtualView>(e)
            .is_some_and(|view| view.variable.is_some());
        let variable_next = matches!(metric, RowMetric::Variable(_));
        if variable_now != variable_next {
            return Err(UiError::IdentityConflict);
        }
        e
    } else {
        let e = w.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Px(280.),
                ..Layout::column()
            },
            Scroll::default(),
            Focusable,
            KeyNavigation(navigate),
            FocusTarget(focus_target),
            ViewportRows(realize),
        ));
        set_parent(w, e, parent);
        let top = spacer(w, e);
        let bottom = spacer(w, e);
        let empty = crate::text(w, e, &props.empty, crate::Typography::Secondary)?;
        w.insert(
            e,
            VirtualView {
                key,
                props: props.clone(),
                items: Arc::from([]),
                indices: Arc::new(HashMap::new()),
                stride: match &metric {
                    RowMetric::Uniform(height) => *height,
                    RowMetric::Variable(_) => 1.0,
                },
                viewport_height: 0.,
                viewport_width: 0.,
                compose,
                rows: BTreeMap::new(),
                selected: None,
                membership: Membership::default(),
                active: None,
                reported: None,
                top,
                bottom,
                empty,
                pointer: None,
                last_click: None,
                variable: None,
            },
        );
        e
    };
    let mut v = w.get::<VirtualView>(root).unwrap().clone();
    let focused = logical_focus(w, root, &v);
    let canonical_focus = w.resource::<Focus>().and_then(|f| f.entity);
    // Canonical focus may have changed since the last requests pass (e.g.
    // request_focus followed immediately by metadata replacement). Reconcile
    // that actual key, not a stale navigation cache. External owners keep
    // their explicit navigation key when this list does not own focus.
    v.active = focused.or(v.active);
    let old_index = v
        .active
        .and_then(|id| v.indices.get(&id).copied())
        .unwrap_or(0);
    // Cancel queued/armed requests for removed or newly disabled rows before
    // replacing metadata. Rebinding performs the same retirement recursively.
    for (id, slot) in &v.rows {
        if !indices
            .get(id)
            .is_some_and(|i| items[*i].enabled && props.enabled)
        {
            retire(w, slot.root);
        }
    }
    if !std::ptr::fn_addr_eq(v.compose, compose) {
        for slot in v.rows.values_mut() {
            retire(w, slot.root);
            reset_content(w, slot);
        }
    }
    v.last_click = None;
    v.props = props;
    let (old_order, old_anchor, old_remainder) = if matches!(metric, RowMetric::Variable(_)) {
        let order = v.items.iter().map(|item| item.id).collect::<Vec<_>>();
        let (anchor, remainder) = v
            .variable
            .as_ref()
            .map(|rows| (rows.anchor, rows.remainder_mp))
            .unwrap_or((None, 0));
        (order, anchor, remainder)
    } else {
        (Vec::new(), None, 0)
    };
    let previous_ids: Vec<ItemId> = v.items.iter().map(|item| item.id).collect();
    v.items = Arc::from(items);
    v.indices = Arc::new(indices);
    v.compose = compose;
    match metric {
        RowMetric::Uniform(height) => {
            v.stride = height;
            v.variable = None;
        }
        RowMetric::Variable(heights) => {
            let ids: Vec<ItemId> = items.iter().map(|item| item.id).collect();
            let (anchor, remainder_mp) =
                repair_anchor(&old_order, old_anchor, old_remainder, &ids, &heights);
            v.stride = heights.first().copied().map(mp_to_points).unwrap_or(1.0);
            v.variable = Some(VariableRows {
                prefix: Arc::from(prefix_sums(&heights)),
                heights: Arc::from(heights),
                anchor,
                remainder_mp,
                projected: 0.0,
                follow_anchor: true,
            });
        }
    }
    if (v.selected.is_some_and(|id| !item_enabled(&v, id))
        || v.props.selection == SelectionMode::None
        || !v.props.enabled)
        && v.selected.take().is_some()
    {
        emit(w, root, CollectionEventKind::Selected(None));
    }
    if matches!(
        v.props.selection,
        SelectionMode::Multiple | SelectionMode::Range
    ) {
        v.selected = None;
    }
    let logical_order: Vec<ItemId> = v.items.iter().map(|item| item.id).collect();
    let enabled_now: Vec<ItemId> = logical_order
        .iter()
        .copied()
        .filter(|id| v.props.enabled && item_enabled(&v, *id))
        .collect();
    let mode = v.props.selection;
    let change = reconcile(
        mode,
        &mut v.membership,
        &previous_ids,
        &logical_order,
        |id| enabled_now.contains(&id),
    );
    if change == MembershipChange::Set {
        emit(w, root, CollectionEventKind::SelectionSetChanged);
    }
    if !v.active.is_some_and(|id| item_enabled(&v, id)) {
        v.active = v
            .items
            .iter()
            .skip(old_index.min(v.items.len().saturating_sub(1)))
            .chain(v.items.iter())
            .find(|i| i.enabled)
            .map(|i| i.id);
    }
    w.get_mut::<Label>(v.empty).unwrap().text = v.props.empty.clone();
    w.insert(root, v);
    realize(w, root);
    if focused.is_some()
        && !canonical_focus.is_some_and(|f| {
            w.is_alive(f)
                && access_details(w, f).focus
                && owner(w, f).is_some_and(|o| {
                    Some(o.id) == focused && item_enabled(w.get::<VirtualView>(root).unwrap(), o.id)
                })
        })
    {
        if let Some(id) = w.get::<VirtualView>(root).and_then(|v| v.active) {
            if w.get::<VirtualView>(root).unwrap().props.enabled {
                VirtualViewHandle { root }.focus(w, id)?;
            } else {
                request_focus(w, root);
            }
        } else {
            request_focus(w, root);
        }
    }
    Ok(VirtualViewHandle { root })
}
// The content entity itself is caller-populated too (Label, Color, styles,
// editor state, etc.). Clearing only children leaks components across keys or
// renderer changes. Reuse the managed row root, but replace its full content.
fn reset_content(w: &mut World, slot: &mut RowSlot) {
    despawn(w, slot.content);
    slot.content = spacer(w, slot.root);
    w.get_mut::<Layout>(slot.content).unwrap().height = Size::Fill;
}
fn spacer(w: &mut World, parent: Entity) -> Entity {
    let e = w.spawn((Layout {
        width: Size::Fill,
        height: Size::Px(0.),
        ..Layout::column()
    },));
    set_parent(w, e, parent);
    e
}
pub(super) fn key_at(w: &World, e: Entity) -> Option<UiId> {
    w.get::<VirtualView>(e).map(|v| v.key)
}
pub(super) fn owns(w: &World, e: Entity) -> bool {
    ancestor_with::<VirtualView>(w, e).is_some()
}
fn emit(w: &mut World, view: Entity, kind: CollectionEventKind) {
    send(w, CollectionEvent { view, kind });
}
fn item_enabled(v: &VirtualView, id: ItemId) -> bool {
    v.indices.get(&id).is_some_and(|i| v.items[*i].enabled)
}
fn owner(w: &World, e: Entity) -> Option<Owner> {
    ancestor_with::<Owner>(w, e).and_then(|e| w.get::<Owner>(e).copied())
}
fn logical_focus(w: &World, root: Entity, v: &VirtualView) -> Option<ItemId> {
    let f = w.resource::<Focus>()?.entity?;
    if f == root {
        v.active
    } else {
        owner(w, f).filter(|o| o.view == root).map(|o| o.id)
    }
}
fn subtree(w: &World, e: Entity, out: &mut Vec<Entity>) {
    out.push(e);
    for child in children_of(w, e) {
        subtree(w, child, out);
    }
}
fn retire(w: &mut World, e: Entity) {
    let mut entities = Vec::new();
    subtree(w, e, &mut entities);
    forget_interaction_targets(w, &entities);
}
fn validate(w: &World, root: Entity) -> Result<(), UiError> {
    let v = w.get::<VirtualView>(root).ok_or(UiError::Stale)?;
    if !w.has::<Scroll>(root)
        || !w.has::<Layout>(root)
        || !w.has::<Label>(v.empty)
        || [v.top, v.bottom, v.empty]
            .iter()
            .any(|e| !w.has::<Layout>(*e) || w.get::<Parent>(*e).map(|p| p.entity) != Some(root))
        || v.rows.values().any(|s| {
            !w.has::<Layout>(s.root)
                || !w.has::<Layout>(s.content)
                || w.get::<Parent>(s.root).map(|p| p.entity) != Some(root)
                || w.get::<Parent>(s.content).map(|p| p.entity) != Some(s.root)
        })
    {
        return Err(UiError::Stale);
    }
    Ok(())
}
fn realize(world: &mut World, root: Entity) -> bool {
    if validate(world, root).is_err() {
        return false;
    }
    let Some(mut view) = world.get::<VirtualView>(root).cloned() else {
        return false;
    };
    let (geometry, mut changed) = reconcile_window(world, root, &mut view);
    changed |= reconcile_realized_rows(world, root, &mut view, &geometry.wanted);
    changed |= project_window(world, root, &view, &geometry);
    // Store before callbacks: renderers and nested component mounting can query
    // the canonical selection and key ownership without borrowing model state.
    world.insert(root, view.clone());
    compose_realized_rows(world, root, &view, &geometry.wanted);
    crate::style::resolve_subtree_styles(world, root);
    changed
}

struct RealizedWindow {
    wanted: Vec<ItemId>,
    top_height: f32,
    bottom_height: f32,
}

/// Geometry policy is pure: only a height transition can reveal canonical row
/// focus. Deliberate scrolling must not snap back on subsequent layout passes.
fn window_geometry(
    requested_offset: f32,
    viewport_height: f32,
    stride: f32,
    item_count: u32,
    resize_focus_index: Option<usize>,
) -> (f32, u32, u32) {
    let max_offset = (item_count as f32 * stride - viewport_height).max(0.);
    let mut offset = requested_offset.clamp(0., max_offset);
    if let Some(index) = resize_focus_index {
        let row_top = index as f32 * stride;
        offset = if row_top < offset {
            row_top
        } else if row_top + stride > offset + viewport_height {
            (row_top + stride - viewport_height).max(0.)
        } else {
            offset
        }
        .clamp(0., max_offset);
    }
    let (first, len) = list_window(offset, viewport_height, stride, item_count);
    (offset, first, len)
}

fn reconcile_window(
    world: &mut World,
    root: Entity,
    view: &mut VirtualView,
) -> (RealizedWindow, bool) {
    if view.variable.is_some() {
        return reconcile_variable(world, root, view);
    }
    let viewport_height = world.get::<Rect>(root).map(|rect| rect.h).unwrap_or(0.);
    let viewport_width = world.get::<Rect>(root).map(|rect| rect.w).unwrap_or(0.);
    let width_changed = viewport_width != view.viewport_width;
    view.viewport_width = viewport_width;
    let height_changed = viewport_height != view.viewport_height;
    let resize_focus_index = if height_changed {
        world
            .resource::<Focus>()
            .and_then(|focus| focus.entity)
            .and_then(|entity| owner(world, entity))
            .filter(|owner| owner.view == root)
            .and_then(|owner| view.indices.get(&owner.id).copied())
    } else {
        None
    };
    let requested_offset = world
        .get::<Scroll>(root)
        .map(|scroll| -scroll.offset[1])
        .unwrap_or(0.);
    let (offset, first, len) = window_geometry(
        requested_offset,
        viewport_height,
        view.stride,
        view.items.len() as u32,
        resize_focus_index,
    );
    if height_changed {
        view.viewport_height = viewport_height;
    }
    if let Some(scroll) = world.get_mut::<Scroll>(root) {
        scroll.offset[1] = -offset;
    }
    let wanted = view
        .items
        .iter()
        .skip(first as usize)
        .take(len as usize)
        .map(|item| item.id)
        .collect();
    (
        RealizedWindow {
            wanted,
            top_height: first as f32 * view.stride,
            bottom_height: (view.items.len() as u32 - first - len) as f32 * view.stride,
        },
        width_changed || height_changed,
    )
}

/// Variable rows share Scroll and row recycling. The integer anchor is the
/// scroll identity; a paint offset that differs from the last projection is input.
fn reconcile_variable(
    world: &mut World,
    root: Entity,
    view: &mut VirtualView,
) -> (RealizedWindow, bool) {
    let viewport_height = world.get::<Rect>(root).map(|rect| rect.h).unwrap_or(0.);
    let viewport_width = world.get::<Rect>(root).map(|rect| rect.w).unwrap_or(0.);
    let width_changed = viewport_width != view.viewport_width;
    view.viewport_width = viewport_width;
    let height_changed = viewport_height != view.viewport_height;
    let resize_focus_index = if height_changed {
        world
            .resource::<Focus>()
            .and_then(|focus| focus.entity)
            .and_then(|entity| owner(world, entity))
            .filter(|owner| owner.view == root)
            .and_then(|owner| view.indices.get(&owner.id).copied())
    } else {
        None
    };
    if height_changed {
        view.viewport_height = viewport_height;
    }
    let Some(variable) = view.variable.clone() else {
        return (
            RealizedWindow {
                wanted: Vec::new(),
                top_height: 0.,
                bottom_height: 0.,
            },
            false,
        );
    };
    let anchor_index = variable
        .anchor
        .and_then(|id| view.indices.get(&id).copied());
    let paint = world
        .get::<Scroll>(root)
        .map(|scroll| -scroll.offset[1])
        .unwrap_or(0.);
    let decision = decide_window(
        &variable.heights,
        &variable.prefix,
        WindowQuery {
            paint_points: paint,
            viewport_points: viewport_height,
            follow_anchor: variable.follow_anchor,
            projected: variable.projected,
            anchor_index,
            remainder_mp: variable.remainder_mp,
            resize_focus_index,
        },
    );
    if let Some(rows) = view.variable.as_mut() {
        rows.anchor = decision
            .anchor_index
            .and_then(|index| view.items.get(index).map(|item| item.id));
        rows.remainder_mp = decision.remainder_mp;
        rows.projected = decision.offset_points;
        rows.follow_anchor = false;
    }
    if let Some(scroll) = world.get_mut::<Scroll>(root) {
        scroll.offset[1] = -decision.offset_points;
    }
    let wanted = view
        .items
        .iter()
        .skip(decision.first)
        .take(decision.len)
        .map(|item| item.id)
        .collect();
    (
        RealizedWindow {
            wanted,
            top_height: decision.top,
            bottom_height: decision.bottom,
        },
        width_changed || height_changed,
    )
}

/// Retire interaction and park focus before recycling content. Row allocation
/// order and LIFO reuse are retained; callbacks run only after model publication.
fn reconcile_realized_rows(
    w: &mut World,
    root: Entity,
    v: &mut VirtualView,
    wanted: &[ItemId],
) -> bool {
    let wanted_set: HashSet<_> = wanted.iter().copied().collect();
    let old: Vec<_> = v.rows.keys().copied().collect();
    let mut spare = Vec::new();
    let mut changed = false;
    for id in old {
        if !wanted_set.contains(&id) {
            let mut slot = v.rows.remove(&id).unwrap();
            // Park focus on the viewport, preserving the logical stable ID.
            if w.resource::<Focus>()
                .and_then(|f| f.entity)
                .is_some_and(|f| ancestor_with::<Owner>(w, f) == Some(slot.root))
            {
                if item_enabled(v, id) {
                    v.active = Some(id);
                }
                request_focus(w, root);
            }
            retire(w, slot.root);
            reset_content(w, &mut slot);
            spare.push(slot);
            changed = true;
        }
    }
    for id in wanted {
        if !v.rows.contains_key(id) {
            let slot = spare.pop().unwrap_or_else(|| {
                let row = w.spawn((Layout::column(), Focusable, ReleaseActivation));
                set_parent(w, row, root);
                let content = spacer(w, row);
                w.get_mut::<Layout>(content).unwrap().height = Size::Fill;
                RowSlot { root: row, content }
            });
            w.insert(
                slot.root,
                Owner {
                    view: root,
                    id: *id,
                },
            );
            v.rows.insert(*id, slot);
            changed = true;
        }
    }
    for slot in spare {
        despawn(w, slot.root);
    }
    changed
}

fn project_window(w: &mut World, root: Entity, v: &VirtualView, geometry: &RealizedWindow) -> bool {
    let mut changed = false;
    for (e, height) in [
        (v.top, geometry.top_height),
        (v.bottom, geometry.bottom_height),
    ] {
        let l = w.get_mut::<Layout>(e).unwrap();
        changed |= l.height != Size::Px(height);
        l.height = Size::Px(height);
    }
    w.insert(
        root,
        Children {
            list: std::iter::once(v.top)
                .chain(geometry.wanted.iter().map(|id| v.rows[id].root))
                .chain([v.bottom, v.empty])
                .collect(),
        },
    );
    if v.items.is_empty() {
        w.remove::<Hidden>(v.empty);
    } else {
        w.insert(v.empty, Hidden);
    }
    w.insert(
        root,
        TabStop(
            (v.rows.is_empty() || !v.active.is_some_and(|id| v.rows.contains_key(&id)))
                && !external_focus_owner(w, root),
        ),
    );
    w.insert(root, Semantics { name: Some(v.props.name.clone()), description: "Arrows move focus. Space/click selects. Enter activates. Embedded controls own their input.".into(), readonly: false });
    w.insert(
        root,
        CollectionAccess {
            role: AccessRole::List,
            expanded: None,
            level: None,
            parent: None,
            position: None,
            set_size: None,
            multiselect: matches!(
                v.props.selection,
                super::SelectionMode::Multiple | super::SelectionMode::Range
            ),
        },
    );
    if v.props.enabled {
        w.remove::<ControlDisabled>(root);
    } else {
        w.insert(root, ControlDisabled);
    }
    changed
}

fn compose_realized_rows(w: &mut World, root: Entity, v: &VirtualView, wanted: &[ItemId]) {
    for &id in wanted {
        let slot = v.rows[&id];
        let item = &v.items[v.indices[&id]];
        let row_height = match &v.variable {
            Some(variable) => mp_to_points(variable.heights[v.indices[&id]]),
            None => v.stride,
        };
        w.insert(
            slot.root,
            Layout {
                width: Size::Fill,
                height: Size::Px(row_height),
                ..Layout::column()
            },
        );
        w.insert(
            slot.root,
            Button {
                action: "rndr-ui:select".into(),
                enabled: item.enabled && v.props.enabled,
            },
        );
        w.insert(slot.root, KeyNavigation(navigate));
        w.insert(slot.root, FocusTarget(focus_target));
        w.insert(slot.root, ActivationHandler(activate));
        w.insert(
            slot.root,
            TabStop(v.active == Some(id) && !external_focus_owner(w, root)),
        );
        w.insert(slot.root, SelectedState(row_selected(v, id)));
        w.insert(
            slot.root,
            crate::UiRecipe(crate::UiStyle {
                background: Some(if row_selected(v, id) {
                    crate::Token::Selected.into()
                } else {
                    let theme = w.resource::<crate::UiTheme>().cloned().unwrap_or_default();
                    crate::controls::host_plane(w, slot.root, &theme)
                }),
                corner: Some(crate::Corner::Compact),
                ..Default::default()
            }),
        );
        w.insert(
            slot.root,
            Semantics {
                name: Some(item.name.clone()),
                ..Semantics::default()
            },
        );
        bind_row_drag(w, root, v, id, slot.root, item);
        w.insert(
            slot.root,
            CollectionAccess {
                role: AccessRole::ListItem,
                expanded: None,
                level: None,
                parent: None,
                position: None,
                set_size: None,
                multiselect: false,
            },
        );
        // Disabled ancestry is inherited by embedded controls too.
        if item.enabled {
            w.remove::<ControlDisabled>(slot.root);
        } else {
            w.insert(slot.root, ControlDisabled);
        }
        (v.compose)(w, slot, item);
    }
}
fn bind_row_drag(
    w: &mut World,
    root: Entity,
    view: &VirtualView,
    id: ItemId,
    row: Entity,
    item: &Item,
) {
    let live = view.props.reorder && view.props.enabled && item.enabled;
    if !live {
        w.remove::<crate::drag::DragSource>(row);
        w.remove::<crate::drag::DropTarget>(row);
        return;
    }
    w.insert(
        row,
        crate::drag::DragSource {
            payload: crate::drag::DragPayload {
                kind: crate::drag::LIST_ROW,
                value: id.0,
                owner: Some(root),
            },
            enabled: true,
            name: item.name.clone(),
            keyboard: crate::drag::DragKeyboard::Host,
        },
    );
    w.insert(
        row,
        crate::drag::DropTarget {
            enabled: true,
            kinds: vec![crate::drag::LIST_ROW],
            owner: Some(root),
            geometry: crate::drag::DropGeometry::reorder(Axis::Column),
            gate: Some(virtual_gate),
        },
    );
}
fn virtual_gate(
    world: &World,
    payload: crate::drag::DragPayload,
    target: Entity,
    place: crate::drag::DropPlace,
) -> bool {
    let Some(row) = owner(world, target) else {
        return false;
    };
    if payload.owner != Some(row.view) {
        return false;
    }
    let Some(view) = world.get::<VirtualView>(row.view) else {
        return false;
    };
    super::reorder_list(view.items.as_ref(), ItemId(payload.value), row.id, place).is_some()
}
pub(super) fn note_drop(world: &mut World, drop: crate::drag::DragDrop) -> bool {
    let Some(root) = drop.payload.owner else {
        return false;
    };
    if !world.has::<VirtualView>(root) {
        return false;
    }
    let Some(view) = world.get::<VirtualView>(root).cloned() else {
        return true;
    };
    if !view.props.reorder {
        return true;
    }
    let Some(target) = owner(world, drop.target) else {
        return true;
    };
    if target.view != root {
        return true;
    }
    let id = ItemId(drop.payload.value);
    if super::reorder_list(view.items.as_ref(), id, target.id, drop.place).is_none() {
        return true;
    }
    let name = item_name(&view, id);
    let target_name = item_name(&view, target.id);
    emit(
        world,
        root,
        CollectionEventKind::Reordered(super::ItemMove {
            id,
            target: target.id,
            place: drop.place,
        }),
    );
    crate::drag::announce(
        world,
        &format!(
            "Moved {name} {} {target_name}.",
            crate::drag::place_word(drop.place)
        ),
    );
    true
}
pub(super) fn reorder_key(world: &mut World, focus: Entity, key: NamedKey) -> bool {
    let root = if world.has::<VirtualView>(focus) {
        focus
    } else if let Some(row) = owner(world, focus) {
        row.view
    } else {
        return false;
    };
    let Some(view) = world.get::<VirtualView>(root).cloned() else {
        return false;
    };
    if !view.props.reorder || !view.props.enabled {
        return false;
    }
    let Some(id) = logical_focus(world, root, &view) else {
        crate::drag::announce(world, "Cannot move.");
        return true;
    };
    if !item_enabled(&view, id) {
        crate::drag::announce(world, "Cannot move.");
        return true;
    }
    let order: Vec<ItemId> = view
        .items
        .iter()
        .filter(|item| item.enabled)
        .map(|item| item.id)
        .collect();
    let name = item_name(&view, id);
    let index = order.iter().position(|item| *item == id);
    let movement = index.and_then(|index| match key {
        NamedKey::ArrowUp if index > 0 => Some((order[index - 1], crate::drag::DropPlace::Before)),
        NamedKey::ArrowDown => order
            .get(index + 1)
            .copied()
            .map(|target| (target, crate::drag::DropPlace::After)),
        _ => None,
    });
    match movement {
        Some((target, place))
            if super::reorder_list(view.items.as_ref(), id, target, place).is_some() =>
        {
            let target_name = item_name(&view, target);
            emit(
                world,
                root,
                CollectionEventKind::Reordered(super::ItemMove { id, target, place }),
            );
            crate::drag::announce(
                world,
                &format!(
                    "Moved {name} {} {target_name}.",
                    crate::drag::place_word(place)
                ),
            );
        }
        _ => crate::drag::announce(world, &format!("Cannot move {name}.")),
    }
    true
}
fn item_name(view: &VirtualView, id: ItemId) -> String {
    view.items
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.name.clone())
        .unwrap_or_default()
}
fn focus_target(w: &mut World, entity: Entity) -> Entity {
    let row = w.get::<Owner>(entity).copied();
    let root = row.map(|o| o.view).unwrap_or(entity);
    let external = w
        .get::<VirtualListPolicy>(root)
        .and_then(|p| p.focus_owner)
        .filter(|owner| access_details(w, *owner).focus);
    if let Some(external) = external {
        if let Some(row) = row {
            if let Some(v) = w.get_mut::<VirtualView>(root) {
                v.active = Some(row.id);
            }
        }
        external
    } else {
        entity
    }
}
fn external_focus_owner(w: &World, root: Entity) -> bool {
    w.get::<VirtualListPolicy>(root)
        .and_then(|p| p.focus_owner)
        .is_some_and(|e| access_details(w, e).focus)
}
fn row_selected(view: &VirtualView, id: ItemId) -> bool {
    match view.props.selection {
        SelectionMode::None => false,
        SelectionMode::Single => view.selected == Some(id),
        SelectionMode::Multiple | SelectionMode::Range => view.membership.ids.contains(&id),
    }
}
fn apply_virtual_gesture(w: &mut World, root: Entity, id: ItemId) -> Result<(), UiError> {
    let mut view = w.get::<VirtualView>(root).ok_or(UiError::Stale)?.clone();
    if !view.props.enabled {
        return Err(UiError::InvalidProps);
    }
    let order: Vec<ItemId> = view.items.iter().map(|item| item.id).collect();
    let enabled_now: Vec<ItemId> = order
        .iter()
        .copied()
        .filter(|id| item_enabled(&view, *id))
        .collect();
    let shift = w.resource::<Input>().is_some_and(|input| input.shift);
    let mode = view.props.selection;
    let change = gesture(
        mode,
        &mut view.selected,
        &mut view.membership,
        id,
        shift,
        &order,
        |id| enabled_now.contains(&id),
    );
    w.insert(root, view);
    match change {
        MembershipChange::Quiet => {}
        MembershipChange::Single(selected) => {
            emit(w, root, CollectionEventKind::Selected(selected))
        }
        MembershipChange::Set => emit(w, root, CollectionEventKind::SelectionSetChanged),
    }
    Ok(())
}
fn activate(w: &mut World, e: Entity) {
    if let Some(o) = w.get::<Owner>(e).copied() {
        let accepted = apply_virtual_gesture(w, o.view, o.id).is_ok();
        // Click-to-activate views (inline choices) report the row only when
        // the view accepted the gesture; a disabled or stale view stays quiet.
        if w.has::<super::ActivateOnClick>(o.view) {
            if accepted {
                emit(w, o.view, CollectionEventKind::Activated(o.id));
            }
            return;
        }
        if w.get::<VirtualListPolicy>(o.view)
            .is_some_and(|p| p.double_click_activate)
            && w.resource::<Input>().is_some_and(|i| i.pointer.released)
        {
            let (frame, ms) = w
                .resource::<Time>()
                .map(|t| (t.frame, t.now.as_millis() as u64))
                .unwrap_or((0, 0));
            let v = w.get_mut::<VirtualView>(o.view).unwrap();
            let double = v.last_click.is_some_and(|(id, old_frame, old_ms)| {
                id == o.id && frame > old_frame && ms.saturating_sub(old_ms) <= 400
            });
            v.last_click = if double {
                None
            } else {
                Some((o.id, frame, ms))
            };
            if double {
                emit(w, o.view, CollectionEventKind::Activated(o.id));
            }
        }
    }
}
fn navigate(w: &mut World, e: Entity, key: &KeyEvent) -> bool {
    navigate_impl(w, e, key, false)
}
fn navigate_impl(w: &mut World, e: Entity, key: &KeyEvent, external: bool) -> bool {
    let root = w.get::<Owner>(e).map(|o| o.view).unwrap_or(e);
    let Some(v) = w.get::<VirtualView>(root).cloned() else {
        return false;
    };
    // This hook is installed ONLY on the viewport/row, never on embedded controls.
    let LogicalKey::Named(k) = key.logical else {
        return false;
    };
    if !matches!(
        k,
        NamedKey::ArrowUp
            | NamedKey::ArrowDown
            | NamedKey::Home
            | NamedKey::End
            | NamedKey::PageUp
            | NamedKey::PageDown
            | NamedKey::Enter
    ) || key.modifiers.command()
        || key.modifiers.alt
        || key.modifiers.shift
    {
        return false;
    }
    if events::<WindowFocus>(w).contains(&WindowFocus::Blurred) {
        return true;
    }
    if key.released
        || key.synthetic
        || !v.props.enabled
        || w.resource::<Input>()
            .is_some_and(|i| i.ime_enabled || !i.ime_preedit.is_empty() || !i.ime_commit.is_empty())
    {
        return true;
    }
    let id = if external
        || w.get::<VirtualListPolicy>(root)
            .is_some_and(|p| p.hover_navigation)
    {
        v.active.or_else(|| logical_focus(w, root, &v))
    } else {
        logical_focus(w, root, &v).or(v.active)
    };
    if k == NamedKey::Enter {
        if !key.repeat {
            if let Some(id) = id.filter(|id| item_enabled(&v, *id)) {
                emit(w, root, CollectionEventKind::Activated(id));
            }
        }
        return true;
    }
    if v.items.is_empty() {
        return true;
    }
    let at = id.and_then(|id| v.indices.get(&id).copied()).unwrap_or(0);
    let page = match &v.variable {
        Some(variable) => {
            let height = w.get::<Rect>(root).map(|rect| rect.h).unwrap_or(0.);
            page_span(
                &variable.prefix,
                at,
                points_to_mp(height).max(0),
                k == NamedKey::PageDown,
            )
        }
        None => (w.get::<Rect>(root).map(|r| r.h).unwrap_or(v.stride) / v.stride)
            .floor()
            .max(1.) as usize,
    };
    let target = match k {
        NamedKey::Home => v.items.iter().find(|i| i.enabled),
        NamedKey::End => v.items.iter().rev().find(|i| i.enabled),
        NamedKey::ArrowUp | NamedKey::PageUp => v.items[..at
            .saturating_sub(if k == NamedKey::PageUp { page } else { 1 })
            .saturating_add(1)]
            .iter()
            .rev()
            .find(|i| i.enabled),
        _ => v
            .items
            .iter()
            .skip(
                (at + if k == NamedKey::PageDown { page } else { 1 })
                    .min(v.items.len().saturating_sub(1)),
            )
            .find(|i| i.enabled),
    }
    .map(|i| i.id);
    if let Some(id) = target {
        if external {
            let _ = (VirtualViewHandle { root }).reveal(w, id);
            w.get_mut::<VirtualView>(root).unwrap().active = Some(id);
        } else {
            let _ = (VirtualViewHandle { root }).focus(w, id);
        }
        if w.get::<VirtualListPolicy>(root)
            .is_some_and(|p| p.selection_follows_navigation)
            && w.get::<VirtualView>(root)
                .is_some_and(|view| view.props.selection == SelectionMode::Single)
        {
            let _ = (VirtualViewHandle { root }).select(w, Some(id));
        }
    }
    true
}
/// Report canonical focus changes once per Input, not every layout refresh.
pub(super) fn chrome(world: &mut World) {
    let theme = world
        .resource::<crate::UiTheme>()
        .cloned()
        .unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|focus| focus.entity);
    let hovered = world
        .resource::<Input>()
        .and_then(|input| hit_test(world, input.pointer.position[0], input.pointer.position[1]));
    for root in world.entities_with::<VirtualView>() {
        let Some(view) = world.get::<VirtualView>(root).cloned() else {
            continue;
        };
        for (id, slot) in &view.rows {
            let Some(item) = view.indices.get(id).map(|index| &view.items[*index]) else {
                continue;
            };
            let enabled = item.enabled && view.props.enabled;
            let selected = row_selected(&view, *id);
            let hover = hovered.is_some_and(|hit| {
                hit == slot.root || ancestor_with::<Owner>(world, hit) == Some(slot.root)
            });
            let pressed = interaction_pressed(world, slot.root);
            let row_focus = focus.is_some_and(|focus| {
                focus == slot.root || ancestor_with::<Owner>(world, focus) == Some(slot.root)
            });
            // At rest (and disabled) a row shows the plane it sits on: the
            // view's content fill normally, or a host overlay such as a
            // palette popup when the view itself is clear.
            let rest = crate::controls::host_plane(world, slot.root, &theme);
            let fill: crate::UiColor = if !enabled {
                rest
            } else if pressed {
                crate::Token::ControlPressed.into()
            } else if hover && !selected {
                crate::Token::ControlHover.into()
            } else if selected {
                crate::Token::Selected.into()
            } else {
                rest
            };
            world.insert(
                slot.root,
                crate::UiRecipe(crate::UiStyle {
                    background: Some(fill),
                    corner: Some(crate::Corner::Compact),
                    ..crate::UiStyle::default()
                }),
            );
            if row_focus && enabled && crate::style::focus_visible(world) {
                world.insert(slot.root, crate::style::keyboard_focus_ring(&theme));
            } else {
                world.remove::<Border>(slot.root);
            }
            let mut labels = vec![slot.content];
            let mut index = 0;
            while index < labels.len() {
                labels.extend(children_of(world, labels[index]));
                index += 1;
            }
            let mut tip = None;
            for entity in labels {
                if let Some(label) = world.get_mut::<Label>(entity) {
                    // An icon glyph is not text: never cut it to `…` or let
                    // it stand in for the row's truncation tip.
                    if !label.text.is_empty() && label.text.chars().all(rndr_core::is_icon_scalar) {
                        continue;
                    }
                    if !label.text.contains('\n') {
                        label.overflow = TextOverflow::Ellipsis;
                    }
                    tip.get_or_insert(entity);
                }
            }
            if let Some(label) = tip {
                crate::inputs::sync_truncation_tooltip(world, slot.root, label, &item.name);
            }
        }
    }
}

pub(super) fn requests(w: &mut World) {
    for root in w.entities_with::<VirtualView>() {
        let mut v = w.get::<VirtualView>(root).unwrap().clone();
        if w.get::<VirtualListPolicy>(root)
            .is_some_and(|p| p.hover_navigation)
        {
            w.insert_resource(MotionWatch { active: true });
        }
        let pointer = w.resource::<Input>().map(|i| i.pointer.position);
        if let Some(position) = pointer {
            let moved = v.pointer.is_some_and(|previous| previous != position);
            v.pointer = Some(position);
            if moved
                && v.props.enabled
                && w.get::<VirtualListPolicy>(root)
                    .is_some_and(|p| p.hover_navigation)
            {
                if let Some(hit) = hit_test(w, position[0], position[1]) {
                    if let Some(o) =
                        owner(w, hit).filter(|o| o.view == root && item_enabled(&v, o.id))
                    {
                        let row = v.rows[&o.id].root;
                        // The nearest control owns its input. Passive label hits
                        // belong to the row; nested Buttons/Checkboxes never do.
                        if ancestor_with::<Button>(w, hit) == Some(row) {
                            v.active = Some(o.id);
                            if w.get::<VirtualListPolicy>(root)
                                .is_some_and(|p| p.selection_follows_navigation)
                                && v.props.selection == SelectionMode::Single
                                && v.selected != Some(o.id)
                            {
                                v.selected = Some(o.id);
                                emit(w, root, CollectionEventKind::Selected(Some(o.id)));
                            }
                        }
                    }
                }
            }
        }
        let f = logical_focus(w, root, &v);
        if f != v.reported {
            if let Some(id) = f {
                v.active = Some(id);
            }
        }
        if f != v.reported {
            emit(w, root, CollectionEventKind::Focused(f));
            v.reported = f;
        }
        w.insert(root, v);
    }
}
fn write_variable_anchor(
    w: &mut World,
    root: Entity,
    id: Option<ItemId>,
    remainder_mp: i64,
) -> Result<(), UiError> {
    let position = {
        let view = w.get::<VirtualView>(root).ok_or(UiError::Stale)?;
        let rows = view.variable.as_ref().ok_or(UiError::InvalidProps)?;
        match id.and_then(|item| view.indices.get(&item).copied()) {
            Some(index) => rows.prefix[index] + remainder_mp,
            None => 0,
        }
    };
    let offset = mp_to_points(position);
    {
        let view = w.get_mut::<VirtualView>(root).ok_or(UiError::Stale)?;
        let rows = view.variable.as_mut().ok_or(UiError::InvalidProps)?;
        rows.anchor = id;
        rows.remainder_mp = remainder_mp;
        rows.follow_anchor = true;
        rows.projected = offset;
    }
    if let Some(scroll) = w.get_mut::<Scroll>(root) {
        scroll.offset[1] = -offset;
    }
    Ok(())
}
impl VirtualViewHandle {
    /// Stable row identity for a currently mounted embedded control/event target.
    /// Returns None for stale entities or entities owned by another list.
    pub fn item_for_entity(self, w: &World, entity: Entity) -> Option<ItemId> {
        owner(w, entity)
            .filter(|o| o.view == self.root)
            .map(|o| o.id)
    }
    /// Current selected stable key for `None` and `Single`.
    /// `Multiple` and `Range` keep this empty; read [`Self::selection`].
    pub fn selected(self, w: &World) -> Option<ItemId> {
        w.get::<VirtualView>(self.root).and_then(|v| v.selected)
    }
    /// Ids in the `Multiple` or `Range` set. Empty for `None` and `Single`.
    pub fn selection(self, w: &World) -> std::collections::BTreeSet<ItemId> {
        w.get::<VirtualView>(self.root)
            .map(|view| view.membership.ids.clone())
            .unwrap_or_default()
    }
    /// Range origin. `None` unless this list is in `Range` and an anchor exists.
    pub fn range_anchor(self, w: &World) -> Option<ItemId> {
        let view = w.get::<VirtualView>(self.root)?;
        (view.props.selection == SelectionMode::Range).then_some(())?;
        view.membership.anchor
    }
    /// Canonical/logical focus, including a row parked on its viewport by scroll.
    pub fn focused(self, w: &World) -> Option<ItemId> {
        w.get::<VirtualView>(self.root)
            .and_then(|v| logical_focus(w, self.root, v))
    }
    /// A currently realized slot, NOT a persistent entity identity.
    pub fn row(self, w: &World, id: ItemId) -> Option<RowSlot> {
        w.get::<VirtualView>(self.root)?.rows.get(&id).copied()
    }
    /// Metadata row count (not realized entity count).
    pub fn len(self, w: &World) -> usize {
        w.get::<VirtualView>(self.root)
            .map(|v| v.items.len())
            .unwrap_or(0)
    }
    /// True when no logical records are present.
    pub fn is_empty(self, w: &World) -> bool {
        self.len(w) == 0
    }
    /// Select without focus/reveal/activation. None clears selection.
    /// `None` and `Single` keep this contract, including `Selected(Option<ItemId>)`.
    /// `Multiple` and `Range` reject `Some`: the selection gesture changes
    /// membership, and `None` clears the set.
    pub fn select(self, w: &mut World, id: Option<ItemId>) -> Result<(), UiError> {
        validate(w, self.root)?;
        let v = w.get_mut::<VirtualView>(self.root).ok_or(UiError::Stale)?;
        if matches!(
            v.props.selection,
            SelectionMode::Multiple | SelectionMode::Range
        ) {
            if id.is_some() || !v.props.enabled {
                return Err(UiError::InvalidProps);
            }
            if v.membership.ids.is_empty() && v.membership.anchor.is_none() {
                return Ok(());
            }
            v.membership.ids.clear();
            v.membership.anchor = None;
            emit(w, self.root, CollectionEventKind::SelectionSetChanged);
            return Ok(());
        }
        if !v.props.enabled
            || id.is_some_and(|id| v.props.selection == SelectionMode::None || !item_enabled(v, id))
        {
            return Err(UiError::InvalidProps);
        }
        if v.selected != id {
            v.selected = id;
            emit(w, self.root, CollectionEventKind::Selected(id));
        }
        Ok(())
    }
    /// Integer scroll identity. `None` for a uniform list, an empty variable list, or a stale handle.
    pub fn anchor(self, w: &World) -> Option<VariableAnchor> {
        let view = w.get::<VirtualView>(self.root)?;
        let rows = view.variable.as_ref()?;
        Some(VariableAnchor {
            id: rows.anchor?,
            remainder_mp: rows.remainder_mp,
        })
    }
    /// Place the viewport's top edge `remainder_mp` milli-points into `id`.
    ///
    /// Refuses a uniform list, an unknown id, a negative remainder, or a
    /// remainder above that row's height, before mutation. A position past the
    /// scrollable end clamps during layout. One point is 1000 milli-points.
    pub fn jump(self, w: &mut World, id: ItemId, remainder_mp: i64) -> Result<(), UiError> {
        validate(w, self.root)?;
        let height = {
            let view = w.get::<VirtualView>(self.root).ok_or(UiError::Stale)?;
            let rows = view.variable.as_ref().ok_or(UiError::InvalidProps)?;
            let index = *view.indices.get(&id).ok_or(UiError::InvalidProps)?;
            rows.heights[index]
        };
        if remainder_mp < 0 || remainder_mp > height {
            return Err(UiError::InvalidProps);
        }
        write_variable_anchor(w, self.root, Some(id), remainder_mp)?;
        layout_propagate(w);
        Ok(())
    }
    /// Replace one supplied height. The prefix updates and the anchor id stays.
    ///
    /// A non-finite, zero, or negative height, and a height that rounds below
    /// one milli-point, refuses before mutation. Shrinking the anchored row
    /// clamps the remainder to the new height. Scroll does not reset to zero.
    pub fn measure_height(self, w: &mut World, id: ItemId, height: f32) -> Result<(), UiError> {
        validate(w, self.root)?;
        let milli = height_to_milli(height).ok_or(UiError::InvalidProps)?;
        let (anchor, remainder, heights, prefix) = {
            let view = w.get::<VirtualView>(self.root).ok_or(UiError::Stale)?;
            let rows = view.variable.as_ref().ok_or(UiError::InvalidProps)?;
            let index = *view.indices.get(&id).ok_or(UiError::InvalidProps)?;
            let old = rows.heights[index];
            let total = rows.prefix.last().copied().unwrap_or(0);
            if milli > old && total.checked_add(milli - old).is_none() {
                return Err(UiError::InvalidProps);
            }
            let mut heights = rows.heights.to_vec();
            heights[index] = milli;
            let mut remainder = rows.remainder_mp;
            if rows.anchor == Some(id) {
                remainder = remainder.clamp(0, milli);
            }
            let prefix = prefix_sums(&heights);
            (rows.anchor, remainder, heights, prefix)
        };
        {
            let view = w.get_mut::<VirtualView>(self.root).ok_or(UiError::Stale)?;
            let rows = view.variable.as_mut().ok_or(UiError::InvalidProps)?;
            rows.heights = Arc::from(heights);
            rows.prefix = Arc::from(prefix);
            rows.anchor = anchor;
            rows.remainder_mp = remainder;
            rows.follow_anchor = true;
        }
        layout_propagate(w);
        Ok(())
    }
    /// Absolute milli-point gap between the integer anchor and the current f32 paint offset.
    /// `None` for a uniform list, an empty anchor, or a stale handle.
    pub fn paint_conversion_error_mp(self, w: &World) -> Option<f64> {
        let view = w.get::<VirtualView>(self.root)?;
        let rows = view.variable.as_ref()?;
        let index = rows.anchor.and_then(|id| view.indices.get(&id).copied())?;
        let position = rows.prefix[index] + rows.remainder_mp;
        let paint = -w.get::<Scroll>(self.root)?.offset[1];
        Some(paint_error_mp(position, paint))
    }
    /// Reveal an enabled logical row, realizing it synchronously. No focus change.
    pub fn reveal(self, w: &mut World, id: ItemId) -> Result<(), UiError> {
        validate(w, self.root)?;
        let v = w.get::<VirtualView>(self.root).ok_or(UiError::Stale)?;
        if !v.props.enabled || !item_enabled(v, id) {
            return Err(UiError::InvalidProps);
        }
        if v.variable.is_some() {
            return self.reveal_variable(w, id);
        }
        let y = v.indices[&id] as f32 * v.stride;
        let h = w.get::<Rect>(self.root).map(|r| r.h).unwrap_or(0.);
        let stride = v.stride;
        let s = w.get_mut::<Scroll>(self.root).ok_or(UiError::Stale)?;
        let offset = -s.offset[1];
        s.offset[1] = -if y < offset {
            y
        } else if y + stride > offset + h {
            (y + stride - h).max(0.)
        } else {
            offset
        };
        layout_propagate(w);
        Ok(())
    }
    fn reveal_variable(self, w: &mut World, id: ItemId) -> Result<(), UiError> {
        let (new_id, new_remainder) = {
            let view = w.get::<VirtualView>(self.root).ok_or(UiError::Stale)?;
            let rows = view.variable.as_ref().ok_or(UiError::InvalidProps)?;
            let index = *view.indices.get(&id).ok_or(UiError::InvalidProps)?;
            let viewport = w.get::<Rect>(self.root).map(|rect| rect.h).unwrap_or(0.);
            let (anchor_index, remainder) = match rows
                .anchor
                .and_then(|anchor| view.indices.get(&anchor).copied())
            {
                Some(anchor_index) => (anchor_index, rows.remainder_mp),
                None => (0, 0),
            };
            let (new_index, new_remainder) = ensure_visible(
                &rows.prefix,
                index,
                anchor_index,
                remainder,
                points_to_mp(viewport).max(0),
            );
            (view.items[new_index].id, new_remainder)
        };
        write_variable_anchor(w, self.root, Some(new_id), new_remainder)?;
        layout_propagate(w);
        Ok(())
    }
    /// Move focus and reveal without selecting or activating. If a row's nested
    /// control already owns focus, explicitly calling this transfers it to row.
    pub fn focus(self, w: &mut World, id: ItemId) -> Result<(), UiError> {
        self.reveal(w, id)?;
        let row = w
            .get::<VirtualView>(self.root)
            .and_then(|v| v.rows.get(&id))
            .map(|s| s.root)
            .unwrap_or(self.root);
        w.get_mut::<VirtualView>(self.root).unwrap().active = Some(id);
        request_focus(w, row);
        // Canonical request_focus reveals using logical rects; refresh them first
        // on the next layout. Our explicit uniform reveal already set the offset.
        Ok(())
    }
    /// Destroy this list and all ephemeral row content, retiring queued input.
    pub fn unmount(self, w: &mut World) -> Result<(), UiError> {
        if !w.has::<VirtualView>(self.root) {
            return Err(UiError::Stale);
        }
        retire(w, self.root);
        despawn(w, self.root);
        Ok(())
    }
    /// Forward a key from an external search field without transferring focus.
    /// Intended for command palettes. Navigation changes logical focus/reveal;
    /// Enter activates that key. No selection-follows-focus is implied.
    pub fn forward_key(self, w: &mut World, key: &KeyEvent) -> bool {
        navigate_impl(w, self.root, key, true)
    }
    /// Current logical navigation key, even while focus is in an external field.
    pub fn active(self, w: &World) -> Option<ItemId> {
        w.get::<VirtualView>(self.root).and_then(|v| v.active)
    }
    /// Scroll to the top and make the first enabled row active, leaving focus alone.
    pub(crate) fn restart(self, w: &mut World) {
        if let Some(v) = w.get_mut::<VirtualView>(self.root) {
            v.active = v.items.iter().find(|i| i.enabled).map(|i| i.id);
        }
        if let Some(s) = w.get_mut::<Scroll>(self.root) {
            s.offset[1] = 0.;
        }
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::window_geometry;
    use rndr_core::list_window;

    #[test]
    fn geometry_matches_original_clamp_reveal_and_window_matrix() {
        for count in [0_u32, 1, 7, 100, 100_000] {
            for stride in [1., 22., 32., 47.5] {
                for height in [0., 1., 80., 320., 10_000.] {
                    for requested in [-100_f32, 0., 50., 1000., 1_000_000.] {
                        for focus in [None, Some(0), Some(count.saturating_sub(1) as usize)] {
                            let max = (count as f32 * stride - height).max(0.);
                            let mut expected = requested.clamp(0., max);
                            if let Some(index) = focus {
                                let top = index as f32 * stride;
                                expected = if top < expected {
                                    top
                                } else if top + stride > expected + height {
                                    (top + stride - height).max(0.)
                                } else {
                                    expected
                                }
                                .clamp(0., max);
                            }
                            let (first, len) = list_window(expected, height, stride, count);
                            assert_eq!(
                                window_geometry(requested, height, stride, count, focus),
                                (expected, first, len)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_explicit_resize_focus_reveals_a_row() {
        assert_eq!(window_geometry(640., 320., 32., 100, None).0, 640.);
        assert_eq!(window_geometry(640., 320., 32., 100, Some(0)).0, 0.);
        assert_eq!(window_geometry(0., 80., 32., 100, Some(9)).0, 240.);
    }
}
