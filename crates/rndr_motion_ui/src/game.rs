//! Walking around in a scene: [`Game`], its keys and its view, which play mode and
//! the [`Player`](crate::Player) share, and then play mode itself.

use std::time::Duration;

use rndr_core::{Color, Focus, Input, PointerButton, Rect, TextAlign, TextStyle, World};
#[cfg(feature = "editor")]
use rndr_kit::view;
use rndr_kit::{Canvas, IntoView, PointerEvent, PointerKind, View};
use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{Document, ObjectId, OrbitCamera, Play, Question, Scene3d};
use rndr_paint::{FillRule, Path, TextSource};
use rndr_ui::{Token, UiTheme};

#[cfg(feature = "editor")]
use crate::editor::{Act, Editor};
#[cfg(feature = "editor")]
use crate::hud;
use crate::hud::Hud;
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
            game.step(passed, asked, menu, |_| ());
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
                    self.game.as_ref().map(Game::marks).unwrap_or_default(),
                    Act::Viewport,
                ),
                hud: if let Some(game) = &self.game {
                    game.hud().view(Act::PlayAgain, |_| Act::PlayAgain)
                },
            },
        }
    }
}

/// What is drawn over the picture of a game.
#[derive(Default)]
pub(crate) struct Marks {
    camera: OrbitCamera,
    /// Above the heads of who is hurt, and of heroes when there are several.
    heads: Vec<Head>,
    /// Lines along the bottom.
    pub hints: Vec<String>,
}

struct Head {
    at: Vec3,
    /// How much of their health is left, when that isn't all.
    left: Option<f32>,
    /// Which player it is.
    player: Option<usize>,
}

/// Where a [`Game`] shows, at [`VIEWPORT_EFFECT`], with its `marks` over it. The
/// pointer goes to [`Game::turn`], by way of an action of the screen it is on.
pub(crate) fn viewport<A>(
    name: &str,
    moving: bool,
    marks: Marks,
    send: impl Fn(PointerEvent) -> A + 'static,
) -> View<A> {
    let canvas = Canvas::new(name)
        .effect(VIEWPORT_EFFECT)
        .animated(moving)
        .draw(move |world, canvas, size| marks.draw(world, canvas, size))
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
            chosen: 0,
            held: Vec::new(),
        })
    }

    /// Take these out at each start.
    pub fn without(mut self, held: &[ObjectId]) -> Self {
        self.held = held.to_vec();
        self.take_out();
        self.hud = Hud::new(&self.play);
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

    /// Go on, with what everyone asks for. `rules` come after that, and before it is
    /// shown. While there is a question it waits.
    pub fn step(
        &mut self,
        passed: Duration,
        mut asked: Asked,
        menu: Menu,
        rules: impl FnOnce(&mut Play),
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
        self.hud.follow(&self.play, passed);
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

    /// What to draw over the picture.
    pub fn marks(&self) -> Marks {
        let play = &self.play;
        let heroes = play.heroes();
        let several = heroes.len() > 1;
        let players = heroes.iter().enumerate().map(|(n, id)| (*id, Some(n)));
        let enemies = play.enemies().into_iter().map(|id| (id, None));
        let at_top = play.healths();
        let heads = players.chain(enemies).filter_map(|(id, player)| {
            let most = play.strength(id)?.health;
            let part = play.health(id) / most;
            // Heroes have a bar in a corner, and so can a boss.
            let has_bar = player.is_some() || at_top.iter().any(|(of, ..)| *of == id);
            let left = (!has_bar && part < 1.0).then_some(part);
            let player = player.filter(|_| several && !play.is_down(id));
            (left.is_some() || player.is_some()).then_some(())?;
            Some(Head {
                at: play.feet_of(id)? + Vec3::Y * play.tall_of(id)? * 1.15,
                left,
                player,
            })
        });
        Marks {
            camera: play.camera(),
            // It would be over their faces.
            heads: heads.filter(|_| !play.is_talking()).collect(),
            hints: Vec::new(),
        }
    }

    /// Start over, once it is won or lost.
    /// Whether it did.
    pub fn again(&mut self) -> bool {
        let over = self.hud.is_over();
        if over {
            self.play.start_over();
            self.take_out();
            self.hud = self.hud.again(&self.play);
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

impl Marks {
    fn draw(&self, world: &World, canvas: &mut rndr_paint::Canvas, size: [f32; 2]) {
        let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
        let view = rndr_motion::View {
            camera: self.camera,
            size,
        };
        let shade = Color {
            a: 0.75,
            ..theme.color(Token::Canvas)
        };
        let write = |canvas: &mut rndr_paint::Canvas, text: &str, at: [f32; 2], wide: f32| {
            let text = TextSource {
                text: text.into(),
                style: TextStyle {
                    family: theme.ui_family.clone(),
                    size: 13.0,
                    align: TextAlign::Center,
                    ..TextStyle::default()
                },
                spans: Vec::new(),
                max_width: wide,
                origin: at,
                color: theme.color(Token::Text),
            };
            canvas.text(world, text);
        };
        for head in &self.heads {
            let Some([x, y]) = view.project(head.at) else {
                continue;
            };
            let [across, up] = [x, y].map(f32::round);
            let mut fill = |x: f32, y: f32, w: f32, h: f32, color: Color| {
                let rect = Rect { x, y, w, h };
                canvas.fill(Path::round_rect(rect, h / 2.0), color, FillRule::NonZero);
            };
            if let Some(left) = head.left {
                fill(across - 25.0, up - 4.0, 50.0, 8.0, shade);
                if left > 0.0 {
                    let wide = (46.0 * left).max(4.0);
                    fill(
                        across - 23.0,
                        up - 2.0,
                        wide,
                        4.0,
                        theme.color(Token::HueRed),
                    );
                }
            }
            if let Some(player) = head.player {
                fill(across - 15.0, up - 20.0, 30.0, 20.0, shade);
                let name = format!("P{}", player + 1);
                write(canvas, &name, [across - 15.0, up - 18.0], 30.0);
            }
        }
        let [width, height] = size;
        const LINE: f32 = 20.0;
        let tall = self.hints.len() as f32 * LINE + 14.0;
        if self.hints.is_empty() {
            return;
        }
        let band = Rect {
            x: 0.0,
            y: height - tall,
            w: width,
            h: tall,
        };
        canvas.fill(Path::round_rect(band, 0.0), shade, FillRule::NonZero);
        for (n, hint) in self.hints.iter().enumerate() {
            write(canvas, hint, [0.0, band.y + 9.0 + n as f32 * LINE], width);
        }
    }
}
