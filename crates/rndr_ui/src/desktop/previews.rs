//! Passive anchored surfaces. Timers use the app runtime, including idle wakeups.
use super::*;
use std::time::Duration;

/// Side of the toast's round dismiss button.
const DISMISS: f32 = 24.;

#[derive(Clone, Copy)]
struct Wake;
impl Event for Wake {}
fn now(w: &World) -> Duration {
    w.resource::<Time>().map(|t| t.now).unwrap_or_default()
}
fn closed(_: &mut World, _: Entity) {}
fn surface(w: &mut World, anchor: Entity, title: &str, width: f32) -> Result<Entity, UiError> {
    if !w.is_alive(anchor) || !w.has::<Layout>(anchor) {
        return Err(UiError::Stale);
    }
    if title.trim().is_empty() {
        return Err(UiError::InvalidProps);
    }
    let root = w.spawn((
        Layout {
            width: Size::Px(width),
            padding: Space::X12.points(),
            gap: Space::X8.points(),
            ..Layout::column()
        },
        Scroll::default(),
        Hidden,
        PassivePopup,
        FocusOwner(anchor),
        AnchoredPopup {
            anchor,
            max_height: 480.,
            closed,
        },
    ));
    w.insert(root, PopupPlacement::Below);
    w.insert(
        root,
        UiRecipe(UiStyle {
            background: Some(Token::Overlay.into()),
            corner: Some(Corner::Overlay),
            ..Default::default()
        }),
    );
    w.insert(root, CornerSmoothing::CONTINUOUS);
    w.insert(root, AccessMark(AccessRole::Group));
    w.insert(
        root,
        Semantics {
            name: Some(title.into()),
            ..Default::default()
        },
    );
    Ok(root)
}

/// Clear margin inside a toast stack, so each toast's shadow is not cut off
/// by the stack's clip. It matches the stack's 12-point right margin, so the
/// padded stack still fits the window with its toasts where they were.
const SHADOW_ROOM: f32 = 12.;

/// Where a padded toast stack of `size` starts in `room`, so its toasts end
/// `margin` points from the far edge, keeping the stack inside the room.
fn edge(room: f32, size: f32, margin: f32) -> f32 {
    (room - size - margin + SHADOW_ROOM)
        .min(room - size)
        .max(0.)
}

/// Floating surfaces sit on two shadows: a tight contact edge and a soft lift.
fn floating(w: &mut World, e: Entity, theme: &UiTheme) {
    let authored = crate::Elevation::Overlay.floating_shadows(theme);
    crate::style::lift(w, e, crate::Elevation::Overlay, Some(authored), theme);
    if let Some(border) = crate::Elevation::Overlay.border(theme) {
        w.insert(e, border);
    }
}

/// Surfaces and toasts fade and rise into place, unless motion is reduced.
fn rise(w: &mut World, e: Entity) {
    motion::enter(
        w,
        e,
        motion::Transition::slide(0.0, 8.0).with_anim(motion::Anim::new(motion::Curve::tween(
            0.18,
            motion::Easing::EaseOut,
        ))),
    );
}
fn show(w: &mut World, root: Entity, anchor: Entity) {
    w.insert(
        root,
        Layer(
            ancestor_with::<Layer>(w, anchor)
                .and_then(|e| w.get::<Layer>(e))
                .map(|l| l.0)
                .unwrap_or(0)
                .saturating_add(1),
        ),
    );
    let appearing = w.has::<Hidden>(root);
    w.remove::<Hidden>(root);
    if appearing && w.has::<HoverState>(root) {
        rise(w, root);
    }
    if w.has::<HoverState>(root) {
        if let Some(by) = w.get_mut::<DescribedBy>(anchor) {
            if !by.0.contains(&root) {
                by.0.push(root);
            }
        } else {
            w.insert(anchor, DescribedBy(vec![root]));
        }
    }
}
fn hide_hover(w: &mut World, root: Entity) {
    if let Some(anchor) = w.get::<HoverState>(root).map(|s| s.anchor) {
        if let Some(by) = w.get_mut::<DescribedBy>(anchor) {
            by.0.retain(|e| *e != root);
        }
    }
    w.insert(root, Hidden);
}
fn restore_focus(w: &mut World, stack: Entity) {
    if let Some((previous, anchor)) = w
        .get::<StackState>(stack)
        .map(|s| (s.return_focus, s.anchor))
    {
        if !previous.is_some_and(|e| request_focus(w, e)) {
            request_focus(w, anchor);
        }
    }
}
fn contains(w: &World, root: Entity, e: Entity) -> bool {
    root == e || is_descendant(w, e, root)
}
fn is_descendant(w: &World, mut e: Entity, root: Entity) -> bool {
    for _ in 0..256 {
        let Some(p) = w.get::<Parent>(e) else {
            return false;
        };
        e = p.entity;
        if e == root {
            return true;
        }
    }
    false
}
fn pointer_inside(w: &World, e: Entity) -> bool {
    w.resource::<Input>().is_some_and(|i| {
        w.get::<Rect>(e)
            .is_some_and(|r| r.contains(i.pointer.position[0], i.pointer.position[1]))
    })
}
fn hovering(w: &World, e: Entity) -> bool {
    w.resource::<Input>().is_some_and(|i| {
        hit_test(w, i.pointer.position[0], i.pointer.position[1])
            .is_some_and(|hit| contains(w, e, hit))
    })
}
fn focus_inside(w: &World, e: Entity) -> bool {
    w.resource::<Focus>()
        .and_then(|f| f.entity)
        .is_some_and(|f| contains(w, e, f))
}

/// Rich informational preview. Mount ordinary noninteractive content under its root.
/// A hover card never moves focus; essential actions belong in a Popover instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverCard {
    /// Detached content root. It starts hidden.
    pub root: Entity,
}
/// Explicit handle spelling for a retained [`HoverCard`].
pub type HoverCardHandle = HoverCard;
struct HoverState {
    anchor: Entity,
    desired: bool,
    suppressed: bool,
    due: Option<Duration>,
    timer: Option<TimerHandle>,
}
impl Component for HoverState {}
impl HoverCard {
    /// Create a 300-point preview. Opens after 250ms hover or immediately on
    /// anchor keyboard focus; a 180ms close grace permits crossing the gap.
    /// The anchor must already be keyboard-focusable for keyboard discovery.
    pub fn new(w: &mut World, anchor: Entity, title: &str) -> Result<HoverCardHandle, UiError> {
        let root = surface(w, anchor, title, 300.)?;
        w.insert(
            root,
            HoverState {
                anchor,
                desired: false,
                suppressed: false,
                due: None,
                timer: None,
            },
        );
        Ok(HoverCardHandle { root })
    }
}
impl HoverCardHandle {
    /// Dismiss until pointer and keyboard focus both leave the anchor/card.
    pub fn dismiss(self, w: &mut World) -> Result<(), UiError> {
        let s = w.get_mut::<HoverState>(self.root).ok_or(UiError::Stale)?;
        s.suppressed = true;
        s.due = None;
        s.timer = None;
        hide_hover(w, self.root);
        Ok(())
    }
    /// Remove the detached preview and all its contents.
    pub fn destroy(self, w: &mut World) -> Result<(), UiError> {
        if !w.has::<HoverState>(self.root) {
            return Err(UiError::Stale);
        }
        hide_hover(w, self.root);
        despawn(w, self.root);
        Ok(())
    }
}

/// A bounded nonmodal notification stack, anchored to an application-owned root.
/// A full stack rejects new notifications rather than evicting focused controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastStack {
    /// Detached scrollable root, logically owned by the mount anchor.
    pub root: Entity,
}
/// Explicit handle spelling for a retained [`ToastStack`].
pub type ToastStackHandle = ToastStack;
/// One notification. The close button remains keyboard reachable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastHandle {
    /// Notification content root.
    pub root: Entity,
    /// Explicit dismiss control.
    pub dismiss: Entity,
}
struct StackState {
    anchor: Entity,
    capacity: usize,
    return_focus: Option<Entity>,
}
impl Component for StackState {}
struct ToastState {
    stack: Entity,
    due: Option<Duration>,
    timer: Option<TimerHandle>,
    dismiss: Entity,
}
impl Component for ToastState {}
impl ToastStack {
    /// Create a stack of 1–8 notifications. Each toast is a polite live Status.
    pub fn new(
        w: &mut World,
        anchor: Entity,
        capacity: usize,
    ) -> Result<ToastStackHandle, UiError> {
        if !(1..=8).contains(&capacity) {
            return Err(UiError::InvalidProps);
        }
        let root = surface(w, anchor, "Notifications", 340. + 2. * SHADOW_ROOM)?;
        // A clear column: each toast is its own floating card, with room
        // around it for its shadow inside the stack's clip.
        if let Some(layout) = w.get_mut::<Layout>(root) {
            layout.padding = SHADOW_ROOM;
            layout.gap = Space::X8.points();
        }
        w.insert(
            root,
            UiRecipe(UiStyle {
                background: Some(crate::Surface::Transparent.fill()),
                ..Default::default()
            }),
        );
        // Presses on its clear margin and between toasts reach the app.
        w.insert(root, PointerPassThrough);
        let return_focus = w.resource::<Focus>().and_then(|f| f.entity);
        w.insert(
            root,
            StackState {
                anchor,
                capacity,
                return_focus,
            },
        );
        Ok(ToastStackHandle { root })
    }
}
impl ToastStackHandle {
    /// Publish plain-text content. `None` persists until dismissed; zero duration
    /// is invalid. Expiry pauses while the pointer or keyboard focus is inside.
    /// Returns InvalidProps when full, before changing the current stack.
    pub fn push(
        self,
        w: &mut World,
        message: &str,
        lifetime: Option<Duration>,
    ) -> Result<ToastHandle, UiError> {
        let s = w.get::<StackState>(self.root).ok_or(UiError::Stale)?;
        if message.trim().is_empty()
            || lifetime.is_some_and(|d| d.is_zero())
            || children_of(w, self.root).len() >= s.capacity
        {
            return Err(UiError::InvalidProps);
        }
        let anchor = s.anchor;
        if !w.is_alive(anchor) {
            return Err(UiError::Stale);
        }
        let root = w.spawn((
            Layout {
                width: Size::Fill,
                min_height: 48.,
                padding: Space::X12.points(),
                gap: Space::X12.points(),
                ..Layout::row()
            },
            Align::center(),
            AccessMark(AccessRole::Status),
            LiveRegion(LivePoliteness::Polite),
            Semantics {
                name: Some(message.into()),
                ..Default::default()
            },
        ));
        w.insert(
            root,
            UiRecipe(UiStyle {
                background: Some(Token::Overlay.into()),
                corner: Some(Corner::Overlay),
                ..Default::default()
            }),
        );
        w.insert(root, CornerSmoothing::CONTINUOUS);
        set_parent(w, root, self.root);
        let label = w.spawn((
            Layout {
                width: Size::Fill,
                ..Layout::column()
            },
            Label::new(message).overflow(TextOverflow::Wrap),
            LabelBox::CONTENT,
        ));
        set_parent(w, label, root);
        w.insert(
            label,
            UiRecipe(UiStyle {
                foreground: Some(Token::Text.into()),
                typography: Some(Typography::Label),
                ..Default::default()
            }),
        );
        let dismiss = w.spawn((
            Layout {
                width: Size::Px(DISMISS),
                height: Size::Px(DISMISS),
                ..Layout::column()
            },
            Align::center(),
            Label::new("×"),
            Button::new("rndr.toast.dismiss"),
            Focusable,
            Semantics {
                name: Some("Dismiss notification".into()),
                ..Default::default()
            },
        ));
        set_parent(w, dismiss, root);
        w.insert(dismiss, ActivationHandler(dismiss_toast));
        w.insert(dismiss, ReleaseActivation);
        w.insert(
            dismiss,
            UiRecipe(UiStyle {
                foreground: Some(Token::Secondary.into()),
                typography: Some(Typography::Label),
                ..Default::default()
            }),
        );
        w.insert(dismiss, LabelBox::CONTENT);
        w.insert(dismiss, Radius(DISMISS * 0.5));
        rise(w, root);
        let timer = lifetime.map(|delay| after(w, delay, Wake));
        let due = lifetime.map(|delay| now(w).saturating_add(delay));
        w.insert(
            root,
            ToastState {
                stack: self.root,
                due,
                timer,
                dismiss,
            },
        );
        show(w, self.root, anchor);
        Ok(ToastHandle { root, dismiss })
    }
    /// Remove all notifications and the detached stack.
    pub fn destroy(self, w: &mut World) -> Result<(), UiError> {
        w.get::<StackState>(self.root).ok_or(UiError::Stale)?;
        if focus_inside(w, self.root) {
            restore_focus(w, self.root);
        }
        despawn(w, self.root);
        Ok(())
    }
}
impl ToastHandle {
    /// Dismiss explicitly. Focus is unchanged unless it was on the removed toast,
    /// in which case it returns to the stack's live application anchor.
    pub fn dismiss(self, w: &mut World) -> Result<(), UiError> {
        let stack = w.get::<ToastState>(self.root).ok_or(UiError::Stale)?.stack;
        if focus_inside(w, self.root) {
            restore_focus(w, stack);
        }
        despawn(w, self.root);
        if children_of(w, stack).is_empty() {
            w.insert(stack, Hidden);
        }
        Ok(())
    }
}
pub(crate) fn capture_escape(w: &mut World) {
    let Some(escape) = w
        .resource::<Input>()
        .filter(|i| !i.ime_enabled && i.ime_preedit.is_empty() && i.ime_commit.is_empty())
        .and_then(|i| {
            i.keys.iter().position(|k| {
                !k.released
                    && !k.repeat
                    && !k.synthetic
                    && !k.modifiers.command()
                    && !k.modifiers.alt
                    && !k.modifiers.shift
                    && k.logical == LogicalKey::Named(NamedKey::Escape)
            })
        })
    else {
        return;
    };
    let roots: Vec<_> = w
        .entities_with::<HoverState>()
        .into_iter()
        .filter(|e| {
            !w.has::<Hidden>(*e)
                || w.get::<HoverState>(*e)
                    .is_some_and(|s| s.desired && s.due.is_some())
        })
        .collect();
    if roots.is_empty() {
        return;
    }
    for root in roots {
        let _ = HoverCardHandle { root }.dismiss(w);
    }
    if let Some(i) = w.resource_mut::<Input>() {
        // Consume exactly the admitted edge. A second Escape in this batch
        // still belongs to the enclosing popup/host, as do modified edges.
        i.keys.remove(escape);
        i.key = None;
    }
}
fn dismiss_toast(w: &mut World, button: Entity) {
    if let Some(root) = w.get::<Parent>(button).map(|p| p.entity) {
        let _ = ToastHandle {
            root,
            dismiss: button,
        }
        .dismiss(w);
    }
}
pub(crate) fn drive(w: &mut World) {
    let time = now(w);
    let blurred = events::<WindowFocus>(w).contains(&WindowFocus::Blurred);
    for root in w.entities_with::<HoverState>() {
        let s = w.get::<HoverState>(root).unwrap();
        let anchor = s.anchor;
        if !w.is_alive(anchor) {
            despawn(w, root);
            continue;
        }
        let focus = focus_inside(w, anchor);
        let inside = hovering(w, anchor) || (!w.has::<Hidden>(root) && hovering(w, root)) || focus;
        let available = access_details(w, anchor).focus;
        let outside_press = w.resource::<Input>().is_some_and(|i| i.pointer.pressed)
            && !pointer_inside(w, anchor)
            && !pointer_inside(w, root);
        if blurred || !available || outside_press {
            let _ = HoverCardHandle { root }.dismiss(w);
            continue;
        }
        if !inside && w.get::<HoverState>(root).unwrap().suppressed {
            let s = w.get_mut::<HoverState>(root).unwrap();
            s.suppressed = false;
            s.desired = false;
        }
        if w.get::<HoverState>(root).unwrap().suppressed {
            continue;
        }
        let desired = inside;
        let s = w.get::<HoverState>(root).unwrap();
        if s.desired != desired || (focus && w.has::<Hidden>(root)) {
            let delay = if desired {
                if focus {
                    Duration::ZERO
                } else {
                    Duration::from_millis(250)
                }
            } else {
                Duration::from_millis(180)
            };
            let timer = after(w, delay, Wake);
            let s = w.get_mut::<HoverState>(root).unwrap();
            s.desired = desired;
            s.due = Some(time.saturating_add(delay));
            s.timer = Some(timer);
        }
        let s = w.get::<HoverState>(root).unwrap();
        if s.due.is_some_and(|due| time >= due) {
            let desired = s.desired;
            let s = w.get_mut::<HoverState>(root).unwrap();
            s.due = None;
            s.timer = None;
            if desired {
                show(w, root, anchor);
            } else {
                hide_hover(w, root);
            }
        }
    }
    for stack in w.entities_with::<StackState>() {
        let anchor = w.get::<StackState>(stack).unwrap().anchor;
        if !w.is_alive(anchor) {
            despawn(w, stack);
            continue;
        }
        if children_of(w, stack).is_empty() || ancestor_with::<Hidden>(w, anchor).is_some() {
            w.insert(stack, Hidden);
        } else {
            show(w, stack, anchor);
        }
        let focused = w.resource::<Focus>().and_then(|f| f.entity);
        if focused.is_some_and(|e| !contains(w, stack, e)) {
            w.get_mut::<StackState>(stack).unwrap().return_focus = focused;
        }
    }
    for root in w.entities_with::<ToastState>() {
        let s = w.get::<ToastState>(root).unwrap();
        let h = ToastHandle {
            root,
            dismiss: s.dismiss,
        };
        if s.due.is_some_and(|due| time >= due) {
            if pointer_inside(w, root) || focus_inside(w, root) {
                let delay = Duration::from_millis(500);
                let timer = after(w, delay, Wake);
                let s = w.get_mut::<ToastState>(root).unwrap();
                s.due = Some(time.saturating_add(delay));
                s.timer = Some(timer);
            } else {
                let _ = h.dismiss(w);
            }
        }
    }
}
pub(crate) fn place(w: &mut World) {
    let theme = w.resource::<UiTheme>().cloned().unwrap_or_default();
    for toast in w.entities_with::<ToastState>() {
        let dismiss = w.get::<ToastState>(toast).unwrap().dismiss;
        let focused = w.resource::<Focus>().and_then(|f| f.entity) == Some(dismiss);
        if focused && crate::style::focus_visible(w) {
            w.insert(dismiss, crate::style::keyboard_focus_ring(&theme));
        } else {
            w.remove::<Border>(dismiss);
        }
        // A quiet round button: clear at rest, an ink tint on hover and press.
        let ink = theme.color(Token::Text);
        let tint = if interaction_pressed(w, dismiss) {
            0.14
        } else if hovering(w, dismiss) {
            0.08
        } else {
            0.0
        };
        if let Some(recipe) = w.get_mut::<UiRecipe>(dismiss) {
            let wash = ink.with_alpha(tint);
            recipe.0.background = Some(crate::UiColor::Explicit(wash)); // design-lint: Text ink wash.
        }
        floating(w, toast, &theme);
    }
    for root in w.entities_with::<HoverState>() {
        floating(w, root, &theme);
    }
    for root in w.entities_with::<StackState>() {
        {
            // Measured toast heights, so a stack of wrapped messages still
            // ends just above the window's bottom edge.
            let viewport = w.resource::<Viewport>().copied().unwrap_or_default();
            let toasts = children_of(w, root);
            let content: f32 = toasts
                .iter()
                .map(|t| w.get::<Rect>(*t).map_or(64., |r| r.h))
                .sum::<f32>()
                + 8. * toasts.len().saturating_sub(1) as f32;
            // The stack is padded by SHADOW_ROOM, so its toasts still end 12
            // points from the right and 16 from the bottom.
            let (cw, ch) = (
                viewport.content_width().max(0.),
                viewport.content_height().max(0.),
            );
            let height = (content + 4. + 2. * SHADOW_ROOM).min(ch);
            let width = (340. + 2. * SHADOW_ROOM).min(cw);
            if let Some(layout) = w.get_mut::<Layout>(root) {
                layout.width = Size::Px(width);
            }
            w.insert(
                root,
                PopupPlacement::At([
                    viewport.insets.left + edge(cw, width, 12.),
                    viewport.insets.top + edge(ch, height, 16.),
                ]),
            );
            if let Some(p) = w.get_mut::<AnchoredPopup>(root) {
                p.max_height = height;
            }
        }
    }
}
