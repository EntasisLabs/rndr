use std::collections::HashSet;

use crate::hotkey::source_code;
use crate::{events, Input, KeyCode, WindowFocus, World};

/// The keys that are down now, for what goes on while a key is held, such as
/// walking in a game.
///
/// [`Input::keys`] is a queue of changes, and releases other than those of Space and
/// Enter are taken out of it before systems run. Insert this resource to have
/// [`App::update`](crate::App::update) keep track of them:
///
/// ```
/// # use rndr_core::{App, HeldKeys, Input, KeyCode, KeyEvent, Modifiers, Platform};
/// # let mut app = App::new();
/// # app.world_mut().insert_resource(Input::default());
/// app.world_mut().insert_resource(HeldKeys::default());
/// let press = KeyEvent::character('w', Modifiers::new());
/// let input = app.world_mut().resource_mut::<Input>().unwrap();
/// input.push_key(press, Platform::Mac);
/// app.update();
/// let held = app.world().resource::<HeldKeys>().unwrap();
/// assert!(held.contains(KeyCode::Letter('w')));
/// ```
///
/// Keys are places on the keyboard, so `Letter('w')` is the key above S on every
/// layout. Nothing is held when the window loses focus, or while Command is
/// down, because a release may not be reported then.
#[derive(Clone, Debug, Default)]
pub struct HeldKeys {
    codes: HashSet<KeyCode>,
}

impl HeldKeys {
    /// Whether `code` is down. Letters are lowercase.
    pub fn contains(&self, code: KeyCode) -> bool {
        self.codes.contains(&code)
    }

    /// Count every key as let go, until it is pressed again.
    pub fn clear(&mut self) {
        self.codes.clear();
    }
}

/// Take in this frame's keys, before anything is taken out of the queue.
pub(crate) fn follow(world: &mut World) {
    if world.resource::<HeldKeys>().is_none() {
        return;
    }
    let mut changes = Vec::new();
    let mut command = false;
    if let Some(input) = world.resource::<Input>() {
        command = input.super_key;
        for event in &input.keys {
            command |= event.modifiers.super_key;
            changes.extend(source_code(event).map(|code| (code, event.released)));
        }
    }
    let Some(held) = world.resource_mut::<HeldKeys>() else {
        return;
    };
    for (code, released) in changes {
        if released {
            held.codes.remove(&code);
        } else {
            held.codes.insert(code);
        }
    }
    if command {
        held.clear();
    }
}

/// Let go of everything when the window lost focus.
pub(crate) fn blur(world: &mut World) {
    if events::<WindowFocus>(world).contains(&WindowFocus::Blurred) {
        if let Some(held) = world.resource_mut::<HeldKeys>() {
            held.clear();
        }
    }
}
