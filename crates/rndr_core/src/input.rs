use crate::entity::Entity;
use crate::keys::{legacy_key, KeyEvent, Platform};

pub use crate::keys::Key;

/// Mouse contact id. A later touch plugin writes a different id into the same slot.
pub const MOUSE_ID: u64 = 0;

/// Which mouse button the pointer event belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerButton {
    /// Primary button.
    #[default]
    Left,
    /// Wheel press.
    Middle,
    /// Secondary button.
    Right,
    /// A button this platform numbered itself. Back is `8`, forward is `9`.
    Other(u16),
}

/// One contact in logical points. The desktop plugin fills this with the mouse.
/// A finger can fill the same slot later.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// Stable id for this contact. The mouse is [`MOUSE_ID`].
    pub id: u64,
    /// Contact position in logical points, origin top-left. Tracks hover
    /// while [`Self::down`] is false.
    pub position: [f32; 2],
    /// Press edge for this update. Stays set when a release arrives in the
    /// same frame, so a click with no gap still activates a button.
    pub pressed: bool,
    /// Contact held this frame. Core does not clear it.
    pub down: bool,
    /// Release edge for this update only.
    pub released: bool,
    /// Button that produced [`Self::pressed`] or [`Self::released`].
    /// While `down` is set with no edge, this is the held button.
    pub button: PointerButton,
    /// Where the button went down, in logical points, when [`Self::pressed`]
    /// is set. `None` on a frame that did not see a press. It differs from
    /// [`Self::position`] when the contact moved before the frame was pumped.
    pub press_at: Option<[f32; 2]>,
}

/// Ask the window loop for a frame on cursor motion while the button is up.
///
/// Dragging already redraws. A widget that reports hover sets `active`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionWatch {
    /// Cursor motion requests a frame.
    pub active: bool,
}

/// Pointer shape the desktop runner applies to the window.
///
/// Absent from the world, the runner draws the platform arrow. A widget
/// that tracks hover writes this every Input frame. The shapes follow CSS
/// `cursor`; a platform without a shape draws its closest one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CursorStyle {
    /// The platform arrow (CSS `default`).
    #[default]
    Arrow,
    /// A pointing hand, for a link under the pointer (CSS `pointer`).
    Hand,
    /// An I-beam, for selectable text under the pointer.
    Text,
    /// The [`crate::CursorImage`] resource. The runner draws the arrow when
    /// that resource is absent.
    Image,
    /// No OS cursor, for views that draw their own (CSS `none`). The OS
    /// shows its cursor again once the pointer leaves the window.
    Hidden,
    /// An open hand over something draggable.
    Grab,
    /// A closed hand while dragging.
    Grabbing,
    /// Four arrows, for moving an object.
    Move,
    /// A precise cross, for picking a point or dragging out a rect.
    Crosshair,
    /// The action is not allowed here.
    NotAllowed,
    /// Dropping here is not allowed.
    NoDrop,
    /// Dropping here copies.
    Copy,
    /// Dropping here makes a link or shortcut.
    Alias,
    /// A context menu is available.
    ContextMenu,
    /// Help is available.
    Help,
    /// Busy in the background; the app still responds.
    Progress,
    /// Busy; the app does not respond.
    Wait,
    /// A table cell or a set of cells.
    Cell,
    /// An I-beam for vertical text.
    VerticalText,
    /// Scrolling in any direction.
    AllScroll,
    /// Zooming in.
    ZoomIn,
    /// Zooming out.
    ZoomOut,
    /// Resizing a column (CSS `col-resize`).
    ResizeColumn,
    /// Resizing a row (CSS `row-resize`).
    ResizeRow,
    /// Resizing the right edge (CSS `e-resize`).
    ResizeEast,
    /// Resizing the top edge.
    ResizeNorth,
    /// Resizing the top-right corner.
    ResizeNorthEast,
    /// Resizing the top-left corner.
    ResizeNorthWest,
    /// Resizing the bottom edge.
    ResizeSouth,
    /// Resizing the bottom-right corner.
    ResizeSouthEast,
    /// Resizing the bottom-left corner.
    ResizeSouthWest,
    /// Resizing the left edge.
    ResizeWest,
    /// Resizing left or right (CSS `ew-resize`).
    ResizeEastWest,
    /// Resizing up or down (CSS `ns-resize`).
    ResizeNorthSouth,
    /// Resizing along the top-right to bottom-left diagonal.
    ResizeNorthEastSouthWest,
    /// Resizing along the top-left to bottom-right diagonal.
    ResizeNorthWestSouthEast,
}

impl Default for Pointer {
    fn default() -> Self {
        Self {
            id: MOUSE_ID,
            position: [0.0, 0.0],
            pressed: false,
            down: false,
            released: false,
            button: PointerButton::Left,
            press_at: None,
        }
    }
}

/// Pointer and key state for the current update. The window plugin writes this.
#[derive(Clone, Debug, Default)]
pub struct Input {
    /// The single active contact. Position tracks hover when the button is up.
    pub pointer: Pointer,
    /// Content-offset delta for this update only, in points. Positive Y moves content down.
    pub scroll: [f32; 2],
    /// Deprecated: legacy form of the first [`KeyEvent`] this frame.
    ///
    /// A frame can contain more than one press. [`Input::keys`] is the queue.
    /// This field stays for one release so existing callers still compile. It is
    /// the first event mapped onto [`Key`] (arrows, Enter, Escape, Tab,
    /// Backspace, Delete, and the primary chords Save/New/Copy/Cut/Paste), or
    /// `None` when that event has no legacy form.
    pub key: Option<Key>,
    /// Key events in arrival order. The runner clears this after a presented frame.
    pub keys: Vec<KeyEvent>,
    /// Insertable text gathered this frame, control characters excluded.
    /// Widgets that read [`Input::keys`] ignore this when the queue is non-empty.
    pub chars: String,
    /// Uncommitted IME composition. Empty when the platform is not composing.
    pub ime_preedit: String,
    /// Cursor range inside [`Input::ime_preedit`], in bytes. `None` when the
    /// platform did not report one; the caret then sits at the end of the preedit.
    pub ime_cursor: Option<(usize, usize)>,
    /// Text the IME committed this frame.
    pub ime_commit: String,
    /// The platform input method is enabled for the focused field.
    ///
    /// The desktop runner sets this from the IME enable and disable events.
    /// A commit while this is true drops key text, so the keys that produced
    /// the commit are not inserted again.
    pub ime_enabled: bool,
    /// Shift held this frame. Extends a selection, reverses Tab, and matches
    /// [`crate::Actions`] chords.
    pub shift: bool,
    /// Control held this frame. [`crate::Actions`] matches chords against it.
    pub ctrl: bool,
    /// Alt / Option held this frame. A held Alt blocks a bare Escape dismiss.
    pub alt: bool,
    /// Super / Command / Windows key, held this frame.
    pub super_key: bool,
    /// Ask the shell to exit. The desktop runner consumes this request and
    /// drains every opted-in [`crate::CloseGuard`] before exiting.
    ///
    /// Focus sets it from Escape when the tree cannot collapse further. A
    /// window dismiss of [`crate::Dismiss::Close`] and a tray item that quits
    /// set it too. Core does not clear it; the desktop runner does, so cancelling
    /// a protected close does not immediately request another one.
    pub quit: bool,
}

impl Input {
    /// Append one event. The deprecated [`Input::key`] shim is the first press only.
    ///
    /// A press also appends [`crate::KeyEvent::insertable_text`] onto
    /// [`Input::chars`]. A release does not. `platform` is used only to map
    /// that first press onto [`Key`]. Modifier flags are left unchanged.
    pub fn push_key(&mut self, event: KeyEvent, platform: Platform) {
        let first_press = self.keys.iter().all(|event| event.released);
        if !event.released {
            if let Some(text) = event.insertable_text() {
                self.chars.push_str(&text);
            }
        }
        let released = event.released;
        self.keys.push(event);
        if first_press && !released {
            self.key = self
                .keys
                .iter()
                .find(|event| !event.released)
                .and_then(|event| legacy_key(event, platform));
        }
    }

    /// Replace [`Input::pointer`] for this frame.
    ///
    /// The desktop runner writes the same slot from the window. A headless
    /// script uses this for a click or a drag. `pressed` and `released` are
    /// edges for this update; `down` and `position` are the contact that is
    /// still held.
    pub fn set_pointer(&mut self, pointer: Pointer) {
        self.pointer = pointer;
    }

    /// Add `delta` to [`Input::scroll`], in points.
    ///
    /// Positive Y moves content down. Calls in the same frame add. Non-finite
    /// components are left as written; scroll applies them as zero.
    pub fn push_scroll(&mut self, delta: [f32; 2]) {
        self.scroll[0] += delta[0];
        self.scroll[1] += delta[1];
    }
}

/// Currently focused [`crate::Focusable`] entity.
///
/// [`crate::apply_focus`] writes this from clicks and tree keys.
/// [`crate::Shell`] inserts the resource. A stale id is snapped on the next
/// focus pass.
#[derive(Clone, Copy, Debug, Default)]
pub struct Focus {
    /// Focused entity, or `None` when nothing has focus. May be dead until
    /// [`crate::apply_focus`] snaps it.
    pub entity: Option<Entity>,
}

/// Whether focus shows its keyboard indicator, like CSS `:focus-visible`.
///
/// A pointer press hides it; keyboard input and assistive-technology focus
/// show it again. Text entry keeps its ring regardless. A missing resource
/// reads as visible, so hosts that never press the pointer are unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusVisible(pub bool);

impl Default for FocusVisible {
    fn default() -> Self {
        Self(true)
    }
}

/// True when `entity` has focus and the keyboard indicator should be drawn.
pub fn focus_ring_visible(world: &crate::World, entity: crate::Entity) -> bool {
    world.resource::<Focus>().and_then(|f| f.entity) == Some(entity)
        && world.resource::<FocusVisible>().is_none_or(|v| v.0)
}

pub(crate) fn set_focus_visible(world: &mut crate::World, visible: bool) {
    match world.resource_mut::<FocusVisible>() {
        Some(v) => v.0 = visible,
        None => world.insert_resource(FocusVisible(visible)),
    }
}

/// Safe-area insets in logical points. Root layout places inside the remainder.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// Top inset in logical points. Zero is flush with the window edge.
    pub top: f32,
    /// Right inset in logical points. Zero is flush with the window edge.
    pub right: f32,
    /// Bottom inset in logical points. Zero is flush with the window edge.
    pub bottom: f32,
    /// Left inset in logical points. Zero is flush with the window edge.
    pub left: f32,
}

/// Window size in logical points. Layout, hit-testing, and scroll use this.
/// `scale` is physical pixels per point. The window plugin writes size and scale
/// and leaves [`Insets`] alone.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    /// Window width in logical points.
    pub width: f32,
    /// Window height in logical points.
    pub height: f32,
    /// Physical pixels per point. [`Self::pixels_per_point`] reads a
    /// non-positive or non-finite value as 1.
    pub scale: f32,
    /// Safe area subtracted by [`Self::content_width`] and
    /// [`Self::content_height`].
    pub insets: Insets,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 800.0,
            height: 600.0,
            scale: 1.0,
            insets: Insets::default(),
        }
    }
}

impl Viewport {
    /// Width and height in logical points. Scale is 1 and insets are zero.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            ..Self::default()
        }
    }

    /// Physical pixels per point. Non-positive or non-finite values read as 1.
    pub fn pixels_per_point(self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        }
    }

    /// Convert `points` to physical pixels with [`Self::pixels_per_point`].
    pub fn to_physical(self, points: f32) -> f32 {
        points * self.pixels_per_point()
    }

    /// Convert `physical` pixels to logical points with [`Self::pixels_per_point`].
    pub fn to_points(self, physical: f32) -> f32 {
        physical / self.pixels_per_point()
    }

    /// Width available to roots after horizontal insets.
    pub fn content_width(self) -> f32 {
        (self.width - self.insets.left - self.insets.right).max(0.0)
    }

    /// Height available to roots after vertical insets.
    pub fn content_height(self) -> f32 {
        (self.height - self.insets.top - self.insets.bottom).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_deltas_add_and_pointer_replaces() {
        let mut input = Input::default();
        input.push_scroll([1.0, -2.0]);
        input.push_scroll([0.5, 4.0]);
        assert_eq!(input.scroll, [1.5, 2.0]);
        let pointer = Pointer {
            position: [8.0, 9.0],
            pressed: true,
            down: true,
            press_at: Some([8.0, 9.0]),
            ..Pointer::default()
        };
        input.set_pointer(pointer);
        assert_eq!(input.pointer.position, [8.0, 9.0]);
        assert!(input.pointer.pressed && input.pointer.down);
        assert_eq!(input.scroll, [1.5, 2.0]);
    }
}
