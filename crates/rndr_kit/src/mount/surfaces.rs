//! Cards, callouts, sheets and toolbars over `rndr_ui`'s, and its icon
//! buttons.

use std::collections::{HashMap, HashSet};

use rndr_core::motion::{self, Transition};
use rndr_core::physics;
use rndr_core::{
    set_parent, Absolute, Component, Entity, Focus, Hidden, Input, KeyEvent, Layout, LogicalKey,
    NamedKey, Padding, PointerPassThrough, Rect, ReleaseActivation, Semantics, Size, TabStop,
    World,
};
use rndr_ui::controls::{
    ButtonProps, ButtonVariant, HostIntent, IconButton as UiIconButton, Toolbar as UiToolbar,
    ToolbarContentWidth,
};
use rndr_ui::sheet::{Sheet as UiSheet, SheetEdge, SheetHandle, SheetProps};
use rndr_ui::{
    Callout as UiCallout, Card as UiCard, Elevation, Space, Typography, UiColor, UiError, UiId,
    UiRecipe, UiStyle, UiTheme,
};

use super::{hug, is_within, place, retire, retire_slot, Node, Route, Slot, Tree};
use crate::element::{Callout, Card, Element, IconButton, Sheet, Stack, Text, Toolbar};
use crate::tree::{Content, IntoView, Key, Slot as TreeSlot, View};

/// How the backdrop comes in.
const DIM: Transition = Transition::fade();

/// A callout's close button, while it has one.
#[derive(Clone, Copy)]
struct Dismiss(Entity);
impl Component for Dismiss {}

/// The parts of a sheet's node, on the node's own entity: a host that
/// covers the parent, the backdrop and the sheet in it.
#[derive(Clone, Copy)]
struct SheetParts {
    sheet: SheetHandle,
    backdrop: Entity,
    edge: SheetEdge,
    open: bool,
    /// What had focus before it opened, to have it back after.
    back: Option<Entity>,
}
impl Component for SheetParts {}

/// The width a toolbar was last given.
#[derive(Clone, Copy)]
struct ToolbarParts {
    available: f32,
}
impl Component for ToolbarParts {}

impl<A: Clone + 'static> Tree<A> {
    /// rndr_ui's card. Its children are a column in the card's content,
    /// sharing the card's path.
    pub(super) fn card(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        card: Card<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let handle = UiCard::mount(world, parent, id, card.title.trim())?;
        if let Some(layout) = world.get_mut::<Layout>(handle.root) {
            layout.width = card.width;
        }
        self.surface_body(world, handle.content, slots, card.stack, path);
        Ok(handle.root)
    }

    /// rndr_ui's callout: the tone's meaning and the title, then the text
    /// and the children. Its close button is at `{path}/dismiss`.
    pub(super) fn callout(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        slots: &mut Vec<(&'static str, Slot)>,
        callout: Callout<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let title = callout.title.trim();
        if title.is_empty() {
            return Err(UiError::InvalidProps);
        }
        let handle = UiCallout::mount(world, parent, id, callout.tone, title)?;
        let mut stack = callout.stack;
        if !callout.text.is_empty() {
            let text = Text::new(callout.text);
            let content = Content::One(Box::new(IntoView::<A>::into_view(text)));
            stack.slots.insert(
                0,
                TreeSlot {
                    name: "text",
                    content,
                },
            );
        }
        self.surface_body(world, handle.content, slots, stack, path);
        let pad = Space::X16.points();
        match callout.on_dismiss {
            Some(action) => {
                let mut props = ButtonProps::new("", HostIntent::Command(id.0));
                props.variant = ButtonVariant::Quiet;
                let name = "Dismiss";
                let icon = rndr_core::Icon::X;
                let button = UiIconButton::icon(world, handle.root, UiId(1), icon, name, props)?;
                let button = button.root;
                hug(world, button);
                // In the corner, out of the title's way.
                let inset = Space::X8.points();
                world.insert(
                    button,
                    Absolute {
                        top: Some(inset),
                        right: Some(inset),
                        ..Absolute::default()
                    },
                );
                let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
                let room = theme.target_min();
                world.insert(
                    handle.root,
                    Padding {
                        top: pad,
                        right: pad + room,
                        bottom: pad,
                        left: pad,
                    },
                );
                world.insert(handle.root, Dismiss(button));
                self.routes.insert(button, Route::Press(action));
                self.paths.insert(super::join(path, "dismiss"), button);
            }
            None => {
                if let Some(Dismiss(button)) = world.get::<Dismiss>(handle.root).copied() {
                    rndr_core::despawn(world, button);
                    world.remove::<Dismiss>(handle.root);
                    world.remove::<Padding>(handle.root);
                }
            }
        }
        Ok(handle.root)
    }

    /// A column of `stack` in `host`, under the surface's own path.
    fn surface_body(
        &mut self,
        world: &mut World,
        host: Entity,
        slots: &mut Vec<(&'static str, Slot)>,
        stack: Stack<A>,
        path: &mut String,
    ) {
        let previous = match slots.pop() {
            Some((_, Slot::One(node))) => Some(node),
            _ => None,
        };
        let body = View::new(Element::Column(stack));
        if let Some(node) = self.node(world, host, previous, body, path, false) {
            slots.push(("", Slot::One(node)));
        }
    }

    /// rndr_ui's sheet in a host that covers `parent`, over a backdrop
    /// that dims the rest while it is open. The path names the sheet; its
    /// backdrop is `{path}/backdrop`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sheet(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        slots: &mut Vec<(&'static str, Slot)>,
        sheet: Sheet<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let title = sheet.title.trim().to_string();
        if title.is_empty() || !(sheet.size.is_finite() && sheet.size > 0.0) {
            return Err(UiError::InvalidProps);
        }
        let cover = Absolute {
            left: Some(0.0),
            top: Some(0.0),
            right: Some(0.0),
            bottom: Some(0.0),
        };
        let fill = Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        };
        let host = match old {
            Some(host) => host,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let host = world.spawn((fill, cover, PointerPassThrough));
                set_parent(world, host, parent);
                host
            }
        };
        let parts = world.get::<SheetParts>(host).copied();
        let backdrop = match parts {
            Some(parts) => parts.backdrop,
            None => {
                let backdrop = world.spawn((
                    fill,
                    cover,
                    rndr_core::Button::new("rndr-kit:sheet-backdrop"),
                    ReleaseActivation,
                    TabStop(false),
                    Hidden,
                ));
                set_parent(world, backdrop, host);
                backdrop
            }
        };
        world.insert(
            backdrop,
            Semantics {
                name: Some(format!("Close {title}")),
                ..Semantics::default()
            },
        );
        if let Some(button) = world.get_mut::<rndr_core::Button>(backdrop) {
            button.enabled = sheet.on_close.is_some();
        }
        dim(world, backdrop);
        // rndr_ui keeps a sheet on the edge it came from.
        let was = match parts {
            Some(parts) if parts.edge != sheet.edge => {
                parts.sheet.unmount(world)?;
                false
            }
            Some(parts) => parts.open,
            None => false,
        };
        let props = SheetProps::new(title.clone(), sheet.size)
            .edge(sheet.edge)
            .detents([0.0, sheet.size]);
        let handle = UiSheet::mount(world, host, UiId(1), props)?;

        let mut stack = sheet.stack;
        let heading = Text::new(title).role(Typography::Title);
        let content = Content::One(Box::new(IntoView::<A>::into_view(heading)));
        stack.slots.insert(
            0,
            TreeSlot {
                name: "title",
                content,
            },
        );
        self.surface_body(world, handle.content, slots, stack, path);

        let focus = world.resource::<Focus>().and_then(|f| f.entity);
        let mut back = parts.and_then(|p| p.back);
        let dragging = physics::is_dragging(world, handle.root);
        if sheet.open {
            world.remove::<Hidden>(handle.root);
            if world.has::<Hidden>(backdrop) {
                world.remove::<Hidden>(backdrop);
                motion::enter(world, backdrop, DIM);
            }
            // Out, or back out when the app kept it open after a close.
            if handle.detent(world) != Some(1) && !dragging {
                handle.open_to(world, 1);
            }
            if !was {
                back = focus.filter(|f| !is_within(world, *f, host));
                rndr_core::request_focus(world, handle.root);
            }
        } else {
            world.insert(backdrop, Hidden);
            if handle.detent(world) != Some(0) && !dragging {
                handle.open_to(world, 0);
            }
            if parts.is_none() {
                // Never out: nothing to slide away.
                world.insert(handle.root, Hidden);
            }
            if was {
                if let Some(back) = back.filter(|b| world.is_alive(*b)) {
                    if focus.is_some_and(|f| is_within(world, f, host)) {
                        rndr_core::request_focus(world, back);
                    }
                }
                back = None;
            }
        }
        world.insert(
            host,
            SheetParts {
                sheet: handle,
                backdrop,
                edge: sheet.edge,
                open: sheet.open,
                back,
            },
        );
        if let Some(close) = sheet.on_close.clone().filter(|_| sheet.open) {
            self.routes.insert(backdrop, Route::Press(close));
        }
        self.routes.insert(
            host,
            Route::Sheet {
                sheet: handle,
                open: sheet.open,
                close: sheet.on_close,
            },
        );
        self.paths.insert(super::join(path, "backdrop"), backdrop);
        self.targets.insert(host, handle.root);
        Ok(host)
    }

    /// What the open sheets were told this frame: Escape while one has
    /// focus, or a drag that shut it. A closed sheet hides once it is in.
    pub(crate) fn sheet_events(&self, world: &mut World) -> Vec<A> {
        let escape = world.resource::<Input>().is_some_and(|input| {
            input.keys.iter().any(|key: &KeyEvent| {
                key.logical == LogicalKey::Named(NamedKey::Escape) && !key.released
            })
        });
        let focus = world.resource::<Focus>().and_then(|f| f.entity);
        let mut actions = Vec::new();
        for (host, route) in &self.routes {
            let Route::Sheet { sheet, open, close } = route else {
                continue;
            };
            let root = sheet.root;
            if !world.is_alive(root) {
                continue;
            }
            let shut = sheet.detent(world) == Some(0) && !physics::is_dragging(world, root);
            if *open {
                let asked = escape && focus.is_some_and(|f| is_within(world, f, *host));
                match close {
                    Some(close) if asked || shut => actions.push(close.clone()),
                    // The view still has it open, and nothing told the app.
                    None if shut => {
                        sheet.open_to(world, 1);
                    }
                    _ => {}
                }
            } else if shut && !motion::is_animating(world, root) && !world.has::<Hidden>(root) {
                // In, out of the tab order and the way.
                world.insert(root, Hidden);
            }
        }
        actions
    }

    /// rndr_ui's toolbar in a host as wide as the room it has. Its
    /// children are the toolbar's own, so it can measure them.
    pub(super) fn toolbar(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        slots: &mut Vec<(&'static str, Slot)>,
        toolbar: Toolbar<A>,
        path: &mut String,
    ) -> Result<Entity, UiError> {
        let host = match old {
            Some(host) => host,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let host = world.spawn((Layout {
                    width: Size::Fill,
                    ..Layout::column()
                },));
                set_parent(world, host, parent);
                host
            }
        };
        let parts = world.get::<ToolbarParts>(host).copied();
        let available = room(world, host)
            .or(parts.map(|p| p.available))
            .or_else(|| world.resource::<rndr_core::Viewport>().map(|v| v.width))
            .unwrap_or(f32::INFINITY)
            .clamp(32.0, 1.0e6); // design-lint: rndr_ui's smallest toolbar, and a finite room.
        let bar = UiToolbar::mount(world, host, UiId(1), available)?.root;
        let label = toolbar.label.trim();
        world.insert(
            bar,
            Semantics {
                name: Some(if label.is_empty() { "Commands" } else { label }.into()),
                ..Semantics::default()
            },
        );
        let order = self.direct_children(world, bar, slots, toolbar.stack.slots, path);
        for child in &order {
            // Sized to its icon or label while the toolbar is one row.
            world.insert(*child, ToolbarContentWidth);
        }
        world.insert(host, ToolbarParts { available });
        self.routes.insert(host, Route::Toolbar);
        Ok(host)
    }

    /// Give each toolbar the width it has now.
    pub(crate) fn toolbar_widths(&self, world: &mut World) {
        for (host, route) in &self.routes {
            if !matches!(route, Route::Toolbar) {
                continue;
            }
            let Some(parts) = world.get::<ToolbarParts>(*host).copied() else {
                continue;
            };
            let Some(width) = room(world, *host).filter(|w| *w >= 32.0) else {
                continue;
            };
            if (width - parts.available).abs() > 0.5
                && UiToolbar::mount(world, *host, UiId(1), width).is_ok()
            {
                world.insert(*host, ToolbarParts { available: width });
            }
        }
    }

    /// Mount `next` straight into `entity`, as a stack mounts its children.
    /// Returns them in order.
    fn direct_children(
        &mut self,
        world: &mut World,
        entity: Entity,
        slots: &mut Vec<(&'static str, Slot)>,
        next: Vec<TreeSlot<A>>,
        path: &mut String,
    ) -> Vec<Entity> {
        let mut old: HashMap<&'static str, Slot> = std::mem::take(slots).into_iter().collect();
        let mut order = Vec::new();
        let base = path.len();
        for slot in next {
            path.truncate(base);
            if base > 0 {
                path.push('/');
            }
            path.push_str(slot.name);
            let mounted = match (slot.content, old.remove(slot.name)) {
                (Content::One(view), previous) => {
                    let previous = match previous {
                        Some(Slot::One(node)) => Some(node),
                        Some(rows) => {
                            retire_slot(world, rows);
                            None
                        }
                        None => None,
                    };
                    self.node(world, entity, previous, *view, path, false)
                        .map(Slot::One)
                }
                (Content::Rows(rows), previous) => {
                    let mut previous: HashMap<Key, Node> = match previous {
                        Some(Slot::Rows(rows)) => rows.into_iter().collect(),
                        Some(one) => {
                            retire_slot(world, one);
                            HashMap::new()
                        }
                        None => HashMap::new(),
                    };
                    let at = path.len();
                    let mut seen = HashSet::new();
                    let mut next = Vec::new();
                    for (key, view) in rows.list {
                        if !seen.insert(key.clone()) {
                            self.problems.push(super::Problem {
                                path: format!("{path}/{key}"),
                                error: UiError::IdentityConflict,
                            });
                            continue;
                        }
                        path.truncate(at);
                        path.push('/');
                        path.push_str(&key.to_string());
                        let was = previous.remove(&key);
                        if let Some(row) = self.node(world, entity, was, view, path, true) {
                            next.push((key, row));
                        }
                    }
                    path.truncate(at);
                    for (_, gone) in previous {
                        retire(world, gone);
                    }
                    Some(Slot::Rows(next))
                }
            };
            if let Some(mounted) = mounted {
                match &mounted {
                    Slot::One(n) => order.push(n.entity),
                    Slot::Rows(rows) => order.extend(rows.iter().map(|(_, n)| n.entity)),
                }
                slots.push((slot.name, mounted));
            }
        }
        path.truncate(base);
        for (_, gone) in old {
            retire_slot(world, gone);
        }
        place(world, entity, &order);
        order
    }

    /// rndr_ui's icon button, as wide as its icon.
    pub(super) fn icon_button(
        &mut self,
        world: &mut World,
        parent: Entity,
        id: UiId,
        button: IconButton<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let label = button.label.trim();
        if label.is_empty() {
            return Err(UiError::InvalidProps);
        }
        let mut props = ButtonProps::new("", HostIntent::Command(id.0));
        props.variant = button.variant;
        props.enabled = button.enabled && button.on_press.is_some();
        let entity = UiIconButton::icon(world, parent, id, button.icon, label, props)?.root;
        hug(world, entity);
        if let Some(action) = button.on_press.filter(|_| button.enabled) {
            self.routes.insert(entity, Route::Press(action));
            if let Some(keys) = &button.keys {
                self.want_keys(path, keys, entity, None);
            }
        }
        self.tip(
            world,
            entity,
            Some(button.tooltip.as_deref().unwrap_or(label)),
        )?;
        Ok(entity)
    }
}

/// The width `host` was laid out at, when it has been.
fn room(world: &World, host: Entity) -> Option<f32> {
    world
        .get::<Rect>(host)
        .map(|r| r.w)
        .filter(|w| w.is_finite() && *w > 0.0)
}

/// The theme's modal dimming on `backdrop`.
fn dim(world: &mut World, backdrop: Entity) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let Some(scrim) = Elevation::Dialog.scrim(&theme) else {
        return;
    };
    let wanted = Some(UiColor::Explicit(scrim)); // design-lint: The theme's dialog scrim has no token.
    if world.get::<UiRecipe>(backdrop).map(|r| r.0.background) != Some(wanted) {
        world.insert(
            backdrop,
            UiRecipe(UiStyle {
                background: wanted,
                ..UiStyle::default()
            }),
        );
    }
}
