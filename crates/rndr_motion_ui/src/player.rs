//! A game on its own, in a window without the editor.

#[cfg(feature = "editor")]
use std::path::Path;
use std::time::Duration;

use rndr_core::{
    request_window_action, App, HeldKeys, Input, LogicalKey, NamedKey, Schedule, Time,
    WindowAction, World,
};
use rndr_kit::{view, PointerEvent, Shell, UiConsumer, View};
use rndr_motion::glam::Vec2;
use rndr_motion::{Controls, Document, ObjectId, SharedScene, Viewport};
use rndr_ui::{apply_theme_bridge, Dialog, OverlayHandle};
use serde::Deserialize;

use crate::game::{self, Game};
use crate::hud;
#[cfg(feature = "editor")]
use crate::pack;
use crate::pad;
use crate::playback::Voice;
use crate::speakers::Speakers;
use crate::{style, theme};

/// A page in a browser is for the browser to close.
const CAN_QUIT: bool = !cfg!(target_arch = "wasm32");
const PAUSED: &str = "Paused";
/// Shown until the player goes somewhere.
const HINTS: [&str; 2] = [
    "WASD or arrows to move  ·  Shift to run  ·  Space to jump  ·  F or click to punch  ·  Drag to look  ·  Esc to pause",
    "Left stick to move, all the way to run  ·  A or ✕ to jump  ·  X or □ to punch  ·  Right stick to look  ·  Start to pause",
];

/// What [`Document::from_json`] leaves out of the file of a game.
#[derive(Deserialize)]
struct Extra {
    play_as: Option<ObjectId>,
}

/// The scene in the file of a game, and who is played.
pub(crate) fn read(text: &str) -> Result<(Document, Option<ObjectId>), String> {
    let document = Document::from_json(text)?;
    let extra: Extra = serde_json::from_str(text).map_err(|e| e.to_string())?;
    Ok((document, extra.play_as))
}

/// The screen of a game that was exported.
pub struct Player {
    title: String,
    /// Or why there is none.
    game: Result<Game, String>,
    paused: bool,
    /// The player knows how to move.
    moved: bool,
    quitting: bool,
    shown: SharedScene,
    /// Silent until there is a window.
    voice: Voice,
    /// It has one, and waits for the first key or click where that is needed.
    silent: bool,
}

/// What can happen in a [`Player`].
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerAct {
    /// The pointer in the picture.
    Look(PointerEvent),
    /// Play again from the start, once the game is won or lost.
    Again,
    /// Close the window.
    Quit,
}

impl Player {
    /// The game that this program is a copy for, when **Export game** made it. An
    /// app with an [`Editor`](crate::Editor) shows this first, or its exported games
    /// would open the editor.
    #[cfg(feature = "editor")]
    pub fn here() -> Option<Self> {
        let program = std::env::current_exe().ok()?;
        let program = program.canonicalize().unwrap_or(program);
        let game = pack::game_of(&program)?;
        Some(Self::open(pack::title(&program), &game))
    }

    /// The game in the file at `path`. One that can't be read says so on screen.
    #[cfg(feature = "editor")]
    pub fn open(title: impl Into<String>, path: &Path) -> Self {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string());
        Self::read(title, text)
    }

    /// The game in a file with this `text`.
    pub fn read(title: impl Into<String>, text: Result<String, String>) -> Self {
        let game = text.and_then(|text| {
            let (document, player) = read(&text)?;
            Game::new(&document, player, 0.0).ok_or_else(|| "nobody is in it".into())
        });
        let player = Self {
            title: title.into(),
            game,
            paused: false,
            moved: false,
            quitting: false,
            shown: SharedScene::default(),
            voice: Voice::default(),
            silent: false,
        };
        player.show();
        player
    }

    /// The game's window, for [`Shell::run`].
    pub fn shell(self) -> Shell<Self> {
        let viewport = Viewport::new(self.shown());
        let title = self.title.clone();
        let player = Self {
            silent: true,
            ..self
        };
        Shell::new(player)
            .title(title)
            .size(1280.0, 800.0)
            .setup(move |app| {
                crate::add_viewport(app, viewport);
                Self::install(app);
            })
    }

    /// The theme, the keys and the pause, for an app that mounted a [`Player`]
    /// itself. It also needs a viewport at [`VIEWPORT_EFFECT`](crate::VIEWPORT_EFFECT).
    pub fn install(app: &mut App) {
        let world = app.world_mut();
        apply_theme_bridge(world, theme());
        world.insert_resource(HeldKeys::default());
        app.add_system_front(Schedule::Input, look);
        app.add_system(Schedule::Update, step);
        app.add_system(Schedule::PostUpdate, |world| {
            hud::lay_over::<Self>(world, "hud");
        });
        let world = app.world_mut();
        let Some(screen) = rndr_kit::entity::<Self>(world, "") else {
            return;
        };
        let Ok(dialog) = Dialog::new(world, screen, PAUSED) else {
            return;
        };
        world.insert_local(Pausing(dialog));
        rndr_kit::mount(app, dialog.root, Pause::default());
    }

    /// The scene on screen, for a [`Viewport`].
    pub fn shown(&self) -> SharedScene {
        SharedScene::clone(&self.shown)
    }

    /// Whether the game waits for Resume.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Why the game can't be played.
    pub fn trouble(&self) -> Option<&str> {
        self.game.as_ref().err().map(String::as_str)
    }

    fn show(&self) {
        if let Ok(game) = &self.game {
            // The scene is plain data, so a panic elsewhere can't leave it broken.
            *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = game.scene();
        }
    }

    #[view]
    fn game_screen(&self, game: &Game) -> View<PlayerAct> {
        Column {
            height: Fill,
            align: Stretch,
            instant: true,
            viewport: game::viewport(
                &self.title,
                // Frames go on for a gamepad, which can't wake the window.
                !self.paused || game.has_pad(),
                if self.moved {
                    ""
                } else {
                    HINTS[usize::from(game.is_by_pad())]
                },
                PlayerAct::Look,
            ),
            hud: game.hud().view(PlayerAct::Again),
        }
    }

    #[view]
    fn trouble_screen(&self, why: &str) -> View<PlayerAct> {
        Column {
            height: Fill,
            align: Center,
            justify: Center,
            style: Style { fill: Canvas },
            told: Column {
                width: 460,
                gap: style::PANEL,
                title: Text("{self.title} can't be opened", role = Title),
                what: Text(
                    "A part of the game is missing or damaged. If it came in a zip file, unpack all of it first. If it did already, get it again from where you got it.",
                    role = Secondary,
                ),
                why: Text(why, role = Caption),
                quit: if CAN_QUIT {
                    Button("Quit", variant = Primary, on_press = Quit)
                },
            },
        }
    }
}

impl UiConsumer for Player {
    type Action = PlayerAct;

    fn view(&self) -> View<PlayerAct> {
        match &self.game {
            Ok(game) => self.game_screen(game),
            Err(why) => self.trouble_screen(why),
        }
    }

    fn handle(&mut self, act: PlayerAct) {
        match (act, &mut self.game) {
            (PlayerAct::Look(event), Ok(game)) if !self.paused => {
                game.turn(event);
                self.show();
            }
            (PlayerAct::Again, Ok(game)) if !self.paused => {
                game.again();
                self.show();
            }
            (PlayerAct::Look(_) | PlayerAct::Again, _) => {}
            // `step` can reach the window.
            (PlayerAct::Quit, _) => self.quitting = true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Resume,
    Quit,
}

/// What shows while the game is paused, and the answer until [`step`] takes it.
#[derive(Default)]
pub(crate) struct Pause {
    answer: Option<Answer>,
    /// How to play.
    keys: &'static str,
}

impl UiConsumer for Pause {
    type Action = Answer;

    #[view]
    fn view(&self) -> View<Answer> {
        Column {
            gap: style::PANEL,
            instant: true,
            title: Text(PAUSED, role = Title),
            keys: Text(self.keys, role = Secondary),
            answers: Row {
                gap: style::BAR,
                resume: Button("Resume", variant = Primary, on_press = Resume),
                quit: if CAN_QUIT {
                    Button("Quit", on_press = Quit)
                },
            },
        }
    }

    fn handle(&mut self, answer: Answer) {
        self.answer = Some(answer);
    }
}

struct Pausing(OverlayHandle);

/// Whether Escape went down since the last step while the game went on.
struct Escape(bool);

/// Take in the presses of this frame, before a button gets them.
fn look(world: &mut World) {
    game::listen(world);
    hud::listen(world);
    let playable = rndr_kit::screen::<Player>(world).is_some_and(|player| player.game.is_ok());
    pad::listen(world, playable);
    let playing = rndr_kit::screen::<Player>(world).is_some_and(|player| !player.paused);
    let escape = LogicalKey::Named(NamedKey::Escape);
    let mut pressed = false;
    if let Some(input) = world.resource_mut::<Input>().filter(|_| playing) {
        // The dialog that it opens would take it too, and close again.
        input.keys.retain(|key| {
            let down = key.logical == escape && !key.released;
            pressed |= down && !key.repeat;
            !down
        });
    }
    world.insert_local(Escape(pressed));
}

fn step(world: &mut World) {
    let Some(player) = rndr_kit::screen::<Player>(world) else {
        return;
    };
    let (paused, playable) = (player.paused, player.game.is_ok());
    let keys = player.game.as_ref().map_or("", Game::keys);
    let over = player.game.as_ref().is_ok_and(|game| game.hud().is_over());
    if player.quitting {
        return request_window_action(world, WindowAction::Close);
    }
    if !playable {
        return;
    }
    let dialog = world.local::<Pausing>().map(|pausing| pausing.0);
    let pad = pad::asked(world);
    if let Some(dialog) = dialog.filter(|_| paused) {
        return wait(world, dialog, pad.is_some_and(|pad| pad.pause || pad.yes));
    }
    let start = pad.is_some_and(|pad| pad.pause);
    let escape = world.local::<Escape>().is_some_and(|escape| escape.0) || start && !over;
    if let Some(dialog) = dialog.filter(|_| escape) {
        let resume = rndr_kit::entity::<Pause>(world, "answers/resume");
        rndr_kit::update(world, |pause: &mut Pause| pause.keys = keys);
        if dialog.open(world, resume).is_ok() {
            rndr_kit::update(world, |player: &mut Player| {
                player.paused = true;
                player.voice.pause();
            });
            return;
        }
    }
    let clicked = world
        .resource::<Input>()
        .is_some_and(|i| i.pointer.released);
    let controls = game::take_keys(world);
    let again = hud::is_enter(world) || start;
    let passed = world.resource::<Time>().map_or(Duration::ZERO, |t| t.delta);
    let may_play = !cfg!(target_arch = "wasm32") || controls != Controls::default() || clicked;
    rndr_kit::update(world, |player: &mut Player| {
        if let Ok(game) = &mut player.game {
            if again {
                game.again();
            }
            game.step(passed.min(game::LONGEST), controls, pad);
            if player.silent && may_play {
                player.voice = Voice::new(Box::new(Speakers));
                player.silent = false;
            }
            player.voice.play_along(game.play());
            player.moved |=
                controls.go != Vec2::ZERO || pad.is_some_and(|pad| pad.controls.go != Vec2::ZERO);
            player.show();
        }
    });
}

/// Do what was answered while the game is paused. Escape hides the dialog by itself, and
/// a gamepad `resumes` without it.
fn wait(world: &mut World, dialog: OverlayHandle, resumes: bool) {
    let answered = rndr_kit::screen::<Pause>(world).is_some_and(|pause| pause.answer.is_some());
    let answer = answered
        .then(|| rndr_kit::update(world, |pause: &mut Pause| pause.answer.take()))
        .and_then(Option::flatten);
    match answer {
        Some(Answer::Quit) => request_window_action(world, WindowAction::Close),
        None if dialog.is_open(world) && !resumes => {}
        Some(Answer::Resume) | None => {
            // Fails only when the dialog is gone, and then there is nothing to hide.
            let _ = dialog.close(world);
            rndr_kit::update(world, |player: &mut Player| player.paused = false);
        }
    }
}
