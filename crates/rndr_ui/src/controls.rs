//! Operating controls on core's canonical input/intent path. See README contracts.
use crate::lifecycle::{find_keyed_child as find, require_layout_parent as parent_valid};
use crate::{Corner, Token, Typography, UiColor, UiError, UiId, UiRecipe, UiStyle, UiTheme};
use rndr_core::{Button as CoreButton, *};

/// Emphasis, not an additional action or checked state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Accent command.
    Primary,
    /// Bordered neutral command.
    Secondary,
    /// Quiet neutral command.
    Quiet,
    /// Explicitly named destructive command; no confirmation is implied.
    Destructive,
}
/// Opaque host-owned source location. The UI never interprets text or offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceLocator {
    /// Host document identity.
    pub document: u64,
    /// Host revision token.
    pub revision: u64,
    /// Host anchor token, not an executable string or assumed byte offset.
    pub anchor: u64,
}
/// Typed request only. Hosts validate identity/revision/permission before use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostIntent {
    /// Application-local command token; no dispatch implementation in the UI.
    Command(u64),
    /// Request source reveal, never mutation or executable Liquid.
    RevealSource(SourceLocator),
}
/// Button properties, updated in place. Busy/validation/checked are unsupported.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonProps {
    /// Visible wrapped label (must not be blank).
    pub label: String,
    /// Persistent accessible name; otherwise the full visible label is used.
    pub name: Option<String>,
    /// Supplementary description.
    pub description: String,
    /// Opaque request carried through the reviewed core FIFO64.
    pub intent: HostIntent,
    /// Visual emphasis only.
    pub variant: ButtonVariant,
    /// Disabled controls cannot focus or activate.
    pub enabled: bool,
    /// Readonly controls can focus, but cannot activate.
    pub readonly: bool,
}
impl ButtonProps {
    /// Enabled secondary command with a visible name.
    pub fn new(label: impl Into<String>, intent: HostIntent) -> Self {
        Self {
            label: label.into(),
            name: None,
            description: String::new(),
            intent,
            variant: ButtonVariant::Secondary,
            enabled: true,
            readonly: false,
        }
    }
}
/// Optional navigation metadata, part of the persistent accessible name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavigationMeta {
    /// Host-selected state; activation does not silently change selection.
    pub selected: bool,
    /// Optional secondary label, retained visibly and accessibly.
    pub secondary: Option<String>,
    /// Explicit textual unsaved marker; no claim about a real save journal.
    pub dirty: bool,
}
/// Formerly marked selection with the row's fill alone, without an edge
/// bar. Every [`NavigationRow`] now shows selection by its fill and has no
/// edge bar, so this marker has no effect.
#[deprecated(note = "selection is shown by the row's fill alone by default")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuietSelection;
#[allow(deprecated)]
impl Component for QuietSelection {}
/// On a [`NavigationRow`] root over active glass: transparent at rest and when
/// selected (the host draws selection, such as a glass pill), and a soft ink
/// tint over the whole row on hover and press, shaped like that pill. Set and
/// cleared by the host
/// as its glass turns on and off; ignored in high contrast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlassRow;
impl Component for GlassRow {}
/// On a focused [`GlassRow`] root: the keyboard ring is a real stroke this
/// refresh inserted, so it removes only its own [`Border`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GlassFocusStroke;
impl Component for GlassFocusStroke {}
/// On a [`NavigationRow`] root: a glyph in a fixed-width cell before the
/// label, so labels line up whatever each glyph's width. The accessible name
/// stays the label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LeadingIcon(pub Icon);
impl Component for LeadingIcon {}
/// Width of a [`LeadingIcon`] cell, in logical points.
const ICON_CELL: f32 = 26.0;
/// Leading text inset of a control label.
const LABEL_INSET: f32 = 6.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Button,
    Icon,
    Navigation,
    Source,
    Tab,
}
#[derive(Clone)]
struct Control {
    id: UiId,
    kind: Kind,
    props: ButtonProps,
    meta: NavigationMeta,
    gap: Entity,
    border: Entity,
    face: Entity,
    label: Entity,
    secondary: Option<Entity>,
    /// Navigation leading glyph cell, shown with [`LeadingIcon`].
    icon: Option<Entity>,
}
impl Component for Control {}
#[derive(Clone, Copy)]
struct OwnedBy(Entity);
impl Component for OwnedBy {}

/// Stable generation-checked root and visible-label slot. No interactive children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlHandle {
    /// Canonical Button or Tab entity, not a wrapper activation target.
    pub root: Entity,
    /// Owned wrapped Label. Do not remove/reparent; use mount to update.
    pub label: Entity,
}
/// Primary/secondary/quiet/destructive command.
pub struct Button;
/// Icon command requiring a persistent nonempty accessible name.
pub struct IconButton;
/// Navigation command with host-owned selected and textual metadata.
pub struct NavigationRow;
/// Compact visible labelled source request; Tab then Enter/Space is its key route.
pub struct SourceAction;
impl Button {
    /// Mount/update under a caller-stable key; never replaces focus or history.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        props: ButtonProps,
    ) -> Result<ControlHandle, UiError> {
        mount_control(
            world,
            parent,
            id,
            Kind::Button,
            props,
            NavigationMeta::default(),
        )
    }
}
impl IconButton {
    /// `glyph` is caller-provided text, or one built-in [`rndr_core::Icon`] scalar.
    /// Name is required; no generic icon fallback is silently announced.
    /// A built-in scalar draws the Lucide glyph, tinted with the label color.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        glyph: &str,
        name: &str,
        mut props: ButtonProps,
    ) -> Result<ControlHandle, UiError> {
        if name.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        props.label = glyph.into();
        props.name = Some(name.into());
        mount_control(
            world,
            parent,
            id,
            Kind::Icon,
            props,
            NavigationMeta::default(),
        )
    }

    /// Built-in Lucide glyph. `name` is the persistent accessible name.
    ///
    /// The visible label is the icon's Private Use scalar. Assistive
    /// technologies hear `name`, not the scalar. An empty name is rejected.
    pub fn icon(
        world: &mut World,
        parent: Entity,
        id: UiId,
        icon: rndr_core::Icon,
        name: &str,
        props: ButtonProps,
    ) -> Result<ControlHandle, UiError> {
        let glyph = icon.scalar().to_string();
        Self::mount(world, parent, id, &glyph, name, props)
    }
}
impl NavigationRow {
    /// Selected and focused are independent. Metadata is visible and announced.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        mut props: ButtonProps,
        meta: NavigationMeta,
    ) -> Result<ControlHandle, UiError> {
        props.variant = ButtonVariant::Quiet;
        mount_control(world, parent, id, Kind::Navigation, props, meta)
    }
}
impl SourceAction {
    /// Visible "Show source" label; host validates every locator at consumption.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        locator: SourceLocator,
        enabled: bool,
    ) -> Result<ControlHandle, UiError> {
        let mut props = ButtonProps::new("Show source", HostIntent::RevealSource(locator));
        // Source reveal is a command, not a muted field or hover-only link.
        props.variant = ButtonVariant::Secondary;
        props.enabled = enabled;
        props.description = "Tab to Show source; Enter or Space requests source reveal".into();
        mount_control(
            world,
            parent,
            id,
            Kind::Source,
            props,
            NavigationMeta::default(),
        )
    }
}
fn action(props: &ButtonProps) -> String {
    format!("rndr-ui:{:?}", props.intent)
}
/// Ownership guard shared with passive adoption; includes all internal slots,
/// not just keyed component roots. Borrowed caller subtrees remain unmarked.
pub(crate) fn owns_entity(world: &World, entity: Entity) -> bool {
    if crate::collections::owns_entity(world, entity) {
        return true;
    }
    if crate::inputs::owns_entity(world, entity) || crate::desktop::owns_entity(world, entity) {
        return true;
    }
    world.has::<OwnedBy>(entity)
}

/// Shared identity check also used by passive surfaces; no global registry.
pub(crate) fn key_at(world: &World, entity: Entity) -> Option<UiId> {
    crate::lifecycle::interactive_key_at(world, entity)
}
/// Family-local identity only; aggregation belongs to lifecycle.
pub(crate) fn local_key_at(world: &World, entity: Entity) -> Option<UiId> {
    world
        .get::<Control>(entity)
        .map(|c| c.id)
        .or_else(|| world.get::<Selector>(entity).map(|s| s.id))
        .or_else(|| world.get::<ToolbarNode>(entity).map(|s| s.id))
}
fn primitive(world: &mut World, parent: Entity, owner: Entity, padding: f32) -> Entity {
    let e = world.spawn((
        Layout {
            width: Size::Fill,
            padding,
            ..Layout::column()
        },
        OwnedBy(owner),
        ResolvedColor,
    ));
    set_parent(world, e, parent);
    e
}
fn mount_control(
    world: &mut World,
    parent: Entity,
    id: UiId,
    kind: Kind,
    props: ButtonProps,
    meta: NavigationMeta,
) -> Result<ControlHandle, UiError> {
    parent_valid(world, parent)?;
    let accessible = props
        .name
        .clone()
        .unwrap_or_else(|| rndr_core::strip_icon_scalars(&props.label));
    if props.label.trim().is_empty()
        || accessible.trim().is_empty()
        || props.name.as_ref().is_some_and(|n| n.trim().is_empty())
    {
        return Err(UiError::InvalidProps);
    }
    let h = if let Some(root) = find(world, parent, id) {
        let c = world
            .get::<Control>(root)
            .ok_or(UiError::IdentityConflict)?;
        if c.kind != kind {
            return Err(UiError::IdentityConflict);
        }
        let h = ControlHandle {
            root,
            label: c.label,
        };
        h.validate(world)?;
        h
    } else {
        let root = world.spawn((
            Layout {
                width: Size::Fill,
                padding: crate::Space::X2.points(),
                ..Layout::column()
            },
            Focusable,
            ReleaseActivation,
            ResolvedColor,
        ));
        world.insert(root, OwnedBy(root));
        set_parent(world, root, parent);
        let gap = primitive(world, root, root, 2.0);
        let border = primitive(world, gap, root, 1.0);
        let face = primitive(world, border, root, 0.0);
        let label = primitive(world, face, root, 0.0);
        world.insert(
            label,
            Label::new(&props.label).overflow(TextOverflow::Ellipsis),
        );
        world.insert(
            label,
            LabelBox {
                inset_x: LABEL_INSET,
                inset_y: 2.0,
                min_height: 0.0,
            },
        );
        if kind == Kind::Icon {
            world.insert(face, Align::center());
            world.get_mut::<Layout>(label).unwrap().width = Size::Hug;
        }
        let secondary = if kind == Kind::Navigation {
            let entity = primitive(world, face, root, 0.0);
            world.insert(entity, Label::new("").overflow(TextOverflow::Ellipsis));
            world.insert(
                entity,
                LabelBox {
                    inset_x: 6.0,
                    ..LabelBox::CONTENT
                },
            );
            world.insert(entity, Hidden);
            Some(entity)
        } else {
            None
        };
        let icon = (kind == Kind::Navigation).then(|| {
            // Absolute in the face, on the label's first line. Icon glyphs
            // fill the top of the line box, so drop them to the cap-height
            // centre of the text beside them.
            let cell = world.spawn((
                Layout {
                    width: Size::Px(ICON_CELL),
                    ..Layout::column()
                },
                Absolute {
                    left: Some(LABEL_INSET),
                    top: Some(1.5),
                    ..Default::default()
                },
                Label::new(""),
                LabelBox {
                    inset_x: 0.0,
                    inset_y: 2.0,
                    min_height: 0.0,
                },
                OwnedBy(root),
                ResolvedColor,
            ));
            world.insert(cell, Hidden);
            set_parent(world, cell, face);
            cell
        });
        world.insert(
            root,
            Control {
                id,
                kind,
                props: props.clone(),
                meta: meta.clone(),
                gap,
                border,
                face,
                label,
                secondary,
                icon,
            },
        );
        ControlHandle { root, label }
    };
    // Changing action or availability cancels an in-flight gesture before update.
    let old = world.get::<Control>(h.root).unwrap();
    if (old.props.intent != props.intent
        || old.props.enabled != props.enabled
        || old.props.readonly != props.readonly)
        && interaction_pressed(world, h.root)
    {
        cancel_activation(world);
    }
    let c = world.get_mut::<Control>(h.root).unwrap();
    c.props = props.clone();
    c.meta = meta.clone();
    if kind != Kind::Tab {
        world.insert(
            h.root,
            CoreButton {
                action: action(&props),
                enabled: props.enabled,
            },
        );
    }
    if props.enabled {
        world.remove::<ControlDisabled>(h.root);
    } else {
        world.insert(h.root, ControlDisabled);
    }
    let mut name = accessible;
    if kind == Kind::Navigation {
        if let Some(v) = &meta.secondary {
            name.push_str(&format!(", {v}"));
        }
        if meta.dirty {
            name.push_str(", unsaved");
        }
        world.insert(h.root, SelectedState(meta.selected));
    }
    world.insert(
        h.root,
        Semantics {
            name: Some(name),
            description: props.description,
            readonly: props.readonly,
        },
    );
    Ok(h)
}
impl ControlHandle {
    /// Reject stale generations, removed primitives and reparented owned slots.
    pub fn validate(self, world: &World) -> Result<(), UiError> {
        let c = world.get::<Control>(self.root).ok_or(UiError::Stale)?;
        if c.label != self.label
            || !world.has::<Layout>(self.root)
            || world.get::<OwnedBy>(self.root).map(|o| o.0) != Some(self.root)
            || !world.has::<ReleaseActivation>(self.root)
            || !world.has::<Label>(self.label)
        {
            return Err(UiError::Stale);
        }
        if c.kind == Kind::Tab {
            if !world.has::<Tab>(self.root) {
                return Err(UiError::Stale);
            }
        } else if !world.has::<CoreButton>(self.root) {
            return Err(UiError::Stale);
        }
        if let Some(secondary) = c.secondary {
            if !world.has::<Label>(secondary)
                || world.get::<OwnedBy>(secondary).map(|o| o.0) != Some(self.root)
                || world.get::<Parent>(secondary).map(|p| p.entity) != Some(c.face)
                || !world.has::<Layout>(secondary)
            {
                return Err(UiError::Stale);
            }
        }
        for (child, parent) in [
            (c.gap, self.root),
            (c.border, c.gap),
            (c.face, c.border),
            (c.label, c.face),
        ] {
            if world.get::<OwnedBy>(child).map(|o| o.0) != Some(self.root)
                || world.get::<Parent>(child).map(|p| p.entity) != Some(parent)
                || !world.has::<Layout>(child)
            {
                return Err(UiError::Stale);
            }
        }
        Ok(())
    }
    /// Destroy owned primitives only; any borrowed subtree is detached, alive.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy_owned(world, self.root);
        Ok(())
    }
}
fn destroy_owned(world: &mut World, root: Entity) {
    fn collect(world: &mut World, e: Entity, root: Entity, out: &mut Vec<Entity>) {
        out.push(e);
        for child in children_of(world, e) {
            if world.get::<OwnedBy>(child).map(|o| o.0) == Some(root) {
                collect(world, child, root, out);
            } else {
                world.remove::<Parent>(child);
                if let Some(c) = world.get_mut::<Children>(e) {
                    c.list.retain(|v| *v != child);
                }
            }
        }
    }
    let mut owned = vec![];
    collect(world, root, root, &mut owned);
    forget_interaction_targets(world, &owned);
    despawn(world, root);
}
/// Validate a core request against its current UI identity and typed payload.
/// This consumes no queue and executes nothing. Drain only `take_action_intents`;
/// preserve order/multiplicity and apply host permission/revision checks next.
pub fn host_intent(world: &World, request: &ActionIntent) -> Option<HostIntent> {
    let c = world.get::<Control>(request.entity)?;
    let h = ControlHandle {
        root: request.entity,
        label: c.label,
    };
    (h.validate(world).is_ok()
        && access_details(world, h.root).activate
        && request.name == action(&c.props)
        && c.kind != Kind::Tab)
        .then_some(c.props.intent)
}

#[derive(Clone)]
struct Selector {
    id: UiId,
    group: Entity,
    tabs: Vec<ControlHandle>,
    panels: Vec<Entity>,
}
impl Component for Selector {}
/// Manual selector with actual panels; content is borrowed unless caller-owned
/// components are independently destroyed. No buffer or selection copying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeHandle {
    /// Stable component root.
    pub root: Entity,
    /// Named native tablist with explicit orientation.
    pub group: Entity,
    /// Canonical Tab targets in hierarchy order.
    pub tabs: Vec<ControlHandle>,
    /// Stable panel content slots, hidden/excluded while inactive.
    pub panels: Vec<Entity>,
}
/// Manual Source/Preview-style tabs; arrows focus, Enter/Space activate.
pub struct ModeSelector;
impl ModeSelector {
    /// Mount/update names without resetting active tab or document state.
    /// `initial` is used only at creation. Count changes require explicit destroy
    /// and remount; no silent content loss or heuristic reconciliation.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        name: &str,
        labels: &[&str],
        orientation: TabOrientation,
        initial: usize,
    ) -> Result<ModeHandle, UiError> {
        parent_valid(world, parent)?;
        if name.trim().is_empty()
            || labels.is_empty()
            || initial >= labels.len()
            || labels.iter().any(|s| s.trim().is_empty())
        {
            return Err(UiError::InvalidProps);
        }
        let h = if let Some(root) = find(world, parent, id) {
            let s = world
                .get::<Selector>(root)
                .ok_or(UiError::IdentityConflict)?;
            let h = ModeHandle {
                root,
                group: s.group,
                tabs: s.tabs.clone(),
                panels: s.panels.clone(),
            };
            h.validate(world)?;
            if h.tabs.len() != labels.len() {
                return Err(UiError::IdentityConflict);
            }
            h
        } else {
            let root = world.spawn((Layout {
                width: Size::Fill,
                gap: crate::Space::X8.points(),
                ..Layout::column()
            },));
            world.insert(root, OwnedBy(root));
            set_parent(world, root, parent);
            let group = primitive(world, root, root, 0.0);
            world.insert(
                group,
                Tabs {
                    selected: initial as u64,
                },
            );
            let mut tabs = vec![];
            let mut panels = vec![];
            for (i, label) in labels.iter().enumerate() {
                let panel = primitive(world, root, root, 0.0);
                world.insert(panel, TabPanel);
                let tab = mount_control(
                    world,
                    group,
                    UiId(i as u64),
                    Kind::Tab,
                    ButtonProps::new(*label, HostIntent::Command(0)),
                    NavigationMeta::default(),
                )?;
                world.insert(tab.root, Tab { id: i as u64 });
                link_tab_panel(world, tab.root, group, panel).map_err(|_| UiError::Stale)?;
                tabs.push(tab);
                panels.push(panel);
            }
            world.insert(
                root,
                Selector {
                    id,
                    group,
                    tabs: tabs.clone(),
                    panels: panels.clone(),
                },
            );
            ModeHandle {
                root,
                group,
                tabs,
                panels,
            }
        };
        world.insert(h.group, ManualTabs(orientation));
        world.insert(
            h.group,
            Semantics {
                name: Some(name.into()),
                ..Semantics::default()
            },
        );
        let layout = world.get_mut::<Layout>(h.group).unwrap();
        layout.axis = if orientation == TabOrientation::Horizontal {
            Axis::Row
        } else {
            Axis::Column
        };
        layout.gap = crate::Space::X4.points();
        for (i, label) in labels.iter().enumerate() {
            let previous = world.get::<Control>(h.tabs[i].root).unwrap().props.clone();
            let props = ButtonProps {
                label: (*label).into(),
                ..previous
            };
            mount_control(
                world,
                h.group,
                UiId(i as u64),
                Kind::Tab,
                props,
                NavigationMeta::default(),
            )?;
        }
        Ok(h)
    }
}
impl ModeHandle {
    /// Opt into content-sized tabs with visible vertical fallback. Supply the
    /// tablist's available logical content width on resize. This reuses the
    /// toolbar's actual text/layout fit check; no guessed label widths. Owns
    /// tab widths and orientation until `clear_fit` or destruction. Focus,
    /// selected panel and borrowed editor state are never reset.
    pub fn fit(&self, world: &mut World, available: f32) -> Result<(), UiError> {
        self.validate(world)?;
        if !available.is_finite() || available < 32.0 {
            return Err(UiError::InvalidProps);
        }
        if !world.has::<AdaptiveModes>(self.group) {
            let layout = world.get::<Layout>(self.group).unwrap();
            let owned = AdaptiveModes {
                width: layout.width,
                gap: layout.gap,
                last_width: None,
                last_gap: None,
                inserted: self
                    .tabs
                    .iter()
                    .filter(|tab| !world.has::<ToolbarContentWidth>(tab.root))
                    .map(|tab| tab.root)
                    .collect(),
            };
            world.insert(self.group, owned);
        }
        world.insert(
            self.group,
            ToolbarNode {
                id: UiId(0),
                available,
            },
        );
        for tab in &self.tabs {
            world.insert(tab.root, ToolbarContentWidth);
        }
        Ok(())
    }
    /// Release fit-owned widths on the next layout. Current orientation remains
    /// explicit; a subsequent mount can choose another orientation. Does not
    /// remove caller content or reset the active panel.
    pub fn clear_fit(&self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        if let Some(owned) = world.get::<AdaptiveModes>(self.group).cloned() {
            let layout = world.get_mut::<Layout>(self.group).unwrap();
            if Some(layout.width) == owned.last_width {
                layout.width = owned.width;
            }
            if Some(layout.gap) == owned.last_gap {
                layout.gap = owned.gap;
            }
            world.remove::<AdaptiveModes>(self.group);
            world.remove::<ToolbarNode>(self.group);
            for tab in owned.inserted {
                world.remove::<ToolbarContentWidth>(tab);
            }
        }
        Ok(())
    }
    /// Validate all generations, direct-parent relations and owned content slots.
    pub fn validate(&self, world: &World) -> Result<(), UiError> {
        let s = world.get::<Selector>(self.root).ok_or(UiError::Stale)?;
        if self.group != s.group
            || !world.has::<Layout>(self.root)
            || !world.has::<Layout>(self.group)
            || self.tabs != s.tabs
            || self.panels != s.panels
            || world.get::<OwnedBy>(self.root).map(|o| o.0) != Some(self.root)
            || world.get::<OwnedBy>(self.group).map(|o| o.0) != Some(self.root)
            || world.get::<Parent>(self.group).map(|p| p.entity) != Some(self.root)
            || !world.has::<Tabs>(self.group)
        {
            return Err(UiError::Stale);
        }
        for (tab, panel) in self.tabs.iter().zip(&self.panels) {
            tab.validate(world)?;
            if world.get::<Parent>(tab.root).map(|p| p.entity) != Some(self.group)
                || world.get::<Parent>(*panel).map(|p| p.entity) != Some(self.root)
                || world.get::<OwnedBy>(*panel).map(|o| o.0) != Some(self.root)
                || !world.has::<Layout>(*panel)
                || !world.has::<TabPanel>(*panel)
                || world
                    .get::<TabRelation>(tab.root)
                    .is_none_or(|r| r.panel != *panel || r.group != self.group)
            {
                return Err(UiError::Stale);
            }
        }
        Ok(())
    }
    /// Update availability/readonly without changing active panel or content.
    pub fn set_available(
        &self,
        world: &mut World,
        index: usize,
        enabled: bool,
        readonly: bool,
    ) -> Result<(), UiError> {
        self.validate(world)?;
        let h = *self.tabs.get(index).ok_or(UiError::InvalidProps)?;
        let c = world.get::<Control>(h.root).unwrap().clone();
        let mut props = c.props;
        props.enabled = enabled;
        props.readonly = readonly;
        mount_control(
            world,
            self.group,
            UiId(index as u64),
            Kind::Tab,
            props,
            c.meta,
        )?;
        Ok(())
    }
    /// Remove owned tabs/panels, detaching all borrowed panel children alive.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        for tab in self.tabs {
            tab.destroy(world)?;
        }
        destroy_owned(world, self.root);
        Ok(())
    }
}

#[derive(Clone)]
struct AdaptiveModes {
    width: Size,
    gap: f32,
    last_width: Option<Size>,
    last_gap: Option<f32>,
    inserted: Vec<Entity>,
}
impl Component for AdaptiveModes {}

#[derive(Clone, Copy)]
struct ToolbarNode {
    id: UiId,
    available: f32,
}
impl Component for ToolbarNode {}
/// Opt a direct toolbar control into content-sized rows instead of equal slabs.
/// The toolbar owns its Layout.width while attached: measured width in rows,
/// Fill in stacked fallback. Removing the marker or leaving the toolbar restores
/// the prior width on the next layout, unless the caller has taken it over.
/// It never hides actions or changes focus/activation semantics.
#[derive(Clone, Copy, Debug)]
pub struct ToolbarContentWidth;
impl Component for ToolbarContentWidth {}

#[derive(Clone, Copy)]
struct ToolbarOwnedWidth {
    baseline: Size,
    last: Size,
}
impl Component for ToolbarOwnedWidth {}

fn toolbar_width(world: &mut World, child: Entity, width: Size) {
    let Some(current) = world.get::<Layout>(child).map(|l| l.width) else {
        return;
    };
    let mut owned = world
        .get::<ToolbarOwnedWidth>(child)
        .copied()
        .unwrap_or(ToolbarOwnedWidth {
            baseline: current,
            last: current,
        });
    // While opted in the marker owns width; remember caller changes for release.
    if current != owned.last {
        owned.baseline = current;
    }
    owned.last = width;
    world.get_mut::<Layout>(child).unwrap().width = width;
    world.insert(child, owned);
}

/// Responsive toolbar recipe, not a menu. Controls stay visible in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolbarHandle {
    /// Layout/content slot. Children are borrowed, not destroyed by teardown.
    pub root: Entity,
}
/// Fits a row only if every direct control's unwrapped measured label fits;
/// otherwise stacks every action vertically. No fake overflow button or hiding.
pub struct Toolbar;
impl Toolbar {
    /// Host supplies logical available width on resize, in place.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        available: f32,
    ) -> Result<ToolbarHandle, UiError> {
        parent_valid(world, parent)?;
        if !available.is_finite() || available < 32.0 {
            return Err(UiError::InvalidProps);
        }
        let root = if let Some(root) = find(world, parent, id) {
            if !world.has::<ToolbarNode>(root) {
                return Err(UiError::IdentityConflict);
            }
            ToolbarHandle { root }.validate(world)?;
            root
        } else {
            let e = world.spawn((
                Layout::column(),
                Align {
                    items: Items::Center,
                    ..Default::default()
                },
            ));
            world.insert(e, OwnedBy(e));
            set_parent(world, e, parent);
            e
        };
        world.insert(root, ToolbarNode { id, available });
        if !world.has::<Semantics>(root) {
            world.insert(
                root,
                Semantics {
                    name: Some("Commands".into()),
                    ..Semantics::default()
                },
            );
        }
        Ok(ToolbarHandle { root })
    }
}
impl ToolbarHandle {
    /// Change the toolbar face without changing its children or interaction.
    /// `None` returns to an unstyled toolbar.
    pub fn set_appearance(
        self,
        world: &mut World,
        appearance: Option<crate::SurfaceAppearance>,
    ) -> Result<(), UiError> {
        self.validate(world)?;
        if let Some(appearance) = appearance {
            world.insert(self.root, appearance);
        } else {
            world.remove::<crate::SurfaceAppearance>(self.root);
        }
        Ok(())
    }

    /// Validate the toolbar's own root, not ownership of its borrowed children.
    pub fn validate(self, world: &World) -> Result<(), UiError> {
        if !world.has::<ToolbarNode>(self.root)
            || !world.has::<Layout>(self.root)
            || world.get::<OwnedBy>(self.root).map(|o| o.0) != Some(self.root)
        {
            return Err(UiError::Stale);
        }
        Ok(())
    }
    /// Remove toolbar only; controls and caller subtrees detach intact.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        destroy_owned(world, self.root);
        Ok(())
    }
}
fn background(world: &mut World, entity: Entity, color: impl Into<UiColor>, corner: Corner) {
    world.insert(
        entity,
        UiRecipe(UiStyle {
            background: Some(color.into()),
            corner: Some(corner),
            ..UiStyle::default()
        }),
    );
}
/// Whether the nearest painted ancestor is see-through: glass, or a
/// translucent fill. Opaque planes, and a window with nothing painted under
/// the control, are not.
pub(crate) fn translucent_host(world: &World, root: Entity, theme: &UiTheme) -> bool {
    let mut parent = world.get::<Parent>(root).map(|p| p.entity);
    while let Some(entity) = parent {
        if crate::style::glass_active(world, entity, theme) {
            return true;
        }
        if let Some(color) = crate::style::background_at(world, entity, theme) {
            if color.a >= 1.0 {
                return false;
            }
            if color.a > 0.0 {
                return true;
            }
        }
        parent = world.get::<Parent>(entity).map(|p| p.entity);
    }
    false
}

/// Text-ink coverage of a bordered control's face on a see-through host, at
/// rest, hovered and pressed.
const VEIL: [f32; 3] = [0.05, 0.09, 0.14];

// Resolve the nearest authored/semantic host plane before the style pass.
// This avoids canvas-colored seams without weakening opaque contrast recipes.
pub(crate) fn host_plane(world: &World, root: Entity, theme: &UiTheme) -> UiColor {
    let mut parent = world.get::<Parent>(root).map(|p| p.entity);
    while let Some(entity) = parent {
        // Glass is a surface even though its own fill is clear: rest clear on
        // it, so the material shows, instead of falling through to whatever
        // lies under the glass.
        if crate::style::glass_active(world, entity, theme) {
            return crate::Surface::Transparent.fill();
        }
        if let Some(color) = crate::style::background_at(world, entity, theme) {
            // A clear ancestor is not a surface. A translucent one is, and it
            // already paints its wash under the control: rest clear on it
            // (stacking the same wash again shows as a darker capsule)
            // instead of falling through to an opaque canvas tile.
            if color.a >= 1.0 {
                return UiColor::Explicit(color); // design-lint: Preserve the resolved opaque parent plane.
            }
            if color.a > 0.0 {
                return crate::Surface::Transparent.fill();
            }
        }
        parent = world.get::<Parent>(entity).map(|p| p.entity);
    }
    // No ancestor paints anything: the control sits on whatever is drawn
    // behind it (the window, or a sibling pane under a floating band), so
    // rest clear rather than as a canvas tile.
    crate::Surface::Transparent.fill()
}

/// Recipe resolution runs before the existing style resolver/Layout/paint.
/// No input processing, queue draining or host command dispatch occurs here.
pub(crate) fn resolve_controls(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focused = world.resource::<Focus>().and_then(|f| f.entity);
    let pointer = world.resource::<Input>().map(|i| i.pointer.position);
    let hovered = pointer
        .and_then(|p| hit_test(world, p[0], p[1]))
        .and_then(|e| {
            if world.has::<Control>(e) {
                Some(e)
            } else {
                ancestor_with::<Control>(world, e)
            }
        });
    for root in world.entities_with::<Control>() {
        let c = world.get::<Control>(root).unwrap().clone();
        if (ControlHandle {
            root,
            label: c.label,
        })
        .validate(world)
        .is_err()
        {
            continue;
        }
        let selected = if c.kind == Kind::Tab {
            world
                .get::<Tab>(root)
                .zip(world.get::<TabRelation>(root))
                .is_some_and(|(t, r)| {
                    world
                        .get::<Tabs>(r.group)
                        .is_some_and(|g| g.selected == t.id)
                })
        } else {
            c.meta.selected
        };
        let pressed = interaction_pressed(world, root);
        let hover = hovered == Some(root) && access_details(world, root).activate;
        let (fill, ink) = if !c.props.enabled {
            (Token::Navigation, Token::Disabled)
        } else if pressed && theme.contrast == crate::Contrast::High {
            (Token::Text, Token::Canvas)
        } else if selected {
            (
                if pressed {
                    Token::ControlPressed
                } else if hover {
                    Token::ControlHover
                } else {
                    Token::Selected
                },
                Token::Text,
            )
        } else {
            match c.props.variant {
                ButtonVariant::Primary => (
                    if pressed {
                        Token::Pressed
                    } else if hover {
                        Token::Hover
                    } else {
                        Token::Accent
                    },
                    Token::OnAccent,
                ),
                ButtonVariant::Destructive => {
                    if pressed {
                        (Token::DangerText, Token::DangerFill)
                    } else {
                        (Token::DangerFill, Token::DangerText)
                    }
                }
                _ => (
                    if pressed {
                        Token::ControlPressed
                    } else if hover {
                        Token::ControlHover
                    } else if c.kind == Kind::Navigation {
                        Token::Navigation
                    } else if c.props.variant == ButtonVariant::Quiet || c.kind == Kind::Tab {
                        Token::Canvas
                    } else {
                        Token::Content
                    },
                    Token::Text,
                ),
            }
        };
        // Reserve the two-color outer ring for focus. Transparent inactive
        // rings let controls sit on any host surface without canvas seams.
        let transparent = crate::Surface::Transparent.fill();
        let ring = focused == Some(root) && crate::style::focus_visible(world);
        let glass_row = c.kind == Kind::Navigation
            && world.has::<GlassRow>(root)
            && theme.contrast != crate::Contrast::High;
        // On glass, hover and press are one soft tint shaped like the host's
        // selection pill: a capsule with continuous corners.
        let tint = if pressed && c.props.enabled {
            0.10
        } else if hover && c.props.enabled {
            0.06
        } else {
            0.0
        };
        if glass_row {
            let wash = if ring { 0.0 } else { tint };
            // The glass host plane is clear, so a fill ring would show through
            // the gap and the clear inside and turn the whole row blue. A
            // focused row draws its outer ring as a real stroke instead; the
            // gap stays clear (the glass is the host plane) and the tint moves
            // inside the gap. Unfocused, the tint covers the whole row and the
            // inner layers stay clear.
            world.insert(
                root,
                UiRecipe(UiStyle {
                    background: Some(UiColor::Explicit(theme.color(Token::Text).with_alpha(wash))), // design-lint: Wash the row with Text ink at the computed hover/press coverage.
                    ..UiStyle::default()
                }),
            );
            if let Some(r) = world.get::<Rect>(root).copied() {
                world.insert(root, Radius(r.h * 0.5));
            }
            world.insert(root, CornerSmoothing::CONTINUOUS);
            if ring {
                let stroke = crate::style::keyboard_focus_ring(&theme);
                if world.get::<Border>(root) != Some(&stroke) {
                    world.insert(root, stroke);
                }
                world.insert(root, GlassFocusStroke);
            }
        } else {
            // Leaving glass: drop the capsule so the focus-ring corner returns.
            if c.kind == Kind::Navigation && world.has::<CornerSmoothing>(root) {
                world.remove::<CornerSmoothing>(root);
                world.remove::<Radius>(root);
            }
            background(
                world,
                root,
                if ring {
                    Token::Focus.into()
                } else {
                    transparent
                },
                Corner::FocusRing,
            );
        }
        if !(glass_row && ring) && world.has::<GlassFocusStroke>(root) {
            world.remove::<GlassFocusStroke>(root);
            world.remove::<Border>(root);
        }
        background(
            world,
            c.gap,
            if ring {
                host_plane(world, root, &theme)
            } else {
                transparent
            },
            Corner::FocusGap,
        );
        // Quiet controls inherit the host plane at rest, rather than painting
        // canvas-colored tiles into content/raised surfaces. HC keeps explicit
        // boundaries; selected markers and independent focus are unchanged.
        let quiet_idle = c.props.enabled
            && !pressed
            && !hover
            && !selected
            && theme.contrast != crate::Contrast::High
            && (c.props.variant == ButtonVariant::Quiet || c.kind == Kind::Tab);
        let idle_plane = host_plane(world, root, &theme);
        let border: UiColor = if quiet_idle {
            idle_plane
        } else {
            (if theme.contrast == crate::Contrast::High {
                Token::StrongStroke
            } else if c.props.variant == ButtonVariant::Primary || selected {
                fill
            } else if c.props.variant == ButtonVariant::Destructive {
                Token::DangerStroke
            } else if c.props.variant == ButtonVariant::Quiet && !hover && !selected {
                fill
            } else {
                Token::StrongStroke
            })
            .into()
        };
        let face: UiColor = if glass_row {
            // The row itself carries the tint; the face lets glass show through.
            transparent
        } else if quiet_idle {
            idle_plane
        } else {
            fill.into()
        };
        // A bordered command on glass or a translucent panel would paint an
        // opaque content tile into the material. It becomes a light wash of
        // text ink with a real one-point stroke instead (a fill ring would
        // show through the see-through face).
        let veiled = c.props.enabled
            && c.props.variant == ButtonVariant::Secondary
            && !selected
            && !glass_row
            && c.kind != Kind::Tab
            && c.kind != Kind::Navigation
            && theme.contrast != crate::Contrast::High
            && translucent_host(world, root, &theme);
        let (border, face) = if veiled {
            let coverage = if pressed {
                VEIL[2]
            } else if hover {
                VEIL[1]
            } else {
                VEIL[0]
            };
            let stroke = Border {
                color: theme.color(Token::StrongStroke),
                width: 1.0,
            };
            if world.get::<Border>(c.border) != Some(&stroke) {
                world.insert(c.border, stroke);
            }
            (
                transparent,
                UiColor::Explicit(theme.color(Token::Text).with_alpha(coverage)), // design-lint: Veil the face with Text ink at the computed coverage.
            )
        } else {
            if world.has::<Border>(c.border) {
                world.remove::<Border>(c.border);
            }
            (border, face)
        };
        if glass_row && ring {
            // The hover/press tint, inside the focus gap, as a capsule.
            world.insert(
                c.border,
                UiRecipe(UiStyle {
                    background: Some(UiColor::Explicit(theme.color(Token::Text).with_alpha(tint))), // design-lint: Wash the row with Text ink at the computed hover/press coverage.
                    ..UiStyle::default()
                }),
            );
            if let Some(r) = world.get::<Rect>(c.border).copied() {
                world.insert(c.border, Radius(r.h * 0.5));
            }
            world.insert(c.border, CornerSmoothing::CONTINUOUS);
        } else {
            if world.has::<CornerSmoothing>(c.border) {
                world.remove::<CornerSmoothing>(c.border);
                world.remove::<Radius>(c.border);
            }
            let border = if glass_row { face } else { border };
            background(world, c.border, border, Corner::Control);
        }
        background(world, c.face, face, Corner::ControlFace);
        world.get_mut::<UiRecipe>(c.face).unwrap().0.padding =
            Some(if theme.density == crate::Density::Comfortable {
                crate::Space::X2
            } else {
                crate::Space::Zero
            });
        let mut label = c.props.label.clone();
        if let Some(secondary) = c.secondary {
            let mut metadata = c.meta.secondary.clone().unwrap_or_default();
            if c.meta.dirty {
                if !metadata.is_empty() {
                    metadata.push_str(" · ");
                }
                metadata.push_str("Unsaved");
            }
            if metadata.is_empty() {
                world.insert(secondary, Hidden);
            } else {
                world.remove::<Hidden>(secondary);
            }
            {
                let shown = world.get_mut::<Label>(secondary).unwrap();
                shown.text = metadata;
                shown.overflow = TextOverflow::Ellipsis;
            }
            let secondary_ink = if !c.props.enabled {
                Token::Disabled
            } else if pressed && theme.contrast == crate::Contrast::High {
                ink
            } else {
                Token::Secondary
            };
            world.insert(
                secondary,
                UiRecipe(UiStyle {
                    foreground: Some(secondary_ink.into()),
                    typography: Some(Typography::Secondary),
                    ..UiStyle::default()
                }),
            );
        }
        if c.props.readonly {
            label.push_str(" (read only)");
        }
        {
            let shown = world.get_mut::<Label>(c.label).unwrap();
            shown.text = label;
            shown.overflow = TextOverflow::Ellipsis;
        }
        let shown = world
            .get::<Label>(c.label)
            .map(|label| label.text.clone())
            .unwrap_or_default();
        crate::inputs::sync_truncation_tooltip(world, root, c.label, &shown);
        let typography = if c.kind == Kind::Source {
            Typography::Emphasis
        } else {
            Typography::Label
        };
        world.insert(
            c.label,
            UiRecipe(UiStyle {
                foreground: Some(ink.into()),
                typography: Some(typography),
                ..UiStyle::default()
            }),
        );
        if let Some(cell) = c.icon {
            let glyph = world.get::<LeadingIcon>(root).map(|i| i.0);
            if let Some(glyph) = glyph {
                world.get_mut::<Label>(cell).unwrap().text = glyph.scalar().to_string();
                world.insert(
                    cell,
                    UiRecipe(UiStyle {
                        foreground: Some(ink.into()),
                        typography: Some(typography),
                        ..UiStyle::default()
                    }),
                );
                world.remove::<Hidden>(cell);
            } else {
                world.insert(cell, Hidden);
            }
            let inset = LABEL_INSET + if glyph.is_some() { ICON_CELL } else { 0.0 };
            if let Some(b) = world.get_mut::<LabelBox>(c.label) {
                b.inset_x = inset;
            }
        }
        let l = world.get_mut::<Layout>(root).unwrap();
        l.min_height = theme.target_min();
        l.min_width = theme.target_min();
    }
}

/// Resolve after the current cascade/type scale, before App's final layout.
/// Tentative rows are measured by core itself, including snapped nested geometry
/// and the text engine's content box. No copied layout/text inset arithmetic.
pub(crate) fn resolve_toolbars(world: &mut World) {
    // Release only our last write, not a later caller takeover. Hidden controls
    // keep ownership while attached, so showing them can reflow normally.
    for child in world.entities_with::<ToolbarOwnedWidth>() {
        let attached = world.has::<ToolbarContentWidth>(child)
            && world.has::<Control>(child)
            && world
                .get::<Parent>(child)
                .is_some_and(|p| world.has::<ToolbarNode>(p.entity));
        if !attached {
            let owned = *world.get::<ToolbarOwnedWidth>(child).unwrap();
            if let Some(l) = world.get_mut::<Layout>(child) {
                if l.width == owned.last {
                    l.width = owned.baseline;
                }
            }
            world.remove::<ToolbarOwnedWidth>(child);
        }
    }
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    // Measure with the actual installed text engine and resolved type style.
    // Unknown borrowed children force stacking rather than assuming a fake menu.
    let engine = text_engine(world);
    let mut candidates = Vec::new();
    for root in world.entities_with::<ToolbarNode>() {
        let node = *world.get::<ToolbarNode>(root).unwrap();
        let children: Vec<_> = children_of(world, root)
            .into_iter()
            .filter(|e| !world.has::<Hidden>(*e))
            .collect();
        let gaps = 8.0 * children.len().saturating_sub(1) as f32;
        let padding = world.get::<Layout>(root).map_or(0.0, |l| l.padding);
        // Retain the historical conservative veto, not as a proof of fit.
        // Every tentative row must also pass actual content geometry below.
        let mut row_budget = gaps + 2.0 * padding;
        let mut known = true;
        let mut content_widths = Vec::new();
        for child in &children {
            if let Some(c) = world.get::<Control>(*child) {
                if (ControlHandle {
                    root: *child,
                    label: c.label,
                })
                .validate(world)
                .is_err()
                {
                    known = false;
                    continue;
                }
                let label = world.get::<Label>(c.label).unwrap();
                let style = world
                    .get::<TextStyle>(c.label)
                    .cloned()
                    .unwrap_or_else(|| theme.typography(Typography::Label));

                let natural = engine
                    .measure(&label.text, &style, &[], f32::INFINITY)
                    .width;
                // Navigation metadata is a separate, smaller wrapped line.
                // Include its real engine measurement when such a row is used
                // inside a toolbar, not just the primary label.
                let natural =
                    if let Some(secondary) = c.secondary.filter(|e| !world.has::<Hidden>(*e)) {
                        let label = world.get::<Label>(secondary).unwrap();
                        let style = world
                            .get::<TextStyle>(secondary)
                            .cloned()
                            .unwrap_or_else(|| theme.typography(Typography::Secondary));
                        natural.max(
                            engine
                                .measure(&label.text, &style, &[], f32::INFINITY)
                                .width,
                        )
                    } else {
                        natural
                    };
                let chrome = [*child, c.gap, c.border, c.face]
                    .iter()
                    .filter_map(|e| world.get::<Layout>(*e))
                    .map(|l| l.padding * 2.0)
                    .sum::<f32>();
                let label_inset = label_box(world, c.label).inset_x * 2.0;
                let metadata_inset = c
                    .secondary
                    .map(|e| label_box(world, e).inset_x * 2.0)
                    .unwrap_or(0.0);
                let mut width =
                    (natural + chrome + label_inset.max(metadata_inset)).max(theme.target_min());
                if world.has::<ToolbarContentWidth>(*child) {
                    // A snug measured width can lose a pixel at either edge
                    // after nested physical snapping (native Parley advances
                    // are fractional). Reserve two device pixels for marked
                    // content-sized actions; final layout still proves fit.
                    let scale = world
                        .resource::<Viewport>()
                        .map(|v| v.scale)
                        .filter(|s| s.is_finite() && *s > 0.0)
                        .unwrap_or(1.0);
                    width = (width * scale).ceil() / scale + 2.0 / scale;
                }
                row_budget += width;
                if world.has::<ToolbarContentWidth>(*child) {
                    content_widths.push((*child, width));
                }
                known &= natural.is_finite();
            } else if let Some(width) = crate::desktop::search_min_width(world, *child) {
                row_budget += width;
            } else {
                known = false;
            }
        }
        let row = known && row_budget <= node.available;
        for (child, width) in content_widths {
            toolbar_width(world, child, if row { Size::Px(width) } else { Size::Fill });
        }
        if let Some(mut owned) = world.get::<AdaptiveModes>(root).cloned() {
            if let Some(layout) = world.get::<Layout>(root) {
                // Before our first write, all current geometry is still authored.
                // Remember same-update composition as well as later takeovers.
                if owned.last_width != Some(layout.width) {
                    owned.width = layout.width;
                }
                if owned.last_gap != Some(layout.gap) {
                    owned.gap = layout.gap;
                }
            }
            owned.last_width = Some(Size::Px(node.available));
            owned.last_gap = Some(crate::Space::X8.points());
            world.insert(root, owned);
        }
        if let Some(l) = world.get_mut::<Layout>(root) {
            l.width = Size::Px(node.available);
            l.axis = if row { Axis::Row } else { Axis::Column };
            l.gap = crate::Space::X8.points();
            if l.axis == Axis::Row && !children.is_empty() {
                candidates.push((root, children));
            }
        }
    }
    if candidates.is_empty() {
        resolve_mode_orientation(world);
        return;
    }
    // A tentative short row can clamp a caller's scroll offset before being
    // rejected. Measurement must not commit that clamp. Restore the original
    // scroll state before each walk and leave final clamping to App's layout.
    let scrolls: Vec<_> = world
        .entities_with::<Scroll>()
        .into_iter()
        .map(|e| (e, *world.get::<Scroll>(e).unwrap()))
        .collect();
    loop {
        for (e, scroll) in &scrolls {
            world.insert(*e, *scroll);
        }
        layout_propagate(world);
        apply_text_layout(world);
        let mut changed = false;
        for (root, children) in &candidates {
            if world.get::<Layout>(*root).unwrap().axis != Axis::Row {
                continue;
            }
            let fits = children.iter().all(|child| {
                let Some(c) = world.get::<Control>(*child) else {
                    return crate::desktop::search_min_width(world, *child).is_some_and(|min| {
                        world
                            .get::<Rect>(*child)
                            .is_some_and(|rect| rect.w + 0.01 >= min && rect.w.is_finite())
                    });
                };
                let label = world.get::<Label>(c.label).unwrap();
                let style = world
                    .get::<TextStyle>(c.label)
                    .cloned()
                    .unwrap_or_else(|| theme.typography(Typography::Label));
                let natural = engine
                    .measure(&label.text, &style, &[], f32::INFINITY)
                    .width;
                // A never-shown hidden ancestor has no allocated Rect yet.
                // Missing geometry cannot prove fit; reveal is reconsidered on
                // the next update using the same authoritative layout walk.
                if let Some(secondary) = c.secondary.filter(|e| !world.has::<Hidden>(*e)) {
                    let Some(rect) = world.get::<Rect>(secondary) else {
                        return false;
                    };
                    let label = world.get::<Label>(secondary).unwrap();
                    let style = world
                        .get::<TextStyle>(secondary)
                        .cloned()
                        .unwrap_or_else(|| theme.typography(Typography::Secondary));
                    let natural = engine
                        .measure(&label.text, &style, &[], f32::INFINITY)
                        .width;
                    if label_box(world, secondary).text_width(rect.w, engine.unit_advance(&style))
                        < natural
                        || !world
                            .get::<TextLayout>(secondary)
                            .is_some_and(|l| l.lines.len() <= 1)
                    {
                        return false;
                    }
                }
                let Some(rect) = world.get::<Rect>(c.label) else {
                    return false;
                };
                let content =
                    label_box(world, c.label).text_width(rect.w, engine.unit_advance(&style));
                rect.w.is_finite()
                    && content >= natural
                    && world
                        .get::<TextLayout>(c.label)
                        .is_some_and(|l| l.lines.len() <= 1)
            });
            if !fits {
                world.get_mut::<Layout>(*root).unwrap().axis = Axis::Column;
                for child in children {
                    if world.has::<ToolbarContentWidth>(*child) {
                        toolbar_width(world, *child, Size::Fill);
                    }
                }
                changed = true;
            }
        }
        // Vetoes only remove rows: at most one per candidate, plus the final
        // stable walk. Recheck other rows if a veto changes ancestor geometry.
        if !changed {
            break;
        }
    }
    for (e, scroll) in scrolls {
        world.insert(e, scroll);
    }
    resolve_mode_orientation(world);
}

fn resolve_mode_orientation(world: &mut World) {
    for group in world.entities_with::<AdaptiveModes>() {
        if let Some(layout) = world.get::<Layout>(group) {
            let orientation = if layout.axis == Axis::Row {
                TabOrientation::Horizontal
            } else {
                TabOrientation::Vertical
            };
            world.insert(group, ManualTabs(orientation));
        }
    }
}
