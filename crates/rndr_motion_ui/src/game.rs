//! Walking around in a scene: [`Game`], its keys and its view, which play mode and
//! the [`Player`](crate::Player) share, and then play mode itself.

use std::time::Duration;

use rndr_core::{
    Color, Focus, HeldKeys, Input, KeyCode, KeyEvent, LogicalKey, NamedKey, PointerButton, Rect,
    TextAlign, TextStyle, World,
};
use rndr_kit::{Canvas, IntoView, PointerEvent, PointerKind, View};
use rndr_motion::glam::Vec2;
use rndr_motion::{Controls, Document, ObjectId, Play, Scene3d};
use rndr_paint::{FillRule, Path, TextSource};
use rndr_ui::{Token, UiTheme};
#[cfg(feature = "editor")]
use {rndr_kit::view, rndr_motion::Object};

#[cfg(feature = "editor")]
use crate::editor::{Act, Editor};
#[cfg(feature = "editor")]
use crate::hud;
use crate::hud::Hud;
use crate::pad::{self, Asked};
use crate::VIEWPORT_EFFECT;
#[cfg(feature = "editor")]
use crate::{close, style};

/// Radians for each point the pointer moves.
pub(crate) const ORBIT: f32 = 0.008;

/// How to play, for people.
pub(crate) const KEYS: &str =
    "WASD or arrows to move  ·  Shift to run  ·  Space to jump  ·  F or click to punch  ·  Drag to look";

/// The most time that passes in one step. A stall shouldn't get anyone through a wall.
pub(crate) const LONGEST: Duration = Duration::from_millis(100);

#[cfg(feature = "editor")]
/// Why there is no game.
pub(crate) const NOBODY: &str = "Add something to play as first";

/// A game that is being played.
pub(crate) struct Game {
    play: Play,
    hud: Hud,
    /// Where the pointer was last, while the view is being turned.
    turning: Option<[f32; 2]>,
    /// How far it has gone since the left button went down.
    dragged: Option<f32>,
    /// A click asked for a punch since the last step.
    clicked: bool,
    /// There is a gamepad, and whether it was used after the keys were.
    pad: Option<bool>,
}

/// How many points a hand moves in a click that isn't meant to turn the view.
const SLIPS: f32 = 6.0;

/// Whether Space and F went down since the last step.
#[derive(Default)]
struct Presses {
    jump: bool,
    punch: bool,
}

/// Take in the presses of this frame, before a button gets them.
pub(crate) fn listen(world: &mut World) {
    let space = [
        LogicalKey::Named(NamedKey::Space),
        LogicalKey::Character(' '),
    ];
    let went_down = |is: &dyn Fn(&KeyEvent) -> bool| {
        world.resource::<Input>().is_some_and(|input| {
            let mut keys = input.keys.iter();
            keys.any(|key| is(key) && !key.repeat && !key.released)
        })
    };
    let presses = Presses {
        jump: went_down(&|key| space.contains(&key.logical)),
        // With Ctrl it is a shortcut.
        punch: went_down(&|key| {
            let held = key.modifiers;
            key.code == Some(KeyCode::Letter('f')) && !held.ctrl && !held.super_key
        }),
    };
    world.insert_local(presses);
}

/// What the keys ask for now. Space is for jumping then, and not for a button.
pub(crate) fn take_keys(world: &mut World) -> Controls {
    // Without its focus a click in progress would be called off.
    let clicking = world.resource::<Input>().is_some_and(|i| i.pointer.down);
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    if focus.is_some() && !clicking {
        world.insert_resource(Focus { entity: None });
    }
    controls(world)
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
    let presses = world.local::<Presses>();
    Controls {
        go: Vec2::new(right, ahead),
        run: input.shift,
        jump: presses.is_some_and(|presses| presses.jump),
        punch: presses.is_some_and(|presses| presses.punch),
    }
}

#[cfg(feature = "editor")]
/// Go on with play mode when it is on, and leave only the shortcuts it has.
pub(crate) fn step(world: &mut World, passed: Duration, acts: &mut Vec<Act>) {
    if !rndr_kit::screen::<Editor>(world).is_some_and(Editor::is_in_play_mode) {
        return;
    }
    acts.retain(|act| matches!(act, Act::Cancel | Act::Save));
    if close::is_asking(world) {
        return;
    }
    let controls = take_keys(world);
    let pad = pad::asked(world);
    let over = rndr_kit::screen::<Editor>(world)
        .and_then(|editor| editor.game.as_ref())
        .is_some_and(|game| game.hud.is_over());
    let start = pad.is_some_and(|pad| pad.pause);
    if hud::is_enter(world) || start && over {
        acts.push(Act::PlayAgain);
    } else if start {
        acts.push(Act::Cancel);
    }
    rndr_kit::update(world, |editor: &mut Editor| {
        editor.go_on(passed, controls, pad);
    });
}

#[cfg(feature = "editor")]
impl Editor {
    /// Whether play mode is on.
    pub fn is_in_play_mode(&self) -> bool {
        self.game.is_some()
    }

    /// Walk around as the selected character, or as the first one.
    pub(crate) fn start_game(&mut self) {
        self.pause();
        let picked = self.object().map(Object::id);
        let Some(game) = Game::new(self.document(), picked, self.frame) else {
            self.status = NOBODY.into();
            return;
        };
        let missing = game.play.missing();
        if !missing.is_empty() {
            let name = self.document().object(game.player());
            let name = name.map_or("It", |o| &o.name);
            self.status = format!(
                "{name} has no animation with {} in its name. Add one with From a file",
                missing.join(" or ")
            );
        }
        self.game = Some(game);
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
            Act::PlayAgain => {
                game.again();
            }
            Act::Save => self.save(),
            Act::Viewport(event) => game.turn(event),
            _ => {}
        }
        self.show();
    }

    fn go_on(&mut self, passed: Duration, controls: Controls, pad: Option<Asked>) {
        if let Some(game) = &mut self.game {
            game.step(passed, controls, pad, |_| ());
            if let Some(trouble) = self.voice.trouble() {
                // Without a sound of its own, nobody waits to hear something.
                if game.play().sound().is_some() {
                    self.status = format!("Can't play the sound: {trouble}");
                }
            }
            self.voice.play_along(game.play());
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
                    match &self.game {
                        Some(game) if game.is_by_pad() => {
                            format!("{}  ·  Start to stop", game.keys())
                        }
                        _ => format!("{KEYS}  ·  Esc to stop"),
                    },
                    role = Caption,
                ),
                status: Text(self.status(), role = Caption),
            },
            stage: Column {
                height: Fill,
                viewport: viewport("Play mode", true, "", Act::Viewport),
                hud: if let Some(game) = &self.game {
                    game.hud().view(Act::PlayAgain)
                },
            },
        }
    }
}

/// Where a [`Game`] shows, at [`VIEWPORT_EFFECT`], with a `hint` at the bottom. The
/// pointer goes to [`Game::turn`], by way of an action of the screen it is on.
pub(crate) fn viewport<A>(
    name: &str,
    moving: bool,
    hint: &'static str,
    send: impl Fn(PointerEvent) -> A + 'static,
) -> View<A> {
    let canvas = Canvas::new(name)
        .effect(VIEWPORT_EFFECT)
        .animated(moving)
        .draw(move |world, canvas, size| say(world, canvas, size, hint))
        .on_pointer(send);
    canvas.into_view()
}

impl Game {
    /// Start in `document` where things are on `frame`, as `picked` or else the
    /// first character. `None` when there is nothing to play as.
    pub fn new(document: &Document, picked: Option<ObjectId>, frame: f32) -> Option<Self> {
        let play = Play::new(document, picked, frame)?;
        Some(Self {
            hud: Hud::new(&play),
            play,
            turning: None,
            dragged: None,
            clicked: false,
            pad: None,
        })
    }

    /// Who is played.
    #[cfg(feature = "editor")]
    pub fn player(&self) -> ObjectId {
        self.play.player()
    }

    pub fn scene(&self) -> Scene3d {
        self.play.scene()
    }

    /// Go on, with what the keys and the gamepad ask for.
    /// `rules` come after that, and before it is shown.
    pub fn step(
        &mut self,
        passed: Duration,
        keys: Controls,
        pad: Option<Asked>,
        rules: impl FnOnce(&mut Play),
    ) {
        let clicked = std::mem::take(&mut self.clicked);
        self.pad = pad.map(|pad| {
            let by_keys = clicked || keys != Controls::default();
            pad.is_used() || !by_keys && self.pad.unwrap_or(true)
        });
        let pad = pad.unwrap_or_default();
        let turn = pad.turn(passed);
        if turn != Vec2::ZERO {
            self.play.look(turn.x, turn.y);
        }
        let controls = Controls {
            go: (keys.go + pad.controls.go).clamp_length_max(keys.go.length().max(1.0)),
            run: keys.run || pad.controls.run,
            jump: keys.jump || pad.controls.jump,
            punch: keys.punch || pad.controls.punch || clicked,
        };
        self.play.step(passed, controls);
        rules(&mut self.play);
        self.hud.follow(&self.play, passed);
        self.hud.by_pad(self.is_by_pad());
    }

    /// Whether it is played with a gamepad.
    pub fn is_by_pad(&self) -> bool {
        self.pad == Some(true)
    }

    /// Whether there is a gamepad.
    pub fn has_pad(&self) -> bool {
        self.pad.is_some()
    }

    /// How to play, for people.
    pub fn keys(&self) -> &'static str {
        if self.is_by_pad() {
            pad::BUTTONS
        } else {
            KEYS
        }
    }

    /// Start over, once it is won or lost.
    /// Whether it did.
    pub fn again(&mut self) -> bool {
        let over = self.hud.is_over();
        if over {
            self.play.start_over();
            self.hud = Hud::new(&self.play);
            self.hud.by_pad(self.is_by_pad());
            self.clicked = false;
        }
        over
    }

    /// For its sound.
    pub fn play(&self) -> &Play {
        &self.play
    }

    pub fn hud(&self) -> &Hud {
        &self.hud
    }

    /// Look around by dragging, zoom by scrolling, and punch by clicking.
    pub fn turn(&mut self, event: PointerEvent) {
        let at = event.at;
        match event.kind {
            PointerKind::Press => {
                self.turning = Some(at);
                self.dragged = (event.button == PointerButton::Left).then_some(0.0);
            }
            PointerKind::Drag => {
                if let Some(last) = self.turning.replace(at) {
                    let moved = [at[0] - last[0], at[1] - last[1]];
                    self.play.look(-moved[0] * ORBIT, moved[1] * ORBIT);
                    if let Some(far) = &mut self.dragged {
                        *far += moved[0].hypot(moved[1]);
                    }
                }
            }
            PointerKind::Release => {
                self.turning = None;
                self.clicked |= self.dragged.take().is_some_and(|far| far < SLIPS);
            }
            PointerKind::Scroll([_, y]) => self.play.zoom((-y * 0.002).exp()),
            PointerKind::Hover => {}
        }
    }
}

/// Say something along the bottom.
fn say(world: &World, canvas: &mut rndr_paint::Canvas, [width, height]: [f32; 2], words: &str) {
    if words.is_empty() {
        return;
    }
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let band = Rect {
        x: 0.0,
        y: height - 34.0,
        w: width,
        h: 34.0,
    };
    let shade = Color {
        a: 0.75,
        ..theme.color(Token::Canvas)
    };
    canvas.fill(Path::round_rect(band, 0.0), shade, FillRule::NonZero);
    let text = TextSource {
        text: words.into(),
        style: TextStyle {
            family: theme.ui_family.clone(),
            size: 13.0,
            align: TextAlign::Center,
            ..TextStyle::default()
        },
        spans: Vec::new(),
        max_width: width,
        origin: [0.0, band.y + 9.0],
        color: theme.color(Token::Text),
    };
    canvas.text(world, text);
}
