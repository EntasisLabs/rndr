//! Walking around in a scene: [`Game`], its keys and its view, which play mode and
//! the [`Player`](crate::Player) share, and then play mode itself.

use std::time::Duration;

use rndr_core::{Focus, Input, PointerButton, World};
#[cfg(feature = "editor")]
use rndr_kit::view;
use rndr_kit::{Canvas, IntoView, PointerEvent, PointerKind, View};
use rndr_motion::glam::Vec2;
use rndr_motion::{Document, ObjectId, Play, Question, Scene3d};

#[cfg(feature = "editor")]
use crate::editor::{Act, Editor};
#[cfg(feature = "editor")]
use crate::hud;
#[cfg(feature = "editor")]
use crate::hud::design::Tried;
use crate::hud::{Hud, HudDesign, HudLook, Overlay, Painting};
use crate::input::{Actions, Asked};
#[cfg(feature = "editor")]
use crate::pad;
use crate::pad::Menu;
use crate::VIEWPORT_EFFECT;
#[cfg(feature = "editor")]
use crate::{close, style};

/// Radians for each point the pointer moves.
pub(crate) const ORBIT: f32 = 0.008;

/// The most time that passes in one step. A stall shouldn't get anyone through a wall.
pub(crate) const LONGEST: Duration = Duration::from_millis(100);

#[cfg(feature = "editor")]
/// Why there is no game.
pub(crate) const NOBODY: &str = "Add something to play as first";

/// What says what to show over a game.
pub(crate) type Shows = dyn FnMut(&Play, &mut Hud);

/// A game that is being played.
pub(crate) struct Game {
    play: Play,
    hud: Overlay,
    /// What the scene says there is to see. Without any that is the usual.
    design: Option<HudDesign>,
    /// Show what the design is tried with where nobody gives it anything.
    #[cfg(feature = "editor")]
    tries: bool,
    /// Where the pointer was last, while the view is being turned.
    turning: Option<[f32; 2]>,
    /// How far it has gone since the left button went down.
    dragged: Option<f32>,
    /// A click asked for a punch since the last step.
    clicked: bool,
    /// There is a gamepad, and whether it was used after the keys were.
    pad: Option<bool>,
    /// Which answer to a question would be given.
    chosen: usize,
    /// What is taken out at the start.
    held: Vec<ObjectId>,
}

/// How many points a hand moves in a click that isn't meant to turn the view.
const SLIPS: f32 = 6.0;

/// Take the focus from whatever has it, since Space is for jumping and not for a button.
pub(crate) fn take_keys(world: &mut World) {
    // Without its focus a click in progress would be called off.
    let clicking = world.resource::<Input>().is_some_and(|i| i.pointer.down);
    let focus = world.resource::<Focus>().and_then(|f| f.entity);
    if focus.is_some() && !clicking {
        world.insert_resource(Focus { entity: None });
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
    take_keys(world);
    let menu = pad::menu(world);
    let game = rndr_kit::screen::<Editor>(world).and_then(|editor| editor.game.as_ref());
    let over = game.is_some_and(|game| game.hud.is_over());
    let heroes = game.map_or(0, |game| game.play.heroes().len());
    let asked = Actions::default().asked(world, heroes);
    let start = menu.pause;
    if hud::is_enter(world) || start && over {
        acts.push(Act::PlayAgain);
    } else if start {
        acts.push(Act::Cancel);
    }
    rndr_kit::update(world, |editor: &mut Editor| {
        editor.go_on(passed, asked, menu);
    });
}

#[cfg(feature = "editor")]
impl Editor {
    /// Whether play mode is on.
    pub fn is_in_play_mode(&self) -> bool {
        self.game.is_some()
    }

    /// Walk around as the first [`cast`](Self::cast) of the scene.
    pub(crate) fn start_game(&mut self) {
        self.pause();
        let game = |id| Game::new(self.document(), Some(id), self.frame);
        let Some(game) = self.cast().and_then(game) else {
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

    fn go_on(&mut self, passed: Duration, asked: Asked, menu: Menu) {
        if let Some(game) = &mut self.game {
            game.step(passed, asked, menu, &Actions::default(), |_| (), None);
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
                    self.game.as_ref().map_or_else(String::new, |game| {
                        let stop = if game.is_by_pad() { "Start" } else { "Esc" };
                        format!(
                            "{}  ·  {stop} to stop",
                            game.keys(&Actions::default()).join("  ·  ")
                        )
                    }),
                    role = Caption,
                ),
                status: Text(self.status(), role = Caption),
            },
            stage: Column {
                height: Fill,
                viewport: viewport(
                    "Play mode",
                    true,
                    self.game.as_ref().map(Game::painting).unwrap_or_default(),
                    Act::Viewport,
                ),
                hud: if let Some(game) = &self.game {
                    game.hud().view(
                        Act::PlayAgain,
                        |_| Act::PlayAgain,
                        rndr_kit::Column::new().into_view(),
                    )
                },
            },
        }
    }
}

/// Where a [`Game`] shows, at [`VIEWPORT_EFFECT`], with a `painting` over it. The
/// pointer goes to [`Game::turn`], by way of an action of the screen it is on.
pub(crate) fn viewport<A>(
    name: &str,
    moving: bool,
    painting: Painting,
    send: impl Fn(PointerEvent) -> A + 'static,
) -> View<A> {
    let canvas = Canvas::new(name)
        .effect(VIEWPORT_EFFECT)
        .animated(moving)
        .draw(move |world, canvas, size| painting.paint(world, canvas, size))
        .on_pointer(send);
    canvas.into_view()
}

impl Game {
    /// Start in `document` where things are on `frame`, as `picked` or else the
    /// first character. `None` when there is nothing to play as.
    pub fn new(document: &Document, picked: Option<ObjectId>, frame: f32) -> Option<Self> {
        let play = Play::new(document, picked, frame)?;
        let design = document.hud().map(|text| HudDesign::from_json(text));
        let design = design.and_then(|design| {
            let told = design.inspect_err(|e| eprintln!("The HUD can't be read:\n{e}"));
            told.ok()
        });
        Some(Self {
            design,
            #[cfg(feature = "editor")]
            tries: false,
            hud: Overlay::default(),
            play,
            turning: None,
            dragged: None,
            clicked: false,
            pad: None,
            chosen: 0,
            held: Vec::new(),
        })
    }

    /// Show what its HUD is tried with where nobody gives it anything.
    #[cfg(feature = "editor")]
    pub fn trying(mut self) -> Self {
        self.tries = true;
        self
    }

    /// Take these out at each start.
    pub fn without(mut self, held: &[ObjectId]) -> Self {
        self.held = held.to_vec();
        self.take_out();
        self
    }

    /// Have what shows over it look like this.
    pub fn look(mut self, look: &HudLook) -> Self {
        self.hud = Overlay::new(look.clone());
        self
    }

    fn take_out(&mut self) {
        for id in &self.held {
            self.play.remove(*id);
        }
    }

    /// Who is played.
    #[cfg(feature = "editor")]
    pub fn player(&self) -> ObjectId {
        self.play.player()
    }

    pub fn scene(&self) -> Scene3d {
        self.play.scene()
    }

    /// Go on, with what everyone asks for. `rules` come after that, and then `hud` says
    /// what to show, or else the scene does. While there is a question it waits.
    pub fn step(
        &mut self,
        passed: Duration,
        mut asked: Asked,
        menu: Menu,
        actions: &Actions,
        rules: impl FnOnce(&mut Play),
        hud: Option<&mut Shows>,
    ) {
        let clicked = std::mem::take(&mut self.clicked);
        self.pad = menu
            .is_there
            .then(|| menu.is_used || !(clicked || asked.by_keys) && self.pad.unwrap_or(true));
        if self.play.question().is_some() {
            self.play.step_all(Duration::ZERO, &[]);
        } else {
            let turn = menu.turn(passed);
            if turn != Vec2::ZERO {
                self.play.look(turn.x, turn.y);
            }
            if let Some(first) = asked.controls.first_mut() {
                first.punch |= clicked;
            }
            self.play.set_keys(asked.pressed, asked.held);
            self.play.step_all(passed, &asked.controls);
            rules(&mut self.play);
            if self.play.question().is_some() {
                self.chosen = 0;
            }
        }
        let mut shows = Hud::default();
        match (hud, &self.design) {
            (Some(hud), _) => hud(&self.play, &mut shows),
            #[cfg(feature = "editor")]
            (None, Some(design)) if self.tries => shows.try_out(design, &self.play, Tried::Played),
            (None, Some(design)) => {
                shows.design(design, &self.play);
            }
            (None, None) => {
                shows.usual(&self.play);
            }
        }
        let (heroes, by_pad) = (self.play.heroes().len(), self.is_by_pad());
        let keys = |name: &str, player: usize| actions.on_key(name, player, heroes, by_pad);
        self.hud.follow(shows, &self.play, passed, &keys);
        self.hud.choose(self.chosen);
        self.hud.by_pad(self.is_by_pad());
    }

    /// Go to another answer of the question, which goes around.
    pub fn choose(&mut self, moves: i32) {
        let count = self.play.question().map_or(0, |asks| asks.options.len());
        if let Ok(count) = i32::try_from(count) {
            self.chosen = (self.chosen as i32 + moves).rem_euclid(count.max(1)) as usize;
        }
    }

    /// The question is answered with `at`, or with what is chosen.
    pub fn answer(&mut self, at: Option<usize>) -> Option<(Question, usize)> {
        let at = at.unwrap_or(self.chosen);
        let count = self.play.question()?.options.len();
        let question = (at < count).then(|| self.play.take_question())??;
        self.chosen = 0;
        Some((question, at))
    }

    /// Enter goes on to what is said next.
    pub fn go_on(&mut self, enter: bool) {
        self.clicked |= enter && self.play.is_talking();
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
    pub fn keys(&self, actions: &Actions) -> Vec<String> {
        actions.told(self.play.heroes().len(), self.is_by_pad())
    }

    /// What to paint over the picture.
    pub fn painting(&self) -> Painting {
        self.hud.painting(&self.play)
    }

    /// Start over, once it is won or lost.
    /// Whether it did.
    pub fn again(&mut self) -> bool {
        let over = self.hud.is_over();
        if over {
            self.play.start_over();
            self.take_out();
            self.hud = self.hud.again();
            self.clicked = false;
        }
        over
    }

    pub(crate) fn observe_keyboard_pair(&mut self, linked: bool) {
        self.clicked = false;
        self.play.observe_keyboard_pair(linked);
    }

    pub fn play(&self) -> &Play {
        &self.play
    }

    /// For its rules.
    pub fn play_mut(&mut self) -> &mut Play {
        &mut self.play
    }

    /// Say whether another level comes after this one.
    pub fn has_next(&mut self, next: bool) {
        self.hud.has_next(next);
    }

    pub fn hud(&self) -> &Overlay {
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
