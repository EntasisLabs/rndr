//! The effects showcase (`?demo=fx` in the browser, `--fx` natively): a card
//! that flips in perspective, a split-flap counter and a row of pattern
//! wipes. A clock drives everything, so it runs, and captures, without input.
//!
//! It uses only the base API in `rndr_core`: [`Perspective`] with
//! [`Backface::Hidden`], [`Wipe`] with each [`WipePattern`], and
//! [`motion::animate`] on [`Prop::RotateX`], [`Prop::RotateY`] and
//! [`Prop::Wipe`].

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rndr_core::clock::Clock;
use rndr_core::filter::{Wipe, WipePattern};
use rndr_core::motion::{self, Anim, Curve, Easing, Prop};
use rndr_core::{
    every, frame_wake, set_parent, Absolute, Align, App, Axis, Backface, Color, Corners, Entity,
    Event, Gradient, Label, Layout, LogicalSize, Perspective, Schedule, Shadow, Shadows, Size,
    TextAlign, TextStyle, Time, WindowConfig, World,
};

const INK: Color = Color::rgb(0.1, 0.11, 0.14);
const MUTED: Color = Color::rgb(0.38, 0.4, 0.46);
const PAPER: Color = Color::rgb(0.95, 0.96, 0.98);
const FLAP_INK: Color = Color::rgb(0.96, 0.95, 0.9);

/// Seconds between card flips.
pub const FLIP_PERIOD: f64 = 2.4;
/// Seconds one card flip takes.
const FLIP_SECONDS: f32 = 0.9;
/// Seconds between counter steps.
pub const COUNT_PERIOD: f64 = 1.2;
/// Seconds each half of a split-flap fall takes.
const FLAP_SECONDS: f32 = 0.18;
/// Seconds for one full wipe out and back in.
pub const WIPE_PERIOD: f64 = 3.6;
/// Seconds one wipe, out or in, takes.
const WIPE_SECONDS: f32 = 1.0;
/// Delay between neighbouring wipe panels, in seconds.
const WIPE_STAGGER: f32 = 0.08;
/// First value the counter shows; it counts up from here.
pub const COUNT_START: u32 = 1996;

const DIGITS: usize = 4;
const DIGIT_W: f32 = 64.0;
const DIGIT_H: f32 = 96.0;
/// Gap between the two halves of a digit, where the hinge is.
const HINGE: f32 = 2.0;
const HALF_H: f32 = (DIGIT_H - HINGE) * 0.5;

/// The wipes the panel row shows, left to right, with their captions.
pub fn patterns() -> [(WipePattern, &'static str); 6] {
    [
        (WipePattern::Linear { angle: 0.0 }, "Linear"),
        (
            WipePattern::Blinds {
                count: 6,
                angle: FRAC_PI_2,
            },
            "Blinds",
        ),
        (WipePattern::Barn { vertical: true }, "Barn"),
        (WipePattern::Iris, "Iris"),
        (WipePattern::Clock, "Clock"),
        (WipePattern::Checker { cells: 4 }, "Checker"),
    ]
}

/// Keeps frames coming between animations, so the clock-driven beats land.
#[derive(Clone, Copy)]
struct Beat;
impl Event for Beat {}

/// One split-flap digit: the halves at rest and the two flaps that fall.
#[derive(Clone, Copy, Debug)]
pub struct Digit {
    /// Top half at rest: the new value.
    pub top: Entity,
    /// Bottom half at rest: the old value until the lower flap covers it.
    pub bottom: Entity,
    /// Upper flap: the old top half, falling forward about its bottom edge.
    pub flap_top: Entity,
    /// Lower flap: the new bottom half, landing from upright.
    pub flap_bottom: Entity,
    /// Labels inside `top`, `bottom`, `flap_top` and `flap_bottom`.
    pub labels: [Entity; 4],
    /// Value the digit shows now.
    pub value: u32,
}

/// The showcase's entities and the beats it has played.
#[derive(Debug)]
pub struct Fx {
    /// Front and back faces of the flip card.
    pub card: [Entity; 2],
    /// Split-flap digits, most significant first.
    pub digits: Vec<Digit>,
    /// Wipe panels, in [`patterns`] order.
    pub panels: Vec<Entity>,
    /// Card flips started.
    pub flips: u64,
    /// Counter steps taken.
    pub count: u64,
    /// Wipe half-cycles started.
    pub wipes: u64,
}

/// The showcase on the wall clock.
pub fn app() -> App {
    build()
}

/// The showcase on a [`StepClock`] that advances `step` seconds a frame,
/// stopping at `until` when it is given. For captures: `?t=1.25` in the
/// page shows the demo exactly 1.25 seconds in, `?step=0.04` plays it at
/// 0.04 seconds a frame however slowly the frames come.
pub fn app_stepped(step: f64, until: Option<f64>) -> App {
    let mut app = build();
    let clock = Arc::new(StepClock::default());
    app.set_clock(Arc::clone(&clock) as Arc<dyn Clock>);
    app.world_mut().insert_resource(Stepper {
        clock,
        step: Duration::from_secs_f64(step.max(0.0)),
        until: until.map(|t| Duration::from_secs_f64(t.max(0.0))),
    });
    app.add_system(Schedule::Update, advance);
    app
}

/// Clock that only the demo's [`Stepper`] moves, one step per frame.
#[derive(Debug, Default)]
pub struct StepClock {
    nanos: AtomicU64,
}

impl StepClock {
    fn set(&self, at: Duration) {
        let nanos = u64::try_from(at.as_nanos()).unwrap_or(u64::MAX);
        self.nanos.store(nanos, Ordering::Relaxed);
    }
}

impl Clock for StepClock {
    fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.nanos.load(Ordering::Relaxed))
    }

    fn instant(&self, at: Duration) -> web_time::Instant {
        // A timer ahead of the clock waits on the wall clock for as long;
        // the steps, not the wall, decide when it fires.
        let now = self.elapsed();
        let wall = web_time::Instant::now();
        wall + at.saturating_sub(now)
    }
}

/// How the [`StepClock`] advances.
struct Stepper {
    clock: Arc<StepClock>,
    step: Duration,
    until: Option<Duration>,
}

/// Demo time the stepped clock has reached, in nanoseconds, for the page.
static STEPPED_NANOS: AtomicU64 = AtomicU64::new(0);

/// Seconds the stepped clock has reached; `index.html` exposes it so a
/// capture can wait for `?t=`.
pub fn stepped_seconds() -> f64 {
    Duration::from_nanos(STEPPED_NANOS.load(Ordering::Relaxed)).as_secs_f64()
}

/// Move the stepped clock one step, until it reaches its stop, and ask for
/// the next frame while it is still moving.
fn advance(world: &mut World) {
    let Some(stepper) = world.resource::<Stepper>() else {
        return;
    };
    let now = stepper.clock.elapsed();
    STEPPED_NANOS.store(
        u64::try_from(now.as_nanos()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
    let mut next = now + stepper.step;
    if let Some(until) = stepper.until {
        next = next.min(until);
    }
    if next > now {
        stepper.clock.set(next);
        frame_wake(world).wake();
    }
}

fn build() -> App {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "rndr effects".into(),
        size: LogicalSize {
            width: 960.0,
            height: 660.0,
        },
        ..WindowConfig::default()
    });
    app.add_system(Schedule::Startup, setup);
    app.add_system(Schedule::Update, drive);
    app
}

fn text(world: &mut World, parent: Entity, text: &str, size: f32, weight: u16, color: Color) {
    let entity = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Hug,
            ..Layout::column()
        },
        Label::new(text).with_color(color),
        TextStyle {
            size,
            weight,
            ..TextStyle::default()
        },
    ));
    set_parent(world, entity, parent);
}

fn column(world: &mut World, parent: Entity, gap: f32) -> Entity {
    let entity = world.spawn(Layout {
        gap,
        width: Size::Hug,
        height: Size::Hug,
        ..Layout::column()
    });
    set_parent(world, entity, parent);
    entity
}

fn setup(world: &mut World) {
    let root = world.spawn((
        Layout {
            gap: 18.0,
            padding: 28.0,
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        PAPER,
    ));
    text(world, root, "Turns and wipes", 28.0, 700, INK);
    text(
        world,
        root,
        "A card flips in perspective, a split-flap counter counts, and six panels wipe out and back.",
        15.0,
        400,
        MUTED,
    );
    let row = world.spawn(Layout {
        axis: Axis::Row,
        gap: 40.0,
        padding: 0.0,
        width: Size::Fill,
        height: Size::Hug,
        ..Layout::row()
    });
    set_parent(world, row, root);
    let card = flip_card(world, row);
    let digits = counter(world, row);
    let panels = wipe_row(world, root);
    world.insert_resource(Fx {
        card,
        digits,
        panels,
        flips: 0,
        count: 0,
        wipes: 0,
    });
    // Frames come on their own while anything animates; the beat covers the
    // gaps between animations so each clock beat starts on time.
    every(world, Duration::from_millis(100), Beat).detach();
}

fn face(world: &mut World, parent: Entity, title: &str, top: Color, bottom: Color) -> Entity {
    let face = world.spawn((
        Layout {
            padding: 20.0,
            gap: 6.0,
            ..Layout::column()
        },
        // Inset so the shadow has room inside the holder, which clips.
        Absolute::fill(28.0),
        Color::rgb(1.0, 1.0, 1.0),
        Corners::all(18.0),
        Gradient::vertical(top, bottom),
        Shadows(vec![Shadow::drop(
            8.0,
            18.0,
            Color::rgba(0.0, 0.0, 0.0, 0.22),
        )]),
    ));
    set_parent(world, face, parent);
    text(world, face, title, 26.0, 700, Color::rgb(1.0, 1.0, 1.0));
    text(
        world,
        face,
        "Perspective + RotateY",
        14.0,
        500,
        Color::rgba(1.0, 1.0, 1.0, 0.85),
    );
    face
}

fn flip_card(world: &mut World, row: Entity) -> [Entity; 2] {
    let column = column(world, row, 12.0);
    let holder = world.spawn(Layout {
        width: Size::Px(296.0),
        height: Size::Px(206.0),
        ..Layout::column()
    });
    set_parent(world, holder, column);
    let front = face(
        world,
        holder,
        "Front",
        Color::rgb(0.38, 0.55, 0.98),
        Color::rgb(0.25, 0.32, 0.86),
    );
    let back = face(
        world,
        holder,
        "Back",
        Color::rgb(0.98, 0.56, 0.42),
        Color::rgb(0.88, 0.3, 0.45),
    );
    // Back to back: the back starts half a turn round, so the two together
    // read as one card. Each hides while it faces away.
    let turn = Perspective::FLAT
        .with_distance(700.0)
        .with_backface(Backface::Hidden);
    world.insert(front, turn);
    world.insert(
        back,
        Perspective {
            rotate_y: -PI,
            ..turn
        },
    );
    text(world, column, "Flip card", 14.0, 600, MUTED);
    [front, back]
}

/// A clipped half of a digit with the whole glyph inside, shifted so the
/// half shows. Returns the half and its label.
fn half(world: &mut World, cell: Entity, upper: bool, value: u32) -> (Entity, Entity) {
    let half = world.spawn((
        Layout {
            width: Size::Px(DIGIT_W),
            height: Size::Px(HALF_H),
            ..Layout::column()
        },
        Absolute {
            left: Some(0.0),
            top: Some(if upper { 0.0 } else { HALF_H + HINGE }),
            ..Absolute::default()
        },
        Color::rgb(0.16, 0.17, 0.2),
        if upper {
            Corners([8.0, 8.0, 0.0, 0.0])
        } else {
            Corners([0.0, 0.0, 8.0, 8.0])
        },
    ));
    set_parent(world, half, cell);
    let glyph = world.spawn((
        Layout {
            width: Size::Px(DIGIT_W),
            height: Size::Px(DIGIT_H),
            ..Layout::column()
        },
        Align::center(),
        Absolute {
            left: Some(0.0),
            top: Some(if upper { 0.0 } else { -(HALF_H + HINGE) }),
            ..Absolute::default()
        },
    ));
    set_parent(world, glyph, half);
    let label = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Hug,
            ..Layout::column()
        },
        Label::new(value.to_string()).with_color(FLAP_INK),
        TextStyle {
            size: 72.0,
            weight: 700,
            align: TextAlign::Center,
            ..TextStyle::default()
        },
    ));
    set_parent(world, label, glyph);
    (half, label)
}

fn counter(world: &mut World, row: Entity) -> Vec<Digit> {
    let column = column(world, row, 12.0);
    let cells = world.spawn(Layout {
        axis: Axis::Row,
        gap: 8.0,
        width: Size::Hug,
        height: Size::Hug,
        ..Layout::row()
    });
    set_parent(world, cells, column);
    let mut digits = Vec::new();
    for value in digits_of(COUNT_START) {
        let cell = world.spawn(Layout {
            width: Size::Px(DIGIT_W),
            height: Size::Px(DIGIT_H),
            ..Layout::column()
        });
        set_parent(world, cell, cells);
        let (top, top_label) = half(world, cell, true, value);
        let (bottom, bottom_label) = half(world, cell, false, value);
        let (flap_top, flap_top_label) = half(world, cell, true, value);
        let (flap_bottom, flap_bottom_label) = half(world, cell, false, value);
        // Each flap turns about the hinge: the upper one about its bottom
        // edge, the lower one about its top edge. The lower flap waits
        // upright, edge-on, until the upper one has fallen.
        let hinge = Perspective::FLAT
            .with_distance(400.0)
            .with_backface(Backface::Hidden);
        world.insert(flap_top, hinge.with_origin(0.5, 1.0));
        world.insert(flap_bottom, hinge.with_origin(0.5, 0.0));
        digits.push(Digit {
            top,
            bottom,
            flap_top,
            flap_bottom,
            labels: [top_label, bottom_label, flap_top_label, flap_bottom_label],
            value,
        });
    }
    text(
        world,
        column,
        "Split-flap: RotateX about the hinge",
        14.0,
        600,
        MUTED,
    );
    digits
}

fn wipe_row(world: &mut World, root: Entity) -> Vec<Entity> {
    let row = world.spawn(Layout {
        axis: Axis::Row,
        gap: 18.0,
        padding: 16.0,
        width: Size::Fill,
        height: Size::Hug,
        ..Layout::row()
    });
    set_parent(world, row, root);
    let tints = [
        (0.38, 0.55, 0.98),
        (0.55, 0.42, 0.95),
        (0.9, 0.42, 0.7),
        (0.98, 0.56, 0.42),
        (0.95, 0.75, 0.3),
        (0.36, 0.82, 0.64),
    ];
    let mut panels = Vec::new();
    for ((pattern, name), (r, g, b)) in patterns().into_iter().zip(tints) {
        let column = column(world, row, 10.0);
        let panel = world.spawn((
            Layout {
                width: Size::Px(124.0),
                height: Size::Px(124.0),
                ..Layout::column()
            },
            Align::center(),
            Color::rgb(1.0, 1.0, 1.0),
            Corners::all(14.0),
            Gradient::vertical(Color::rgb(r, g, b), Color::rgb(r * 0.7, g * 0.7, b * 0.75)),
            Wipe {
                softness: 2.0,
                ..Wipe::new(pattern, 0.0)
            },
        ));
        set_parent(world, panel, column);
        let mark = world.spawn((
            Layout {
                width: Size::Px(40.0),
                height: Size::Px(40.0),
                ..Layout::column()
            },
            Color::rgba(1.0, 1.0, 1.0, 0.85),
            Corners::all(20.0),
        ));
        set_parent(world, mark, panel);
        text(world, column, name, 14.0, 600, MUTED);
        panels.push(panel);
    }
    panels
}

/// Decimal digits of `value`, most significant first, padded to [`DIGITS`].
pub fn digits_of(value: u32) -> [u32; DIGITS] {
    let mut out = [0; DIGITS];
    let mut rest = value;
    for slot in out.iter_mut().rev() {
        *slot = rest % 10;
        rest /= 10;
    }
    out
}

fn tween(seconds: f32, easing: Easing) -> Anim {
    Anim::new(Curve::tween(seconds, easing))
}

fn set_text(world: &mut World, label: Entity, value: u32) {
    world.insert(label, Label::new(value.to_string()).with_color(FLAP_INK));
}

/// Start every beat the clock has reached since the last frame.
fn drive(world: &mut World) {
    let now = world
        .resource::<Time>()
        .map_or(0.0, |time| time.now.as_secs_f64());
    let Some(fx) = world.resource::<Fx>() else {
        return;
    };
    let flips = (now / FLIP_PERIOD) as u64;
    let count = (now / COUNT_PERIOD) as u64;
    let wipes = (now / (WIPE_PERIOD * 0.5)) as u64;
    let (card, digits, panels) = (fx.card, fx.digits.clone(), fx.panels.clone());
    let (old_flips, old_count, old_wipes) = (fx.flips, fx.count, fx.wipes);
    if flips > old_flips {
        // Front turns from n half-turns to n + 1; the back stays half a turn
        // behind it.
        let front = flips as f32 * PI;
        let ease = tween(FLIP_SECONDS, Easing::EaseInOut);
        motion::animate(world, card[0], Prop::RotateY, front, ease);
        motion::animate(world, card[1], Prop::RotateY, front - PI, ease);
    }
    let mut digits = digits;
    if count > old_count {
        let value = COUNT_START + count as u32;
        for (digit, new) in digits.iter_mut().zip(digits_of(value)) {
            if digit.value != new {
                flap(world, digit, new);
            }
        }
    }
    if wipes > old_wipes {
        // Even half-cycles wipe out, odd ones wipe back in.
        let target = if wipes % 2 == 1 { 1.0 } else { 0.0 };
        for (i, panel) in panels.iter().enumerate() {
            let anim = tween(WIPE_SECONDS, Easing::EaseInOut).delay(i as f32 * WIPE_STAGGER);
            motion::animate(world, *panel, Prop::Wipe, target, anim);
        }
    }
    if let Some(fx) = world.resource_mut::<Fx>() {
        fx.flips = flips;
        fx.count = count;
        fx.wipes = wipes;
        fx.digits = digits;
    }
}

/// Turn `digit` from its value to `new`: the old top half falls forward to
/// edge-on, then the new bottom half lands from upright.
fn flap(world: &mut World, digit: &mut Digit, new: u32) {
    let old = digit.value;
    let [top, bottom, flap_top, flap_bottom] = digit.labels;
    set_text(world, top, new);
    set_text(world, bottom, old);
    set_text(world, flap_top, old);
    set_text(world, flap_bottom, new);
    motion::set(world, digit.flap_top, Prop::RotateX, 0.0);
    motion::set(world, digit.flap_bottom, Prop::RotateX, FRAC_PI_2);
    // Negative tips the upper flap's top edge toward the viewer and down.
    motion::animate(
        world,
        digit.flap_top,
        Prop::RotateX,
        -FRAC_PI_2,
        tween(FLAP_SECONDS, Easing::EaseIn),
    );
    motion::animate(
        world,
        digit.flap_bottom,
        Prop::RotateX,
        0.0,
        tween(FLAP_SECONDS, Easing::EaseOut).delay(FLAP_SECONDS),
    );
    digit.value = new;
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, PI};
    use std::sync::Arc;
    use std::time::Duration;

    use rndr_core::filter::Wipe;
    use rndr_core::{App, Label, ManualClock, Perspective, World};

    use super::*;

    /// The showcase on a fake clock, after its first frame.
    fn showcase() -> (App, Arc<ManualClock>) {
        let mut app = app();
        let clock = Arc::new(ManualClock::new());
        app.set_clock(Arc::clone(&clock) as Arc<dyn rndr_core::clock::Clock>);
        app.update();
        (app, clock)
    }

    /// Run frames at 60 Hz until `seconds` have passed.
    fn run(app: &mut App, clock: &ManualClock, seconds: f64) {
        for _ in 0..(seconds * 60.0).ceil() as u32 {
            clock.advance(Duration::from_secs_f64(1.0 / 60.0));
            app.update();
        }
    }

    fn turn(world: &World, entity: Entity) -> Perspective {
        *world.get::<Perspective>(entity).expect("perspective")
    }

    fn text_of(world: &World, entity: Entity) -> String {
        world.get::<Label>(entity).expect("label").text.clone()
    }

    fn fx(world: &World) -> &Fx {
        world.resource::<Fx>().expect("fx state")
    }

    #[test]
    fn the_stepped_clock_advances_a_step_a_frame_and_holds_at_its_stop() {
        let mut app = app_stepped(0.25, Some(1.0));
        let mut seen = Vec::new();
        for _ in 0..7 {
            app.update();
            let now = app
                .world_mut()
                .resource::<rndr_core::Time>()
                .expect("time")
                .now;
            seen.push(now.as_secs_f64());
        }
        assert_eq!(seen, [0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0]);
        // The demo reads the stepped time: held at 1.0, no beat has come,
        // and once the clock passes COUNT_PERIOD the counter steps.
        let state = fx(app.world_mut());
        assert_eq!((state.flips, state.count), (0, 0));
        let mut app = app_stepped(0.4, Some(COUNT_PERIOD + 0.4));
        for _ in 0..8 {
            app.update();
        }
        assert_eq!(fx(app.world_mut()).count, 1);
    }

    #[test]
    fn digits_pad_to_four() {
        assert_eq!(digits_of(7), [0, 0, 0, 7]);
        assert_eq!(digits_of(1996), [1, 9, 9, 6]);
        assert_eq!(digits_of(12345), [2, 3, 4, 5]);
    }

    #[test]
    fn the_card_starts_front_up_and_flips_to_its_back() {
        let (mut app, clock) = showcase();
        let [front, back] = fx(app.world_mut()).card;
        let world = app.world_mut();
        assert!(turn(world, front).shows());
        assert!(!turn(world, back).shows(), "the back starts facing away");
        assert_eq!(turn(world, front).backface, Backface::Hidden);

        run(
            &mut app,
            &clock,
            FLIP_PERIOD + f64::from(FLIP_SECONDS) + 0.2,
        );
        let world = app.world_mut();
        let (front, back) = (turn(world, front), turn(world, back));
        assert!((front.rotate_y - PI).abs() < 1.0e-3, "{front:?}");
        assert!(back.rotate_y.abs() < 1.0e-3, "{back:?}");
        assert!(!front.shows() && back.shows());
        assert_eq!(front.distance, 700.0, "the turn keeps the card's distance");
    }

    #[test]
    fn the_counter_steps_and_its_flaps_land() {
        let (mut app, clock) = showcase();
        run(
            &mut app,
            &clock,
            COUNT_PERIOD + f64::from(FLAP_SECONDS) * 2.0 + 0.2,
        );
        let world = app.world_mut();
        let digits = fx(world).digits.clone();
        let shown: Vec<u32> = digits.iter().map(|digit| digit.value).collect();
        assert_eq!(shown, digits_of(COUNT_START + 1).to_vec());
        let last = digits[DIGITS - 1];
        let [top, bottom, flap_top, flap_bottom] = last.labels;
        assert_eq!(text_of(world, top), "7");
        assert_eq!(text_of(world, bottom), "6", "covered by the lower flap");
        assert_eq!(text_of(world, flap_top), "6");
        assert_eq!(text_of(world, flap_bottom), "7");
        let upper = turn(world, last.flap_top);
        let lower = turn(world, last.flap_bottom);
        assert!((upper.rotate_x + FRAC_PI_2).abs() < 1.0e-3, "{upper:?}");
        assert!(!upper.shows(), "the fallen flap is edge-on and hidden");
        assert!(lower.rotate_x.abs() < 1.0e-3 && lower.shows(), "{lower:?}");
        assert_eq!(upper.origin, [0.5, 1.0]);
        assert_eq!(lower.origin, [0.5, 0.0]);
        // Unchanged digits did not flap.
        let first = digits[0];
        assert_eq!(turn(world, first.flap_top).rotate_x, 0.0);
    }

    #[test]
    fn each_panel_wipes_out_along_its_pattern_and_back() {
        let (mut app, clock) = showcase();
        // The last panel starts five staggers late; all hold briefly once done.
        let tail = f64::from(WIPE_SECONDS + WIPE_STAGGER * 5.0) + 0.05;
        run(&mut app, &clock, WIPE_PERIOD * 0.5 + tail);
        let world = app.world_mut();
        let panels = fx(world).panels.clone();
        for (panel, (pattern, name)) in panels.iter().zip(patterns()) {
            let wipe = world.get::<Wipe>(*panel).copied().expect("wipe");
            assert_eq!(wipe.pattern, pattern, "{name} keeps its pattern");
            assert!((wipe.amount - 1.0).abs() < 1.0e-3, "{name}: {wipe:?}");
        }
        run(&mut app, &clock, WIPE_PERIOD * 0.5);
        let world = app.world_mut();
        for panel in &panels {
            let wipe = world.get::<Wipe>(*panel).copied().expect("wipe");
            assert!(wipe.amount.abs() < 1.0e-3, "{wipe:?}");
        }
    }
}
