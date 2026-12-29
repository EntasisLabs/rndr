//! The front of the house: what is on, and the film itself.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use rndr_core::{
    Absolute, App, Color, Focus, GradientStop, Icon, Input, LogicalKey, NamedKey, Rect, Schedule,
    Time, World,
};
use rndr_kit::{view, Cx, PointerEvent, PointerKind, Shell, Style, UiConsumer, View};
use rndr_motion::{SharedScene, Viewport};
use rndr_paint::{Canvas, FillRule, Path, PathGradient};
use rndr_render::GpuEffects;

use crate::film::{write, Letters, Side, Title};
use crate::films::PROGRAMME;
use crate::making::smooth;
use crate::projector::{strike, Projector};
use crate::score::Score;
use crate::speakers::Speakers;
use crate::style::{APART, LINES, MARGIN, ROUND, UNDER};

/// Where the renderer finds the scene of the film.
pub(crate) const VIEWPORT: u64 = 1;
/// How long before its best picture a film starts behind the programme.
const LEAD: f32 = 2.5;
/// How long the pointer rests before the name of the film goes away again.
const REST: f32 = 2.4;

const NAME: Style = Style::new().size(64.0);
const LINE: Style = Style::new().size(19.0);
const MADE: Style = Style::new().size(15.0).opacity(0.85);
const POSTER: [f32; 2] = [160.0, 90.0];

/// What someone did.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Chose a film.
    Choose(usize),
    /// Clicked the poster of a film.
    Poster(usize),
    /// Went on in the programme, or back.
    Turn(isize),
    /// Started the film, stopped it, or let it go on.
    Go,
    /// Went back to the programme.
    Leave,
    /// Did something with the pointer over the film.
    Point(PointerEvent),
}

/// The cinema.
pub struct Cinema {
    projector: Rc<RefCell<Projector>>,
    /// Which film of the programme is on.
    on: usize,
    /// It is watched, and not only behind its name.
    watching: bool,
    paused: bool,
    /// Seconds until the pointer has rested long enough.
    stirred: Rc<RefCell<f32>>,
    sound: Sound,
}

/// The music, which is written when its film comes on.
#[derive(Default)]
struct Sound {
    /// Opened with the first film that someone watches.
    speakers: Option<Speakers>,
    of: Option<&'static str>,
    writing: Option<Receiver<Vec<[f32; 2]>>>,
}

impl Default for Cinema {
    fn default() -> Self {
        Self::new(0)
    }
}

impl Cinema {
    /// Open with one of the films in [`PROGRAMME`] chosen.
    pub fn new(on: usize) -> Self {
        let on = on.min(PROGRAMME.len() - 1);
        let mut film = Projector::new(&PROGRAMME[on], SharedScene::default());
        film.wind(PROGRAMME[on].best - LEAD);
        Self {
            projector: Rc::new(RefCell::new(film)),
            on,
            watching: false,
            paused: false,
            stirred: Rc::default(),
            sound: Sound::default(),
        }
    }

    /// Start with the film rather than with the programme.
    pub fn watching(self) -> Self {
        self.projector.borrow_mut().wind(0.0);
        Self {
            watching: true,
            ..self
        }
    }

    /// The film that is on.
    pub fn title(&self) -> &'static Title {
        &PROGRAMME[self.on]
    }

    /// How far it is, in seconds.
    pub fn at(&self) -> f32 {
        self.projector.borrow().at()
    }

    /// Whether it is watched, and not only behind its name.
    pub fn is_watching(&self) -> bool {
        self.watching
    }

    fn choose(&mut self, on: usize) {
        if on == self.on || on >= PROGRAMME.len() {
            return;
        }
        self.on = on;
        let mut projector = self.projector.borrow_mut();
        let scene = projector.scene();
        strike(&scene);
        *projector = Projector::new(&PROGRAMME[on], scene);
        if !self.watching {
            projector.wind(PROGRAMME[on].best - LEAD);
        }
    }

    /// Let `passed` seconds go by, and say how far the film is then.
    fn pass(&mut self, passed: f32) -> f32 {
        let mut stirred = self.stirred.borrow_mut();
        *stirred = (*stirred - passed).max(0.0);
        let film = self.projector.borrow();
        let still = self.watching && self.paused;
        let mut at = film.at() + if still { 0.0 } else { passed };
        if at >= film.title().seconds {
            at = 0.0;
            // The programme goes on behind its names. A film that was watched is over.
            self.watching = false;
        }
        let playing = self.watching && !self.paused;
        self.sound.follow(film.title(), at, self.watching, playing);
        at
    }
}

impl Sound {
    fn follow(&mut self, title: &'static Title, at: f32, watching: bool, playing: bool) {
        if watching && self.of != Some(title.id) {
            self.of = Some(title.id);
            let (done, writing) = mpsc::channel();
            self.writing = Some(writing);
            let speakers = self.speakers.get_or_insert_with(Speakers::open);
            speakers.load(None);
            std::thread::spawn(move || {
                let mut score = Score::new(title.seconds);
                (title.music)(&mut score);
                // Nobody waits for it once another film is on.
                let _ = done.send(score.finish());
            });
        }
        let Some(speakers) = &self.speakers else {
            return;
        };
        match self.writing.as_ref().map(Receiver::try_recv) {
            Some(Ok(sound)) => {
                speakers.load(Some(Arc::new(sound)));
                self.writing = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.writing = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        speakers.follow(at, playing);
    }
}

impl UiConsumer for Cinema {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let film = Rc::clone(&self.projector);
        let stirred = Rc::clone(&self.stirred);
        let (watching, paused) = (self.watching, self.paused);
        let title = self.title();
        Column {
            height: Fill,
            align: Stretch,
            instant: true,
            film: Canvas(
                title.name,
                effect = VIEWPORT,
                animated = !(watching && paused),
                draw = move |world, canvas, size| {
                    let film = film.borrow();
                    film.draw(world, canvas, size);
                    if watching {
                        let shown = if paused {
                            1.0
                        } else {
                            smooth(0.0, 0.5, *stirred.borrow())
                        };
                        told(world, canvas, size, &film, shown);
                    } else {
                        shade(canvas, size);
                    }
                },
                on_pointer = Point,
            ),
            programme: if !self.watching {
                Column {
                    justify: End,
                    height: Fill,
                    padding: MARGIN,
                    gap: LINES,
                    name: Text(title.name, role = Title, style = NAME),
                    line: Text(title.line, style = LINE),
                    with: Text(title.made_with, style = MADE),
                    room: Spacer(size = 8),
                    watch: Button("Watch", icon = Icon::Play, variant = Primary, on_press = Go),
                    apart: Spacer(size = 14),
                    films: Row {
                        gap: APART,
                        each: for (at, film) in PROGRAMME.iter().enumerate() {
                            Column {
                                key: at,
                                gap: UNDER,
                                poster: Image(
                                    film.poster,
                                    label = film.name,
                                    width = POSTER[0],
                                    height = POSTER[1],
                                    radius = ROUND,
                                ),
                                name: Button(
                                    film.name,
                                    variant = if at == self.on { Secondary } else { Quiet },
                                    on_press = Choose(at),
                                ),
                            }
                        },
                    },
                }
            },
        }
    }

    fn handle(&mut self, act: Act, _: &mut Cx<Self>) {
        self.act(act);
    }
}

impl Cinema {
    fn act(&mut self, act: Act) {
        *self.stirred.borrow_mut() = REST;
        match act {
            Act::Choose(on) => self.choose(on),
            Act::Poster(on) if on == self.on => self.act(Act::Go),
            Act::Poster(on) => self.choose(on),
            Act::Turn(by) => {
                let count = PROGRAMME.len() as isize;
                self.choose((self.on as isize + by).rem_euclid(count) as usize);
            }
            Act::Go if self.watching => self.paused = !self.paused,
            Act::Go => {
                self.watching = true;
                self.paused = false;
                self.projector.borrow_mut().wind(0.0);
            }
            Act::Leave => self.watching = false,
            Act::Point(event) => {
                if self.watching && event.kind == PointerKind::Release {
                    self.paused = !self.paused;
                }
            }
        }
    }
}

/// The dark that names are read on.
fn shade(canvas: &mut Canvas, [wide, high]: [f32; 2]) {
    let stop = |offset, dark| GradientStop {
        offset,
        color: Color::BLACK.with_alpha(dark),
    };
    let from = high * 0.35;
    let below = Path::polygon(&[[0.0, from], [wide, from], [wide, high], [0.0, high]]);
    let stops = vec![stop(0.0, 0.0), stop(0.55, 0.42), stop(1.0, 0.82)];
    let dark = PathGradient::linear([0.0, from], [0.0, high], stops);
    canvas.fill_gradient(below, dark, FillRule::NonZero);
    let to = wide * 0.62;
    let beside = Path::polygon(&[[0.0, 0.0], [to, 0.0], [to, high], [0.0, high]]);
    let stops = vec![stop(0.0, 0.55), stop(0.6, 0.24), stop(1.0, 0.0)];
    let dark = PathGradient::linear([0.0, 0.0], [to, 0.0], stops);
    canvas.fill_gradient(beside, dark, FillRule::NonZero);
}

/// What is on and how far it is, for a moment after the pointer moved.
fn told(world: &World, canvas: &mut Canvas, size: [f32; 2], film: &Projector, shown: f32) {
    if shown <= 0.0 {
        return;
    }
    const AWAY: f32 = 28.0;
    let [wide, high] = size;
    let ink = Color::WHITE.with_alpha(0.9 * shown);
    let title = film.title();
    let at = [AWAY, high - AWAY - 16.0];
    write(
        world,
        canvas,
        title.name,
        at,
        Side::Right,
        Letters::new(15.0, 600),
        ink,
    );
    let at = [wide - AWAY, high - AWAY - 16.0];
    let keys = "Space to pause   ·   Esc to leave";
    let quiet = Color::WHITE.with_alpha(0.6 * shown);
    write(
        world,
        canvas,
        keys,
        at,
        Side::Left,
        Letters::new(13.0, 400),
        quiet,
    );
    let mut line = |to: f32, color| {
        let (y, to) = (high - AWAY + 2.0, AWAY + (wide - AWAY * 2.0) * to);
        let bar = Path::polygon(&[[AWAY, y], [to, y], [to, y + 2.0], [AWAY, y + 2.0]]);
        canvas.fill(bar, color, FillRule::NonZero);
    };
    line(1.0, Color::WHITE.with_alpha(0.25 * shown));
    line((film.at() / title.seconds).max(1e-3), ink);
}

/// The cinema in a window.
pub fn shell(cinema: Cinema) -> Shell<Cinema> {
    let scene = cinema.projector.borrow().scene();
    Shell::new(cinema)
        .title("rndr cinema")
        .size(1280.0, 720.0)
        .min_size(760.0, 420.0)
        .appearance(rndr_kit::Appearance::Dark)
        .setup(move |app: &mut App| {
            let mut effects = GpuEffects::new();
            effects.insert(VIEWPORT, Viewport::new(scene));
            app.world_mut().insert_resource(effects);
            run_in(app);
        })
}

/// What the cinema needs besides its screen.
pub(crate) fn run_in(app: &mut App) {
    // Before a button gets the keys.
    app.add_system_front(Schedule::Input, listen);
    app.add_system(Schedule::Update, step);
    app.add_system(Schedule::PostUpdate, lay_over);
}

/// Arrows go through the programme, Space starts and stops, and Escape goes back. A click on
/// a poster chooses its film, and one more starts it.
fn listen(world: &mut World) {
    let Some(input) = world.resource::<Input>() else {
        return;
    };
    let pressed = input
        .keys
        .iter()
        .filter(|key| !key.released && !key.synthetic);
    let mut acts: Vec<Act> = pressed
        .filter_map(|key| match key.logical {
            LogicalKey::Named(NamedKey::ArrowLeft) => Some(Act::Turn(-1)),
            LogicalKey::Named(NamedKey::ArrowRight) => Some(Act::Turn(1)),
            LogicalKey::Named(NamedKey::Escape) => Some(Act::Leave),
            LogicalKey::Named(NamedKey::Space) | LogicalKey::Character(' ') if !key.repeat => {
                Some(Act::Go)
            }
            _ => None,
        })
        .collect();
    let pointer = input.pointer.clone();
    let choosing = rndr_kit::screen::<Cinema>(world).is_some_and(|cinema| !cinema.watching);
    // A button that has the focus takes Space itself.
    if choosing
        && world
            .resource::<Focus>()
            .is_some_and(|focus| focus.entity.is_some())
    {
        acts.retain(|act| *act != Act::Go);
    }
    if choosing && pointer.released {
        let on = |film: &usize| {
            let poster = format!("programme/films/each/{film}/poster");
            let poster = rndr_kit::entity::<Cinema>(world, &poster);
            let place = poster.and_then(|poster| world.get::<Rect>(poster));
            place.is_some_and(|place| place.contains(pointer.position[0], pointer.position[1]))
        };
        acts.extend((0..PROGRAMME.len()).find(on).map(Act::Poster));
    }
    if !acts.is_empty() {
        rndr_kit::update(world, |cinema: &mut Cinema| {
            acts.into_iter().for_each(|act| cinema.act(act));
        });
    }
}

/// One frame of the film.
fn step(world: &mut World) {
    let passed = world
        .resource::<Time>()
        .map_or(Duration::ZERO, |time| time.delta);
    // After a pause of the window it goes on where it was.
    let passed = passed.as_secs_f32().min(0.1);
    let shown = rndr_kit::update(world, |cinema: &mut Cinema| {
        (Rc::clone(&cinema.projector), cinema.pass(passed))
    });
    if let Some((projector, at)) = shown {
        projector.borrow_mut().show(at, world);
    }
}

/// The programme is over the film, not below it.
fn lay_over(world: &mut World) {
    if let Some(programme) = rndr_kit::entity::<Cinema>(world, "programme") {
        if !world.has::<Absolute>(programme) {
            world.insert(programme, Absolute::fill(0.0));
        }
    }
}
