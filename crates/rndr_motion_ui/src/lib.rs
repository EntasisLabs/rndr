//! The motion editor: a 3D viewport with handles, a list of objects, an
//! inspector and a timeline.
//!
//! [`Editor`] is an ordinary `rndr_kit` screen over a
//! [`Project`](rndr_motion::Project). It keeps what isn't part of the
//! document: the selection, the tool, the playhead and the view.
//!
//! | Key | Does |
//! | --- | --- |
//! | Space | Plays or stops |
//! | G, R, S, D | Move, rotate, scale, draw |
//! | P | Poses a figure: pull on a hand and the arm follows |
//! | E | Erases strokes |
//! | `[` and `]` | Narrow and widen the pen |
//! | F | Looks at the selected object |
//! | K | Adds a key for the object and its parts on this frame |
//! | Left, Right | Steps a frame. Home goes to the start |
//! | Delete | Deletes the selected key, or the object |
//! | Escape | Cancels a drag, or what was typed in a field |
//! | Ctrl or Cmd with Z, Shift+Z, S | Undo, redo, save |
//!
//! Drag empty space to turn the view, or with the right button to slide it.
//! Scroll to zoom. The timeline slides and zooms the same way. Shortcuts wait while a text field has focus.
//!
//! An object can be attached to another, and then it moves and turns with it. It
//! turns about its joint. **Figure** adds a person made that way, and **Pose**
//! bends its limbs. A planted foot stays where it is while the rest moves.
//!
//! Closing the window asks first when there are changes that aren't saved.
#![deny(missing_docs)]

mod close;
mod editor;
mod export;
mod figure;
mod file;
mod overlay;
mod palette;
mod screen;
mod style;
mod sun;
mod timeline;

pub use editor::{Act, Channel, Editor, Field, LightNumber, Mode, Pick, VideoNumber};

use std::time::Duration;

use rndr_core::{
    frame_wake, App, CapturesKeys, Focus, Input, KeyEvent, LogicalKey, NamedKey, Schedule, Time,
    World,
};
use rndr_kit::Shell;
use rndr_motion::{Tool, Viewport};
use rndr_render::GpuEffects;
use rndr_ui::{apply_theme_bridge, Appearance, Density, UiTheme};

/// The effect id the 3D viewport draws at.
pub const VIEWPORT_EFFECT: u64 = 0x6d6f_7469_6f6e;

/// The editor's window. Run it to open it or, from the command line, to
/// script it.
pub fn shell(editor: Editor) -> Shell<Editor> {
    let title = editor.title();
    let viewport = Viewport::new(editor.shown());
    Shell::new(editor)
        .title(title)
        .size(1240.0, 780.0)
        .setup(move |app| {
            let world = app.world_mut();
            if world.resource::<GpuEffects>().is_none() {
                world.insert_resource(GpuEffects::new());
            }
            if let Some(effects) = world.resource_mut::<GpuEffects>() {
                effects.insert(VIEWPORT_EFFECT, viewport);
            }
            install(app);
        })
}

/// The dark theme, shortcuts, playback and the question before closing, for an app that mounted an
/// [`Editor`] itself. The viewport also needs its effect registered at
/// [`VIEWPORT_EFFECT`], which [`shell`] does.
pub fn install(app: &mut App) {
    let world = app.world_mut();
    apply_theme_bridge(world, theme());
    let wake = frame_wake(world);
    rndr_kit::update(world, |editor: &mut Editor| editor.wake = wake);
    app.add_system_front(Schedule::Input, look);
    app.add_system(Schedule::Update, step);
    close::install(app);
}

fn theme() -> UiTheme {
    UiTheme {
        appearance: Appearance::Dark,
        density: Density::Compact,
        ..UiTheme::default()
    }
}

/// What was pressed this frame, and where. A focused field or button takes the
/// keys it sees out of [`Input`], so this looks first.
#[derive(Default)]
struct Pressed {
    keys: Vec<KeyEvent>,
    typing: bool,
    on_control: bool,
    /// Keys and clicks are for the question about closing.
    asking: bool,
}

fn look(world: &mut World) {
    let focused = world.resource::<Focus>().and_then(|f| f.entity);
    let typing = focused.is_some_and(|e| world.has::<CapturesKeys>(e));
    let input = world.resource::<Input>();
    // While text is being composed, Enter and Escape are for the composition.
    let input = input.filter(|i| i.ime_preedit.is_empty() && i.ime_commit.is_empty());
    let pressed = |key: &&KeyEvent| !key.released && !key.synthetic;
    let pressed = Pressed {
        keys: input
            .map(|i| i.keys.iter().filter(pressed).cloned().collect())
            .unwrap_or_default(),
        typing,
        on_control: focused.is_some() && !typing,
        asking: close::is_asking(world),
    };
    world.insert_local(pressed);
}

/// Shortcuts, then playback.
fn step(world: &mut World) {
    let passed = world.resource::<Time>().map_or(Duration::ZERO, |t| t.delta);
    let pressed = world
        .local_mut::<Pressed>()
        .map(std::mem::take)
        .unwrap_or_default();
    let clicked = world
        .resource::<Input>()
        .is_some_and(|i| i.pointer.released);
    let focused = world.resource::<Focus>().and_then(|f| f.entity);
    let on_field = focused.is_some_and(|e| world.has::<CapturesKeys>(e));
    let left = pressed.keys.iter().any(|key| {
        [NamedKey::Enter, NamedKey::Escape]
            .map(LogicalKey::Named)
            .contains(&key.logical)
    });
    // Enter and Escape finish a field. A clicked button would otherwise keep
    // focus, and take the next Space.
    let finished = if on_field {
        pressed.typing && left
    } else {
        clicked
    };
    if finished && !pressed.asking && focused.is_some() {
        world.insert_resource(Focus { entity: None });
    }
    let acts: Vec<Act> = pressed
        .keys
        .iter()
        .filter(|_| !pressed.asking)
        .filter_map(|key| shortcut(key, pressed.typing, pressed.on_control))
        .collect();
    let busy = rndr_kit::screen::<Editor>(world)
        .is_some_and(|editor| editor.is_playing() || editor.has_export_news());
    if busy || !acts.is_empty() {
        rndr_kit::update(world, |editor: &mut Editor| {
            editor.follow_export();
            // Before Play, which starts from now and not from the last frame.
            // A stall shouldn't skip half the animation.
            editor.advance(passed.min(Duration::from_millis(100)));
            for act in acts {
                editor.act(act);
            }
        });
    }
}

fn shortcut(key: &KeyEvent, typing: bool, on_control: bool) -> Option<Act> {
    let held = key.modifiers;
    if held.ctrl || held.super_key {
        return match key.logical {
            LogicalKey::Character('s' | 'S') => Some(Act::Save),
            LogicalKey::Character('z' | 'Z') if !typing && held.shift => Some(Act::Redo),
            LogicalKey::Character('z' | 'Z') if !typing => Some(Act::Undo),
            _ => None,
        };
    }
    if typing && key.logical == LogicalKey::Named(NamedKey::Escape) {
        return Some(Act::Cancel);
    }
    if typing || held.alt {
        return None;
    }
    match key.logical {
        // Space and arrows belong to a control reached with the keyboard.
        LogicalKey::Named(NamedKey::Space) | LogicalKey::Character(' ') if !on_control => {
            Some(Act::Play)
        }
        LogicalKey::Named(NamedKey::ArrowLeft) if !on_control => Some(Act::Step(-1)),
        LogicalKey::Named(NamedKey::ArrowRight) if !on_control => Some(Act::Step(1)),
        LogicalKey::Named(NamedKey::Home) => Some(Act::Start),
        LogicalKey::Named(NamedKey::Delete | NamedKey::Backspace) => Some(Act::Delete),
        LogicalKey::Named(NamedKey::Escape) => Some(Act::Cancel),
        LogicalKey::Character(c) => match c.to_ascii_lowercase() {
            'g' => Some(Act::Mode(Mode::Handles(Tool::Move))),
            'r' => Some(Act::Mode(Mode::Handles(Tool::Rotate))),
            's' => Some(Act::Mode(Mode::Handles(Tool::Scale))),
            'p' => Some(Act::Mode(Mode::Pose)),
            'd' => Some(Act::Mode(Mode::Draw)),
            'e' => Some(Act::Mode(Mode::Erase)),
            '[' => Some(Act::Widen(0.8)),
            ']' => Some(Act::Widen(1.25)),
            'f' => Some(Act::Look),
            'k' => Some(Act::KeyAll),
            _ => None,
        },
        _ => None,
    }
}
