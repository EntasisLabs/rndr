//! Playing with a gamepad.
//!
//! The left stick goes, and runs when it is pushed all the way. The right one looks
//! around. Buttons are called by where they are, since each maker has other names for
//! them: the lowest one jumps, and the left one punches.

use std::time::Duration;

use gilrs::{Axis, Button, EventType, Gilrs};
use rndr_core::{events, WindowConfig, WindowFocus, World};
use rndr_motion::glam::Vec2;
use rndr_motion::Controls;

/// How to play with one, for people.
pub(crate) const BUTTONS: &str =
    "Left stick to move, all the way to run  ·  A or Cross to jump  ·  X or Square to punch  ·  Right stick to look";

/// How far a stick is moved before it counts, and before it runs.
const REST: f32 = 0.15;
const RUNS: f32 = 0.8;
/// Radians a second that the view turns by, to the side and up or down.
const TURN: Vec2 = Vec2::new(3.2, 1.9);

/// What a gamepad did since the last time.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reading {
    /// The left stick and the right one, to the right along X and up along Y.
    pub sticks: [Vec2; 2],
    /// Buttons that are down.
    pub held: Vec<Button>,
    /// Buttons that went down, even when they are up again.
    pub pressed: Vec<Button>,
}

/// Where readings come from. `None` is no gamepad.
pub(crate) trait Source {
    fn read(&mut self) -> Option<Reading>;
}

/// Those of this computer, or the browser's. All of them play together.
struct Real(Gilrs);

impl Source for Real {
    fn read(&mut self) -> Option<Reading> {
        let mut reading = Reading::default();
        while let Some(event) = self.0.next_event() {
            if let EventType::ButtonPressed(button, _) = event.event {
                reading.pressed.push(button);
            }
        }
        let mut found = false;
        for (_, pad) in self.0.gamepads() {
            found = true;
            let sticks = [
                [Axis::LeftStickX, Axis::LeftStickY],
                [Axis::RightStickX, Axis::RightStickY],
            ];
            for (all, axes) in reading.sticks.iter_mut().zip(sticks) {
                *all += Vec2::from(axes.map(|axis| pad.value(axis)));
            }
            let held = USED.into_iter().filter(|button| pad.is_pressed(*button));
            reading.held.extend(held);
        }
        found.then_some(reading)
    }
}

const RUN: [Button; 4] = [
    Button::LeftTrigger,
    Button::LeftTrigger2,
    Button::RightTrigger,
    Button::LeftThumb,
];
const PUNCH: [Button; 2] = [Button::West, Button::RightTrigger2];
const ARROWS: [(Button, Vec2); 4] = [
    (Button::DPadUp, Vec2::Y),
    (Button::DPadDown, Vec2::NEG_Y),
    (Button::DPadLeft, Vec2::NEG_X),
    (Button::DPadRight, Vec2::X),
];
/// What does something for as long as it is down.
const USED: [Button; 8] = [
    RUN[0],
    RUN[1],
    RUN[2],
    RUN[3],
    ARROWS[0].0,
    ARROWS[1].0,
    ARROWS[2].0,
    ARROWS[3].0,
];

/// The gamepad, and what it asks for in this frame.
#[derive(Default)]
struct Pad {
    /// None before it is needed, and when the system has no such thing.
    source: Option<Box<dyn Source>>,
    opened: bool,
    /// Another window is in front, and has it.
    away: bool,
    now: Option<Asked>,
}

/// What the gamepad asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Asked {
    pub controls: Controls,
    /// Radians a second to turn the view by.
    look: Vec2,
    /// Start was pressed.
    pub pause: bool,
    /// The button that says yes was pressed.
    pub yes: bool,
}

impl Asked {
    fn new(reading: &Reading) -> Self {
        let [go, look] = reading.sticks.map(past_rest);
        let is_held = |buttons: &[Button]| buttons.iter().any(|b| reading.held.contains(b));
        let pressed = |buttons: &[Button]| buttons.iter().any(|b| reading.pressed.contains(b));
        let arrows = ARROWS.iter().filter(|(button, _)| is_held(&[*button]));
        let arrows: Vec2 = arrows.map(|(_, way)| *way).sum();
        // Walking slower than a walk is for a stick that isn't pushed far.
        let stick = (go / RUNS).clamp_length_max(1.0);
        Self {
            controls: Controls {
                go: (stick + arrows).clamp_length_max(1.0),
                run: go.length() > RUNS || is_held(&RUN),
                jump: pressed(&[Button::South]),
                punch: pressed(&PUNCH),
            },
            // Small turns are for aiming.
            look: look * look.length() * TURN,
            pause: pressed(&[Button::Start]),
            yes: pressed(&[Button::South]),
        }
    }

    /// How far to turn the view in `passed`, for [`Play::look`](rndr_motion::Play::look).
    pub fn turn(&self, passed: Duration) -> Vec2 {
        Vec2::new(-self.look.x, -self.look.y) * passed.as_secs_f32()
    }

    /// Whether anyone does anything with it.
    pub fn is_used(&self) -> bool {
        *self != Self::default()
    }
}

/// A stick that is let go never quite goes back to the middle.
fn past_rest(stick: Vec2) -> Vec2 {
    let far = stick.length();
    let past = ((far - REST) / (1.0 - REST)).clamp(0.0, 1.0);
    stick / far.max(REST) * past
}

/// Use `source` from now on.
#[cfg(all(test, feature = "editor"))]
pub(crate) fn plug_in(world: &mut World, source: Box<dyn Source>) {
    world.insert_local(Pad {
        source: Some(source),
        opened: true,
        ..Pad::default()
    });
}

/// Take in what the gamepad did. It is looked for once it is `needed`.
pub(crate) fn listen(world: &mut World, needed: bool) {
    // A script has no window, and nobody in front of it.
    let has_window = world.resource::<WindowConfig>().is_some();
    let mut pad = world
        .local_mut::<Pad>()
        .map(std::mem::take)
        .unwrap_or_default();
    for focus in events::<WindowFocus>(world) {
        pad.away = matches!(focus, WindowFocus::Blurred);
    }
    if needed && has_window && !pad.opened {
        pad.opened = true;
        pad.source = Gilrs::new().ok().map(|all| Box::new(Real(all)) as _);
    }
    let reading = pad.source.as_mut().and_then(|source| source.read());
    let reading = reading.map(|r| if pad.away { Reading::default() } else { r });
    pad.now = reading.map(|reading| Asked::new(&reading));
    world.insert_local(pad);
}

/// What the gamepad asks for now. `None` is no gamepad.
pub(crate) fn asked(world: &World) -> Option<Asked> {
    world.local::<Pad>()?.now
}

#[cfg(all(test, feature = "editor"))]
mod tests {
    use std::sync::{Arc, Mutex};

    use rndr_core::{send, take_window_actions, Color};
    use rndr_kit::Harness;
    use rndr_motion::glam::Vec3;
    use rndr_motion::{Object, Project};

    use super::*;
    use crate::{Act, Editor, Player};

    /// A gamepad to push buttons on. Presses are seen once.
    #[derive(Clone, Default)]
    struct Pretend(Arc<Mutex<Option<Reading>>>);

    impl Source for Pretend {
        fn read(&mut self) -> Option<Reading> {
            let mut now = self.0.lock().unwrap();
            let seen = now.clone();
            if let Some(now) = &mut *now {
                now.pressed.clear();
            }
            seen
        }
    }

    impl Pretend {
        fn sticks(&self, go: Vec2, look: Vec2) {
            self.0.lock().unwrap().get_or_insert_default().sticks = [go, look];
        }
        fn press(&self, button: Button) {
            let mut now = self.0.lock().unwrap();
            now.get_or_insert_default().pressed.push(button);
        }
    }

    fn start() -> (Harness<Player>, Pretend) {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let player = Player::read("Run", Ok(project.document().to_json()));
        let mut ui = Harness::build(player, (1280.0, 800.0), |_| {});
        Player::install(ui.app());
        let pad = Pretend::default();
        plug_in(ui.app().world_mut(), Box::new(pad.clone()));
        ui.frame();
        (ui, pad)
    }

    fn hero(ui: &mut Harness<Player>) -> Vec3 {
        ui.screen().shown().lock().unwrap().cubes[0].position
    }

    fn texts(ui: &mut Harness<Player>) -> String {
        let texts = rndr_paint::frame(ui.app()).texts();
        texts.into_iter().map(|t| t.text).collect()
    }

    /// What the pause says about how to play.
    fn told(ui: &mut Harness<Player>) -> String {
        let world = ui.app().world();
        let keys = rndr_kit::entity::<crate::player::Pause>(world, "keys").unwrap();
        world
            .get::<rndr_core::Label>(keys)
            .unwrap()
            .text
            .to_string()
    }

    /// How far it goes in a second.
    fn goes(ui: &mut Harness<Player>, pad: &Pretend, stick: Vec2) -> f32 {
        pad.sticks(stick, Vec2::ZERO);
        ui.wait(500);
        let from = hero(ui);
        ui.wait(1000);
        let went = hero(ui).distance(from);
        pad.sticks(Vec2::ZERO, Vec2::ZERO);
        ui.wait(500);
        went
    }

    #[test]
    fn the_stick_walks_and_runs_as_far_as_it_is_pushed() {
        let (mut ui, pad) = start();
        assert!(texts(&mut ui).contains("WASD"));
        let [rests, slow, walks, runs] =
            [0.1, 0.45, 0.8, 1.0].map(|far| goes(&mut ui, &pad, Vec2::Y * far));
        assert_eq!(rests, 0.0, "a stick is never quite in the middle");
        assert!(0.2 < slow && slow * 1.5 < walks && walks * 1.5 < runs);
        let side = goes(&mut ui, &pad, Vec2::X);
        assert!((side - runs).abs() < 0.3, "{side} {runs}");
    }

    #[test]
    fn buttons_jump_and_the_other_stick_looks() {
        let (mut ui, pad) = start();
        let camera = |ui: &mut Harness<Player>| ui.screen().shown().lock().unwrap().camera;
        let before = camera(&mut ui).yaw;
        pad.sticks(Vec2::ZERO, Vec2::X);
        ui.wait(500);
        let right = camera(&mut ui).yaw - before;
        pad.sticks(Vec2::ZERO, Vec2::ZERO);
        let from = hero(&mut ui).y;
        pad.press(Button::South);
        ui.wait(250);
        assert!(hero(&mut ui).y > from + 0.5);
        // As dragging to the left does, which turns the world to the left.
        assert!(right < -1.0, "{right}");
    }

    #[test]
    fn start_pauses_and_goes_on() {
        let (mut ui, pad) = start();
        pad.sticks(Vec2::ZERO, Vec2::ZERO);
        ui.frame();
        assert!(texts(&mut ui).contains("Left stick"), "it is there");
        for by in [Button::Start, Button::South] {
            pad.press(Button::Start);
            ui.wait(100);
            assert!(ui.screen().is_paused());
            assert!(told(&mut ui).contains("Right stick to look"));
            pad.press(by);
            ui.wait(100);
            assert!(!ui.screen().is_paused());
            assert!(hero(&mut ui).y < 0.6, "that wasn't a jump");
        }
        assert!(take_window_actions(ui.app().world_mut()).is_empty());
        // Whoever has the keyboard is told about that.
        ui.key("w").unwrap();
        ui.key("escape").unwrap();
        assert!(told(&mut ui).contains("WASD"));
    }

    #[test]
    fn it_does_nothing_in_another_window() {
        let (mut ui, pad) = start();
        send(ui.app().world_mut(), WindowFocus::Blurred);
        ui.frame();
        assert_eq!(goes(&mut ui, &pad, Vec2::Y), 0.0);
        send(ui.app().world_mut(), WindowFocus::Focused);
        ui.frame();
        assert!(goes(&mut ui, &pad, Vec2::Y) > 0.5);
    }

    #[test]
    fn it_plays_in_the_editor_and_only_in_play_mode() {
        let mut ui = Harness::build(Editor::default(), (1240.0, 780.0), |_| {});
        crate::install(ui.app());
        let pad = Pretend::default();
        plug_in(ui.app().world_mut(), Box::new(pad.clone()));
        pad.sticks(Vec2::Y, Vec2::ZERO);
        let hero = |ui: &mut Harness<Editor>| ui.screen().shown().lock().unwrap().cubes[0].position;
        ui.frame();
        let from = hero(&mut ui);
        ui.wait(300);
        assert_eq!(hero(&mut ui), from);
        rndr_kit::update(ui.app().world_mut(), |e: &mut Editor| e.act(Act::PlayMode));
        ui.wait(500);
        assert!(hero(&mut ui).distance(from) > 0.3);
        pad.press(Button::Start);
        ui.wait(100);
        assert!(!ui.screen().is_in_play_mode());
    }
}
