//! Accessibility tree for the widgets already in the world.
//!
//! [`access_tree`] walks the hierarchy and emits a role, a name, and bounds
//! for each interactive widget. Layout containers that have no role of their
//! own are flattened, so a button is not buried under nameless groups.
//! [`Hidden`](crate::Hidden) subtrees are skipped.
//!
//! The desktop runner pushes this tree to the platform on macOS and Windows.
//! [`apply_access`] performs a focus, activate, or set-value command from
//! that platform. A list can also be walked from the keyboard: a [`ListKeys`](crate::ListKeys)
//! list is focusable, and arrows move its selection when focus is on it.

use crate::button::Button;
use crate::disclosure::{toggle_disclosure, Disclosure, Focusable};
use crate::editor::Buffer;
use crate::entity::Entity;
use crate::event::send;
use crate::field::TextField;
use crate::hierarchy::{children_of, Parent};
use crate::input::Focus;
use crate::layout::Rect;
use crate::list::{List, ListActivated, ListItem};
use crate::prompt::Prompt;
use crate::style::Label;
use crate::tabs::{Hidden, Tab, Tabs};
use crate::world::World;

/// Window id that is not an entity. Entity ids start at 1.
pub const ACCESS_ROOT: u64 = u64::MAX;

/// Role stored on an [`AccessNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessRole {
    /// The window. One root, id [`ACCESS_ROOT`].
    Window,
    /// A group of other nodes. Used for a focusable row that is not a more
    /// specific widget.
    Group,
    /// A [`crate::Button`].
    Button,
    /// A [`Label`] that is not the text of a button or list row.
    Label,
    /// A [`TextField`], [`Prompt`], or [`crate::Editor`].
    TextInput,
    /// An editable single-line search query.
    SearchInput,
    /// A two-state on/off switch.
    Switch,
    /// A modal dialog with a caller-supplied accessible title.
    Dialog,
    /// A [`List`].
    List,
    /// One pooled [`ListItem`].
    ListItem,
    /// A [`Tabs`] header row.
    TabList,
    /// One [`crate::Tab`].
    Tab,
    /// A [`Disclosure`].
    Disclosure,
    /// Application-owned hierarchical collection.
    Tree,
    /// One node in an application-owned tree.
    TreeItem,
    /// Row-focused data table, not an editable grid.
    Table,
    /// Stable data row.
    Row,
    /// Named table column header.
    ColumnHeader,
    /// Passive data cell.
    Cell,
    /// Two-state checked control.
    CheckBox,
    /// Noneditable popup selection trigger.
    ComboBox,
    /// Single or multiple selection popup.
    ListBox,
    /// Stable option in a ListBox.
    Option,
    /// Interactive canonical viewport scroll track.
    ScrollBar,
    /// Source code. The value is the code text. The name is the language or
    /// title when one was set.
    Code,
    /// A tooltip that describes another node. Pair it with [`DescribedBy`]
    /// on the node it describes.
    Tooltip,
    /// A positioned image. The name is the label or the source.
    Image,
    /// A single-value or one-thumb range slider. Pair it with [`NumericAccess`].
    Slider,
    /// A numeric field that also steps. Pair it with [`NumericAccess`].
    /// A [`TextField`] keeps this role when it is also marked with it.
    SpinButton,
    /// A polite live status region, such as a toast. Pair it with [`LiveRegion`].
    Status,
    /// A heading. [`AccessNode::level`] is 1 through 6 when the source named one.
    Heading,
    /// A paragraph of prose.
    Paragraph,
    /// A link. The name is the label. The value is the destination when one is known.
    Link,
    /// Progress of a task. With [`NumericAccess`] it is determinate and its
    /// value is published; without it the task is busy for an unknown time.
    /// Never settable by assistive technology.
    ProgressIndicator,
    /// A named set of mutually exclusive [`AccessRole::RadioButton`]s.
    RadioGroup,
    /// One choice in a radio group. Pair it with [`SelectionAccess::checked`].
    RadioButton,
}
/// Supplemental selection projection; input still uses canonical Button admission.
#[derive(Clone, Debug)]
pub struct SelectionAccess {
    /// Projected role.
    pub role: AccessRole,
    /// Checked state for CheckBox or Switch.
    pub checked: Option<bool>,
    /// Expanded state for trigger only.
    pub expanded: Option<bool>,
    /// True for multiple-selection ListBox.
    pub multiselect: bool,
    /// Live controlled popup, only while expanded.
    pub controls: Option<Entity>,
    /// Live trigger labelling the popup.
    pub labelled_by: Option<Entity>,
    /// Option the combobox names as the active descendant while focus stays
    /// on the field. The platform bridge publishes this id; it does not move focus.
    pub active_descendant: Option<Entity>,
}
impl crate::Component for SelectionAccess {}
/// Passive table projection; does not add cell focus, input or model ownership.
#[derive(Clone, Debug)]
pub struct DataAccess {
    /// Table, Row, ColumnHeader, Cell or an internal Group.
    pub role: AccessRole,
    /// Stable live column header entities labelling this cell.
    pub headers: Vec<Entity>,
}
impl crate::Component for DataAccess {}

/// Semantic projection for composed collections; does not install input or data ownership.
#[derive(Clone, Copy, Debug)]
pub struct CollectionAccess {
    /// Collection or row role.
    pub role: AccessRole,
    /// Expanded state for branches only.
    pub expanded: Option<bool>,
    /// One-based tree depth (rows only).
    pub level: Option<usize>,
    /// Logical tree parent row. The layout may be a flat scroll stack; the
    /// accessibility projection restores hierarchy without a second layout tree.
    pub parent: Option<Entity>,
    /// One-based position among siblings. `None` when the row does not publish one.
    pub position: Option<usize>,
    /// Sibling count, including this row. `None` when the row does not publish one.
    pub set_size: Option<usize>,
    /// The collection allows more than one selected row.
    pub multiselect: bool,
}
impl crate::Component for CollectionAccess {}

/// Pins an [`AccessRole`] onto an entity that would otherwise be a plain
/// label, a nameless box, or skipped.
///
/// Specific widgets still win: a button, field, list, table, disclosure or
/// scrollbar keeps its own role. This is checked immediately before the
/// plain [`crate::Label`] role.
#[derive(Clone, Copy, Debug)]
pub struct AccessMark(pub AccessRole);
impl crate::Component for AccessMark {}

/// Entities whose content describes this one.
///
/// The desktop bridge maps these through AccessKit `described_by`, the same
/// way [`DataAccess::headers`] describes a cell. Targets that are hidden or
/// no longer alive are omitted.
#[derive(Clone, Debug)]
pub struct DescribedBy(pub Vec<Entity>);
impl crate::Component for DescribedBy {}

/// Published numeric range for a slider or spin button.
///
/// Assistive technologies read this value. A set-value request does not write
/// it; the request is [`NumericAccessSet`], and the control publishes a new
/// value by replacing this component.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumericAccess {
    /// Last published value.
    pub value: f64,
    /// Inclusive lower bound.
    pub min: f64,
    /// Inclusive upper bound.
    pub max: f64,
    /// Small step. Zero or non-finite disables snapping.
    pub step: f64,
    /// Large step, such as Page Up.
    pub jump: f64,
    /// `true` for a horizontal control, `false` for a vertical one.
    pub horizontal: bool,
}
impl crate::Component for NumericAccess {}

impl NumericAccess {
    /// Short decimal for `value`, trimmed to micro-units so it round-trips.
    pub fn text(value: f64) -> String {
        if !value.is_finite() {
            return "0".into();
        }
        let scaled = (value * 1_000_000.0).round() / 1_000_000.0;
        if scaled == 0.0 {
            return "0".into();
        }
        let mut text = format!("{scaled}");
        if text.contains('.') {
            while text.ends_with('0') {
                text.pop();
            }
            if text.ends_with('.') {
                text.pop();
            }
        }
        if text == "-0" {
            "0".into()
        } else {
            text
        }
    }

    /// Clamp `value` into range. Exact endpoints stay put; other values snap
    /// to [`Self::step`] when that step is finite and positive.
    pub fn normalize(self, value: f64) -> Option<f64> {
        if !value.is_finite() || !self.min.is_finite() || !self.max.is_finite() {
            return None;
        }
        let (min, max) = if self.min <= self.max {
            (self.min, self.max)
        } else {
            (self.max, self.min)
        };
        let clamped = value.clamp(min, max);
        const ENDPOINT: f64 = 1e-9;
        if (clamped - min).abs() <= ENDPOINT || (clamped - max).abs() <= ENDPOINT {
            return Some(if (clamped - min).abs() <= ENDPOINT {
                min
            } else {
                max
            });
        }
        if self.step.is_finite() && self.step > 0.0 {
            let steps = ((clamped - min) / self.step).round();
            Some((min + steps * self.step).clamp(min, max))
        } else {
            Some(clamped)
        }
    }
}

/// Assistive-technology request for a new [`NumericAccess`] value.
///
/// [`try_apply_access`] sends this and leaves the published value unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumericAccessSet {
    /// Slider thumb or spin button that was targeted.
    pub entity: Entity,
    /// Clamped, snapped value.
    pub value: f64,
}
impl crate::Event for NumericAccessSet {}

/// How soon a live region should be announced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePoliteness {
    /// Speak after the current announcement.
    Polite,
    /// Interrupt the current announcement.
    Assertive,
}

/// Marks a node as a live region. [`AccessRole::Status`] is the usual role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveRegion(
    /// Politeness of the announcement.
    pub LivePoliteness,
);
impl crate::Component for LiveRegion {}

/// One node in [`AccessTree`].
#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    /// [`access_id`] of the entity, or [`ACCESS_ROOT`] for the window.
    pub id: u64,
    /// Widget kind.
    pub role: AccessRole,
    /// Name read by a client. Empty when the widget has no label.
    pub name: String,
    /// Current text of a field, prompt, or editor. Empty for other roles.
    pub value: String,
    /// Layout rect in logical points. Zero when the entity has no [`Rect`].
    pub bounds: Rect,
    /// Child ids, in hierarchy order.
    pub children: Vec<u64>,
    /// The node can take keyboard focus.
    pub focusable: bool,
    /// This node, or a descendant that was folded into it, is focused.
    pub focused: bool,
    /// Selected tab or list row.
    pub selected: bool,
    /// `false` only for a disabled [`crate::Button`].
    pub enabled: bool,
    /// `Some` when the node is a disclosure. `true` means it is open.
    pub expanded: Option<bool>,
    /// Heading level, or the depth of a tree row. `None` when the role has none.
    pub level: Option<usize>,
}

/// Accessibility nodes that are not entities.
///
/// A live markdown surface publishes one node per block, including blocks that
/// are not painted. Their ids have bit 63 set, so [`entity_from_access_id`]
/// does not decode them as entities. The nodes are children of the entity
/// that carries this component, and that entity's layout children are not
/// walked again.
///
/// A painted composite (a graph's nodes, say) can keep its own keyboard focus
/// on one of its items: while the owner entity has [`Focus`], a node published
/// with [`AccessNode::focused`] takes the platform focus as the owner's active
/// descendant, and the owner reports itself unfocused. While the owner is not
/// focused the flag is ignored, so a stale overlay cannot claim focus.
#[derive(Clone, Debug, Default)]
pub struct AccessOverlay {
    /// Nodes in preorder. Each node's [`AccessNode::children`] are ids in this
    /// same list.
    pub nodes: Vec<AccessNode>,
}
impl crate::Component for AccessOverlay {}

/// Host/widget callback for a synthetic overlay node activation.
/// The dispatcher checks live, visible ownership and an enabled, activatable
/// node first (see [`access_overlay_node_activatable`]); the callback must
/// additionally reject stale document state. It must not interpret IDs as
/// entities or launch external resources implicitly.
#[derive(Clone, Copy)]
pub struct AccessOverlayActivate(pub fn(&mut World, Entity, u64) -> AccessCommandResult);
impl crate::Component for AccessOverlayActivate {}

#[derive(Default)]
struct OverlayIds(u64);

/// Allocate a world-unique synthetic accessibility ID (bit 63 set).
/// Never reuse these IDs for a replacement document or a new source revision:
/// queued native actions must not acquire a different target.
pub fn allocate_access_overlay_id(world: &mut World) -> u64 {
    if !world.has_resource::<OverlayIds>() {
        world.insert_resource(OverlayIds::default());
    }
    let ids = world.resource_mut::<OverlayIds>().unwrap();
    ids.0 = ids
        .0
        .checked_add(1)
        .filter(|id| *id < (1_u64 << 63) - 1)
        .expect("overlay accessibility ID space exhausted");
    (1_u64 << 63) | ids.0
}

/// Whether a published overlay node offers activation: it is enabled and is
/// either a link with a target in [`AccessNode::value`] or a
/// [`focusable`](AccessNode::focusable) button, list item, tree item or
/// option. An unfocusable list item is passive document structure (a
/// markdown bullet, say), and other roles describe content; neither
/// activates.
pub fn access_overlay_node_activatable(node: &AccessNode) -> bool {
    node.enabled
        && match node.role {
            AccessRole::Link => !node.value.is_empty(),
            AccessRole::Button
            | AccessRole::ListItem
            | AccessRole::TreeItem
            | AccessRole::Option => node.focusable,
            _ => false,
        }
}

/// Whether an overlay node is currently activatable and exposed under its
/// owner. A hidden/dead owner or a retired synthetic ID refuses.
pub fn access_overlay_can_activate(world: &World, entity: Entity, node: u64) -> bool {
    world.has::<AccessOverlayActivate>(entity)
        && world.get::<AccessOverlay>(entity).is_some_and(|overlay| {
            overlay
                .nodes
                .iter()
                .any(|n| n.id == node && access_overlay_node_activatable(n))
        })
        && {
            let tree = access_tree(world);
            tree.nodes.iter().any(|n| n.id == access_id(entity))
                && tree.nodes.iter().any(|n| n.id == node)
        }
}

/// The window node plus every node [`access_tree`] emitted.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessTree {
    /// [`ACCESS_ROOT`].
    pub root: u64,
    /// Nodes in preorder. The first is the window when the tree is non-empty.
    pub nodes: Vec<AccessNode>,
}

/// Stable id for `entity`. Never zero and never [`ACCESS_ROOT`] for a real entity.
pub fn access_id(entity: Entity) -> u64 {
    let raw = (u64::from(entity.generation()) << 32) | u64::from(entity.index());
    let id = raw.saturating_add(1);
    if id == ACCESS_ROOT {
        ACCESS_ROOT - 1
    } else {
        id
    }
}

/// Entity encoded by [`access_id`], whether or not it is still alive.
///
/// [`ACCESS_ROOT`] returns `None`. An [`AccessOverlay`] id, which has bit 63
/// set, also returns `None`.
pub fn entity_from_access_id(id: u64) -> Option<Entity> {
    // Bit 63 marks an [`AccessOverlay`] node. [`ACCESS_ROOT`] is the only
    // all-ones id, and it is rejected above this bit test by the comparison
    // with [`ACCESS_ROOT`] once the high bit is also set — so test the root
    // first.
    if id == 0 || id == ACCESS_ROOT || id & (1 << 63) != 0 {
        return None;
    }
    let raw = id - 1;
    Some(Entity::new(raw as u32, (raw >> 32) as u32))
}

/// Build the tree from `world`.
///
/// The window node is always present. Its children are the interactive widgets
/// and labels that are not hidden and not folded into a parent button or row.
pub fn access_tree(world: &World) -> AccessTree {
    let focus = world.resource::<Focus>().and_then(|focus| focus.entity);
    let mut nodes = Vec::new();
    let mut children = Vec::new();
    for root in widget_roots(world) {
        children.extend(collect(world, root, focus, &mut nodes));
    }
    // Keep logical tree hierarchy even when the layout is a flat visible stack.
    // Iterating projected preorder preserves application sibling reorderings.
    let ids: std::collections::BTreeSet<_> = nodes.iter().map(|n| n.id).collect();
    let mut moved = std::collections::BTreeSet::new();
    let mut logical = std::collections::BTreeMap::<u64, Vec<u64>>::new();
    for node in &nodes {
        if let Some(parent) = entity_from_access_id(node.id)
            .and_then(|e| world.get::<CollectionAccess>(e))
            .and_then(|a| a.parent)
            .map(access_id)
            .filter(|p| ids.contains(p))
        {
            moved.insert(node.id);
            logical.entry(parent).or_default().push(node.id);
        }
    }
    children.retain(|id| !moved.contains(id));
    for node in &mut nodes {
        node.children.retain(|id| !moved.contains(id));
        if let Some(children) = logical.remove(&node.id) {
            node.children.extend(children);
        }
    }
    nodes.insert(
        0,
        AccessNode {
            id: ACCESS_ROOT,
            role: AccessRole::Window,
            name: window_name(world),
            value: String::new(),
            bounds: window_bounds(world),
            children,
            focusable: false,
            focused: false,
            selected: false,
            enabled: true,
            expanded: None,
            level: None,
        },
    );
    AccessTree {
        root: ACCESS_ROOT,
        nodes,
    }
}

/// What a platform accessibility client asked the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessCommand {
    /// Move [`Focus`] to an entity.
    Focus(Entity),
    /// Press a button, activate a list row, or toggle a disclosure.
    Activate(Entity),
    /// Activate a synthetic link under its generation-qualified overlay owner.
    ActivateOverlay {
        /// Entity publishing the overlay and its activation callback.
        entity: Entity,
        /// Exact published synthetic ID, not an entity ID.
        node: u64,
    },
    /// Set a focused editor's directed selection against a published text state.
    /// Readonly selection is allowed; this does not replace text or steal focus.
    SetTextSelection {
        /// Target generation-qualified view.
        entity: Entity,
        /// Exact previously published source state.
        state: crate::AccessTextState,
        /// Directed document byte endpoints.
        selection: crate::editing::SourceSelection,
    },
    /// Set a scrollbar's positive numeric offset. Replacing text is unsupported.
    SetValue {
        /// Target entity.
        entity: Entity,
        /// New text.
        value: String,
    },
}

/// Apply `command`. A dead entity is ignored.
///
/// Activate on a button writes [`crate::Fired`] when the button is enabled.
/// Activate on a list item selects it and sends [`ListActivated`]. Activate on
/// a list sends [`ListActivated`] for the current selection. Activate on a
/// disclosure toggles it.
pub fn apply_access(world: &mut World, command: AccessCommand) {
    let _ = try_apply_access(world, command);
}

/// Observable result for an accessibility request. The compatibility void
/// entry point delegates here; unsupported mutations never alter text/history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessCommandResult {
    /// Focus/selection/disclosure applied.
    Applied,
    /// Canonical button/tab result, including cardinality and overflow.
    Activation(crate::ActivationResult),
    /// Text SetValue requires a validated editor-history operation, not a raw write.
    UnsupportedSetValue,
    /// Invalid/hidden/disabled/readonly/unsupported target.
    Rejected,
}

/// Validate and apply the exact same matrix the native bridge advertises.
pub fn try_apply_access(world: &mut World, command: AccessCommand) -> AccessCommandResult {
    match command {
        AccessCommand::Focus(entity) => {
            if crate::request_focus(world, entity) {
                crate::input::set_focus_visible(world, true);
                AccessCommandResult::Applied
            } else {
                AccessCommandResult::Rejected
            }
        }
        AccessCommand::ActivateOverlay { entity, node } => {
            if !access_overlay_can_activate(world, entity, node) {
                return AccessCommandResult::Rejected;
            }
            let handler = world.get::<AccessOverlayActivate>(entity).unwrap().0;
            handler(world, entity, node)
        }
        AccessCommand::Activate(entity) => {
            if !crate::access_details(world, entity).activate {
                return AccessCommandResult::Rejected;
            }
            if world.has::<Button>(entity) || world.has::<Tab>(entity) {
                AccessCommandResult::Activation(crate::try_activate(world, entity))
            } else {
                activate(world, entity);
                AccessCommandResult::Applied
            }
        }
        AccessCommand::SetTextSelection {
            entity,
            state,
            selection,
        } => crate::access_text::set_selection(world, entity, state, selection),
        AccessCommand::SetValue { entity, value } if world.has::<crate::Scrollbar>(entity) => {
            if value
                .parse::<f32>()
                .ok()
                .is_some_and(|v| crate::set_scrollbar_value(world, entity, v))
            {
                AccessCommandResult::Applied
            } else {
                AccessCommandResult::Rejected
            }
        }
        AccessCommand::SetValue { entity, value } if world.has::<NumericAccess>(entity) => {
            if !crate::access_details(world, entity).set_value {
                return AccessCommandResult::Rejected;
            }
            let Some(access) = world.get::<NumericAccess>(entity).copied() else {
                return AccessCommandResult::Rejected;
            };
            let Some(next) = value.parse::<f64>().ok().and_then(|v| access.normalize(v)) else {
                return AccessCommandResult::Rejected;
            };
            send(
                world,
                NumericAccessSet {
                    entity,
                    value: next,
                },
            );
            AccessCommandResult::Applied
        }
        AccessCommand::SetValue { .. } => AccessCommandResult::UnsupportedSetValue,
    }
}

fn activate(world: &mut World, entity: Entity) {
    if !world.is_alive(entity) {
        return;
    }
    if world.has::<Button>(entity) || world.has::<Tab>(entity) {
        crate::try_activate(world, entity);
        return;
    }
    if let Some(item) = world.get::<ListItem>(entity).copied() {
        if let Some(list) = ancestor_list(world, entity) {
            if let Some(list_state) = world.get_mut::<List>(list) {
                list_state.selected = Some(item.index);
            }
            send(
                world,
                ListActivated {
                    list,
                    index: item.index,
                },
            );
        }
        return;
    }
    if world.has::<List>(entity) {
        if let Some(index) = world.get::<List>(entity).and_then(|list| list.selected) {
            send(
                world,
                ListActivated {
                    list: entity,
                    index,
                },
            );
        }
        return;
    }
    if world.has::<Disclosure>(entity) {
        toggle_disclosure(world, entity);
    }
}

fn ancestor_list(world: &World, mut entity: Entity) -> Option<Entity> {
    for _ in 0..64 {
        if world.has::<List>(entity) {
            return Some(entity);
        }
        entity = world.get::<Parent>(entity)?.entity;
        if !world.is_alive(entity) {
            return None;
        }
    }
    None
}

fn collect(
    world: &World,
    entity: Entity,
    focus: Option<Entity>,
    out: &mut Vec<AccessNode>,
) -> Vec<u64> {
    if !world.is_alive(entity) || world.has::<Hidden>(entity) {
        return Vec::new();
    }
    let Some(role) = role_of(world, entity) else {
        let mut ids = Vec::new();
        for child in children_of(world, entity) {
            ids.extend(collect(world, child, focus, out));
        }
        return ids;
    };
    let id = access_id(entity);
    let mut children = Vec::new();
    let overlay = world.has::<AccessOverlay>(entity);
    if !overlay
        && !matches!(
            role,
            AccessRole::Button
                | AccessRole::CheckBox
                | AccessRole::Switch
                | AccessRole::ComboBox
                | AccessRole::Option
                | AccessRole::ListItem
                | AccessRole::TreeItem
                | AccessRole::Label
                | AccessRole::Code
                | AccessRole::Tooltip
                | AccessRole::Image
                | AccessRole::Slider
                | AccessRole::ProgressIndicator
                | AccessRole::RadioButton
                | AccessRole::SpinButton
                | AccessRole::Heading
                | AccessRole::Paragraph
                | AccessRole::Link
        )
    {
        for child in children_of(world, entity) {
            children.extend(collect(world, child, focus, out));
        }
    }
    let has_focus = focus.is_some_and(|focus| {
        focus == entity
            || (!world.has::<CollectionAccess>(entity) && focus_inside(world, entity, focus))
    });
    // An overlay item focused while its owner holds focus is the active
    // descendant; otherwise its flag is stale and ignored.
    let mut delegated = false;
    if let Some(overlay) = world.get::<AccessOverlay>(entity) {
        let nested: std::collections::BTreeSet<u64> = overlay
            .nodes
            .iter()
            .flat_map(|node| node.children.iter().copied())
            .collect();
        for node in &overlay.nodes {
            if !nested.contains(&node.id) {
                children.push(node.id);
            }
            let mut node = node.clone();
            node.focused &= has_focus;
            delegated |= node.focused;
            out.push(node);
        }
    }
    // Composed tree rows fold passive content into the supplied name, but
    // expose their separate disclosure command to assistive technologies.
    if role == AccessRole::TreeItem
        && world
            .get::<CollectionAccess>(entity)
            .is_some_and(|a| a.expanded.is_some())
    {
        children.extend(collection_commands(world, entity, focus, out));
    }
    let name = world
        .get::<crate::Semantics>(entity)
        .and_then(|s| s.name.clone())
        .unwrap_or_else(|| match role {
            AccessRole::TextInput | AccessRole::SearchInput => text_name(world, entity),
            _ => visible_text(world, entity),
        });
    let value = match role {
        AccessRole::TextInput | AccessRole::SearchInput | AccessRole::SpinButton => {
            text_value(world, entity)
        }
        // A text field projected as a combobox keeps its typed value. A button
        // trigger does not: its name is the summary, and its value stays empty.
        AccessRole::ComboBox if world.has::<TextField>(entity) => text_value(world, entity),
        AccessRole::Code => world
            .get::<Label>(entity)
            .map(|label| label.text.clone())
            .unwrap_or_default(),
        AccessRole::Slider | AccessRole::ProgressIndicator => world
            .get::<NumericAccess>(entity)
            .map(|access| NumericAccess::text(access.value))
            .unwrap_or_default(),
        _ => String::new(),
    };
    let node = AccessNode {
        id,
        role,
        name,
        value,
        bounds: world.get::<Rect>(entity).copied().unwrap_or(Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        }),
        children,
        focusable: if world.has::<CollectionAccess>(entity)
            || world.has::<SelectionAccess>(entity)
            || matches!(
                role,
                AccessRole::Slider | AccessRole::SpinButton | AccessRole::Status
            ) {
            crate::access_details(world, entity).focus
        } else {
            world.has::<Focusable>(entity)
                || matches!(
                    role,
                    AccessRole::Button
                        | AccessRole::TextInput
                        | AccessRole::SearchInput
                        | AccessRole::SpinButton
                        | AccessRole::List
                        | AccessRole::Tab
                )
        },
        focused: has_focus && !delegated,
        selected: selected(world, entity, role),
        enabled: crate::interaction::policy(world, entity).0,
        expanded: world
            .get::<SelectionAccess>(entity)
            .and_then(|s| s.expanded)
            .or_else(|| {
                world
                    .get::<CollectionAccess>(entity)
                    .and_then(|a| a.expanded)
                    .or_else(|| world.get::<Disclosure>(entity).map(|d| d.open))
            }),
        level: world
            .get::<CollectionAccess>(entity)
            .and_then(|access| access.level),
    };
    out.push(node);
    vec![id]
}

// Passive composition wrappers do not hide a branch's separate AT command.
fn collection_commands(
    world: &World,
    entity: Entity,
    focus: Option<Entity>,
    out: &mut Vec<AccessNode>,
) -> Vec<u64> {
    let mut commands = Vec::new();
    for child in children_of(world, entity) {
        if world.has::<Hidden>(child) {
            continue;
        }
        if world.has::<Button>(child) {
            commands.extend(collect(world, child, focus, out));
        } else {
            commands.extend(collection_commands(world, child, focus, out));
        }
    }
    commands
}

fn role_of(world: &World, entity: Entity) -> Option<AccessRole> {
    if world.has::<crate::Scrollbar>(entity) {
        return Some(AccessRole::ScrollBar);
    }
    if let Some(access) = world.get::<SelectionAccess>(entity) {
        return Some(access.role);
    }
    if let Some(access) = world.get::<DataAccess>(entity) {
        return Some(access.role);
    }
    if let Some(access) = world.get::<CollectionAccess>(entity) {
        return Some(access.role);
    }
    if world.has::<Button>(entity) {
        return Some(AccessRole::Button);
    }
    if world.has::<TextField>(entity) {
        if let Some(AccessMark(role @ (AccessRole::SpinButton | AccessRole::SearchInput))) =
            world.get::<AccessMark>(entity)
        {
            return Some(*role);
        }
        return Some(AccessRole::TextInput);
    }
    if world.has::<Prompt>(entity) || world.has::<crate::editor::Editor>(entity) {
        return Some(AccessRole::TextInput);
    }
    if world.has::<List>(entity) {
        return Some(AccessRole::List);
    }
    if world.has::<ListItem>(entity) {
        return Some(AccessRole::ListItem);
    }
    if world.has::<Tabs>(entity) {
        return Some(AccessRole::TabList);
    }
    if world.has::<Tab>(entity) {
        return Some(AccessRole::Tab);
    }
    if world.has::<Disclosure>(entity) {
        return Some(AccessRole::Disclosure);
    }
    if let Some(mark) = world.get::<AccessMark>(entity) {
        return Some(mark.0);
    }
    if world.has::<Label>(entity) {
        if decorative_icon_label(world, entity) {
            return None;
        }
        return Some(AccessRole::Label);
    }
    if world.has::<crate::TabPanel>(entity) {
        return Some(AccessRole::Group);
    }
    if world.has::<Focusable>(entity) {
        return Some(AccessRole::Group);
    }
    None
}

fn selected(world: &World, entity: Entity, role: AccessRole) -> bool {
    if let Some(state) = world.get::<crate::SelectedState>(entity) {
        return state.0;
    }
    match role {
        AccessRole::ListItem => world
            .get::<ListItem>(entity)
            .is_some_and(|item| item.selected),
        AccessRole::Tab => {
            let id = world.get::<Tab>(entity).map(|tab| tab.id);
            let tabs = crate::tabs::tab_group(world, entity);
            match (id, tabs) {
                (Some(id), Some(tabs)) => world
                    .get::<Tabs>(tabs)
                    .is_some_and(|tabs| tabs.selected == id),
                _ => false,
            }
        }
        _ => false,
    }
}

fn text_name(world: &World, entity: Entity) -> String {
    if world.has::<Prompt>(entity) {
        "Prompt".to_string()
    } else if world.has::<crate::editor::Editor>(entity) {
        "Editor".to_string()
    } else {
        "Text field".to_string()
    }
}

fn text_value(world: &World, entity: Entity) -> String {
    if let Some(buffer) = world.get::<Buffer>(entity) {
        return buffer.text();
    }
    let text = world
        .get::<Label>(entity)
        .map(|label| label.text.clone())
        .unwrap_or_default();
    // Assistive tech hears how long a secure value is, not what it says.
    if world.has::<crate::Secure>(entity) {
        crate::secure::mask(&text)
    } else {
        text
    }
}

/// An icon-only label is decoration. Its scalar is not an accessible name.
fn decorative_icon_label(world: &World, entity: Entity) -> bool {
    world.get::<Label>(entity).is_some_and(|label| {
        !label.text.is_empty()
            && label.text.chars().any(crate::is_icon_scalar)
            && crate::strip_icon_scalars(&label.text).is_empty()
    })
}

fn visible_text(world: &World, entity: Entity) -> String {
    let mut parts = Vec::new();
    if let Some(label) = world.get::<Label>(entity) {
        let text = crate::strip_icon_scalars(&label.text);
        if !text.is_empty() {
            parts.push(text);
        }
    }
    for child in children_of(world, entity) {
        if world.has::<Hidden>(child)
            || (role_of(world, child).is_some_and(|role| role != AccessRole::Label))
        {
            continue;
        }
        let nested = visible_text(world, child);
        if !nested.is_empty() {
            parts.push(nested);
        }
    }
    parts.join(" ")
}

fn focus_inside(world: &World, ancestor: Entity, focus: Entity) -> bool {
    let mut current = focus;
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match world.get::<Parent>(current).map(|parent| parent.entity) {
            Some(parent) if world.is_alive(parent) => current = parent,
            _ => return false,
        }
    }
    false
}

fn widget_roots(world: &World) -> Vec<Entity> {
    let mut roots = Vec::new();
    let mut consider = world.entities_with::<Label>();
    consider.extend(world.entities_with::<Button>());
    consider.extend(world.entities_with::<List>());
    consider.extend(world.entities_with::<TextField>());
    consider.extend(world.entities_with::<Prompt>());
    consider.extend(world.entities_with::<crate::Editor>());
    consider.extend(world.entities_with::<Focusable>());
    consider.extend(world.entities_with::<AccessOverlay>());
    consider.extend(world.entities_with::<Disclosure>());
    consider.extend(world.entities_with::<Tabs>());
    consider.extend(world.entities_with::<crate::TabPanel>());
    for entity in consider {
        let root = top(world, entity);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

fn top(world: &World, mut entity: Entity) -> Entity {
    for _ in 0..64 {
        match world.get::<Parent>(entity).map(|parent| parent.entity) {
            Some(parent) if world.is_alive(parent) => entity = parent,
            _ => break,
        }
    }
    entity
}

fn window_name(world: &World) -> String {
    world
        .resource::<crate::window::WindowConfig>()
        .map(|config| config.title.clone())
        .unwrap_or_else(|| "rndr".to_string())
}

fn window_bounds(world: &World) -> Rect {
    world
        .resource::<crate::input::Viewport>()
        .map(|viewport| Rect {
            x: 0.0,
            y: 0.0,
            w: viewport.width,
            h: viewport.height,
        })
        .unwrap_or(Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        })
}
