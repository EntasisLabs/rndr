//! General-purpose popup shells around normal RNDR widget trees.
use crate::{
    Corner, Elevation, Space, SurfaceAppearance, Token, UiError, UiRecipe, UiStyle, UiTheme,
};
use rndr_core::*;

/// Anchored surface: Escape or an outside press dismisses it; Tab cycles inside.
pub struct Popover;
/// Centered modal surface: Escape dismisses it; outside presses are swallowed.
pub struct Dialog;

/// A retained overlay root. The overlay owns its subtree like any layout root.
/// Destroying the anchor also retires the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayHandle {
    /// Mount ordinary children here before opening.
    pub root: Entity,
}
#[derive(Clone, Copy)]
struct Shell;
impl Component for Shell {}

impl Popover {
    /// Create a closed surface anchored to an existing widget. Mount its contents,
    /// then call `open`. `title` is a stable accessible name, not visible chrome.
    #[allow(clippy::new_ret_no_self)] // Popover is a marker; `new` returns its handle.
    pub fn new(world: &mut World, anchor: Entity, title: &str) -> Result<OverlayHandle, UiError> {
        shell(world, anchor, title, false)
    }
}
impl Dialog {
    /// Create a closed dialog. Mount the visible heading, inputs and buttons as
    /// ordinary children; the caller owns what its commands mean.
    #[allow(clippy::new_ret_no_self)] // Dialog is a marker; `new` returns its handle.
    pub fn new(world: &mut World, anchor: Entity, title: &str) -> Result<OverlayHandle, UiError> {
        shell(world, anchor, title, true)
    }
}
fn shell(
    world: &mut World,
    anchor: Entity,
    title: &str,
    dialog: bool,
) -> Result<OverlayHandle, UiError> {
    if !world.is_alive(anchor) || !world.has::<Layout>(anchor) {
        return Err(UiError::Stale);
    }
    if title.trim().is_empty() {
        return Err(UiError::InvalidProps);
    }
    let root = world.spawn((
        Layout {
            width: Size::Px(if dialog { 440.0 } else { 280.0 }),
            gap: Space::X8.points(),
            padding: Space::X16.points(),
            ..Layout::column()
        },
        Scroll::default(),
        Hidden,
        Focusable,
        TabStop(false),
    ));
    world.insert(root, Shell);
    world.insert(
        root,
        AnchoredPopup {
            anchor,
            max_height: 560.0,
            closed,
        },
    );
    world.insert(root, PopupTabCycle);
    world.insert(
        root,
        if dialog {
            PopupPlacement::Center
        } else {
            PopupPlacement::Below
        },
    );
    world.insert(
        root,
        AccessMark(if dialog {
            AccessRole::Dialog
        } else {
            AccessRole::Group
        }),
    );
    world.insert(
        root,
        Semantics {
            name: Some(title.into()),
            ..Default::default()
        },
    );
    world.insert(
        root,
        UiRecipe(UiStyle {
            background: Some(Token::Overlay.into()),
            corner: Some(Corner::Overlay),
            ..Default::default()
        }),
    );
    Ok(OverlayHandle { root })
}

/// Overlay closed by app, keyboard or pointer (but not when its anchor is destroyed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayClosed {
    /// The now-hidden overlay, which can be reopened with its state intact.
    pub root: Entity,
}
impl Event for OverlayClosed {}
fn closed(world: &mut World, root: Entity) {
    send(world, OverlayClosed { root });
}

impl OverlayHandle {
    fn validate(self, world: &World) -> Result<(), UiError> {
        if !world.has::<Shell>(self.root)
            || !world.has::<Layout>(self.root)
            || !world
                .get::<AnchoredPopup>(self.root)
                .is_some_and(|p| world.is_alive(p.anchor))
        {
            return Err(UiError::Stale);
        }
        Ok(())
    }
    /// True only while the retained overlay is visible.
    pub fn is_open(self, world: &World) -> bool {
        self.validate(world).is_ok() && !world.has::<Hidden>(self.root)
    }
    /// Open and focus a caller-chosen descendant, or the shell if no target is
    /// specified or the target cannot receive focus. Tab reaches its first control.
    pub fn open(self, world: &mut World, initial_focus: Option<Entity>) -> Result<(), UiError> {
        self.validate(world)?;
        if initial_focus
            .is_some_and(|e| e != self.root && ancestor_with::<Shell>(world, e) != Some(self.root))
        {
            return Err(UiError::InvalidProps);
        }
        if !open_popup(world, self.root) {
            return Err(UiError::Stale);
        }
        if !initial_focus.is_some_and(|e| request_focus(world, e)) {
            request_focus(world, self.root);
        }
        Ok(())
    }
    /// Hide and restore focus to the live anchor when eligible.
    pub fn close(self, world: &mut World) -> Result<(), UiError> {
        self.validate(world)?;
        close_popup(world, self.root, true);
        Ok(())
    }
    /// Change the face without touching popup scope, focus, or user content.
    pub fn set_appearance(
        self,
        world: &mut World,
        appearance: Option<SurfaceAppearance>,
    ) -> Result<(), UiError> {
        self.validate(world)?;
        if let Some(appearance) = appearance {
            world.insert(self.root, appearance);
        } else {
            world.remove::<SurfaceAppearance>(self.root);
        }
        Ok(())
    }
    /// Close and remove the shell and its subtree. For retained content, use `close`.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        if !world.has::<Shell>(self.root) {
            return Err(UiError::Stale);
        }
        close_popup(world, self.root, true);
        despawn(world, self.root);
        Ok(())
    }
}

pub(crate) fn styles(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for root in world.entities_with::<Shell>() {
        let elevation = if world.get::<PopupPlacement>(root) == Some(&PopupPlacement::Center) {
            Elevation::Dialog
        } else {
            Elevation::Overlay
        };
        let authored = elevation.shadow(&theme).map(|s| vec![s]);
        if authored.is_some() {
            crate::style::lift(world, root, elevation, authored, &theme);
        }
        // A modal dims everything behind it. The scrim is a spread shadow
        // under the face, so it fades and moves with the dialog and leaves
        // hit testing to the modal scope, which already swallows outside presses.
        if let Some(scrim) = elevation.backdrop(&theme) {
            let mut list = world
                .get::<Shadows>(root)
                .map(|s| s.0.clone())
                .unwrap_or_default();
            list.insert(0, scrim);
            world.insert(root, Shadows(list));
        }
        if let Some(border) = elevation.border(&theme) {
            world.insert(root, border);
        }
    }
}
