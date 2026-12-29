//! What players ask for, by keys and by gamepads.
//!
//! What they can do has names, such as `"jump"`, and each has keys and gamepad buttons.
//! Alone, a player has all of the keys. Of several, the first two have their own half of
//! the keyboard, and gamepads go to the last ones, so that two can play with only one.

use rndr_core::{HeldKeys, Input, KeyCode, KeyEvent, LogicalKey, NamedKey, World};
use rndr_motion::glam::Vec2;
use rndr_motion::Controls;

use crate::pad::{self, PadButton};

/// The ways to go, which are told apart from the rest.
const WAYS: [(&str, Vec2); 4] = [
    ("up", Vec2::Y),
    ("left", Vec2::NEG_X),
    ("down", Vec2::NEG_Y),
    ("right", Vec2::X),
];

/// Something a player can do.
#[derive(Clone, Debug)]
struct Action {
    name: String,
    /// One for each player.
    keys: Vec<KeyCode>,
    buttons: Vec<PadButton>,
}

/// All that players can do, and with what.
#[derive(Clone, Debug)]
pub(crate) struct Actions {
    all: Vec<Action>,
    /// Shift runs, for the first one.
    shift: bool,
    /// The game isn't here that has the others. Show a key for those too.
    guesses: bool,
}

impl Default for Actions {
    fn default() -> Self {
        use KeyCode::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Letter, Space};
        use PadButton as Pad;
        let action = |name: &str, keys: &[KeyCode], buttons: &[PadButton]| Action {
            name: name.into(),
            keys: keys.to_vec(),
            buttons: buttons.to_vec(),
        };
        Self {
            all: vec![
                action("up", &[Letter('w'), ArrowUp], &[Pad::DPadUp]),
                action("left", &[Letter('a'), ArrowLeft], &[Pad::DPadLeft]),
                action("down", &[Letter('s'), ArrowDown], &[Pad::DPadDown]),
                action("right", &[Letter('d'), ArrowRight], &[Pad::DPadRight]),
                action("run", &[Letter('h')], &[Pad::RightTrigger, Pad::LeftThumb]),
                action("jump", &[Space, Letter('j')], &[Pad::South]),
                action(
                    "punch",
                    &[Letter('f'), Letter('k')],
                    &[Pad::West, Pad::RightTrigger2],
                ),
                action(
                    "block",
                    &[Letter('q'), Letter('l')],
                    &[Pad::LeftTrigger, Pad::LeftTrigger2],
                ),
            ],
            shift: true,
            guesses: false,
        }
    }
}

/// What everyone asks for in this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Asked {
    /// For each hero.
    pub controls: Vec<Controls>,
    /// The names of what was pressed and what is held, and by whom.
    pub pressed: Vec<(String, usize)>,
    pub held: Vec<(String, usize)>,
    /// Someone used a key.
    pub by_keys: bool,
}

impl Actions {
    /// Do `name` with these keys, one for each player, and this button.
    pub fn set(&mut self, name: &str, keys: &[KeyCode], button: Option<PadButton>) {
        let keys: Vec<KeyCode> = keys.iter().copied().map(folded).collect();
        for action in &mut self.all {
            // A key does one thing. What had it goes without.
            action.keys.retain(|key| !keys.contains(key));
            action.buttons.retain(|other| Some(*other) != button);
        }
        self.all.retain(|action| action.name != name);
        self.shift &= name != "run";
        self.all.push(Action {
            name: name.into(),
            keys,
            buttons: button.into_iter().collect(),
        });
    }

    /// The keys of the hero at `at`.
    fn keys<'a>(&self, action: &'a Action, at: usize, heroes: usize) -> &'a [KeyCode] {
        if heroes == 1 {
            return &action.keys;
        }
        // Shift is what the first one runs with.
        let run = action.name == "run" && self.shift;
        let at = if run { at.checked_sub(1) } else { Some(at) };
        at.and_then(|at| action.keys.get(at..at + 1))
            .unwrap_or_default()
    }

    /// What so many `heroes` are asked to do.
    #[cfg(feature = "editor")]
    pub fn asked(&self, world: &World, heroes: usize) -> Asked {
        self.sample(world, heroes, false)
    }

    /// Sample player inputs; when `exclusive` is true, ignore scripted inputs and gamepads.
    pub(crate) fn sample(&self, world: &World, heroes: usize, exclusive: bool) -> Asked {
        let mut asked = Asked {
            controls: vec![Controls::default(); heroes],
            ..Asked::default()
        };
        let none = Vec::new();
        let presses = world.local::<Presses>().map_or(&none, |all| &all.0);
        let (input, held) = (world.resource::<Input>(), world.resource::<HeldKeys>());
        // With Ctrl it is a shortcut.
        let ctrl = input.is_some_and(|input| input.ctrl);
        let is_held = |key: &KeyCode| {
            held.is_some_and(|held| held.contains(*key))
                && !(ctrl && matches!(key, KeyCode::Letter(_)))
        };
        let shift = self.shift && input.is_some_and(|input| input.shift);
        for at in 0..heroes {
            for action in &self.all {
                let keys = self.keys(action, at, heroes);
                if keys.iter().any(|key| presses.contains(key)) {
                    asked.pressed.push((action.name.clone(), at));
                }
                let runs = shift && at == 0 && action.name == "run";
                if runs || keys.iter().any(is_held) {
                    asked.held.push((action.name.clone(), at));
                }
            }
        }
        if let Some(scripted) = world.local::<Scripted>().filter(|_| !exclusive) {
            asked.pressed.extend(scripted.pressed.iter().cloned());
            asked.held.extend(scripted.held.iter().cloned());
        }
        asked.by_keys = !asked.pressed.is_empty() || !asked.held.is_empty();
        let mut ways = vec![Vec2::ZERO; heroes];
        let mut fast = vec![false; heroes];
        let pads = if exclusive { &[][..] } else { pad::all(world) };
        // The last ones have them, but nobody is left without who could have one.
        let first = heroes.saturating_sub(pads.len());
        for (n, pad) in pads.iter().enumerate().filter(|_| heroes > 0) {
            let at = (first + n) % heroes;
            for action in &self.all {
                let mut buttons = action.buttons.iter();
                if buttons.any(|button| pad.pressed.contains(button)) {
                    asked.pressed.push((action.name.clone(), at));
                }
                let mut buttons = action.buttons.iter();
                if buttons.any(|button| pad.held.contains(button)) {
                    asked.held.push((action.name.clone(), at));
                }
            }
            let (go, runs) = pad.goes();
            ways[at] += go;
            fast[at] |= runs;
        }
        for (at, controls) in asked.controls.iter_mut().enumerate() {
            let pressed = |name: &str| asked.pressed.iter().any(|(n, by)| n == name && *by == at);
            let held = |name: &str| asked.held.iter().any(|(n, by)| n == name && *by == at);
            let keys: Vec2 = WAYS
                .iter()
                .filter(|(name, _)| held(name))
                .map(|(_, way)| *way)
                .sum();
            let go = keys + ways[at];
            *controls = Controls {
                go: go.clamp_length_max(keys.length().max(1.0)),
                run: held("run") || fast[at],
                jump: pressed("jump"),
                punch: pressed("punch"),
                block: held("block"),
            };
        }
        asked
    }

    /// The same, for a HUD that is tried out without its game. What isn't known has its first
    /// letter for a key.
    #[cfg(feature = "editor")]
    pub fn guessing(mut self) -> Self {
        self.guesses = true;
        self
    }

    /// What is on the key or the button that has the player at `at` do `name`.
    pub fn on_key(&self, name: &str, at: usize, heroes: usize, by_pad: bool) -> Option<String> {
        let known = self.all.iter().find(|action| action.name == name);
        if self.guesses && known.is_none() {
            return Some(name.chars().next()?.to_uppercase().to_string());
        }
        let action = known?;
        if by_pad {
            return Some(pad::short(*action.buttons.first()?).to_owned());
        }
        if name == "run" && self.shift && at == 0 {
            return Some("Shift".into());
        }
        self.keys(action, at, heroes).first().copied().map(key_name)
    }

    /// How to play, for people: a line for one, or one for each of the first two.
    pub fn told(&self, heroes: usize, by_pad: bool) -> Vec<String> {
        const BETWEEN: &str = "  ·  ";
        let others = self.all.iter().filter(|action| !is_way(&action.name));
        if by_pad {
            let mut all = vec!["Left stick to move, all the way to run".to_owned()];
            let named = others.filter(|action| action.name != "run");
            all.extend(named.filter_map(|action| {
                let button = pad::name(*action.buttons.first()?);
                Some(format!("{button} to {}", action.name))
            }));
            all.push("Right stick to look".into());
            return vec![all.join(BETWEEN)];
        }
        let lines = (0..heroes.min(2)).map(|at| {
            let ways: Vec<String> = WAYS
                .iter()
                .filter_map(|(name, _)| {
                    let action = self.all.iter().find(|action| action.name == *name)?;
                    Some(key_name(action.keys.get(at).copied()?))
                })
                .collect();
            let ways = if ways.iter().any(|way| way.len() > 1) {
                "Arrows".to_owned()
            } else {
                ways.concat()
            };
            let mut all = Vec::new();
            if heroes == 1 {
                all.push(format!("{ways} or arrows to move"));
            } else {
                all.push(format!("Player {}: {ways} to move", at + 1));
            }
            for action in others.clone() {
                let key = if action.name == "run" && self.shift && at == 0 {
                    Some("Shift".to_owned())
                } else {
                    self.keys(action, at, heroes).first().copied().map(key_name)
                };
                let click = action.name == "punch" && heroes == 1;
                all.extend(key.map(|key| {
                    let key = if click { key + " or click" } else { key };
                    format!("{key} to {}", action.name)
                }));
            }
            if heroes == 1 {
                all.push("Drag to look".into());
            }
            all.join(BETWEEN)
        });
        lines.collect()
    }
}

fn is_way(name: &str) -> bool {
    WAYS.iter().any(|(way, _)| *way == name)
}

fn folded(key: KeyCode) -> KeyCode {
    match key {
        KeyCode::Letter(letter) => KeyCode::Letter(letter.to_ascii_lowercase()),
        key => key,
    }
}

fn key_name(key: KeyCode) -> String {
    match key {
        KeyCode::Letter(letter) => letter.to_ascii_uppercase().to_string(),
        KeyCode::Digit(digit) => digit.to_string(),
        KeyCode::Function(n) => format!("F{n}"),
        KeyCode::ArrowUp => "Up".into(),
        KeyCode::ArrowDown => "Down".into(),
        KeyCode::ArrowLeft => "Left".into(),
        KeyCode::ArrowRight => "Right".into(),
        KeyCode::Comma => ",".into(),
        KeyCode::Period => ".".into(),
        KeyCode::Slash => "/".into(),
        KeyCode::Semicolon => ";".into(),
        KeyCode::Quote => "'".into(),
        key => format!("{key:?}"),
    }
}

/// The keys that went down since the last step.
#[derive(Default)]
struct Presses(Vec<KeyCode>);

/// What a [`Rehearsal`](crate::Rehearsal) has players do: names, and by whom.
#[derive(Default)]
pub(crate) struct Scripted {
    /// Taken out once they were seen.
    pub pressed: Vec<(String, usize)>,
    pub held: Vec<(String, usize)>,
}

/// Forget what was pressed, once a step has seen it.
pub(crate) fn seen(world: &mut World) {
    if let Some(scripted) = world.local_mut::<Scripted>() {
        scripted.pressed.clear();
    }
}

/// Take in the presses of this frame, before a button gets them.
pub(crate) fn listen(world: &mut World) {
    let presses = world.resource::<Input>().map(|input| {
        let new = input.keys.iter().filter(|key| {
            // With Ctrl it is a shortcut.
            let held = key.modifiers;
            !key.repeat && !key.released && !held.ctrl && !held.super_key
        });
        new.filter_map(code_of).collect()
    });
    world.insert_local(Presses(presses.unwrap_or_default()));
}

/// The numbers that were pressed, to choose with.
pub(crate) fn digit(world: &World) -> Option<usize> {
    let mut all = world.local::<Presses>()?.0.iter();
    all.find_map(|key| match key {
        KeyCode::Digit(digit) => Some(usize::from(*digit)),
        _ => None,
    })
}

/// Which key it is, also when a system only tells what it writes.
fn code_of(event: &KeyEvent) -> Option<KeyCode> {
    event.code.map(folded).or(match event.logical {
        LogicalKey::Named(NamedKey::Space) | LogicalKey::Character(' ') => Some(KeyCode::Space),
        LogicalKey::Character(letter) => KeyCode::letter(letter).or_else(|| {
            let digit = letter.to_digit(10)?;
            KeyCode::digit(u8::try_from(digit).ok()?)
        }),
        _ => None,
    })
}

#[cfg(all(test, feature = "editor"))]
mod tests {
    use super::*;

    #[test]
    fn what_only_the_game_knows_has_a_key_while_a_hud_is_tried_out() {
        let actions = Actions::default();
        assert_eq!(actions.on_key("super", 0, 2, false), None);
        let actions = actions.guessing();
        assert_eq!(actions.on_key("super", 0, 2, false).unwrap(), "S");
        assert_eq!(actions.on_key("block", 1, 2, false).unwrap(), "L");
    }
}
