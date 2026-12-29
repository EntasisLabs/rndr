//! A game on its own, in a window without the editor.

use std::path::Path;
use std::time::Duration;

use rndr_core::{
    request_window_action, text_engine, App, HeldKeys, Input, KeyCode, LogicalKey, NamedKey,
    Schedule, Time, WindowAction, World,
};
use rndr_kit::{view, Cx, PointerEvent, Shell, UiConsumer, View};
use rndr_motion::glam::Vec2;
use rndr_motion::{
    Document, Happening, ObjectId, Phase, Play, PlayEvent, Question, Scene3d, SharedScene, Viewport,
};
use rndr_ui::{apply_theme_bridge, Dialog, OverlayHandle};
use serde::Deserialize;

use crate::game::{self, Game};
#[cfg(not(target_arch = "wasm32"))]
use crate::hud::design::Live;
#[cfg(feature = "editor")]
use crate::hud::design::Tried;
use crate::hud::{self, Hud, HudDesign, HudLook, Painting};
use crate::input::{self, Actions};
#[cfg(feature = "editor")]
use crate::pack;
use crate::pad::{self, PadButton};
use crate::playback::Voice;
use crate::speakers::Speakers;
use crate::style;

/// A page in a browser is for the browser to close.
const CAN_QUIT: bool = !cfg!(target_arch = "wasm32");
const PAUSED: &str = "Paused";
const NOBODY: &str = "nobody is in it";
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

/// A game in a window of its own, with its keys, gamepad, sounds, score and pause.
///
/// It plays by the [roles](rndr_motion::Role) of what is in its scene. An application
/// adds rules of its own with [`on`](Self::on), [`each_step`](Self::each_step) and
/// [`on_start`](Self::on_start), things to do of its own with [`action`](Self::action),
/// and more levels with [`then`](Self::then).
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
    rules: Vec<Rule>,
    /// What they did themselves in the last step.
    late: Vec<Happening>,
    actions: Actions,
    /// All of its levels, and which one is played.
    stages: Vec<Stage>,
    level: usize,
    /// Which answer to a question was clicked.
    clicked: Option<usize>,
    /// Scene composition hooks run on the built [`Scene3d`] before publication to the viewport.
    scene_hooks: Vec<SceneHook>,
    /// Opt-in fixed two-player keyboard pairing without pads, scripts, or clicks.
    fixed_keys: bool,
    /// Whether fixed keyboard mode observed a valid neutral poll since the last break.
    neutral: bool,
    /// Those for the start haven't been asked yet.
    fresh: bool,
    look: HudLook,
    fonts: Vec<Vec<u8>>,
    /// What to show over the picture, when that isn't the usual.
    shows: Option<Shows>,
    /// What was pressed in a view of the game's own since the last step.
    tapped: Vec<String>,
}

/// A level of a [`Player`]: a scene, and who is played in it.
#[derive(Clone, Debug)]
pub struct Stage {
    document: Document,
    hero: Option<ObjectId>,
    held: Vec<ObjectId>,
}

impl Stage {
    /// The scene, and who is played, or else as [`Play::new`] says.
    pub fn new(document: Document, hero: Option<ObjectId>) -> Self {
        Self {
            document,
            hero,
            held: Vec::new(),
        }
    }

    /// Take some out as soon as it starts, which are only there to
    /// [`spawn`](Play::spawn) others like them.
    pub fn hold(mut self, ids: impl IntoIterator<Item = ObjectId>) -> Self {
        self.held.extend(ids);
        self
    }
}

/// What a rule does with what happened, who pressed something, or an answer.
type Told = Box<dyn FnMut(&mut Play, Happening)>;
type Pressed = Box<dyn FnMut(&mut Play, ObjectId)>;
type Chosen = Box<dyn FnMut(&mut Play, &Question, usize)>;
type Shows = Box<dyn FnMut(&Play, &mut Hud)>;
type SceneHook = Box<dyn FnMut(&Play, &mut Scene3d)>;

/// A rule of an application, by when to ask it.
enum Rule {
    Start(Box<dyn FnMut(&mut Play)>),
    Step(Box<dyn FnMut(&mut Play)>),
    On(PlayEvent, Box<dyn FnMut(&mut Play)>),
    When(PlayEvent, Told),
    Press(String, Pressed),
    Choice(Chosen),
}

/// Ask the rules after a step of `play`: those for the start, for what happened, for what
/// was pressed, and for each step. What the rules do themselves is for the next time, in
/// `late`, or two could go on forever.
fn ask(rules: &mut [Rule], late: &mut Vec<Happening>, fresh: bool, play: &mut Play) {
    let mut all = std::mem::take(late);
    let own = play.happened().len();
    all.extend_from_slice(play.happened());
    if fresh {
        for rule in rules.iter_mut() {
            if let Rule::Start(does) = rule {
                does(play);
            }
        }
    }
    for happening in all {
        for rule in rules.iter_mut() {
            match rule {
                Rule::On(event, does) if *event == happening.event => does(play),
                Rule::When(event, does) if *event == happening.event => does(play, happening),
                _ => {}
            }
        }
    }
    if play.score().phase == Phase::Playing {
        for rule in rules.iter_mut() {
            if let Rule::Press(name, does) = rule {
                for who in play.pressed(name) {
                    if !play.is_down(who) {
                        does(play, who);
                    }
                }
            }
        }
    }
    for rule in rules {
        if let Rule::Step(does) = rule {
            does(play);
        }
    }
    let new = play.happened().get(own..);
    late.extend_from_slice(new.unwrap_or_default());
}

/// What can happen in a [`Player`].
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerAct {
    /// The pointer in the picture.
    Look(PointerEvent),
    /// Play again from the start, once the game is won or lost, or go to the next level.
    Again,
    /// Answer the question with one of its options.
    Choose(usize),
    /// Do what [`Player::action`] calls this, as if the first player had pressed its key.
    /// That is for the buttons of a view in a [`Hud`].
    Press(String),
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

    /// The game in the file at `path`, which the editor saved or exported. One that
    /// can't be read says so on screen.
    pub fn open(title: impl Into<String>, path: impl AsRef<Path>) -> Self {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string());
        Self::read(title, text)
    }

    /// The game in a file with this `text`.
    pub fn read(title: impl Into<String>, text: Result<String, String>) -> Self {
        let stage = text.and_then(|text| read(&text));
        let stage = stage.map(|(document, hero)| Stage::new(document, hero));
        Self::with(title.into(), stage)
    }

    /// The game in `document`, played as `hero`, or else as [`Play::new`] says.
    pub fn new(title: impl Into<String>, document: &Document, hero: Option<ObjectId>) -> Self {
        Self::of(title, Stage::new(document.clone(), hero))
    }

    /// The game that starts with this level.
    pub fn of(title: impl Into<String>, level: impl Into<Stage>) -> Self {
        Self::with(title.into(), Ok(level.into()))
    }

    fn with(title: String, stage: Result<Stage, String>) -> Self {
        let look = HudLook::default();
        let game = stage.as_ref().map_err(String::clone);
        let game = game.and_then(|stage| start(stage, &look));
        let mut player = Self {
            title,
            game,
            paused: false,
            moved: false,
            quitting: false,
            shown: SharedScene::default(),
            voice: Voice::default(),
            silent: false,
            rules: Vec::new(),
            late: Vec::new(),
            actions: Actions::default(),
            stages: stage.into_iter().collect(),
            level: 0,
            clicked: None,
            scene_hooks: Vec::new(),
            fixed_keys: false,
            neutral: false,
            fresh: true,
            look,
            fonts: Vec::new(),
            shows: None,
            tapped: Vec::new(),
        };
        player.show();
        player
    }

    /// Have another level, which comes after winning the one before. The last one starts
    /// from the first again. [`Play::go_to`] goes to any of them, and [`Play::level`]
    /// says which one it is. All rules go for every level.
    pub fn then(mut self, level: impl Into<Stage>) -> Self {
        self.stages.push(level.into());
        if let Ok(game) = &mut self.game {
            game.has_next(true);
        }
        self
    }

    /// Something that players can do, called by a verb such as `"open"`, which is told
    /// with the other keys. `keys` has one for each player: `[KeyCode::Letter('e')]`. A
    /// lone player can use any of them. The button is on every gamepad.
    ///
    /// The rules get it from [`on_press`](Self::on_press), and [`Play::is_held`] says
    /// whether it is held down. A key or a button that did something else doesn't any
    /// more.
    ///
    /// These are there already, and can be given other keys the same way: `"up"`,
    /// `"left"`, `"down"`, `"right"`, `"run"`, `"jump"`, `"punch"` and `"block"`.
    ///
    /// | | Alone | Player 1 of 2 | Player 2 of 2 | Gamepad |
    /// | --- | --- | --- | --- | --- |
    /// | go | WASD, arrows | WASD | arrows | left stick, arrows |
    /// | jump | Space, J | Space | J | `South` |
    /// | punch | F, K, click | F, click | K | `West`, `RightTrigger2` |
    /// | block | Q, L | Q | L | `LeftTrigger`, `LeftTrigger2` |
    /// | run | Shift, H | Shift | H | stick all the way, `RightTrigger` |
    pub fn action(
        mut self,
        name: &str,
        keys: impl AsRef<[KeyCode]>,
        button: impl Into<Option<PadButton>>,
    ) -> Self {
        self.actions.set(name, keys.as_ref(), button.into());
        self
    }

    /// Do something each time a player presses what is called `name`. The hero they play
    /// comes with it. It isn't asked for who is down, or once the game is over.
    pub fn on_press(
        mut self,
        name: impl Into<String>,
        does: impl FnMut(&mut Play, ObjectId) + 'static,
    ) -> Self {
        self.rules.push(Rule::Press(name.into(), Box::new(does)));
        self
    }

    /// Do something each time `event` happens. When a rule makes it happen, the others
    /// are asked in the next step.
    pub fn on(mut self, event: PlayEvent, does: impl FnMut(&mut Play) + 'static) -> Self {
        self.rules.push(Rule::On(event, Box::new(does)));
        self
    }

    /// The same, with where it happened, how hard, and to whom.
    pub fn when(
        mut self,
        event: PlayEvent,
        does: impl FnMut(&mut Play, Happening) + 'static,
    ) -> Self {
        self.rules.push(Rule::When(event, Box::new(does)));
        self
    }

    /// Do something once someone has answered a question from [`Play::ask`], with the
    /// number of their answer, from 0.
    pub fn on_choice(mut self, does: impl FnMut(&mut Play, &Question, usize) + 'static) -> Self {
        self.rules.push(Rule::Choice(Box::new(does)));
        self
    }

    /// Do something after each step of the game, which are as many as there are
    /// pictures. It isn't asked while the game is paused, or waits for an answer.
    pub fn each_step(mut self, does: impl FnMut(&mut Play) + 'static) -> Self {
        self.rules.push(Rule::Step(Box::new(does)));
        self
    }

    /// Do something when a level starts, and each time it starts over. This is where to
    /// reset what other rules remember.
    pub fn on_start(mut self, does: impl FnMut(&mut Play) + 'static) -> Self {
        self.rules.push(Rule::Start(Box::new(does)));
        self
    }

    /// Compose additional visuals (such as `GameWorld` emitters, terrain, fog, post-processing,
    /// sequencer camera overrides, or overlay cubes) onto each rendered [`Scene3d`] right before
    /// it is published to the viewport.
    pub fn on_scene(mut self, does: impl FnMut(&Play, &mut Scene3d) + 'static) -> Self {
        self.scene_hooks.push(Box::new(does));
        self
    }

    /// Say what shows over the picture. It is asked after each step, and starts with nothing
    /// in it. Without this or a [`design`](Self::design), a game has the HUD that the studio
    /// put into its scene, and without that [the usual](Hud::usual).
    ///
    /// ```no_run
    /// use rndr_motion_ui::{Count, HeroCard, Player, Sign, HudSpot};
    ///
    /// # let player: Player = todo!();
    /// player.hud(|game, hud| {
    ///     for (who, spot) in game.heroes().into_iter().zip([HudSpot::TopLeft, HudSpot::TopRight]) {
    ///         hud.put(spot, HeroCard::of(game, who));
    ///     }
    ///     hud.put(HudSpot::Top, Count::new(Sign::Coin, game.score().coins)).hits();
    /// });
    /// ```
    pub fn hud(mut self, shows: impl FnMut(&Play, &mut Hud) + 'static) -> Self {
        self.shows = Some(Box::new(shows));
        self
    }

    /// Show what is in a file that the HUD maker of the studio wrote, or someone else. To
    /// have more than that, call [`Hud::design`] in [`hud`](Self::hud).
    pub fn design(self, design: HudDesign) -> Self {
        self.hud(move |game, hud| {
            hud.design(&design, game);
        })
    }

    /// See what a design looks like over the picture without the rest of the game: what the
    /// game would give it is as `"try"` in its file says.
    #[cfg(feature = "editor")]
    pub(crate) fn try_out(self, design: HudDesign) -> Self {
        let mut player = self.hud(move |game, hud| hud.try_out(&design, game, Tried::Shown));
        // Without telling how to play.
        player.moved = true;
        player.actions = player.actions.guessing();
        player
    }

    /// The same with the file at `path`. While the game runs, a change in it is there at
    /// once, which is for working on it. What is wrong with it shows on screen.
    ///
    /// ```no_run
    /// # let player: rndr_motion_ui::Player = todo!();
    /// player.hud_file("huds/fight.hud.json").run();
    /// ```
    #[cfg(not(target_arch = "wasm32"))]
    pub fn hud_file(self, path: impl AsRef<Path>) -> Self {
        let mut live = Live::new(path.as_ref());
        self.hud(move |game, hud| live.show(game, hud))
    }

    /// Have everything over the picture look like this, and questions and the pause too.
    pub fn look(mut self, look: HudLook) -> Self {
        if let Ok(game) = self.game {
            self.game = Ok(game.look(&look));
        }
        self.look = look;
        self
    }

    /// Have another font, from a `.ttf` or `.otf` file with these `bytes`. The
    /// [`HudLook`] says where to use it, by the name of its family.
    pub fn font(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.fonts.push(bytes.into());
        self
    }

    /// Pin both keyboard maps; no pad, script or click contributions.
    pub fn fixed_keyboard_pair(mut self) -> Self {
        self.fixed_keys = true;
        self
    }

    /// Start the level at `at`, if there is one.
    fn enter(&mut self, at: usize) {
        let Some(stage) = self.stages.get(at) else {
            return;
        };
        self.game = start(stage, &self.look);
        if let Ok(game) = &mut self.game {
            game.play_mut().set_level(at);
            game.has_next(at + 1 < self.stages.len());
        }
        self.level = at;
        self.fresh = true;
        self.clicked = None;
        self.voice.stop();
    }

    /// Go to another answer of the question, or give one.
    fn choose(&mut self, moves: i32, at: Option<usize>, yes: bool) {
        let Ok(game) = &mut self.game else {
            return;
        };
        game.choose(moves);
        if !yes && at.is_none() {
            return;
        }
        let Some((question, at)) = game.answer(at) else {
            return;
        };
        for rule in &mut self.rules {
            if let Rule::Choice(does) = rule {
                does(game.play_mut(), &question, at);
            }
        }
    }

    /// After it is over: the next level, or this one again.
    fn go_on(&mut self) {
        let Ok(game) = &mut self.game else {
            return;
        };
        let won = game.play().score().phase == Phase::Won;
        if !game.hud().is_over() {
            return;
        }
        if won && self.stages.len() > 1 {
            self.enter((self.level + 1) % self.stages.len());
        } else {
            self.fresh |= game.again();
        }
    }

    /// Open its window, and return when that is closed.
    pub fn run(self) {
        self.shell().run();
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
            .appearance(rndr_kit::Appearance::Dark)
            .setup(move |app| {
                crate::add_viewport(app, viewport);
                Self::install(app);
            })
    }

    /// The theme, the keys and the pause, for an app that mounted a [`Player`]
    /// itself. It also needs a viewport at [`VIEWPORT_EFFECT`](crate::VIEWPORT_EFFECT).
    pub fn install(app: &mut App) {
        let world = app.world_mut();
        let screen = rndr_kit::screen::<Self>(world);
        let own = screen.map(|player| (player.look.clone(), player.fonts.clone()));
        let (worn, fonts) = own.unwrap_or_default();
        apply_theme_bridge(world, worn.theme());
        world.insert_local(Worn(worn));
        hud::add_fonts(&*text_engine(world), &fonts);
        world.insert_resource(HeldKeys::default());
        app.add_system_front(Schedule::Input, look);
        app.add_system(Schedule::Update, step);
        app.add_system(Schedule::PostUpdate, wear);
        app.add_system(Schedule::PostUpdate, |world| {
            hud::lay_over::<Self>(world, "hud", |player| {
                let game = player.game.as_ref().ok()?;
                Some((game.hud(), game.play()))
            });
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

    /// For a rehearsal.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn game(&self) -> Result<&Play, &str> {
        self.game.as_ref().map(Game::play).map_err(String::as_str)
    }

    /// What the HUD says, as the game gave it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn hud_words(&self) -> Vec<&str> {
        self.game
            .as_ref()
            .map_or(Vec::new(), |game| game.hud().words())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn game_mut(&mut self) -> Option<&mut Play> {
        self.game.as_mut().ok().map(Game::play_mut)
    }

    fn show(&mut self) {
        if let Ok(game) = &self.game {
            // The scene is plain data, so a panic elsewhere can't leave it broken.
            let mut scene = game.scene();
            let play = game.play();
            for hook in &mut self.scene_hooks {
                hook(play, &mut scene);
            }
            *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = scene;
        }
    }

    /// How to play shows until someone goes somewhere.
    fn painting(&self, game: &Game) -> Painting {
        let mut painting = game.painting();
        // Words are more important.
        if !self.moved && game.play().spoken().is_none() {
            painting.hints = game.keys(&self.actions);
            if let Some(last) = painting.hints.last_mut() {
                let key = if game.is_by_pad() { "Start" } else { "Esc" };
                *last += &format!("  ·  {key} to pause");
            }
        }
        painting
    }

    #[view]
    fn game_screen(&self, game: &Game) -> View<PlayerAct> {
        Column {
            height: Fill,
            align: Stretch,
            instant: true,
            viewport: game::viewport(
                &format!("{}. {}", self.title, game.hud().told()),
                // Frames go on for a gamepad, which can't wake the window.
                !self.paused || game.has_pad(),
                self.painting(game),
                PlayerAct::Look,
            ),
            hud: game
                .hud()
                .view(PlayerAct::Again, PlayerAct::Choose, game.hud().own_view()),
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

fn start(stage: &Stage, look: &HudLook) -> Result<Game, String> {
    let game = Game::new(&stage.document, stage.hero, 0.0);
    game.map(|game| game.without(&stage.held).look(look))
        .ok_or_else(|| NOBODY.into())
}

impl UiConsumer for Player {
    type Action = PlayerAct;

    fn view(&self) -> View<PlayerAct> {
        match &self.game {
            Ok(game) => self.game_screen(game),
            Err(why) => self.trouble_screen(why),
        }
    }

    fn handle(&mut self, act: PlayerAct, _: &mut Cx<Self>) {
        self.act(act);
    }
}

impl Player {
    pub(crate) fn act(&mut self, act: PlayerAct) {
        match (act, &mut self.game) {
            (PlayerAct::Look(event), Ok(game)) if !self.paused => {
                game.turn(event);
                self.show();
            }
            (PlayerAct::Again, Ok(_)) if !self.paused => {
                self.go_on();
                self.show();
            }
            (PlayerAct::Choose(at), Ok(_)) if !self.paused => self.clicked = Some(at),
            (PlayerAct::Press(name), Ok(_)) if !self.paused => self.tapped.push(name),
            (
                PlayerAct::Look(_) | PlayerAct::Again | PlayerAct::Choose(_) | PlayerAct::Press(_),
                _,
            ) => {}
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
    keys: Vec<String>,
}

impl UiConsumer for Pause {
    type Action = Answer;

    #[view]
    fn view(&self) -> View<Answer> {
        Column {
            gap: style::PANEL,
            instant: true,
            title: Text(PAUSED, role = Title),
            keys: for (at, line) in self.keys.iter().enumerate() {
                Text(line.clone(), key = at, role = Secondary)
            },
            answers: Row {
                gap: style::BAR,
                resume: Button("Resume", variant = Primary, on_press = Resume),
                quit: if CAN_QUIT {
                    Button("Quit", on_press = Quit)
                },
            },
        }
    }

    fn handle(&mut self, answer: Answer, _: &mut Cx<Self>) {
        self.answer = Some(answer);
    }
}

struct Pausing(OverlayHandle);

/// Whether Escape went down since the last step while the game went on.
struct Escape(bool);

/// Take in the presses of this frame, before a button gets them.
/// The look that buttons and questions have now.
struct Worn(HudLook);

/// Have them look like the HUD, once the game gave it another look.
fn wear(world: &mut World) {
    let screen = rndr_kit::screen::<Player>(world);
    let Some(Ok(game)) = screen.map(|player| player.game.as_ref()) else {
        return;
    };
    let look = game.hud().look();
    if world.local::<Worn>().is_none_or(|worn| worn.0 != *look) {
        let look = look.clone();
        apply_theme_bridge(world, look.theme());
        world.insert_local(Worn(look));
    }
}

fn look(world: &mut World) {
    input::listen(world);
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
    let keys = player.game.as_ref().map(|game| game.keys(&player.actions));
    let keys = keys.unwrap_or_default();
    let over = player.game.as_ref().is_ok_and(|game| game.hud().is_over());
    if player.quitting {
        return request_window_action(world, WindowAction::Close);
    }
    if !playable {
        return;
    }
    let dialog = world.local::<Pausing>().map(|pausing| pausing.0);
    let menu = if player.fixed_keys {
        pad::Menu::default()
    } else {
        pad::menu(world)
    };
    if let Some(dialog) = dialog.filter(|_| paused) {
        return wait(world, dialog, menu.pause || menu.yes);
    }
    let start = menu.pause;
    let escape = world.local::<Escape>().is_some_and(|escape| escape.0) || start && !over;
    if let Some(dialog) = dialog.filter(|_| escape) {
        let resume = rndr_kit::entity::<Pause>(world, "answers/resume");
        rndr_kit::update(world, |pause: &mut Pause| pause.keys = keys);
        if dialog.open(world, resume).is_ok() {
            rndr_kit::update(world, |player: &mut Player| {
                player.neutral = false;
                player.paused = true;
                player.voice.pause();
            });
            return;
        }
    }
    let clicked = world
        .resource::<Input>()
        .is_some_and(|i| i.pointer.released);
    game::take_keys(world);
    let Some(player) = rndr_kit::screen::<Player>(world) else {
        return;
    };
    let play = player.game.as_ref().ok().map(Game::play);
    let mut asked = player.actions.sample(
        world,
        play.map_or(0, |p| p.heroes().len()),
        player.fixed_keys,
    );
    let available = pad::focused(world)
        && world.resource::<HeldKeys>().is_some()
        && world
            .resource::<Input>()
            .is_some_and(|i| !i.super_key && !i.ctrl && !i.pointer.pressed && !i.pointer.released)
        && world.local::<input::Scripted>().is_none()
        && play.is_some_and(|p| p.heroes().len() == 2);
    let asks = play.is_some_and(|play| play.question().is_some());
    let enter = hud::is_enter(world);
    input::seen(world);
    let digit = input::digit(world).and_then(|digit| digit.checked_sub(1));
    let passed = world.resource::<Time>().map_or(Duration::ZERO, |t| t.delta);
    let may_play = !cfg!(target_arch = "wasm32") || asked.by_keys || clicked;
    rndr_kit::update(world, |player: &mut Player| {
        if asks {
            let moves = |ways: [&str; 2]| {
                let mut all = asked.pressed.iter();
                let used = all.any(|(name, _)| ways.contains(&name.as_str()));
                i32::from(used && !menu.is_used)
            };
            let moves = menu.moves + moves(["down", "right"]) - moves(["up", "left"]);
            let digit = player.clicked.take().or(digit);
            player.choose(moves, digit, enter || menu.yes);
            // What answered it isn't also a jump.
            asked.pressed.clear();
            for controls in &mut asked.controls {
                (controls.jump, controls.punch) = (false, false);
            }
        } else if enter || start {
            player.go_on();
            if let Ok(game) = &mut player.game {
                game.go_on(enter);
            }
        }
        let tapped = std::mem::take(&mut player.tapped).into_iter();
        asked
            .pressed
            .extend(tapped.filter(|_| !asks).map(|name| (name, 0)));
        let fresh = !asks && std::mem::take(&mut player.fresh);
        let went = asked
            .controls
            .iter()
            .any(|controls| controls.go != Vec2::ZERO);
        if let Ok(game) = &mut player.game {
            let (rules, late) = (&mut player.rules, &mut player.late);
            if fresh {
                late.clear();
            }
            let passed = passed.min(game::LONGEST);
            if player.fixed_keys {
                let valid = available && !asks && !fresh;
                let linked = valid && player.neutral;
                player.neutral =
                    valid && (linked || (asked.pressed.is_empty() && asked.held.is_empty()));
                if !linked {
                    asked = Default::default();
                }
                game.observe_keyboard_pair(linked);
            }
            let shows = &mut player.shows;
            game.step(
                passed,
                asked,
                menu,
                &player.actions,
                |play| ask(rules, late, fresh, play),
                shows.as_deref_mut(),
            );
            if player.silent && may_play {
                player.voice = Voice::new(Box::new(Speakers));
                player.silent = false;
            }
            player.voice.play_along(game.play());
            player.moved |= went && !asks;
            if let Some(level) = game.play().goes_to() {
                player.enter(level);
            }
        }
        player.show();
    });
    let player = rndr_kit::screen::<Player>(world);
    let overlay = player.and_then(|player| Some(player.game.as_ref().ok()?.hud().clone()));
    if let Some(overlay) = overlay {
        hud::load_pictures(world, &overlay);
    }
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
