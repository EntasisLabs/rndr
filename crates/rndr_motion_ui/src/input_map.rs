//! Rebindable input mapping, action/axis sampling, and interaction prompt HUD overlay.
//!
//! This module provides three composable layers that work identically in desktop,
//! web, and headless test environments:
//!
//! 1. **Data-driven bindings ([`InputMap`])**: named actions mapped to one or more
//!    [`InputSource`]s across keyboard, mouse, and gamepad, with optional chord
//!    modifiers, conflict-free runtime rebinding, human-readable key glyphs, and
//!    [`LookConfig`] tuning presets.
//! 2. **Per-frame sampling ([`InputTracker`], [`InputFrame`])**: deterministic edge
//!    detection (`just_pressed` / `just_released`), hold timers, radial deadzone and
//!    response-curve shaping ([`shape_stick`]), live [`World`] sampling, and lossless
//!    lowering into [`rndr_motion::Controls`].
//! 3. **HUD presentation ([`PromptHudModel`], [`PromptOverlay`], [`paint_prompt_hud`])**:
//!    a dark-translucent interaction prompt pill with keycap badge, hold-progress bar,
//!    and optional perspective indicator pill painted directly to [`rndr_paint::Canvas`].

use std::collections::BTreeMap;

use rndr_core::{
    text_engine, Color, HeldKeys, Input, KeyCode, KeyEvent, LogicalKey, Modifiers, NamedKey,
    PointerButton, Pointers, Rect, TextAlign, TextStyle, World, FONT_WEIGHT_BOLD,
    FONT_WEIGHT_REGULAR,
};
use rndr_motion::glam::Vec2;
use rndr_motion::Controls;
use rndr_paint::{Canvas, FillRule, Path, SceneLayer, Stroke, TextSource};
use rndr_ui::{Token, UiTheme};
use serde::{Deserialize, Serialize};

use crate::pad::{self, PadButton};

/// Standard action name for moving forward (`+Y` on [`InputFrame::move_axis`]).
pub const ACTION_MOVE_FORWARD: &str = "move_forward";
/// Standard action name for moving backward (`-Y` on [`InputFrame::move_axis`]).
pub const ACTION_MOVE_BACK: &str = "move_back";
/// Standard action name for strafing or moving left (`-X` on [`InputFrame::move_axis`]).
pub const ACTION_MOVE_LEFT: &str = "move_left";
/// Standard action name for strafing or moving right (`+X` on [`InputFrame::move_axis`]).
pub const ACTION_MOVE_RIGHT: &str = "move_right";
/// Standard action name for sprinting / running.
pub const ACTION_SPRINT: &str = "sprint";
/// Standard action name for crouching.
pub const ACTION_CROUCH: &str = "crouch";
/// Standard action name for jumping.
pub const ACTION_JUMP: &str = "jump";
/// Standard action name for interacting with world objects.
pub const ACTION_INTERACT: &str = "interact";
/// Standard action name for primary attack / punch.
pub const ACTION_ATTACK: &str = "attack";
/// Standard action name for blocking / guarding.
pub const ACTION_BLOCK: &str = "block";
/// Standard action name for toggling between camera perspectives (e.g. 1P / 3P).
pub const ACTION_TOGGLE_PERSPECTIVE: &str = "toggle_perspective";
/// Standard action name for pausing or opening the pause menu.
pub const ACTION_PAUSE: &str = "pause";

/// Mouse buttons that can be bound to gameplay actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseBtn {
    /// Primary (left) mouse button.
    Left,
    /// Secondary (right) mouse button.
    Right,
    /// Middle (wheel) mouse button.
    Middle,
}

/// A physical input control from keyboard, mouse, or gamepad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    /// Physical keyboard key position.
    Key(KeyCode),
    /// Mouse button.
    Mouse(MouseBtn),
    /// Gamepad button.
    Gamepad(PadButton),
}

impl InputSource {
    /// Returns a concise, human-readable glyph label suitable for HUD keycap badges.
    pub fn glyph_label(&self) -> String {
        match *self {
            Self::Key(code) => key_glyph_label(code),
            Self::Mouse(MouseBtn::Left) => "LMB".to_owned(),
            Self::Mouse(MouseBtn::Right) => "RMB".to_owned(),
            Self::Mouse(MouseBtn::Middle) => "MMB".to_owned(),
            Self::Gamepad(button) => pad_glyph_label(button).to_owned(),
        }
    }

    /// Normalize case-sensitive key letters to lowercase so comparisons stay canonical.
    fn normalized(self) -> Self {
        match self {
            Self::Key(code) => Self::Key(fold_key(code)),
            other => other,
        }
    }
}

/// Binding configuration for a single named action.
///
/// An action triggers when any of its [`sources`](Self::sources) is active. Keyboard and
/// mouse sources also require any enabled chord modifier flags (`require_shift`,
/// `require_ctrl`, `require_alt`). If an action has modifier requirements and no keyboard
/// or mouse sources (for example, `Shift` to sprint alongside gamepad triggers), holding
/// the required modifier(s) alone satisfies the keyboard side while gamepad sources still
/// work independently.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionBinding {
    /// Alternative physical controls bound to this action.
    pub sources: Vec<InputSource>,
    /// Require the Shift modifier for keyboard/mouse activation.
    pub require_shift: bool,
    /// Require the Control modifier for keyboard/mouse activation.
    pub require_ctrl: bool,
    /// Require the Alt / Option modifier for keyboard/mouse activation.
    pub require_alt: bool,
}

impl ActionBinding {
    /// Creates an unmodified binding with the provided alternative sources.
    pub fn new(sources: impl Into<Vec<InputSource>>) -> Self {
        let mut sources: Vec<InputSource> = sources
            .into()
            .into_iter()
            .map(InputSource::normalized)
            .collect();
        dedup_preserve_order(&mut sources);
        Self {
            sources,
            require_shift: false,
            require_ctrl: false,
            require_alt: false,
        }
    }

    /// Requires Shift for keyboard/mouse activation.
    pub fn with_shift(mut self) -> Self {
        self.require_shift = true;
        self
    }

    /// Requires Control for keyboard/mouse activation.
    pub fn with_ctrl(mut self) -> Self {
        self.require_ctrl = true;
        self
    }

    /// Requires Alt / Option for keyboard/mouse activation.
    pub fn with_alt(mut self) -> Self {
        self.require_alt = true;
        self
    }

    fn normalized(mut self) -> Self {
        for source in &mut self.sources {
            *source = source.normalized();
        }
        dedup_preserve_order(&mut self.sources);
        self
    }

    fn has_modifier_requirement(&self) -> bool {
        self.require_shift || self.require_ctrl || self.require_alt
    }

    fn has_keyboard_or_mouse_source(&self) -> bool {
        self.sources
            .iter()
            .any(|source| !matches!(source, InputSource::Gamepad(_)))
    }
}

/// Sensitivity, deadzone, and response-curve settings for camera look and analog sticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookConfig {
    /// Mouse look sensitivity in radians per logical pixel (default `0.0032`).
    pub mouse_sensitivity: f32,
    /// Gamepad right-stick angular speed in radians per second (default `2.4`).
    pub gamepad_sensitivity: f32,
    /// Radial deadzone radius for analog sticks in `0.0..1.0` (default `0.15`).
    pub stick_deadzone: f32,
    /// Nonlinear power-curve exponent applied to look stick magnitude (default `1.6`).
    pub response_exponent: f32,
    /// When `true`, vertical look pitch is inverted for both mouse and gamepad.
    pub invert_y: bool,
}

impl Default for LookConfig {
    fn default() -> Self {
        Self {
            mouse_sensitivity: 0.0032,
            gamepad_sensitivity: 2.4,
            stick_deadzone: 0.15,
            response_exponent: 1.6,
            invert_y: false,
        }
    }
}

/// Data-driven, rebindable collection of action bindings and look tuning parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct InputMap {
    bindings: BTreeMap<String, ActionBinding>,
    /// Camera look sensitivity, deadzone, and curve configuration.
    pub look: LookConfig,
}

impl Default for InputMap {
    fn default() -> Self {
        Self::first_person()
    }
}

impl InputMap {
    /// Standard first-person preset.
    ///
    /// Uses `WASD` movement, `Shift` sprint, `C` crouch, `Space` jump, `E` interact,
    /// `LMB` / `F` attack, `RMB` / `Q` block, `V` toggle perspective, `Esc` pause, and
    /// standard gamepad equivalents.
    pub fn first_person() -> Self {
        use InputSource::{Gamepad, Key, Mouse};
        use KeyCode::{Escape, Letter, Space};
        use PadButton as Pad;

        let mut map = Self {
            bindings: BTreeMap::new(),
            look: LookConfig::default(),
        };
        map.bind(
            ACTION_MOVE_FORWARD,
            ActionBinding::new([Key(Letter('w')), Gamepad(Pad::DPadUp)]),
        );
        map.bind(
            ACTION_MOVE_BACK,
            ActionBinding::new([Key(Letter('s')), Gamepad(Pad::DPadDown)]),
        );
        map.bind(
            ACTION_MOVE_LEFT,
            ActionBinding::new([Key(Letter('a')), Gamepad(Pad::DPadLeft)]),
        );
        map.bind(
            ACTION_MOVE_RIGHT,
            ActionBinding::new([Key(Letter('d')), Gamepad(Pad::DPadRight)]),
        );
        map.bind(
            ACTION_SPRINT,
            ActionBinding::new([Gamepad(Pad::LeftThumb), Gamepad(Pad::RightTrigger)]).with_shift(),
        );
        map.bind(
            ACTION_CROUCH,
            ActionBinding::new([Key(Letter('c')), Gamepad(Pad::East)]),
        );
        map.bind(
            ACTION_JUMP,
            ActionBinding::new([Key(Space), Gamepad(Pad::South)]),
        );
        map.bind(
            ACTION_INTERACT,
            ActionBinding::new([Key(Letter('e')), Gamepad(Pad::North)]),
        );
        map.bind(
            ACTION_ATTACK,
            ActionBinding::new([
                Mouse(MouseBtn::Left),
                Key(Letter('f')),
                Gamepad(Pad::West),
                Gamepad(Pad::RightTrigger2),
            ]),
        );
        map.bind(
            ACTION_BLOCK,
            ActionBinding::new([
                Mouse(MouseBtn::Right),
                Key(Letter('q')),
                Gamepad(Pad::LeftTrigger),
                Gamepad(Pad::LeftTrigger2),
            ]),
        );
        map.bind(
            ACTION_TOGGLE_PERSPECTIVE,
            ActionBinding::new([Key(Letter('v')), Gamepad(Pad::RightThumb)]),
        );
        map.bind(
            ACTION_PAUSE,
            ActionBinding::new([Key(Escape), Gamepad(Pad::Start)]),
        );
        map
    }

    /// Third-person preset extending classic `Play` defaults with arrow keys, `E`
    /// interact, and `V` perspective toggling.
    pub fn third_person() -> Self {
        use InputSource::{Gamepad, Key, Mouse};
        use KeyCode::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Escape, Letter, Space};
        use PadButton as Pad;

        let mut map = Self {
            bindings: BTreeMap::new(),
            look: LookConfig {
                mouse_sensitivity: 0.0028,
                gamepad_sensitivity: 2.2,
                ..LookConfig::default()
            },
        };
        map.bind(
            ACTION_MOVE_FORWARD,
            ActionBinding::new([Key(Letter('w')), Key(ArrowUp), Gamepad(Pad::DPadUp)]),
        );
        map.bind(
            ACTION_MOVE_BACK,
            ActionBinding::new([Key(Letter('s')), Key(ArrowDown), Gamepad(Pad::DPadDown)]),
        );
        map.bind(
            ACTION_MOVE_LEFT,
            ActionBinding::new([Key(Letter('a')), Key(ArrowLeft), Gamepad(Pad::DPadLeft)]),
        );
        map.bind(
            ACTION_MOVE_RIGHT,
            ActionBinding::new([Key(Letter('d')), Key(ArrowRight), Gamepad(Pad::DPadRight)]),
        );
        map.bind(
            ACTION_SPRINT,
            ActionBinding::new([Gamepad(Pad::RightTrigger), Gamepad(Pad::LeftThumb)]).with_shift(),
        );
        map.bind(
            ACTION_CROUCH,
            ActionBinding::new([Key(Letter('c')), Gamepad(Pad::East)]),
        );
        map.bind(
            ACTION_JUMP,
            ActionBinding::new([Key(Space), Key(Letter('j')), Gamepad(Pad::South)]),
        );
        map.bind(
            ACTION_INTERACT,
            ActionBinding::new([Key(Letter('e')), Gamepad(Pad::North)]),
        );
        map.bind(
            ACTION_ATTACK,
            ActionBinding::new([
                Mouse(MouseBtn::Left),
                Key(Letter('f')),
                Key(Letter('k')),
                Gamepad(Pad::West),
                Gamepad(Pad::RightTrigger2),
            ]),
        );
        map.bind(
            ACTION_BLOCK,
            ActionBinding::new([
                Mouse(MouseBtn::Right),
                Key(Letter('q')),
                Key(Letter('l')),
                Gamepad(Pad::LeftTrigger),
                Gamepad(Pad::LeftTrigger2),
            ]),
        );
        map.bind(
            ACTION_TOGGLE_PERSPECTIVE,
            ActionBinding::new([Key(Letter('v')), Gamepad(Pad::RightThumb)]),
        );
        map.bind(
            ACTION_PAUSE,
            ActionBinding::new([Key(Escape), Gamepad(Pad::Start)]),
        );
        map
    }

    /// Accessibility-oriented preset with a wider stick deadzone, gentler look curve,
    /// and conflict-free single-hand alternatives for both left- and right-hand play.
    pub fn accessible() -> Self {
        use InputSource::{Gamepad, Key, Mouse};
        use KeyCode::{
            ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Backspace, Enter, Escape, Letter, Space, Tab,
        };
        use PadButton as Pad;

        let mut map = Self {
            bindings: BTreeMap::new(),
            look: LookConfig {
                mouse_sensitivity: 0.0020,
                gamepad_sensitivity: 1.5,
                stick_deadzone: 0.25,
                response_exponent: 2.0,
                invert_y: false,
            },
        };
        map.bind(
            ACTION_MOVE_FORWARD,
            ActionBinding::new([Key(Letter('w')), Key(ArrowUp), Gamepad(Pad::DPadUp)]),
        );
        map.bind(
            ACTION_MOVE_BACK,
            ActionBinding::new([Key(Letter('s')), Key(ArrowDown), Gamepad(Pad::DPadDown)]),
        );
        map.bind(
            ACTION_MOVE_LEFT,
            ActionBinding::new([Key(Letter('a')), Key(ArrowLeft), Gamepad(Pad::DPadLeft)]),
        );
        map.bind(
            ACTION_MOVE_RIGHT,
            ActionBinding::new([Key(Letter('d')), Key(ArrowRight), Gamepad(Pad::DPadRight)]),
        );
        map.bind(
            ACTION_SPRINT,
            ActionBinding::new([Gamepad(Pad::LeftThumb), Gamepad(Pad::RightTrigger)]).with_shift(),
        );
        map.bind(
            ACTION_CROUCH,
            ActionBinding::new([Key(Letter('c')), Key(Letter('z')), Gamepad(Pad::East)]),
        );
        map.bind(
            ACTION_JUMP,
            ActionBinding::new([Key(Space), Key(Enter), Gamepad(Pad::South)]),
        );
        map.bind(
            ACTION_INTERACT,
            ActionBinding::new([
                Key(Letter('e')),
                Key(Tab),
                Mouse(MouseBtn::Middle),
                Gamepad(Pad::North),
            ]),
        );
        map.bind(
            ACTION_ATTACK,
            ActionBinding::new([
                Mouse(MouseBtn::Left),
                Key(Letter('f')),
                Key(Letter('j')),
                Gamepad(Pad::West),
                Gamepad(Pad::RightTrigger2),
            ]),
        );
        map.bind(
            ACTION_BLOCK,
            ActionBinding::new([
                Mouse(MouseBtn::Right),
                Key(Letter('q')),
                Key(Letter('k')),
                Gamepad(Pad::LeftTrigger),
                Gamepad(Pad::LeftTrigger2),
            ]),
        );
        map.bind(
            ACTION_TOGGLE_PERSPECTIVE,
            ActionBinding::new([Key(Letter('v')), Key(Letter('p')), Gamepad(Pad::RightThumb)]),
        );
        map.bind(
            ACTION_PAUSE,
            ActionBinding::new([Key(Escape), Key(Backspace), Gamepad(Pad::Start)]),
        );
        map
    }

    /// Inserts or replaces the complete [`ActionBinding`] for `action`.
    pub fn bind(&mut self, action: impl Into<String>, binding: ActionBinding) {
        self.bindings.insert(action.into(), binding.normalized());
    }

    /// Rebinds the primary source of `action` to `source`.
    ///
    /// When `clear_conflicts` is `true`, `source` is stripped from every other action so
    /// a single key or button never double-fires. Existing sources of the same device
    /// group (keyboard/mouse vs. gamepad) on `action` are replaced while preserving
    /// fallback bindings from the other device group, and `source` becomes the first
    /// entry returned by [`Self::primary_glyph`].
    pub fn rebind_primary(&mut self, action: &str, source: InputSource, clear_conflicts: bool) {
        let source = source.normalized();
        if clear_conflicts {
            for (name, binding) in &mut self.bindings {
                if name != action {
                    binding.sources.retain(|existing| *existing != source);
                }
            }
        }
        let binding = self.bindings.entry(action.to_owned()).or_default();
        match source {
            InputSource::Key(_) | InputSource::Mouse(_) => {
                binding
                    .sources
                    .retain(|existing| matches!(existing, InputSource::Gamepad(_)));
                binding.require_shift = false;
                binding.require_ctrl = false;
                binding.require_alt = false;
            }
            InputSource::Gamepad(_) => {
                binding
                    .sources
                    .retain(|existing| !matches!(existing, InputSource::Gamepad(_)));
            }
        }
        binding.sources.insert(0, source);
    }

    /// Returns the human-readable primary glyph label for `action` (for HUD key badges).
    ///
    /// Returns an empty string if `action` is unbound.
    pub fn primary_glyph(&self, action: &str) -> String {
        let Some(binding) = self.bindings.get(action) else {
            return String::new();
        };
        let mut parts = Vec::new();
        if binding.require_ctrl {
            parts.push("CTRL".to_owned());
        }
        if binding.require_alt {
            parts.push("ALT".to_owned());
        }
        if binding.require_shift {
            parts.push("SHIFT".to_owned());
        }
        if let Some(first) = binding.sources.first() {
            let pad_only_with_mods = !parts.is_empty() && !binding.has_keyboard_or_mouse_source();
            if !pad_only_with_mods {
                parts.push(first.glyph_label());
            }
        }
        parts.join("+")
    }

    /// Returns the [`ActionBinding`] registered for `action`, if any.
    pub fn binding(&self, action: &str) -> Option<&ActionBinding> {
        self.bindings.get(action)
    }

    /// Returns all registered action bindings in deterministic name order.
    pub fn bindings(&self) -> &BTreeMap<String, ActionBinding> {
        &self.bindings
    }
}

/// Per-frame digital press, edge, and hold-duration state for a single action.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionFrameState {
    /// `true` while the action is active during this frame.
    pub held: bool,
    /// `true` on the rising edge when transitioning from released to held.
    pub just_pressed: bool,
    /// `true` on the falling edge when transitioning from held to released.
    pub just_released: bool,
    /// Continuous duration in seconds that the action has been held (`0.0` when released).
    pub hold_seconds: f32,
}

/// Complete sampled input state for a single frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputFrame {
    /// Camera-relative movement vector clamped to length `<= 1.0` (`+X` right, `+Y` forward).
    pub move_axis: Vec2,
    /// Look rotation delta `(yaw, pitch)` in radians for this frame, matching
    /// [`rndr_motion::Play::look`] sign conventions (mouse/stick right produces negative
    /// yaw; mouse down / stick down produces positive pitch unless `invert_y` is enabled).
    pub look_delta: Vec2,
    /// Per-action digital states keyed deterministically by action name.
    pub actions: BTreeMap<String, ActionFrameState>,
}

impl InputFrame {
    /// Returns `true` if `action` is currently held.
    pub fn is_held(&self, action: &str) -> bool {
        self.actions.get(action).is_some_and(|state| state.held)
    }

    /// Returns `true` if `action` transitioned from released to held on this frame.
    pub fn just_pressed(&self, action: &str) -> bool {
        self.actions
            .get(action)
            .is_some_and(|state| state.just_pressed)
    }

    /// Returns `true` if `action` transitioned from held to released on this frame.
    pub fn just_released(&self, action: &str) -> bool {
        self.actions
            .get(action)
            .is_some_and(|state| state.just_released)
    }

    /// Returns how many continuous seconds `action` has been held (`0.0` if not held).
    pub fn hold_seconds(&self, action: &str) -> f32 {
        self.actions
            .get(action)
            .map_or(0.0, |state| state.hold_seconds)
    }

    /// Lowers this frame into backward-compatible [`rndr_motion::Controls`].
    ///
    /// Maps `move_axis -> go`, `ACTION_SPRINT` (held) `-> run`, `ACTION_JUMP`
    /// (`just_pressed`) `-> jump`, `ACTION_ATTACK` (`just_pressed`) `-> punch`, and
    /// `ACTION_BLOCK` (held) `-> block`.
    pub fn to_controls(&self) -> Controls {
        let go = if self.move_axis.is_finite() {
            self.move_axis.clamp_length_max(1.0)
        } else {
            Vec2::ZERO
        };
        Controls {
            go,
            run: self.is_held(ACTION_SPRINT),
            jump: self.just_pressed(ACTION_JUMP),
            punch: self.just_pressed(ACTION_ATTACK),
            block: self.is_held(ACTION_BLOCK),
        }
    }
}

/// Applies a radial deadzone and power response curve to a 2D analog stick reading.
///
/// Readings inside `deadzone` collapse to [`Vec2::ZERO`]. Outside the deadzone, magnitude
/// is remapped smoothly from `deadzone..=1.0` to `0.0..=1.0`, raised to `exponent`, and
/// applied along the original direction. Non-finite inputs return [`Vec2::ZERO`].
pub fn shape_stick(raw: Vec2, deadzone: f32, exponent: f32) -> Vec2 {
    if !raw.is_finite() {
        return Vec2::ZERO;
    }
    let dz = if deadzone.is_finite() {
        deadzone.clamp(0.0, 0.99)
    } else {
        0.0
    };
    let exp = if exponent.is_finite() && exponent > 0.0 {
        exponent
    } else {
        1.0
    };
    let len = raw.length();
    if len <= dz || len <= f32::EPSILON {
        return Vec2::ZERO;
    }
    let remapped = ((len - dz) / (1.0 - dz)).clamp(0.0, 1.0);
    let curved = remapped.powf(exp);
    (raw / len) * curved
}

/// Stateful per-frame input sampler tracking edges and hold timers across frames.
#[derive(Clone, Debug, Default)]
pub struct InputTracker {
    prev_held: BTreeMap<String, bool>,
    hold_seconds: BTreeMap<String, f32>,
}

impl InputTracker {
    /// Creates a new tracker with no previously held actions.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all tracked edge and hold-duration state (for example on pause or focus loss).
    pub fn reset(&mut self) {
        self.prev_held.clear();
        self.hold_seconds.clear();
    }

    /// Samples raw headless input slices into an [`InputFrame`] with no modifier keys held.
    ///
    /// This method requires no OS window or [`World`], making it deterministic for unit
    /// tests and replay harnesses. To include keyboard chord modifiers (`Shift`, `Ctrl`,
    /// `Alt`), use [`Self::update_raw_with_modifiers`].
    #[allow(clippy::too_many_arguments)]
    pub fn update_raw(
        &mut self,
        map: &InputMap,
        held_keys: &[KeyCode],
        held_mouse: &[MouseBtn],
        held_pad: &[PadButton],
        left_stick: Vec2,
        right_stick: Vec2,
        mouse_delta_px: Vec2,
        dt: f32,
    ) -> InputFrame {
        self.update_raw_with_modifiers(
            map,
            held_keys,
            held_mouse,
            held_pad,
            Modifiers::new(),
            left_stick,
            right_stick,
            mouse_delta_px,
            dt,
        )
    }

    /// Samples raw headless input slices together with explicit keyboard [`Modifiers`].
    #[allow(clippy::too_many_arguments)]
    pub fn update_raw_with_modifiers(
        &mut self,
        map: &InputMap,
        held_keys: &[KeyCode],
        held_mouse: &[MouseBtn],
        held_pad: &[PadButton],
        modifiers: Modifiers,
        left_stick: Vec2,
        right_stick: Vec2,
        mouse_delta_px: Vec2,
        dt: f32,
    ) -> InputFrame {
        let dt = sanitize_positive(dt);
        let folded_keys: Vec<KeyCode> = held_keys.iter().copied().map(fold_key).collect();

        let mut actions = BTreeMap::new();
        let mut next_held = BTreeMap::new();
        let mut next_hold_seconds = BTreeMap::new();

        for (name, binding) in &map.bindings {
            let held = eval_binding(binding, &folded_keys, held_mouse, held_pad, modifiers);
            let was_held = self.prev_held.get(name).copied().unwrap_or(false);
            let prev_secs = self.hold_seconds.get(name).copied().unwrap_or(0.0);
            let hold_secs = if held { prev_secs + dt } else { 0.0 };

            let state = ActionFrameState {
                held,
                just_pressed: held && !was_held,
                just_released: !held && was_held,
                hold_seconds: hold_secs,
            };
            actions.insert(name.clone(), state);
            next_held.insert(name.clone(), held);
            next_hold_seconds.insert(name.clone(), hold_secs);
        }

        self.prev_held = next_held;
        self.hold_seconds = next_hold_seconds;

        let is_held = |name: &str| actions.get(name).is_some_and(|state| state.held);
        let digital_x =
            f32::from(is_held(ACTION_MOVE_RIGHT)) - f32::from(is_held(ACTION_MOVE_LEFT));
        let digital_y =
            f32::from(is_held(ACTION_MOVE_FORWARD)) - f32::from(is_held(ACTION_MOVE_BACK));
        let digital = Vec2::new(digital_x, digital_y);
        // Movement stick applies deadzone linearly for smooth walk-to-run pacing.
        let analog_move = shape_stick(left_stick, map.look.stick_deadzone, 1.0);
        let combined_move = digital + analog_move;
        let move_axis = if combined_move.is_finite() {
            combined_move.clamp_length_max(1.0)
        } else {
            Vec2::ZERO
        };

        let look_delta = compute_look_delta(map.look, right_stick, mouse_delta_px, dt);

        InputFrame {
            move_axis,
            look_delta,
            actions,
        }
    }

    /// Samples live keyboard, mouse, modifier, and gamepad state from `world`.
    ///
    /// Reads [`HeldKeys`], [`Input`], [`Pointers`], and gamepad state without
    /// mutating the world.
    pub fn sample_world(
        &mut self,
        map: &InputMap,
        world: &World,
        mouse_delta_px: Vec2,
        dt: f32,
    ) -> InputFrame {
        let held_keys = collect_world_keys(map, world);
        let held_mouse = collect_world_mouse(world);
        let modifiers = world
            .resource::<Input>()
            .map_or(Modifiers::new(), |input| Modifiers {
                shift: input.shift,
                ctrl: input.ctrl,
                alt: input.alt,
                super_key: input.super_key,
            });

        let mut held_pad = Vec::new();
        let mut left_stick = Vec2::ZERO;
        let mut right_stick = Vec2::ZERO;
        for reading in pad::all(world) {
            for &button in reading.held.iter().chain(reading.pressed.iter()) {
                if !held_pad.contains(&button) {
                    held_pad.push(button);
                }
            }
            if reading.sticks[0].is_finite() {
                left_stick += reading.sticks[0];
            }
            if reading.sticks[1].is_finite() {
                right_stick += reading.sticks[1];
            }
        }
        left_stick = left_stick.clamp_length_max(1.0);
        right_stick = right_stick.clamp_length_max(1.0);

        self.update_raw_with_modifiers(
            map,
            &held_keys,
            &held_mouse,
            &held_pad,
            modifiers,
            left_stick,
            right_stick,
            mouse_delta_px,
            dt,
        )
    }
}

/// Presentation model for the interaction prompt and camera perspective HUD overlay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PromptHudModel {
    /// Keycap glyph label for the interact action (typically from `InputMap::primary_glyph(ACTION_INTERACT)`).
    pub key_glyph: String,
    /// Action verb displayed beside the keycap (for example `"Open"` or `"Talk"`).
    pub verb: String,
    /// Target object label displayed after the verb (for example `"Shrine Gate"`).
    pub label: String,
    /// Hold-to-interact fill progress in `0.0..=1.0`; values `> 0.0` render an active fill bar.
    pub hold_progress: f32,
    /// Optional top-right perspective pill text (for example `"1P · FIRST PERSON"`).
    pub perspective_label: Option<String>,
    /// Optional keycap badge shown inside the perspective pill (for example `"V"`).
    pub toggle_key_glyph: Option<String>,
}

/// Thin stateful wrapper around [`PromptHudModel`] that paints to a [`Canvas`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PromptOverlay {
    /// Current HUD model rendered by [`Self::paint`].
    pub model: PromptHudModel,
}

impl PromptOverlay {
    /// Creates an overlay holding `model`.
    pub fn new(model: PromptHudModel) -> Self {
        Self { model }
    }

    /// Paints the overlay inside `viewport` using [`paint_prompt_hud`].
    pub fn paint(&self, world: &World, canvas: &mut Canvas, viewport: Rect) {
        paint_prompt_hud(world, canvas, viewport, &self.model);
    }
}

/// Paints a dark-translucent interaction prompt pill and optional top-right perspective
/// badge onto `canvas`, clipped cleanly to `viewport`.
///
/// Zero-sized or non-finite viewports return without emitting commands or panicking, and
/// all [`Canvas`] layer operations are strictly balanced.
pub fn paint_prompt_hud(
    world: &World,
    canvas: &mut Canvas,
    viewport: Rect,
    model: &PromptHudModel,
) {
    if !is_valid_viewport(viewport) {
        return;
    }

    let has_prompt = !model.verb.is_empty() || !model.label.is_empty();
    let perspective_text = model
        .perspective_label
        .as_deref()
        .filter(|text| !text.is_empty());
    if !has_prompt && perspective_text.is_none() {
        return;
    }

    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let engine = text_engine(world);
    let accent = resolve_accent(&theme);

    canvas.push_layer(SceneLayer::scissor(viewport));

    if has_prompt {
        paint_interaction_pill(
            world,
            canvas,
            viewport,
            model,
            &theme,
            engine.as_ref(),
            accent,
        );
    }

    if let Some(perspective) = perspective_text {
        paint_perspective_pill(
            world,
            canvas,
            viewport,
            perspective,
            model
                .toggle_key_glyph
                .as_deref()
                .filter(|glyph| !glyph.is_empty()),
            &theme,
            engine.as_ref(),
            accent,
        );
    }

    canvas.pop_layer();
}

fn paint_interaction_pill(
    world: &World,
    canvas: &mut Canvas,
    viewport: Rect,
    model: &PromptHudModel,
    theme: &UiTheme,
    engine: &dyn rndr_core::TextEngine,
    accent: Color,
) {
    let progress = if model.hold_progress.is_finite() {
        model.hold_progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let show_bar = progress > 0.0;

    let key_style = TextStyle {
        family: theme.ui_family.clone(),
        size: 13.0,
        weight: FONT_WEIGHT_BOLD,
        align: TextAlign::Center,
        ..TextStyle::default()
    };
    let verb_style = TextStyle {
        family: theme.ui_family.clone(),
        size: 14.0,
        weight: FONT_WEIGHT_BOLD,
        align: TextAlign::Start,
        ..TextStyle::default()
    };
    let label_style = TextStyle {
        family: theme.ui_family.clone(),
        size: 14.0,
        weight: FONT_WEIGHT_REGULAR,
        align: TextAlign::Start,
        ..TextStyle::default()
    };

    let has_key = !model.key_glyph.is_empty();
    let key_measure = if has_key {
        engine.measure(&model.key_glyph, &key_style, &[], f32::INFINITY)
    } else {
        rndr_core::TextMeasure {
            width: 0.0,
            height: 0.0,
            line_count: 0,
        }
    };
    let verb_measure = if !model.verb.is_empty() {
        engine.measure(&model.verb, &verb_style, &[], f32::INFINITY)
    } else {
        rndr_core::TextMeasure {
            width: 0.0,
            height: 0.0,
            line_count: 0,
        }
    };
    let label_measure = if !model.label.is_empty() {
        engine.measure(&model.label, &label_style, &[], f32::INFINITY)
    } else {
        rndr_core::TextMeasure {
            width: 0.0,
            height: 0.0,
            line_count: 0,
        }
    };

    let pad_x = 14.0;
    let key_h = 26.0;
    let key_w = if has_key {
        (key_measure.width + 14.0).max(28.0)
    } else {
        0.0
    };
    let key_gap = if has_key { 11.0 } else { 0.0 };
    let text_gap = if !model.verb.is_empty() && !model.label.is_empty() {
        7.0
    } else {
        0.0
    };

    let content_w = key_w + key_gap + verb_measure.width + text_gap + label_measure.width;
    let max_pill_w = (viewport.w - 24.0).max(0.0);
    if max_pill_w <= 8.0 {
        return;
    }
    let pill_w = (content_w + pad_x * 2.0).clamp(112.0_f32.min(max_pill_w), max_pill_w);
    let pill_h = if show_bar { 50.0 } else { 42.0 };
    if pill_h > viewport.h {
        return;
    }

    let bottom_margin = (viewport.h * 0.12).clamp(18.0, 92.0);
    let pill_x = (viewport.x + (viewport.w - pill_w) * 0.5).round();
    let pill_y = (viewport.y + viewport.h - bottom_margin - pill_h)
        .max(viewport.y + 8.0)
        .round();
    let pill_rect = Rect {
        x: pill_x,
        y: pill_y,
        w: pill_w,
        h: pill_h,
    };
    let pill_radius = crate::style::prompt_hud::PILL_RADIUS.min(pill_h * 0.5);

    // Subtle grounded shadow underneath the translucent pill.
    let shadow_rect = Rect {
        x: pill_rect.x,
        y: pill_rect.y + 2.5,
        w: pill_rect.w,
        h: pill_rect.h,
    };
    canvas.fill(
        Path::round_rect(shadow_rect, pill_radius),
        crate::style::prompt_hud::PILL_SHADOW,
        FillRule::NonZero,
    );

    // Main dark-translucent capsule and crisp border.
    let pill_path = Path::round_rect(pill_rect, pill_radius);
    canvas.fill(
        pill_path.clone(),
        crate::style::prompt_hud::PILL_BG,
        FillRule::NonZero,
    );
    let rim_color = if show_bar {
        accent.with_alpha(0.35 + 0.50 * progress)
    } else {
        crate::style::prompt_hud::PILL_BORDER
    };
    canvas.stroke(pill_path, rim_color, Stroke::solid(1.25));

    // Top subtle specular edge line inside the pill.
    let top_inset = pill_radius.max(10.0);
    if pill_w > top_inset * 2.0 + 4.0 {
        canvas.stroke(
            Path::line(
                [pill_x + top_inset, pill_y + 1.0],
                [pill_x + pill_w - top_inset, pill_y + 1.0],
            ),
            crate::style::prompt_hud::PILL_SPECULAR,
            Stroke::solid(1.0),
        );
    }

    let row_center_y = pill_y + if show_bar { 21.0 } else { pill_h * 0.5 };
    let mut cursor_x = pill_x + pad_x;

    // High-contrast keycap badge.
    if has_key {
        let key_rect = Rect {
            x: cursor_x.round(),
            y: (row_center_y - key_h * 0.5).round(),
            w: key_w.round(),
            h: key_h,
        };
        let key_radius = crate::style::prompt_hud::KEYCAP_RADIUS;
        // Keycap base bevel for crisp tactile silhouette.
        let key_lip = Rect {
            x: key_rect.x,
            y: key_rect.y + 1.5,
            w: key_rect.w,
            h: key_rect.h,
        };
        canvas.fill(
            Path::round_rect(key_lip, key_radius),
            crate::style::prompt_hud::KEYCAP_LIP,
            FillRule::NonZero,
        );
        let key_path = Path::round_rect(key_rect, key_radius);
        canvas.fill(
            key_path.clone(),
            crate::style::prompt_hud::KEYCAP_BG,
            FillRule::NonZero,
        );
        let key_stroke = if show_bar {
            accent.with_alpha(0.85)
        } else {
            crate::style::prompt_hud::KEYCAP_BORDER
        };
        canvas.stroke(
            key_path,
            key_stroke,
            Stroke::solid(if show_bar { 1.75 } else { 1.0 }),
        );

        let key_text_y = key_rect.y + ((key_rect.h - key_measure.height) * 0.5).max(1.0);
        canvas.text(
            world,
            TextSource {
                text: model.key_glyph.clone(),
                style: key_style,
                spans: Vec::new(),
                max_width: key_rect.w,
                origin: [key_rect.x, key_text_y],
                color: crate::style::prompt_hud::KEYCAP_INK,
            },
        );
        cursor_x += key_w + key_gap;
    }

    // Verb text (high-contrast primary ink).
    let remaining_w = (pill_x + pill_w - pad_x - cursor_x).max(0.0);
    if !model.verb.is_empty() && remaining_w > 4.0 {
        let verb_y = row_center_y - verb_measure.height * 0.5;
        canvas.text(
            world,
            TextSource {
                text: model.verb.clone(),
                style: verb_style,
                spans: Vec::new(),
                max_width: remaining_w,
                origin: [cursor_x.round(), verb_y],
                color: crate::style::prompt_hud::VERB_INK,
            },
        );
        cursor_x += verb_measure.width + text_gap;
    }

    // Target label (soft cool-silver secondary contrast).
    let label_remaining_w = (pill_x + pill_w - pad_x - cursor_x).max(0.0);
    if !model.label.is_empty() && label_remaining_w > 4.0 {
        let label_y = row_center_y - label_measure.height * 0.5;
        canvas.text(
            world,
            TextSource {
                text: model.label.clone(),
                style: label_style,
                spans: Vec::new(),
                max_width: label_remaining_w,
                origin: [cursor_x.round(), label_y],
                color: crate::style::prompt_hud::LABEL_INK,
            },
        );
    }

    // Hold-to-interact progress bar along the bottom interior of the pill.
    if show_bar {
        let track_w = (pill_w - pad_x * 2.0).max(0.0);
        if track_w > 4.0 {
            let bar_h = 4.0;
            let bar_y = pill_y + pill_h - 10.0;
            let track_rect = Rect {
                x: pill_x + pad_x,
                y: bar_y,
                w: track_w,
                h: bar_h,
            };
            canvas.fill(
                Path::round_rect(track_rect, bar_h * 0.5),
                crate::style::prompt_hud::PROGRESS_TRACK,
                FillRule::NonZero,
            );
            let fill_w = (track_w * progress).clamp(bar_h, track_w);
            let fill_rect = Rect {
                x: track_rect.x,
                y: track_rect.y,
                w: fill_w,
                h: bar_h,
            };
            canvas.fill(
                Path::round_rect(fill_rect, bar_h * 0.5),
                accent.with_alpha(0.95),
                FillRule::NonZero,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_perspective_pill(
    world: &World,
    canvas: &mut Canvas,
    viewport: Rect,
    perspective_label: &str,
    toggle_glyph: Option<&str>,
    theme: &UiTheme,
    engine: &dyn rndr_core::TextEngine,
    accent: Color,
) {
    let label_style = TextStyle {
        family: theme.ui_family.clone(),
        size: 11.5,
        weight: FONT_WEIGHT_BOLD,
        align: TextAlign::Start,
        ..TextStyle::default()
    };
    let key_style = TextStyle {
        family: theme.ui_family.clone(),
        size: 11.0,
        weight: FONT_WEIGHT_BOLD,
        align: TextAlign::Center,
        ..TextStyle::default()
    };

    let label_measure = engine.measure(perspective_label, &label_style, &[], f32::INFINITY);
    let key_measure =
        toggle_glyph.map(|glyph| engine.measure(glyph, &key_style, &[], f32::INFINITY));

    let pad_x = 10.0;
    let dot_size = 7.0;
    let dot_gap = crate::style::prompt_hud::DOT_GAP;
    let key_h = 18.0;
    let (key_w, key_gap) = match key_measure {
        Some(measure) => ((measure.width + 10.0).max(20.0), 8.0),
        None => (0.0, 0.0),
    };

    let max_pill_w = (viewport.w - 24.0).max(0.0);
    if max_pill_w <= 12.0 {
        return;
    }
    let pill_w =
        (pad_x * 2.0 + dot_size + dot_gap + label_measure.width + key_gap + key_w).min(max_pill_w);
    let pill_h = 28.0;
    if pill_h > viewport.h {
        return;
    }

    let margin = 16.0_f32.min((viewport.w - pill_w).max(0.0) * 0.5);
    let pill_x = (viewport.x + viewport.w - margin - pill_w).round();
    let pill_y = (viewport.y + 14.0_f32.min((viewport.h - pill_h).max(0.0))).round();
    let pill_rect = Rect {
        x: pill_x,
        y: pill_y,
        w: pill_w,
        h: pill_h,
    };
    let pill_radius = crate::style::prompt_hud::PERSPECTIVE_RADIUS.min(pill_h * 0.5);

    let pill_path = Path::round_rect(pill_rect, pill_radius);
    canvas.fill(
        pill_path.clone(),
        crate::style::prompt_hud::PERSPECTIVE_BG,
        FillRule::NonZero,
    );
    canvas.stroke(
        pill_path,
        crate::style::prompt_hud::PERSPECTIVE_BORDER,
        Stroke::solid(1.0),
    );

    let center_y = pill_y + pill_h * 0.5;
    let mut cursor_x = pill_x + pad_x;

    // Accent status dot.
    let dot_rect = Rect {
        x: cursor_x.round(),
        y: (center_y - dot_size * 0.5).round(),
        w: dot_size,
        h: dot_size,
    };
    canvas.fill(
        Path::round_rect(dot_rect, dot_size * 0.5),
        accent.with_alpha(0.95),
        FillRule::NonZero,
    );
    cursor_x += dot_size + dot_gap;

    // Perspective label.
    let reserved_right = pad_x + key_gap + key_w;
    let label_max_w = (pill_x + pill_w - reserved_right - cursor_x).max(0.0);
    if label_max_w > 4.0 {
        canvas.text(
            world,
            TextSource {
                text: perspective_label.to_owned(),
                style: label_style,
                spans: Vec::new(),
                max_width: label_max_w,
                origin: [cursor_x.round(), center_y - label_measure.height * 0.5],
                color: crate::style::prompt_hud::PERSPECTIVE_INK,
            },
        );
    }

    // Optional mini toggle keycap badge on the right.
    if let (Some(glyph), Some(measure)) = (toggle_glyph, key_measure) {
        let key_x = (pill_x + pill_w - pad_x - key_w).round();
        if key_x > pill_x + 4.0 {
            let key_rect = Rect {
                x: key_x,
                y: (center_y - key_h * 0.5).round(),
                w: key_w.round(),
                h: key_h,
            };
            let key_path = Path::round_rect(key_rect, 4.5);
            canvas.fill(
                key_path.clone(),
                crate::style::prompt_hud::MINI_KEY_BG,
                FillRule::NonZero,
            );
            canvas.stroke(
                key_path,
                crate::style::prompt_hud::MINI_KEY_BORDER,
                Stroke::solid(1.0),
            );
            canvas.text(
                world,
                TextSource {
                    text: glyph.to_owned(),
                    style: key_style,
                    spans: Vec::new(),
                    max_width: key_rect.w,
                    origin: [
                        key_rect.x,
                        key_rect.y + ((key_rect.h - measure.height) * 0.5).max(0.5),
                    ],
                    color: crate::style::prompt_hud::MINI_KEY_INK,
                },
            );
        }
    }
}

fn eval_binding(
    binding: &ActionBinding,
    folded_keys: &[KeyCode],
    held_mouse: &[MouseBtn],
    held_pad: &[PadButton],
    modifiers: Modifiers,
) -> bool {
    let pad_match = binding
        .sources
        .iter()
        .any(|source| matches!(source, InputSource::Gamepad(btn) if held_pad.contains(btn)));
    if pad_match {
        return true;
    }

    let mods_ok = (!binding.require_shift || modifiers.shift)
        && (!binding.require_ctrl || modifiers.ctrl)
        && (!binding.require_alt || modifiers.alt);
    if !mods_ok {
        return false;
    }

    if binding.has_keyboard_or_mouse_source() {
        binding.sources.iter().any(|source| match *source {
            InputSource::Key(code) => folded_keys.contains(&fold_key(code)),
            InputSource::Mouse(btn) => held_mouse.contains(&btn),
            InputSource::Gamepad(_) => false,
        })
    } else {
        binding.has_modifier_requirement()
    }
}

fn compute_look_delta(look: LookConfig, right_stick: Vec2, mouse_delta_px: Vec2, dt: f32) -> Vec2 {
    let mouse_sens = sanitize_finite(look.mouse_sensitivity);
    let pad_sens = sanitize_finite(look.gamepad_sensitivity);
    let mouse = if mouse_delta_px.is_finite() {
        mouse_delta_px
    } else {
        Vec2::ZERO
    };
    let shaped_right = shape_stick(right_stick, look.stick_deadzone, look.response_exponent);
    let y_sign = if look.invert_y { -1.0 } else { 1.0 };

    let yaw = -mouse.x * mouse_sens - shaped_right.x * pad_sens * dt;
    let pitch = (mouse.y * mouse_sens - shaped_right.y * pad_sens * dt) * y_sign;
    let out = Vec2::new(yaw, pitch);
    if out.is_finite() {
        out
    } else {
        Vec2::ZERO
    }
}

fn collect_world_keys(map: &InputMap, world: &World) -> Vec<KeyCode> {
    let mut keys = Vec::new();
    if let Some(held) = world.resource::<HeldKeys>() {
        for binding in map.bindings.values() {
            for source in &binding.sources {
                if let InputSource::Key(code) = *source {
                    let folded = fold_key(code);
                    if held.contains(folded) && !keys.contains(&folded) {
                        keys.push(folded);
                    }
                }
            }
        }
    }
    if let Some(input) = world.resource::<Input>() {
        // Track per-frame key events so headless Worlds without App::update() still sample cleanly.
        let mut frame_state: Vec<(KeyCode, bool)> = Vec::new();
        for event in &input.keys {
            if let Some(code) = key_code_of(event) {
                let is_down = !event.released;
                if let Some((_, state)) = frame_state.iter_mut().find(|(k, _)| *k == code) {
                    *state = is_down;
                } else {
                    frame_state.push((code, is_down));
                }
            }
        }
        for (code, is_down) in frame_state {
            if is_down {
                if !keys.contains(&code) {
                    keys.push(code);
                }
            } else {
                keys.retain(|existing| *existing != code);
            }
        }
    }
    keys
}

fn collect_world_mouse(world: &World) -> Vec<MouseBtn> {
    let mut buttons = Vec::new();
    if let Some(pointers) = world.resource::<Pointers>() {
        if let Some(primary) = pointers.primary() {
            for (ptr_btn, mouse_btn) in [
                (PointerButton::Left, MouseBtn::Left),
                (PointerButton::Right, MouseBtn::Right),
                (PointerButton::Middle, MouseBtn::Middle),
            ] {
                if primary.buttons.contains(ptr_btn) && !buttons.contains(&mouse_btn) {
                    buttons.push(mouse_btn);
                }
            }
        }
    }
    if let Some(input) = world.resource::<Input>() {
        if input.pointer.down {
            if let Some(btn) = pointer_to_mouse(input.pointer.button) {
                if !buttons.contains(&btn) {
                    buttons.push(btn);
                }
            }
        }
    }
    buttons
}

fn pointer_to_mouse(button: PointerButton) -> Option<MouseBtn> {
    match button {
        PointerButton::Left => Some(MouseBtn::Left),
        PointerButton::Right => Some(MouseBtn::Right),
        PointerButton::Middle => Some(MouseBtn::Middle),
        PointerButton::Other(_) => None,
    }
}

fn key_code_of(event: &KeyEvent) -> Option<KeyCode> {
    event.code.map(fold_key).or(match event.logical {
        LogicalKey::Named(NamedKey::Space) | LogicalKey::Character(' ') => Some(KeyCode::Space),
        LogicalKey::Named(NamedKey::Enter) => Some(KeyCode::Enter),
        LogicalKey::Named(NamedKey::Escape) => Some(KeyCode::Escape),
        LogicalKey::Named(NamedKey::Tab) => Some(KeyCode::Tab),
        LogicalKey::Named(NamedKey::Backspace) => Some(KeyCode::Backspace),
        LogicalKey::Named(NamedKey::Delete) => Some(KeyCode::Delete),
        LogicalKey::Named(NamedKey::ArrowUp) => Some(KeyCode::ArrowUp),
        LogicalKey::Named(NamedKey::ArrowDown) => Some(KeyCode::ArrowDown),
        LogicalKey::Named(NamedKey::ArrowLeft) => Some(KeyCode::ArrowLeft),
        LogicalKey::Named(NamedKey::ArrowRight) => Some(KeyCode::ArrowRight),
        LogicalKey::Named(NamedKey::Home) => Some(KeyCode::Home),
        LogicalKey::Named(NamedKey::End) => Some(KeyCode::End),
        LogicalKey::Named(NamedKey::PageUp) => Some(KeyCode::PageUp),
        LogicalKey::Named(NamedKey::PageDown) => Some(KeyCode::PageDown),
        LogicalKey::Named(NamedKey::F(n)) => KeyCode::function(n),
        LogicalKey::Character(ch) => KeyCode::letter(ch).or_else(|| {
            let digit = ch.to_digit(10)?;
            KeyCode::digit(u8::try_from(digit).ok()?)
        }),
        _ => None,
    })
}

fn fold_key(code: KeyCode) -> KeyCode {
    match code {
        KeyCode::Letter(letter) => KeyCode::Letter(letter.to_ascii_lowercase()),
        other => other,
    }
}

fn key_glyph_label(code: KeyCode) -> String {
    match code {
        KeyCode::Letter(letter) => letter.to_ascii_uppercase().to_string(),
        KeyCode::Digit(digit) => digit.to_string(),
        KeyCode::Function(n) => format!("F{n}"),
        KeyCode::ArrowUp => "↑".to_owned(),
        KeyCode::ArrowDown => "↓".to_owned(),
        KeyCode::ArrowLeft => "←".to_owned(),
        KeyCode::ArrowRight => "→".to_owned(),
        KeyCode::Enter => "ENTER".to_owned(),
        KeyCode::Escape => "ESC".to_owned(),
        KeyCode::Tab => "TAB".to_owned(),
        KeyCode::Backspace => "BKSP".to_owned(),
        KeyCode::Delete => "DEL".to_owned(),
        KeyCode::Insert => "INS".to_owned(),
        KeyCode::Home => "HOME".to_owned(),
        KeyCode::End => "END".to_owned(),
        KeyCode::PageUp => "PGUP".to_owned(),
        KeyCode::PageDown => "PGDN".to_owned(),
        KeyCode::Space => "SPACE".to_owned(),
        KeyCode::Minus => "-".to_owned(),
        KeyCode::Equal => "=".to_owned(),
        KeyCode::BracketLeft => "[".to_owned(),
        KeyCode::BracketRight => "]".to_owned(),
        KeyCode::Backslash => "\\".to_owned(),
        KeyCode::Semicolon => ";".to_owned(),
        KeyCode::Quote => "'".to_owned(),
        KeyCode::Comma => ",".to_owned(),
        KeyCode::Period => ".".to_owned(),
        KeyCode::Slash => "/".to_owned(),
        KeyCode::Backquote => "`".to_owned(),
    }
}

fn pad_glyph_label(button: PadButton) -> &'static str {
    match button {
        PadButton::South => "A",
        PadButton::East => "B",
        PadButton::West => "X",
        PadButton::North => "Y",
        PadButton::LeftTrigger => "LB",
        PadButton::RightTrigger => "RB",
        PadButton::LeftTrigger2 => "LT",
        PadButton::RightTrigger2 => "RT",
        PadButton::LeftThumb => "L3",
        PadButton::RightThumb => "R3",
        PadButton::DPadUp => "D↑",
        PadButton::DPadDown => "D↓",
        PadButton::DPadLeft => "D←",
        PadButton::DPadRight => "D→",
        PadButton::Select => "SELECT",
        PadButton::Start => "START",
        PadButton::Mode => "HOME",
        PadButton::C => "C",
        PadButton::Z => "Z",
        _ => "PAD",
    }
}

fn dedup_preserve_order(items: &mut Vec<InputSource>) {
    let mut seen = Vec::with_capacity(items.len());
    items.retain(|item| {
        if seen.contains(item) {
            false
        } else {
            seen.push(*item);
            true
        }
    });
}

fn is_valid_viewport(viewport: Rect) -> bool {
    viewport.x.is_finite()
        && viewport.y.is_finite()
        && viewport.w.is_finite()
        && viewport.h.is_finite()
        && viewport.w > 1.0
        && viewport.h > 1.0
}

fn resolve_accent(theme: &UiTheme) -> Color {
    let focus = theme.color(Token::Focus);
    if focus.r.is_finite() && focus.g.is_finite() && focus.b.is_finite() && focus.a > 0.05 {
        focus
    } else {
        crate::style::prompt_hud::FALLBACK_ACCENT
    }
}

fn sanitize_positive(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn sanitize_finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use rndr_core::{App, ContactPhase, ContactUpdate, Platform, PointerButtons, PointerKind};
    use rndr_paint::Op;

    use super::*;

    #[test]
    fn glyph_labels_cover_keyboard_mouse_and_gamepad() {
        assert_eq!(InputSource::Key(KeyCode::Letter('e')).glyph_label(), "E");
        assert_eq!(InputSource::Key(KeyCode::Letter('V')).glyph_label(), "V");
        assert_eq!(InputSource::Key(KeyCode::Digit(7)).glyph_label(), "7");
        assert_eq!(InputSource::Key(KeyCode::Function(12)).glyph_label(), "F12");
        assert_eq!(InputSource::Key(KeyCode::Space).glyph_label(), "SPACE");
        assert_eq!(InputSource::Key(KeyCode::Escape).glyph_label(), "ESC");
        assert_eq!(InputSource::Key(KeyCode::ArrowUp).glyph_label(), "↑");
        assert_eq!(InputSource::Key(KeyCode::ArrowDown).glyph_label(), "↓");
        assert_eq!(InputSource::Key(KeyCode::ArrowLeft).glyph_label(), "←");
        assert_eq!(InputSource::Key(KeyCode::ArrowRight).glyph_label(), "→");

        assert_eq!(InputSource::Mouse(MouseBtn::Left).glyph_label(), "LMB");
        assert_eq!(InputSource::Mouse(MouseBtn::Right).glyph_label(), "RMB");
        assert_eq!(InputSource::Mouse(MouseBtn::Middle).glyph_label(), "MMB");

        assert_eq!(InputSource::Gamepad(PadButton::South).glyph_label(), "A");
        assert_eq!(InputSource::Gamepad(PadButton::East).glyph_label(), "B");
        assert_eq!(InputSource::Gamepad(PadButton::West).glyph_label(), "X");
        assert_eq!(InputSource::Gamepad(PadButton::North).glyph_label(), "Y");
        assert_eq!(
            InputSource::Gamepad(PadButton::LeftThumb).glyph_label(),
            "L3"
        );
        assert_eq!(
            InputSource::Gamepad(PadButton::RightTrigger2).glyph_label(),
            "RT"
        );
    }

    #[test]
    fn mouse_btn_serde_round_trip() {
        for btn in [MouseBtn::Left, MouseBtn::Right, MouseBtn::Middle] {
            let json = serde_json::to_string(&btn).expect("serialize MouseBtn");
            let back: MouseBtn = serde_json::from_str(&json).expect("deserialize MouseBtn");
            assert_eq!(back, btn);
        }
    }

    #[test]
    fn presets_provide_expected_bindings_and_look_curves() {
        let fp = InputMap::first_person();
        assert_eq!(fp.primary_glyph(ACTION_MOVE_FORWARD), "W");
        assert_eq!(fp.primary_glyph(ACTION_SPRINT), "SHIFT");
        assert_eq!(fp.primary_glyph(ACTION_CROUCH), "C");
        assert_eq!(fp.primary_glyph(ACTION_JUMP), "SPACE");
        assert_eq!(fp.primary_glyph(ACTION_INTERACT), "E");
        assert_eq!(fp.primary_glyph(ACTION_ATTACK), "LMB");
        assert_eq!(fp.primary_glyph(ACTION_BLOCK), "RMB");
        assert_eq!(fp.primary_glyph(ACTION_TOGGLE_PERSPECTIVE), "V");
        assert_eq!(fp.primary_glyph(ACTION_PAUSE), "ESC");
        assert_eq!(fp.look, LookConfig::default());

        let tp = InputMap::third_person();
        assert!(tp
            .binding(ACTION_MOVE_FORWARD)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::ArrowUp)));
        assert!(tp
            .binding(ACTION_JUMP)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::Letter('j'))));
        assert_eq!(tp.primary_glyph(ACTION_INTERACT), "E");
        assert_eq!(tp.primary_glyph(ACTION_TOGGLE_PERSPECTIVE), "V");

        let acc = InputMap::accessible();
        assert!(acc.look.stick_deadzone > fp.look.stick_deadzone);
        assert!(acc.look.mouse_sensitivity < fp.look.mouse_sensitivity);
        assert!(acc.look.gamepad_sensitivity < fp.look.gamepad_sensitivity);
        assert!(acc.look.response_exponent > fp.look.response_exponent);
        assert!(acc
            .binding(ACTION_INTERACT)
            .unwrap()
            .sources
            .contains(&InputSource::Mouse(MouseBtn::Middle)));
    }

    #[test]
    fn rebind_primary_clears_conflicts_and_updates_glyphs() {
        let mut map = InputMap::first_person();
        let f_key = InputSource::Key(KeyCode::Letter('F')); // uppercase verifies folding
        assert!(map
            .binding(ACTION_ATTACK)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::Letter('f'))));

        map.rebind_primary(ACTION_INTERACT, f_key, true);
        assert_eq!(map.primary_glyph(ACTION_INTERACT), "F");
        assert!(!map
            .binding(ACTION_ATTACK)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::Letter('f'))));
        assert!(!map
            .binding(ACTION_INTERACT)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::Letter('e'))));
        assert!(map
            .binding(ACTION_INTERACT)
            .unwrap()
            .sources
            .contains(&InputSource::Gamepad(PadButton::North)));

        // Without clearing conflicts, another action retains the source.
        map.rebind_primary(ACTION_CROUCH, InputSource::Key(KeyCode::Letter('f')), false);
        assert_eq!(map.primary_glyph(ACTION_CROUCH), "F");
        assert!(map
            .binding(ACTION_INTERACT)
            .unwrap()
            .sources
            .contains(&InputSource::Key(KeyCode::Letter('f'))));

        // Rebinding Shift-only sprint clears the modifier flag so the new key works bare.
        map.rebind_primary(ACTION_SPRINT, InputSource::Key(KeyCode::Letter('r')), true);
        assert_eq!(map.primary_glyph(ACTION_SPRINT), "R");
        assert!(!map.binding(ACTION_SPRINT).unwrap().require_shift);
    }

    #[test]
    fn shape_stick_enforces_deadzone_curve_clamping_and_finiteness() {
        assert_eq!(shape_stick(Vec2::new(0.10, 0.05), 0.15, 1.6), Vec2::ZERO);
        assert_eq!(shape_stick(Vec2::new(f32::NAN, 0.5), 0.15, 1.6), Vec2::ZERO);
        assert_eq!(
            shape_stick(Vec2::new(f32::INFINITY, 0.0), 0.15, 1.6),
            Vec2::ZERO
        );

        let full = shape_stick(Vec2::new(1.0, 0.0), 0.15, 1.6);
        assert!((full.x - 1.0).abs() < 1e-5 && full.y.abs() < 1e-5);

        let clamped = shape_stick(Vec2::new(2.0, 2.0), 0.15, 1.6);
        assert!((clamped.length() - 1.0).abs() < 1e-5);
        assert!((clamped.x - clamped.y).abs() < 1e-5);

        let linear_mid = shape_stick(Vec2::new(0.5, 0.0), 0.15, 1.0);
        let curved_mid = shape_stick(Vec2::new(0.5, 0.0), 0.15, 1.6);
        assert!(curved_mid.x > 0.0 && curved_mid.x < linear_mid.x);
    }

    #[test]
    fn tracker_edges_hold_timers_and_controls_lowering() {
        let map = InputMap::first_person();
        let mut tracker = InputTracker::new();

        // Frame 1: press jump + attack + block + forward/right diagonal + sprint via gamepad.
        let f1 = tracker.update_raw(
            &map,
            &[KeyCode::Letter('w'), KeyCode::Letter('d'), KeyCode::Space],
            &[MouseBtn::Left, MouseBtn::Right],
            &[PadButton::LeftThumb],
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            0.1,
        );
        assert!(f1.just_pressed(ACTION_JUMP));
        assert!(f1.is_held(ACTION_JUMP));
        assert!(!f1.just_released(ACTION_JUMP));
        assert!((f1.hold_seconds(ACTION_JUMP) - 0.1).abs() < 1e-5);
        assert!(f1.move_axis.length() <= 1.0 + 1e-5);
        assert!(f1.move_axis.x > 0.7 && f1.move_axis.y > 0.7);

        let c1 = f1.to_controls();
        assert_eq!(c1.go, f1.move_axis);
        assert!(c1.run);
        assert!(c1.jump);
        assert!(c1.punch);
        assert!(c1.block);

        // Frame 2: keep holding jump + attack + block -> rising edges clear, timers grow.
        let f2 = tracker.update_raw(
            &map,
            &[KeyCode::Space],
            &[MouseBtn::Left, MouseBtn::Right],
            &[],
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            0.25,
        );
        assert!(!f2.just_pressed(ACTION_JUMP));
        assert!(f2.is_held(ACTION_JUMP));
        assert!((f2.hold_seconds(ACTION_JUMP) - 0.35).abs() < 1e-5);
        assert!(f2.just_released(ACTION_SPRINT));

        let c2 = f2.to_controls();
        assert!(!c2.run);
        assert!(!c2.jump);
        assert!(!c2.punch);
        assert!(c2.block);

        // Frame 3: release everything -> falling edges fire and hold timers reset to zero.
        let f3 = tracker.update_raw(
            &map,
            &[],
            &[],
            &[],
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            0.05,
        );
        assert!(f3.just_released(ACTION_JUMP));
        assert!(!f3.is_held(ACTION_JUMP));
        assert_eq!(f3.hold_seconds(ACTION_JUMP), 0.0);
    }

    #[test]
    fn chords_and_shift_sprint_work_with_modifiers() {
        let mut map = InputMap::first_person();
        map.bind(
            "quick_save",
            ActionBinding::new([InputSource::Key(KeyCode::Letter('s'))]).with_ctrl(),
        );
        assert_eq!(map.primary_glyph("quick_save"), "CTRL+S");

        let mut tracker = InputTracker::new();
        // Bare 's' does not fire Ctrl+S chord, and no Shift means no sprint.
        let f1 = tracker.update_raw_with_modifiers(
            &map,
            &[KeyCode::Letter('s')],
            &[],
            &[],
            Modifiers::new(),
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            0.016,
        );
        assert!(!f1.is_held("quick_save"));
        assert!(!f1.is_held(ACTION_SPRINT));

        // Shift activates modifier-only sprint; Ctrl+S activates quick_save.
        let f2 = tracker.update_raw_with_modifiers(
            &map,
            &[KeyCode::Letter('s')],
            &[],
            &[],
            Modifiers {
                shift: true,
                ctrl: true,
                alt: false,
                super_key: false,
            },
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::ZERO,
            0.016,
        );
        assert!(f2.just_pressed("quick_save"));
        assert!(f2.just_pressed(ACTION_SPRINT));
    }

    #[test]
    fn look_delta_respects_sensitivity_deadzone_and_invert_y() {
        let mut map = InputMap::first_person();
        let mut tracker = InputTracker::new();

        // Diagonal (1, 1) is radially clamped to unit length (FRAC_1_SQRT_2, FRAC_1_SQRT_2).
        let diag = std::f32::consts::FRAC_1_SQRT_2;
        let normal = tracker.update_raw(
            &map,
            &[],
            &[],
            &[],
            Vec2::ZERO,
            Vec2::new(1.0, 1.0),
            Vec2::new(100.0, -50.0),
            0.5,
        );
        let expected_yaw =
            -100.0 * map.look.mouse_sensitivity - diag * map.look.gamepad_sensitivity * 0.5;
        let expected_pitch =
            -50.0 * map.look.mouse_sensitivity - diag * map.look.gamepad_sensitivity * 0.5;
        assert!((normal.look_delta.x - expected_yaw).abs() < 1e-4);
        assert!((normal.look_delta.y - expected_pitch).abs() < 1e-4);

        map.look.invert_y = true;
        let inverted = tracker.update_raw(
            &map,
            &[],
            &[],
            &[],
            Vec2::ZERO,
            Vec2::new(1.0, 1.0),
            Vec2::new(100.0, -50.0),
            0.5,
        );
        assert!((inverted.look_delta.x - normal.look_delta.x).abs() < 1e-4);
        assert!((inverted.look_delta.y + normal.look_delta.y).abs() < 1e-4);

        // Opposing keys cancel cleanly, and non-finite inputs never propagate NaN.
        let bad = tracker.update_raw(
            &map,
            &[KeyCode::Letter('w'), KeyCode::Letter('s')],
            &[],
            &[],
            Vec2::new(f32::NAN, 0.0),
            Vec2::new(f32::INFINITY, f32::NAN),
            Vec2::new(f32::NAN, f32::NEG_INFINITY),
            f32::NAN,
        );
        assert_eq!(bad.move_axis, Vec2::ZERO);
        assert!(bad.look_delta.is_finite());
    }

    #[test]
    fn sample_world_reads_held_keys_modifiers_and_mouse_buttons() {
        let mut app = App::new();
        app.world_mut().insert_resource(Input::default());
        app.world_mut().insert_resource(HeldKeys::default());
        app.world_mut().insert_resource(Pointers::new());

        {
            let input = app.world_mut().resource_mut::<Input>().unwrap();
            input.shift = true;
            input.push_key(KeyEvent::character('w', Modifiers::new()), Platform::Mac);
            input.push_key(KeyEvent::character('e', Modifiers::new()), Platform::Mac);
        }
        {
            let mut buttons = PointerButtons::new();
            buttons.set(PointerButton::Left, true);
            buttons.set(PointerButton::Right, true);
            let pointers = app.world_mut().resource_mut::<Pointers>().unwrap();
            pointers.apply(ContactUpdate {
                id: rndr_core::MOUSE_ID,
                kind: PointerKind::Mouse,
                phase: ContactPhase::Start,
                position: [100.0, 100.0],
                pressure: Some(1.0),
                tilt: None,
                twist: None,
                buttons,
                button: PointerButton::Left,
                time: std::time::Duration::ZERO,
            });
        }
        app.update();

        let map = InputMap::first_person();
        let mut tracker = InputTracker::new();
        let frame = tracker.sample_world(&map, app.world(), Vec2::new(10.0, 0.0), 1.0 / 60.0);

        assert!((frame.move_axis.y - 1.0).abs() < 1e-5);
        assert!(frame.is_held(ACTION_SPRINT));
        assert!(frame.just_pressed(ACTION_INTERACT));
        assert!(frame.is_held(ACTION_ATTACK));
        assert!(frame.is_held(ACTION_BLOCK));
        assert!(frame.look_delta.x < 0.0);

        tracker.reset();
        let next = tracker.sample_world(&map, app.world(), Vec2::ZERO, 1.0 / 60.0);
        assert!(next.just_pressed(ACTION_INTERACT));
    }

    #[test]
    fn paint_prompt_hud_emits_balanced_layers_and_text_runs() {
        let world = World::new();
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let model = PromptHudModel {
            key_glyph: "E".to_owned(),
            verb: "Open".to_owned(),
            label: "Shrine Gate".to_owned(),
            hold_progress: 0.65,
            perspective_label: Some("1P · FIRST PERSON".to_owned()),
            toggle_key_glyph: Some("V".to_owned()),
        };

        let mut canvas = Canvas::new();
        PromptOverlay::new(model).paint(&world, &mut canvas, viewport);
        let scene = canvas.into_scene();

        let mut pushes = 0usize;
        let mut pops = 0usize;
        let mut texts = Vec::new();
        let mut path_ops = 0usize;
        for op in &scene.commands {
            match op {
                Op::PushLayer(_) => pushes += 1,
                Op::PopLayer => pops += 1,
                Op::Path(_) => path_ops += 1,
                Op::Glyphs(glyph) => {
                    if let Some(source) = &glyph.source {
                        texts.push(source.text.clone());
                    }
                }
                _ => {}
            }
        }

        assert_eq!(pushes, 1);
        assert_eq!(pops, 1);
        assert!(
            path_ops >= 8,
            "expected pill, keycap, progress bar, and badge paths"
        );
        assert!(texts.iter().any(|t| t == "E"));
        assert!(texts.iter().any(|t| t == "Open"));
        assert!(texts.iter().any(|t| t == "Shrine Gate"));
        assert!(texts.iter().any(|t| t == "1P · FIRST PERSON"));
        assert!(texts.iter().any(|t| t == "V"));
    }

    #[test]
    fn paint_prompt_hud_handles_degenerate_viewports_and_empty_models_safely() {
        let world = World::new();
        let model = PromptHudModel {
            key_glyph: "E".to_owned(),
            verb: "Inspect".to_owned(),
            label: "Lantern".to_owned(),
            hold_progress: f32::NAN,
            perspective_label: Some("3P · OVER SHOULDER".to_owned()),
            toggle_key_glyph: Some("V".to_owned()),
        };

        for bad_viewport in [
            Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            Rect {
                x: 0.0,
                y: 0.0,
                w: -200.0,
                h: 100.0,
            },
            Rect {
                x: f32::NAN,
                y: 0.0,
                w: 640.0,
                h: 480.0,
            },
            Rect {
                x: 0.0,
                y: 0.0,
                w: f32::INFINITY,
                h: 480.0,
            },
        ] {
            let mut canvas = Canvas::new();
            paint_prompt_hud(&world, &mut canvas, bad_viewport, &model);
            assert!(canvas.into_scene().commands.is_empty());
        }

        // Empty model emits nothing even on a valid viewport.
        let mut empty_canvas = Canvas::new();
        paint_prompt_hud(
            &world,
            &mut empty_canvas,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
            },
            &PromptHudModel::default(),
        );
        assert!(empty_canvas.into_scene().commands.is_empty());

        // Tiny valid viewport with NaN hold_progress does not panic and balances layers.
        let mut tiny_canvas = Canvas::new();
        paint_prompt_hud(
            &world,
            &mut tiny_canvas,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 40.0,
                h: 40.0,
            },
            &model,
        );
        let scene = tiny_canvas.into_scene();
        let pushes = scene
            .commands
            .iter()
            .filter(|op| matches!(op, Op::PushLayer(_)))
            .count();
        let pops = scene
            .commands
            .iter()
            .filter(|op| matches!(op, Op::PopLayer))
            .count();
        assert_eq!(pushes, pops);
    }
}
