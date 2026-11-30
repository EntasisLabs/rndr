//! A field that records a keyboard shortcut.
//!
//! It shows the current shortcut as [`Keybind`] chips, or a placeholder.
//! Activating it (click, Enter or Space) starts recording; the next chord
//! with a modifier, or a lone function key, is reported as
//! [`ShortcutRecorded`]. Escape cancels, Backspace or Delete clears, and Tab
//! or moving focus away stops recording. The host owns the value and
//! remounts with what it accepts.
//!
//! While recording, the app's [`Keymap`] and action chords stand down
//! ([`RecordsKeys`]), so recording ⌘K does not also run ⌘K. OS-level global
//! hotkeys and native menu accelerators are outside the app and still fire.
use super::*;

/// A field that records a keyboard shortcut.
pub struct ShortcutRecorder;

/// Retained shortcut recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutRecorderHandle {
    /// Stable layout root; also the focusable control.
    pub root: Entity,
}

/// A recorder finished: `Some` keystroke, or `None` when cleared. The host
/// decides whether to accept it and remounts with the value it keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutRecorded {
    /// The recorder's root.
    pub recorder: Entity,
    /// The recorded keystroke, or `None` when the user cleared it.
    pub shortcut: Option<Keystroke>,
}
impl Event for ShortcutRecorded {}

#[derive(Clone, Debug)]
struct State {
    label: String,
    value: Option<Keystroke>,
    recording: bool,
    text: Entity,
    chips: Entity,
}
impl Component for State {}

const PLACEHOLDER: &str = "Record shortcut";
const PROMPT: &str = "Press a shortcut…";

/// A lone modifier press reaches the app as an unidentified key.
fn modifier_only(key: &LogicalKey) -> bool {
    matches!(key, LogicalKey::Unidentified)
}

/// The keystroke a key event asks for on `platform`, with primary folded in.
fn stroke(event: &KeyEvent, platform: Platform) -> Keystroke {
    let m = event.modifiers;
    let trigger = match event.logical {
        LogicalKey::Character(c) => LogicalKey::Character(c.to_ascii_lowercase()),
        other => other,
    };
    let mut s = Keystroke::logical(trigger);
    let primary = m.primary(platform);
    s.primary = primary;
    s.shift = m.shift;
    s.alt = m.alt;
    if platform.primary_is_super() {
        s.ctrl = m.ctrl;
    } else {
        s.super_key = m.super_key;
    }
    s
}

/// One chip per modifier, then the key, in the platform's order.
pub(crate) fn chips(s: &Keystroke, platform: Platform) -> Vec<String> {
    let key = Keystroke {
        trigger: s.trigger,
        ..Keystroke::logical(LogicalKey::Named(NamedKey::Space))
    }
    .label(platform);
    let mut out = Vec::new();
    if platform.primary_is_super() {
        for (on, glyph) in [
            (s.ctrl, "⌃"),
            (s.alt, "⌥"),
            (s.shift, "⇧"),
            (s.primary || s.super_key, "⌘"),
        ] {
            if on {
                out.push(glyph.to_string());
            }
        }
    } else {
        for (on, word) in [
            (s.primary || s.ctrl, "Ctrl"),
            (s.super_key, "Win"),
            (s.alt, "Alt"),
            (s.shift, "Shift"),
        ] {
            if on {
                out.push(word.to_string());
            }
        }
    }
    out.push(key);
    out
}

fn function_key(key: &LogicalKey) -> bool {
    matches!(key, LogicalKey::Named(NamedKey::F(_)))
}

impl ShortcutRecorder {
    /// Mount or reconcile by key. `label` names the control ("Toggle
    /// sidebar"); `value` is the shortcut the host currently keeps.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        label: &str,
        value: Option<Keystroke>,
    ) -> Result<ShortcutRecorderHandle, UiError> {
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Shortcut)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Shortcut,
                    Layout {
                        width: Size::Hug,
                        min_width: 160.0,
                        min_height: 36.0,
                        gap: Space::X8.points(),
                        ..Layout::row()
                    },
                );
                world.insert(
                    root,
                    Padding {
                        top: Space::X4.points(),
                        right: Space::X12.points(),
                        bottom: Space::X4.points(),
                        left: Space::X12.points(),
                    },
                );
                world.insert(
                    root,
                    Align {
                        justify: Justify::Start,
                        items: Items::Center,
                    },
                );
                world.insert(root, Focusable);
                button(world, root, "rndr-ui:record-shortcut", start);
                world.insert(root, KeyNavigation(on_key));
                world.insert(root, BeforePopupNavigation);
                let text = world.spawn((
                    Layout {
                        width: Size::Hug,
                        ..Layout::column()
                    },
                    Label::new(PLACEHOLDER).overflow(TextOverflow::Visible),
                    LabelBox::CONTENT,
                    IgnorePointer,
                ));
                own(world, root, text, root);
                let chips = world.spawn((
                    Layout {
                        width: Size::Hug,
                        ..Layout::row()
                    },
                    IgnorePointer,
                ));
                own(world, root, chips, root);
                world.insert(
                    root,
                    State {
                        label: String::new(),
                        value: None,
                        recording: false,
                        text,
                        chips,
                    },
                );
                root
            }
        };
        let handle = ShortcutRecorderHandle { root };
        let mut state = handle.state(world)?;
        state.label = label.trim().to_string();
        state.value = value;
        world.insert(root, state);
        handle.project(world);
        Ok(handle)
    }
}

impl ShortcutRecorderHandle {
    fn state(self, world: &World) -> Result<State, UiError> {
        world.get::<State>(self.root).cloned().ok_or(UiError::Stale)
    }

    /// Whether the recorder is waiting for a chord.
    pub fn is_recording(self, world: &World) -> bool {
        world.get::<State>(self.root).is_some_and(|s| s.recording)
    }

    /// The shortcut last mounted.
    pub fn value(self, world: &World) -> Result<Option<Keystroke>, UiError> {
        Ok(self.state(world)?.value)
    }

    /// Destroy every owned entity, including the chips.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        let state = self.state(world)?;
        if let Some(keys) = keybind_root(world, state.chips) {
            let _ = (DisplayHandle { root: keys }).destroy(world);
        }
        super::destroy(world, self.root);
        Ok(())
    }

    /// Text, chips and accessible name from the state.
    fn project(self, world: &mut World) {
        let Ok(state) = self.state(world) else {
            return;
        };
        let platform = platform_of(world);
        let show_chips = !state.recording && state.value.is_some();
        let words = if state.recording { PROMPT } else { PLACEHOLDER };
        if let Some(label) = world.get_mut::<Label>(state.text) {
            if label.text != words {
                label.text = words.into();
            }
        }
        set_hidden(world, state.text, show_chips);
        match (show_chips, state.value) {
            (true, Some(value)) => {
                let keys = chips(&value, platform);
                let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
                let _ = Keybind::mount(world, state.chips, UiId(1), &keys);
                world.remove::<Hidden>(state.chips);
            }
            _ => {
                world.insert(state.chips, Hidden);
            }
        }
        let spoken = match (state.recording, state.value) {
            (true, _) => format!("{}, recording, press a shortcut", state.label),
            (false, Some(v)) => format!("{}, {}", state.label, v.label(platform)),
            (false, None) => format!("{}, not set", state.label),
        };
        name(world, self.root, &spoken);
    }

    fn set_recording(self, world: &mut World, on: bool) {
        let Some(state) = world.get_mut::<State>(self.root) else {
            return;
        };
        if state.recording == on {
            return;
        }
        state.recording = on;
        if on {
            world.insert(self.root, RecordsKeys);
        } else {
            world.remove::<RecordsKeys>(self.root);
        }
        self.project(world);
    }
}

fn keybind_root(world: &World, chips: Entity) -> Option<Entity> {
    children_of(world, chips).first().copied()
}

fn start(world: &mut World, root: Entity) {
    let handle = ShortcutRecorderHandle { root };
    if world.resource::<Focus>().and_then(|f| f.entity) != Some(root) {
        request_focus(world, root);
    }
    handle.set_recording(world, true);
}

fn finish(world: &mut World, root: Entity, shortcut: Option<Keystroke>) {
    (ShortcutRecorderHandle { root }).set_recording(world, false);
    send(
        world,
        ShortcutRecorded {
            recorder: root,
            shortcut,
        },
    );
}

fn on_key(world: &mut World, root: Entity, key: &KeyEvent) -> bool {
    if !(ShortcutRecorderHandle { root }).is_recording(world) {
        return false;
    }
    // Everything is the recorder's while it records, including releases.
    if key.released || key.synthetic || key.repeat || modifier_only(&key.logical) {
        return true;
    }
    let plain = key.modifiers == Modifiers::default();
    match &key.logical {
        LogicalKey::Named(NamedKey::Escape) if plain => {
            (ShortcutRecorderHandle { root }).set_recording(world, false);
            true
        }
        LogicalKey::Named(NamedKey::Backspace | NamedKey::Delete) if plain => {
            finish(world, root, None);
            true
        }
        // Tab leaves: stop recording and let focus traversal run.
        LogicalKey::Named(NamedKey::Tab) if !key.modifiers.command() && !key.modifiers.alt => {
            (ShortcutRecorderHandle { root }).set_recording(world, false);
            false
        }
        logical => {
            let platform = platform_of(world);
            let m = key.modifiers;
            let modified = m.ctrl
                || m.alt
                || m.super_key
                || (m.shift && !matches!(logical, LogicalKey::Character(_)));
            if modified || function_key(logical) {
                finish(world, root, Some(stroke(key, platform)));
            }
            // A bare letter or Shift+letter is not a shortcut: keep waiting.
            true
        }
    }
}

/// Stop recording when focus moves away, and draw the field and its
/// recording ring from the theme.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    for root in world.entities_with::<State>() {
        let handle = ShortcutRecorderHandle { root };
        let state = world.get::<State>(root).cloned().unwrap();
        if state.recording && focus != Some(root) {
            handle.set_recording(world, false);
        }
        let recording = handle.is_recording(world);
        world.insert(root, theme.color(Token::Text).with_alpha(0.06));
        world.insert(
            root,
            Border {
                color: if recording {
                    theme.color(Token::Focus)
                } else {
                    theme.color(Token::Text).with_alpha(0.14)
                },
                width: if recording { 2.0 } else { 1.0 },
            },
        );
        if let Some(r) = world.get::<Rect>(root).copied() {
            world.insert(root, Radius(r.h * 0.5));
        }
        world.insert(root, CornerSmoothing::CONTINUOUS);
        world.insert(
            state.text,
            UiRecipe(UiStyle {
                foreground: Some(
                    if recording {
                        Token::Text
                    } else {
                        Token::Secondary
                    }
                    .into(),
                ),
                typography: Some(Typography::Label),
                ..UiStyle::default()
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_fold_primary_and_lowercase_letters() {
        let mut e = KeyEvent::character('K', Modifiers::default());
        e.modifiers.super_key = true;
        e.modifiers.shift = true;
        let mac = stroke(&e, Platform::Mac);
        assert!(mac.primary && mac.shift && !mac.super_key && !mac.ctrl);
        assert_eq!(chips(&mac, Platform::Mac), ["⇧", "⌘", "K"]);
        let mut w = KeyEvent::character('k', Modifiers::default());
        w.modifiers.ctrl = true;
        let win = stroke(&w, Platform::Windows);
        assert!(win.primary && !win.ctrl);
        assert_eq!(chips(&win, Platform::Windows), ["Ctrl", "K"]);
        assert!(win.matches(&w, Platform::Windows));
    }
}
