//! Play mode: walking around in the scene.

use std::time::Duration;

use rndr_core::{Focus, HeldKeys, Input, KeyCode, LogicalKey, NamedKey, World};
use rndr_kit::{view, PointerEvent, PointerKind, View};
use rndr_motion::glam::Vec2;
use rndr_motion::{Controls, Object, Play};

use crate::editor::{Act, Editor, ORBIT};
use crate::hud::{self, Hud};
use crate::{close, style, VIEWPORT_EFFECT};

/// Play mode, while it is on.
pub(crate) struct Game {
    play: Play,
    hud: Hud,
    /// Where the pointer was last, while the view is being turned.
    turning: Option<[f32; 2]>,
}

/// Whether Space went down since the last step.
#[derive(Default)]
pub(crate) struct Jump(bool);

/// Take in the presses of this frame, before a button gets them.
pub(crate) fn listen(world: &mut World) {
    let space = [
        LogicalKey::Named(NamedKey::Space),
        LogicalKey::Character(' '),
    ];
    let jump = world.resource::<Input>().is_some_and(|input| {
        let mut keys = input.keys.iter();
        keys.any(|key| space.contains(&key.logical) && !key.repeat && !key.released)
    });
    world.insert_local(Jump(jump));
}

/// What the keys that are down ask for. W, A, S and D are places on the keyboard.
fn controls(world: &World) -> Controls {
    let (Some(input), Some(held)) = (world.resource::<Input>(), world.resource::<HeldKeys>())
    else {
        return Controls::default();
    };
    let on = |letter, arrow| {
        // With Ctrl it is a shortcut.
        let held = held.contains(KeyCode::Letter(letter)) && !input.ctrl || held.contains(arrow);
        f32::from(u8::from(held))
    };
    let right = on('d', KeyCode::ArrowRight) - on('a', KeyCode::ArrowLeft);
    let ahead = on('w', KeyCode::ArrowUp) - on('s', KeyCode::ArrowDown);
    Controls {
        go: Vec2::new(right, ahead),
        run: input.shift,
        jump: world.local::<Jump>().is_some_and(|jump| jump.0),
    }
}

/// Go on with play mode when it is on, and leave only the shortcuts it has.
pub(crate) fn step(world: &mut World, passed: Duration, acts: &mut Vec<Act>) {
    if !rndr_kit::screen::<Editor>(world).is_some_and(Editor::is_in_play_mode) {
        return;
    }
    acts.retain(|act| matches!(act, Act::Cancel | Act::Save));
    if close::is_asking(world) {
        return;
    }
    // Space is for jumping, not for a button. Without its focus a click in progress
    // would be called off.
    let focused = world
        .resource::<Focus>()
        .is_some_and(|f| f.entity.is_some());
    let clicking = world.resource::<Input>().is_some_and(|i| i.pointer.down);
    if focused && !clicking {
        world.insert_resource(Focus { entity: None });
    }
    let controls = controls(world);
    if hud::is_enter(world) {
        acts.push(Act::PlayAgain);
    }
    rndr_kit::update(world, |editor: &mut Editor| {
        editor.go_on(passed, controls);
    });
}

impl Editor {
    /// Whether play mode is on.
    pub fn is_in_play_mode(&self) -> bool {
        self.game.is_some()
    }

    /// Walk around as the selected character, or as the first one.
    pub(crate) fn start_game(&mut self) {
        self.pause();
        let picked = self.object().map(Object::id);
        let Some(play) = Play::new(self.document(), picked, self.frame) else {
            self.status = "Add something to play as first".into();
            return;
        };
        let missing = play.missing();
        if !missing.is_empty() {
            let name = self.document().object(play.player());
            let name = name.map_or("It", |o| &o.name);
            self.status = format!(
                "{name} has no animation with {} in its name. Add one with From a file",
                missing.join(" or ")
            );
        }
        self.game = Some(Game {
            hud: Hud::new(&play),
            play,
            turning: None,
        });
    }

    /// What can be done in play mode.
    pub(crate) fn play_act(&mut self, act: Act) {
        let Some(game) = &mut self.game else {
            return;
        };
        match act {
            Act::PlayMode | Act::Cancel => {
                self.game = None;
                self.returned = true;
                self.status.clear();
                self.voice.stop();
            }
            Act::PlayAgain if game.hud.is_over() => {
                game.play.start_over();
                game.hud = Hud::new(&game.play);
            }
            Act::Save => self.save(),
            Act::Viewport(event) => game.turn(event),
            _ => {}
        }
        self.show();
    }

    fn go_on(&mut self, passed: Duration, controls: Controls) {
        if let Some(game) = &mut self.game {
            game.play.step(passed, controls);
            game.hud.follow(&game.play, passed);
            if let Some(trouble) = self.voice.trouble() {
                // Without a sound of its own, nobody waits to hear something.
                if game.play.sound().is_some() {
                    self.status = format!("Can't play the sound: {trouble}");
                }
            }
            self.voice.play_along(&game.play);
            self.show();
        }
    }

    #[view]
    pub(crate) fn play_screen(&self) -> View<Act> {
        Column {
            height: Fill,
            align: Stretch,
            instant: true,
            style: Style { fill: Canvas },
            bar: Row {
                gap: style::PANEL,
                padding: style::BAR,
                align: Center,
                style: Style { fill: Navigation },
                stop: Button("Stop", on_press = PlayMode),
                keys: Text(
                    "WASD or arrows to move  ·  Shift to run  ·  Space to jump  ·  Drag to look around  ·  Esc to stop",
                    role = Caption,
                ),
                status: Text(self.status(), role = Caption),
            },
            stage: Column {
                height: Fill,
                viewport: Canvas(
                    "Play mode",
                    effect = VIEWPORT_EFFECT,
                    animated = true,
                    draw = |_, _, _| {},
                    on_pointer = Viewport,
                ),
                hud: if let Some(game) = &self.game {
                    game.hud.view(Act::PlayAgain)
                },
            },
        }
    }
}

impl Game {
    pub fn scene(&self) -> rndr_motion::Scene3d {
        self.play.scene()
    }

    fn turn(&mut self, event: PointerEvent) {
        let at = event.at;
        match event.kind {
            PointerKind::Press => self.turning = Some(at),
            PointerKind::Drag => {
                if let Some(last) = self.turning.replace(at) {
                    let moved = [at[0] - last[0], at[1] - last[1]];
                    self.play.look(-moved[0] * ORBIT, moved[1] * ORBIT);
                }
            }
            PointerKind::Release => self.turning = None,
            PointerKind::Scroll([_, y]) => self.play.zoom((-y * 0.002).exp()),
            PointerKind::Hover => {}
        }
    }
}
