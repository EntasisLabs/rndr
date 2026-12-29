//! The apps that fly by. They are made like any other app with `rndr_kit`, and they run.

use rndr_core::{Color, GradientStop, Icon, World};
use rndr_kit::{view, Cx, UiConsumer, View};
use rndr_paint::{Canvas, Cap, FillRule, Join, Path, PathGradient, SceneLayer, Stroke};
use rndr_ui::{AvatarStatus, CalendarDate};

use crate::making::{blend, mix, smooth};
use crate::style::{ink, EDGE, NEAR, ROOM, TIGHT, WIDE};

/// Something that goes on by itself.
pub(super) trait Lives: UiConsumer<Action = ()> + 'static {
    /// What it shows at a time of the film.
    fn live(&mut self, at: f32);
}

fn gradient(from: [f32; 2], to: [f32; 2], colors: &[Color]) -> PathGradient {
    let last = (colors.len() - 1) as f32;
    let stop = |(at, color): (usize, &Color)| GradientStop {
        offset: at as f32 / last,
        color: *color,
    };
    PathGradient::linear(from, to, colors.iter().enumerate().map(stop).collect())
}

/// A player with a record on.
#[derive(Default)]
pub(super) struct Player {
    at: f32,
}

/// The picture on the record: the sun over a road that comes closer.
fn cover(canvas: &mut Canvas, [wide, high]: [f32; 2], at: f32) {
    let frame = rndr_core::Rect {
        x: 0.0,
        y: 0.0,
        w: wide,
        h: high,
    };
    canvas.push_layer(SceneLayer::clip_round_rect(frame, 16.0));
    let all = Path::polygon(&[[0.0, 0.0], [wide, 0.0], [wide, high], [0.0, high]]);
    let sky = [ink(0x1b1147), ink(0x7b2a8c), ink(0xff5f7e), ink(0xffb86b)];
    canvas.fill_gradient(
        all,
        gradient([0.0, 0.0], [0.0, high * 0.7], &sky),
        FillRule::NonZero,
    );
    let sun = [wide * 0.5, high * 0.48];
    let round = Path::ellipse(sun, [wide * 0.25; 2]);
    let light = gradient(
        [0.0, high * 0.2],
        [0.0, high * 0.7],
        &[ink(0xfff0a8), ink(0xff4f86)],
    );
    canvas.fill_gradient(round, light, FillRule::NonZero);
    for band in 0..5 {
        let share = band as f32 / 5.0;
        let y = high * (0.46 + share * 0.2);
        let thick = 2.0 + share * 7.0;
        let bar = Path::polygon(&[[0.0, y], [wide, y], [wide, y + thick], [0.0, y + thick]]);
        canvas.fill(
            bar,
            blend(ink(0xe4496f), ink(0xff8f70), share),
            FillRule::NonZero,
        );
    }
    let ground = high * 0.66;
    let floor = Path::polygon(&[[0.0, ground], [wide, ground], [wide, high], [0.0, high]]);
    canvas.fill_gradient(
        floor,
        gradient([0.0, ground], [0.0, high], &[ink(0x3a1259), ink(0x120824)]),
        FillRule::NonZero,
    );
    let line = ink(0xff7ad9).with_alpha(0.75);
    for ray in -9..=9 {
        let x = ray as f32;
        let from = [wide * 0.5 + x * 9.0, ground];
        canvas.stroke(
            Path::line(from, [wide * 0.5 + x * 62.0, high]),
            line,
            Stroke::solid(1.2),
        );
    }
    for row in 0..9 {
        let far = (row as f32 + (at * 1.6).fract()) / 9.0;
        let y = ground + (high - ground) * far * far;
        canvas.stroke(
            Path::line([0.0, y], [wide, y]),
            line,
            Stroke::solid(0.6 + far * 1.2),
        );
    }
    canvas.pop_layer();
}

impl UiConsumer for Player {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let at = self.at;
        let gone = 62.0 + at;
        let clock = |time: f32| format!("{}:{:02}", time as u32 / 60, time as u32 % 60);
        Column {
            height: Fill,
            padding: EDGE,
            gap: ROOM,
            align: Stretch,
            cover: Canvas(
                "Cover",
                height = 316,
                draw = move |_: &World, canvas: &mut Canvas, size| cover(canvas, size, at),
            ),
            name: Row {
                align: Center,
                words: Column {
                    gap: TIGHT,
                    title: Text("Night Drive", role = Title),
                    by: Text("The Borrow Checkers", role = Secondary),
                },
                push: Spacer,
                like: IconButton(Icon::Heart, label = "Like"),
            },
            along: Slider(
                "Along",
                value = gone,
                min = 0.0,
                max = 214.0,
                show_label = false,
            ),
            times: Row {
                gone: Text(clock(gone), role = Caption),
                push: Spacer,
                left: Text(clock(214.0), role = Caption),
            },
            keys: Row {
                gap: ROOM,
                justify: Center,
                align: Center,
                back: IconButton(Icon::ChevronsLeft, label = "Back"),
                stop: Button("Pause", icon = Icon::Pause, variant = Primary),
                next: IconButton(Icon::ChevronsRight, label = "Next"),
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Player {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// Friends, talking about tonight.
#[derive(Default)]
pub(super) struct Chat {
    at: f32,
}

/// When something is said, by whom, and what.
const SAID: [(f32, &str, &str); 9] = [
    (-9.0, "Maya", "Is the new build out?"),
    (-8.0, "Jonas", "Since this morning"),
    (-7.0, "Ada", "It draws the whole city now"),
    (1.5, "Maya", "At night too?"),
    (3.0, "Ada", "At night. In the rain."),
    (5.0, "Jonas", "And this chat?"),
    (
        7.0,
        "Ada",
        "This chat is on a sheet of glass, two metres wide",
    ),
    (9.0, "Maya", "Wait. We are in the movie?"),
    (11.5, "Ada", "Wave!"),
];

impl UiConsumer for Chat {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        // The next thing Ada says is being written.
        let next = SAID
            .iter()
            .find(|(when, who, _)| *who == "Ada" && *when > self.at);
        let draft = next.map_or(String::new(), |(when, _, text)| {
            let share = smooth(when - 1.6, when - 0.3, self.at);
            text.chars()
                .take((share * text.len() as f32) as usize)
                .collect()
        });
        Column {
            height: Fill,
            top: Row {
                gap: ROOM,
                padding: ROOM,
                align: Center,
                title: Text("Release night", role = Heading),
                push: Spacer,
                here: Avatars {
                    max: 3,
                    people: for name in ["Ada", "Maya", "Jonas"] {
                        Avatar(name, key = name, status = AvatarStatus::Online)
                    },
                },
            },
            line: Divider,
            chat: Conversation {
                label: "Release night",
                names: true,
                messages: for (at, (_, who, text)) in SAID
                    .iter()
                    .enumerate()
                    .filter(|(_, said)| said.0 <= self.at)
                {
                    Message(
                        *text,
                        key = at,
                        own = *who == "Ada",
                        sender = *who,
                        at = at as i64 * 60,
                        day = "Today",
                        time = format!("23:{:02}", 40 + at),
                    )
                },
            },
            write: Row {
                gap: NEAR,
                padding: ROOM,
                align: Center,
                me: Avatar("Ada", size = 28),
                draft: Composer("Message", value = draft, placeholder = "Write to everyone"),
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Chat {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// Numbers that go up.
#[derive(Default)]
pub(super) struct Sales {
    at: f32,
}

fn curve(canvas: &mut Canvas, [wide, high]: [f32; 2], at: f32) {
    let value = |x: f32| {
        let wave = (x * 1.3).sin() * 0.12 + (x * 3.1 + 0.6).sin() * 0.06 + (x * 0.5).cos() * 0.1;
        (0.26 + x * 0.052 + wave).clamp(0.04, 0.98)
    };
    for row in 1..4 {
        let y = high * row as f32 / 4.0;
        canvas.stroke(
            Path::line([0.0, y], [wide, y]),
            ink(0x808898).with_alpha(0.22),
            Stroke::solid(1.0),
        );
    }
    let shown = mix(0.18, 1.0, smooth(1.0, 13.0, at));
    let points: Vec<_> = (0..=120)
        .map(|step| step as f32 / 120.0)
        .filter(|x| *x <= shown)
        .map(|x| [x * wide, high * (1.0 - value(x * 11.0))])
        .collect();
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let mut under = points.clone();
    under.extend([[last[0], high], [first[0], high]]);
    let blue = ink(0x3d7bff);
    let fade = gradient(
        [0.0, 0.0],
        [0.0, high],
        &[blue.with_alpha(0.42), blue.with_alpha(0.0)],
    );
    canvas.fill_gradient(Path::polygon(&under), fade, FillRule::NonZero);
    let mut line = Path::builder();
    line.move_to(*first);
    for point in &points[1..] {
        line.line_to(*point);
    }
    let stroke = Stroke::solid(3.2)
        .with_cap(Cap::Round)
        .with_join(Join::Round);
    canvas.stroke(line.build(), blue, stroke);
    canvas.fill(
        Path::ellipse(*last, [11.0; 2]),
        blue.with_alpha(0.25),
        FillRule::NonZero,
    );
    canvas.fill(Path::ellipse(*last, [5.0; 2]), blue, FillRule::NonZero);
}

impl UiConsumer for Sales {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let at = self.at;
        // A new number now and then, so that each has time to roll.
        let step = (at * 0.9).floor();
        let of = |from: f32, more: f32| {
            let number = (from + more * step) as u32;
            if number >= 1000 {
                format!("{},{:03}", number / 1000, number % 1000)
            } else {
                number.to_string()
            }
        };
        let cards = [
            ("Players", of(18_204.0, 617.0), "+12%"),
            ("Worlds", of(1_284.0, 23.0), "+8%"),
            ("Frames a second", of(118.0, 0.2), "+4%"),
        ];
        Column {
            height: Fill,
            padding: EDGE,
            gap: ROOM,
            align: Stretch,
            top: Row {
                gap: NEAR,
                align: Center,
                title: Text("Tonight", role = Title),
                live: Badge("Live", tone = Success),
                push: Spacer,
                again: IconButton(Icon::RefreshCw, label = "Refresh"),
                more: IconButton(Icon::SlidersHorizontal, label = "Filters"),
            },
            cards: Row {
                gap: ROOM,
                each: for (name, value, change) in cards {
                    Card {
                        key: name,
                        title: name,
                        gap: TIGHT,
                        value: RollingNumber(value, role = Title),
                        change: Badge(change, tone = Success),
                    }
                },
            },
            chart: Canvas(
                "Players over time",
                height = 208,
                draw = move |_: &World, canvas: &mut Canvas, size| curve(canvas, size, at),
            ),
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Sales {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// A week with something in it.
#[derive(Default)]
pub(super) struct Week {
    at: f32,
}

impl UiConsumer for Week {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let day = |day| CalendarDate::new(2026, 12, day).expect("a day in December");
        let plans = [
            ("Storyboards", 14, 9 * 60, 11 * 60),
            ("Lighting", 15, 10 * 60, 12 * 60 + 30),
            ("Lunch with Maya", 15, 13 * 60, 14 * 60),
            ("Score", 16, 9 * 60 + 30, 11 * 60 + 30),
            ("Sound", 17, 11 * 60, 13 * 60),
            ("Colour", 18, 9 * 60, 10 * 60 + 30),
            ("Premiere", 18, 13 * 60, 15 * 60),
        ];
        let count = 3 + (self.at * 0.6) as usize;
        Column {
            height: Fill,
            padding: ROOM,
            gap: ROOM,
            align: Stretch,
            week: HourGrid {
                label: "Week",
                first: Some(day(14)),
                days: 5,
                selected: Some(day(16)),
                today: Some(day(16)),
                now: 10 * 60 + 20,
                height: Fill,
                plans: for (title, on, start, end) in plans.into_iter().take(count) {
                    CalendarEvent(title, key = title, day = day(on), start = start, end = end)
                },
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Week {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// The code of a small app, being written.
#[derive(Default)]
pub(super) struct Code {
    at: f32,
}

const SOURCE: &str = r#"#[view]
fn view(&self) -> View<Act> {
    Column {
        padding: 24,
        gap: 12,
        title: Text("The lamp in the hall"),
        light: Switch(
            "On",
            checked = self.on,
            on_change = Flip,
        ),
    }
}

fn handle(&mut self, act: Act, _: &mut Cx<Self>) {
    match act {
        Act::Flip(on) => self.on = on,
    }
}"#;

impl UiConsumer for Code {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let share = smooth(-2.0, 10.0, self.at);
        let written: String = SOURCE
            .chars()
            .take((share * SOURCE.len() as f32) as usize)
            .collect();
        Column {
            height: Fill,
            padding: ROOM,
            gap: ROOM,
            align: Stretch,
            top: Row {
                align: Center,
                gap: NEAR,
                name: Text("lamp.rs", role = Heading),
                kind: Badge("Rust", tone = Accent),
                push: Spacer,
                run: Button("Run", icon = Icon::Play, variant = Primary),
            },
            code: CodeEditor("lamp.rs", value = written, gutter = true, height = Fill),
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Code {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// The settings, where someone turns off the light.
#[derive(Default)]
pub(super) struct Settings {
    at: f32,
}

/// When it gets dark.
pub(super) const DARK: f32 = 13.6;

impl UiConsumer for Settings {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let at = self.at;
        Column {
            height: Fill,
            padding: EDGE,
            gap: WIDE,
            align: Stretch,
            title: Text("Display", role = Title),
            look: Segmented(
                "Appearance",
                options = [(0, "Light"), (1, "Dark")],
                selected = i32::from(at >= DARK),
            ),
            bright: Slider(
                "Brightness",
                value = mix(86.0, 38.0, smooth(9.6, 12.4, at)),
                min = 0.0,
                max = 100.0,
            ),
            line: Divider,
            warm: Switch("Warmer after sunset", checked = at > 8.8),
            calm: Switch("Less motion", checked = false),
            glass: Switch("Glass", checked = at > 1.0),
            push: Spacer,
            done: Button("Done", variant = Primary),
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Settings {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}

/// A board of trains, with leaves that flip.
#[derive(Default)]
pub(super) struct Trains {
    at: f32,
}

const TRAINS: [(&str, &str, &str); 7] = [
    ("21:04", "LISBON", "A2"),
    ("21:15", "VIENNA", "B7"),
    ("21:32", "BERGEN", "C1"),
    ("21:47", "NAPLES", "A5"),
    ("22:10", "KRAKOW", "B3"),
    ("22:26", "MALAGA", "C4"),
    ("22:41", "PRAGUE", "A1"),
];

impl UiConsumer for Trains {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        let first = ((self.at + 1.0) / 6.0) as usize;
        let rows = (0..4).map(|row| (row, TRAINS[(first + row) % TRAINS.len()]));
        Column {
            height: Fill,
            padding: EDGE,
            gap: ROOM,
            title: Text("Departures", role = Title),
            rows: for (row, (time, place, gate)) in rows {
                Row {
                    key: row,
                    gap: WIDE,
                    time: SplitFlap(time, cells = 5),
                    place: SplitFlap(place, cycle = true, cells = 6),
                    gate: SplitFlap(gate, cycle = true, cells = 2),
                }
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

impl Lives for Trains {
    fn live(&mut self, at: f32) {
        self.at = at;
    }
}
