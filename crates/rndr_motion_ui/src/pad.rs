//! Playing with gamepads.
//!
//! The left stick goes, and runs when it is pushed all the way. The right one looks
//! around. Buttons are called by where they are, since each maker has other names for
//! them: the lowest one jumps, and the left one punches. What each of them does is up to
//! [`Actions`](crate::input::Actions).

use std::time::Duration;

use gilrs::{Axis, EventType, Gilrs};
use rndr_core::{events, WindowConfig, WindowFocus, World};
use rndr_motion::glam::Vec2;

pub use gilrs::Button as PadButton;

/// How far a stick is moved before it counts, and before it runs.
const REST: f32 = 0.15;
const RUNS: f32 = 0.8;
/// Radians a second that the view turns by, to the side and up or down.
const TURN: Vec2 = Vec2::new(3.2, 1.9);

/// What one gamepad did since the last time.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reading {
    /// The left stick and the right one, to the right along X and up along Y.
    pub sticks: [Vec2; 2],
    /// Buttons that are down.
    pub held: Vec<PadButton>,
    /// Buttons that went down, even when they are up again.
    pub pressed: Vec<PadButton>,
}

/// Where readings come from, one for each gamepad.
pub(crate) trait Source {
    fn read(&mut self) -> Vec<Reading>;
}

/// Those of this computer, or the browser's.
struct Real(Gilrs);

impl Source for Real {
    fn read(&mut self) -> Vec<Reading> {
        let mut pressed = Vec::new();
        while let Some(event) = self.0.next_event() {
            if let EventType::ButtonPressed(button, _) = event.event {
                pressed.push((event.id, button));
            }
        }
        let read = |(id, pad): (gilrs::GamepadId, gilrs::Gamepad<'_>)| {
            let sticks = [
                [Axis::LeftStickX, Axis::LeftStickY],
                [Axis::RightStickX, Axis::RightStickY],
            ];
            let own = pressed.iter().filter(|(by, _)| *by == id);
            Reading {
                sticks: sticks.map(|axes| Vec2::from(axes.map(|axis| pad.value(axis)))),
                held: ALL.into_iter().filter(|b| pad.is_pressed(*b)).collect(),
                pressed: own.map(|(_, button)| *button).collect(),
            }
        };
        self.0.gamepads().map(read).collect()
    }
}

/// Every button there is a name for.
const ALL: [PadButton; 16] = [
    PadButton::South,
    PadButton::East,
    PadButton::West,
    PadButton::North,
    PadButton::LeftTrigger,
    PadButton::RightTrigger,
    PadButton::LeftTrigger2,
    PadButton::RightTrigger2,
    PadButton::LeftThumb,
    PadButton::RightThumb,
    PadButton::DPadUp,
    PadButton::DPadDown,
    PadButton::DPadLeft,
    PadButton::DPadRight,
    PadButton::Select,
    PadButton::Start,
];

/// What is on a button, where there is little room.
pub(crate) fn short(button: PadButton) -> &'static str {
    match button {
        PadButton::South => "A",
        PadButton::East => "B",
        PadButton::West => "X",
        PadButton::North => "Y",
        PadButton::LeftTrigger => "LB",
        PadButton::RightTrigger => "RB",
        PadButton::LeftTrigger2 => "LT",
        PadButton::RightTrigger2 => "RT",
        PadButton::LeftThumb => "LS",
        PadButton::RightThumb => "RS",
        button => name(button),
    }
}

/// What is on a button, for people.
pub(crate) fn name(button: PadButton) -> &'static str {
    match button {
        PadButton::South => "A or Cross",
        PadButton::East => "B or Circle",
        PadButton::West => "X or Square",
        PadButton::North => "Y or Triangle",
        PadButton::LeftTrigger => "Left bumper",
        PadButton::RightTrigger => "Right bumper",
        PadButton::LeftTrigger2 => "Left trigger",
        PadButton::RightTrigger2 => "Right trigger",
        PadButton::LeftThumb => "Left stick",
        PadButton::RightThumb => "Right stick",
        PadButton::DPadUp => "Up",
        PadButton::DPadDown => "Down",
        PadButton::DPadLeft => "Left",
        PadButton::DPadRight => "Right",
        PadButton::Select => "Select",
        PadButton::Start => "Start",
        _ => "A button",
    }
}

/// The gamepads, and what they did in this frame.
#[derive(Default)]
struct Pads {
    /// None before one is needed, and when the system has no such thing.
    source: Option<Box<dyn Source>>,
    opened: bool,
    /// Window currently holds focus and was not interrupted by a focus transition this poll.
    focused: bool,
    interrupted: bool,
    /// Another window is in front, and has them.
    away: bool,
    now: Vec<Reading>,
    /// Which way a stick was held in a menu, which moves on once each time.
    leaned: i32,
    menu: Menu,
}

/// What any of them does that isn't playing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Menu {
    /// There is one.
    pub is_there: bool,
    /// Someone does something with one.
    pub is_used: bool,
    /// Radians a second to turn the view by.
    look: Vec2,
    /// Start was pressed.
    pub pause: bool,
    /// The button that says yes was pressed.
    pub yes: bool,
    /// To the next choice, or back with -1.
    pub moves: i32,
}

impl Menu {
    /// How far to turn the view in `passed`, for [`Play::look`](rndr_motion::Play::look).
    pub fn turn(&self, passed: Duration) -> Vec2 {
        Vec2::new(-self.look.x, -self.look.y) * passed.as_secs_f32()
    }
}

impl Reading {
    /// Where the left stick goes, and whether that is far enough to run.
    pub fn goes(&self) -> (Vec2, bool) {
        let go = past_rest(self.sticks[0]);
        // Walking slower than a walk is for a stick that isn't pushed far.
        ((go / RUNS).clamp_length_max(1.0), go.length() > RUNS)
    }

    fn is_used(&self) -> bool {
        let sticks = self.sticks.map(past_rest);
        sticks != [Vec2::ZERO; 2] || !self.held.is_empty() || !self.pressed.is_empty()
    }
}

impl Pads {
    fn menu(&mut self) -> Menu {
        let pressed = |wanted: &[PadButton]| {
            let mut all = self.now.iter().flat_map(|reading| &reading.pressed);
            all.any(|button| wanted.contains(button))
        };
        let looks = self.now.iter().map(|reading| {
            let look = past_rest(reading.sticks[1]);
            // Small turns are for aiming.
            look * look.length() * TURN
        });
        let leans = self.now.iter().map(|reading| reading.sticks[0]);
        let leans = leans.map(|stick| {
            if stick.x.abs() > stick.y.abs() {
                stick.x
            } else {
                -stick.y
            }
        });
        let lean: f32 = leans.sum();
        let lean = if lean.abs() < 0.5 {
            0
        } else {
            lean.signum() as i32
        };
        let moves = if lean == self.leaned { 0 } else { lean };
        let menu = Menu {
            is_there: !self.now.is_empty(),
            is_used: self.now.iter().any(Reading::is_used),
            look: looks.sum(),
            pause: pressed(&[PadButton::Start]),
            yes: pressed(&[PadButton::South]),
            moves: moves + i32::from(pressed(&[PadButton::DPadDown, PadButton::DPadRight]))
                - i32::from(pressed(&[PadButton::DPadUp, PadButton::DPadLeft])),
        };
        self.leaned = lean;
        menu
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
    world.insert_local(Pads {
        source: Some(source),
        opened: true,
        ..Pads::default()
    });
}

/// Take in what gamepads did. They are looked for once they are `needed`.
pub(crate) fn listen(world: &mut World, needed: bool) {
    // A script has no window, and nobody in front of it.
    let has_window = world.resource::<WindowConfig>().is_some();
    let mut pad = world
        .local_mut::<Pads>()
        .map(std::mem::take)
        .unwrap_or_default();
    pad.interrupted = false;
    for focus in events::<WindowFocus>(world) {
        pad.interrupted = true;
        pad.focused = matches!(focus, WindowFocus::Focused);
        pad.away = matches!(focus, WindowFocus::Blurred);
    }
    if needed && has_window && !pad.opened {
        pad.opened = true;
        pad.source = Gilrs::new().ok().map(|all| Box::new(Real(all)) as _);
    }
    let readings = pad.source.as_mut().map(|source| source.read());
    pad.now = readings.unwrap_or_default();
    if pad.away {
        pad.now.fill(Reading::default());
    }
    pad.menu = pad.menu();
    world.insert_local(pad);
}

/// Whether the window is focused and was not interrupted by a focus event during this poll.
pub(crate) fn focused(world: &World) -> bool {
    world
        .local::<Pads>()
        .is_some_and(|p| p.focused && !p.interrupted)
}

/// What each gamepad does now.
pub(crate) fn all(world: &World) -> &[Reading] {
    world.local::<Pads>().map_or(&[], |pads| &pads.now)
}

/// What they do that isn't playing.
pub(crate) fn menu(world: &World) -> Menu {
    world
        .local::<Pads>()
        .map_or(Menu::default(), |pads| pads.menu)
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
    struct Pretend(Arc<Mutex<Vec<Reading>>>);

    impl Source for Pretend {
        fn read(&mut self) -> Vec<Reading> {
            let mut now = self.0.lock().unwrap();
            let seen = now.clone();
            for now in &mut *now {
                now.pressed.clear();
            }
            seen
        }
    }

    impl Pretend {
        /// Do something with one of them, which is there from then on.
        fn of(&self, at: usize, does: impl FnOnce(&mut Reading)) {
            let mut now = self.0.lock().unwrap();
            let count = now.len().max(at + 1);
            now.resize_with(count, Reading::default);
            does(&mut now[at]);
        }
        fn sticks(&self, go: Vec2, look: Vec2) {
            self.of(0, |pad| pad.sticks = [go, look]);
        }
        fn press(&self, button: PadButton) {
            self.of(0, |pad| pad.pressed.push(button));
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
        let keys = rndr_kit::entity::<crate::player::Pause>(world, "keys/0").unwrap();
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
        pad.press(PadButton::South);
        ui.wait(250);
        assert!(hero(&mut ui).y > from + 0.5);
        // As dragging to the left does, which turns the world to the left.
        assert!(right < -1.0, "{right}");
    }

    #[test]
    fn gamepads_go_to_the_last_players_and_buttons_can_be_given_away() {
        let mut project = Project::default();
        for (name, x) in [("Ann", 1.0), ("Bo", -1.0)] {
            let mut cube = Object::cube(name, Color::WHITE).at(Vec3::new(x, 0.5, 0.0));
            cube.role = rndr_motion::Role::Hero;
            project.add(cube).unwrap();
        }
        let who = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&who);
        let player = Player::new("Two", project.document(), None)
            .action("kick", [], PadButton::West)
            .on_press("kick", move |_, who| seen.lock().unwrap().push(who.0));
        let mut ui = Harness::build(player, (1280.0, 800.0), |_| {});
        Player::install(ui.app());
        let pad = Pretend::default();
        plug_in(ui.app().world_mut(), Box::new(pad.clone()));
        let places = |ui: &mut Harness<Player>| {
            let shown = ui.screen().shown();
            let cubes = &shown.lock().unwrap().cubes;
            [cubes[0].position, cubes[1].position]
        };
        let from = places(&mut ui);
        let went = |ui: &mut Harness<Player>, from: [Vec3; 2]| {
            let now = places(ui);
            [0, 1].map(|at| now[at].distance(from[at]) > 0.4)
        };
        // One goes to the second, and leaves the keys to the first.
        pad.sticks(Vec2::Y, Vec2::ZERO);
        pad.press(PadButton::West);
        ui.wait(600);
        assert_eq!(went(&mut ui, from), [false, true]);
        assert_eq!(*who.lock().unwrap(), [2]);
        // With two, each has their own.
        pad.sticks(Vec2::ZERO, Vec2::ZERO);
        pad.of(1, |_| ());
        ui.wait(500);
        let from = places(&mut ui);
        pad.sticks(Vec2::Y, Vec2::ZERO);
        pad.press(PadButton::West);
        ui.wait(600);
        assert_eq!(went(&mut ui, from), [true, false]);
        assert_eq!(*who.lock().unwrap(), [2, 1]);
    }

    #[test]
    fn start_pauses_and_goes_on() {
        let (mut ui, pad) = start();
        pad.sticks(Vec2::ZERO, Vec2::ZERO);
        ui.frame();
        assert!(texts(&mut ui).contains("Left stick"), "it is there");
        for by in [PadButton::Start, PadButton::South] {
            pad.press(PadButton::Start);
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
    fn answering_a_question_isnt_a_jump() {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let player = Player::new("Ask", project.document(), None)
            .on_start(|game| game.ask("Ready?", &["Yes", "No"]));
        let mut ui = Harness::build(player, (1280.0, 800.0), |_| {});
        Player::install(ui.app());
        let pad = Pretend::default();
        plug_in(ui.app().world_mut(), Box::new(pad.clone()));
        ui.wait(100);
        let asks = |ui: &Harness<Player>| ui.screen().game().unwrap().question().is_some();
        assert!(asks(&ui));
        pad.press(PadButton::South);
        ui.wait(250);
        assert!(!asks(&ui) && hero(&mut ui).y < 0.6);
        pad.press(PadButton::South);
        ui.wait(250);
        assert!(hero(&mut ui).y > 1.0, "now it is one");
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
        pad.press(PadButton::Start);
        ui.wait(100);
        assert!(!ui.screen().is_in_play_mode());
    }
}
