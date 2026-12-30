//! The signs over the street. Each is a small screen that goes on being drawn.

use std::f32::consts::TAU;

use rndr_core::{Color, GradientStop, Rect, World};
use rndr_motion::FaceCanvas;
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, PathGradient, SceneLayer, Stroke};

use crate::film::{write, Letters, Side};
use crate::making::{blend, chance, mix, smooth};
use crate::style::ink;

const NIGHT: Color = ink(0x07060c);
const ROSE: Color = ink(0xff3d7f);
const CYAN: Color = ink(0x35e0ff);
const AMBER: Color = ink(0xffb347);
const LIME: Color = ink(0x9dff6a);
const PALE: Color = ink(0xfff3e2);

/// A box on a sign, from its corner at the top left.
fn part(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        w: width,
        h: height,
    }
}

/// What draws a sign as it is at a time.
type Draw = fn(&World, &mut Canvas, f32);

/// A sign that is drawn again as often as it has something new to show.
pub(super) struct Sign {
    size: [f32; 2],
    /// How many pictures a second.
    pace: f32,
    draw: Draw,
    last: Option<(i32, FaceCanvas)>,
}

impl Sign {
    pub(super) const fn new(size: [f32; 2], pace: f32, draw: Draw) -> Self {
        Self {
            size,
            pace,
            draw,
            last: None,
        }
    }

    pub(super) fn at(&mut self, at: f32, world: &World) -> FaceCanvas {
        let step = (at * self.pace).floor() as i32;
        if let Some((drawn, canvas)) = &self.last {
            if *drawn == step {
                return canvas.clone();
            }
        }
        let mut canvas = Canvas::new();
        let [wide, high] = self.size;
        let all = Path::polygon(&[[0.0, 0.0], [wide, 0.0], [wide, high], [0.0, high]]);
        canvas.fill(all, NIGHT, FillRule::NonZero);
        (self.draw)(world, &mut canvas, step as f32 / self.pace);
        let canvas = FaceCanvas::new(canvas.into_scene(), wide, high);
        self.last = Some((step, canvas.clone()));
        canvas
    }
}

/// A tube of light along `path`.
fn tube(canvas: &mut Canvas, path: &Path, color: Color, wide: f32) {
    let line = |wide| {
        Stroke::solid(wide)
            .with_cap(Cap::Round)
            .with_join(Join::Round)
    };
    canvas.push_layer(SceneLayer::default().with_blur(wide * 1.6));
    canvas.stroke(path.clone(), color.with_alpha(0.8), line(wide * 2.2));
    canvas.pop_layer();
    canvas.stroke(path.clone(), color, line(wide));
    let mut hot = color;
    for side in [&mut hot.r, &mut hot.g, &mut hot.b] {
        *side = mix(*side, 1.0, 0.72);
    }
    canvas.stroke(path.clone(), hot, line(wide * 0.42));
}

/// Words that shine.
fn shine(
    world: &World,
    canvas: &mut Canvas,
    words: &str,
    at: [f32; 2],
    letters: Letters,
    color: Color,
) {
    canvas.push_layer(SceneLayer::default().with_blur(letters.size * 0.12));
    write(
        world,
        canvas,
        words,
        at,
        Side::Middle,
        letters,
        color.with_alpha(color.a * 0.9),
    );
    canvas.pop_layer();
    write(world, canvas, words, at, Side::Middle, letters, color);
}

fn edge(canvas: &mut Canvas, [wide, high]: [f32; 2], color: Color) {
    let frame = part(9.0, 9.0, wide - 18.0, high - 18.0);
    tube(canvas, &Path::round_rect(frame, 12.0), color, 3.6);
}

/// Words from top to bottom.
fn stack(
    world: &World,
    canvas: &mut Canvas,
    words: &str,
    top: [f32; 2],
    step: f32,
    letters: Letters,
    color: Color,
) {
    for (row, letter) in words.chars().enumerate() {
        let at = [top[0], top[1] + row as f32 * step];
        shine(
            world,
            canvas,
            letter.encode_utf8(&mut [0; 4]),
            at,
            letters,
            color,
        );
    }
}

pub(super) fn noodles(world: &World, canvas: &mut Canvas, at: f32) {
    edge(canvas, [130.0, 440.0], ROSE);
    // Steam that curls up from a bowl.
    for curl in 0..3 {
        let mut path = Path::builder();
        for step in 0..=14 {
            let up = step as f32 / 14.0;
            let sway = (up * 7.0 - at * 3.0 + curl as f32 * 1.3).sin() * 5.0 * up;
            let point = [44.0 + curl as f32 * 21.0 + sway, 62.0 - up * 34.0];
            if step == 0 {
                path.move_to(point);
            } else {
                path.line_to(point);
            }
        }
        tube(canvas, &path.build(), PALE, 2.4);
    }
    let mut bowl = Path::builder();
    bowl.move_to([26.0, 74.0]).line_to([104.0, 74.0]).cubic_to(
        [102.0, 104.0],
        [84.0, 112.0],
        [65.0, 112.0],
    );
    bowl.cubic_to([46.0, 112.0], [28.0, 104.0], [26.0, 74.0])
        .close();
    tube(canvas, &bowl.build(), AMBER, 4.0);
    stack(
        world,
        canvas,
        "NOODLE",
        [65.0, 154.0],
        49.0,
        Letters::new(50.0, 800),
        ROSE,
    );
}

pub(super) fn hotel(world: &World, canvas: &mut Canvas, at: f32) {
    edge(canvas, [120.0, 420.0], CYAN);
    for (row, letter) in "HOTEL".chars().enumerate() {
        // One of them has seen better days.
        let gone = row == 3 && chance((at * 14.0) as u32) < 0.35;
        let color = if gone { CYAN.with_alpha(0.12) } else { CYAN };
        let place = [60.0, 62.0 + row as f32 * 74.0];
        shine(
            world,
            canvas,
            letter.encode_utf8(&mut [0; 4]),
            place,
            Letters::new(66.0, 700),
            color,
        );
    }
}

pub(super) fn jazz(world: &World, canvas: &mut Canvas, at: f32) {
    edge(canvas, [320.0, 200.0], AMBER);
    shine(
        world,
        canvas,
        "JAZZ CELLAR",
        [160.0, 48.0],
        Letters::new(35.0, 700).apart(0.06),
        PALE,
    );
    for bar in 0..15 {
        let n = bar as f32;
        let beat = (1.0 - (at * 2.0).fract()).powi(2);
        let high = 0.25
            + 0.45 * ((at * (3.0 + n * 0.37) + n * 1.9).sin() * 0.5 + 0.5)
            + 0.3 * beat * (1.0 - n / 15.0);
        for cell in 0..(high * 11.0) as i32 {
            let cell = cell as f32;
            let color = if cell > 7.0 {
                ROSE
            } else if cell > 4.0 {
                AMBER
            } else {
                CYAN
            };
            let shape = part(30.0 + n * 17.6, 172.0 - cell * 9.6, 13.0, 6.6);
            canvas.fill(Path::round_rect(shape, 1.6), color, FillRule::NonZero);
        }
    }
}

pub(super) fn cat(world: &World, canvas: &mut Canvas, at: f32) {
    edge(canvas, [240.0, 240.0], LIME);
    let mut head = Path::builder();
    head.move_to([66.0, 112.0])
        .line_to([64.0, 44.0])
        .line_to([102.0, 72.0])
        .line_to([138.0, 72.0]);
    head.line_to([176.0, 44.0]).line_to([174.0, 112.0]);
    head.cubic_to([176.0, 158.0], [146.0, 172.0], [120.0, 172.0]);
    head.cubic_to([94.0, 172.0], [64.0, 158.0], [66.0, 112.0])
        .close();
    tube(canvas, &head.build(), PALE, 4.4);
    // It looks up and down the street, and blinks.
    let look = (at * 0.9).sin().signum() * 4.0;
    let open = 1.0
        - smooth(0.0, 0.06, (at * 0.45).fract()) * (1.0 - smooth(0.06, 0.12, (at * 0.45).fract()));
    for x in [97.0, 143.0] {
        let eye = Path::ellipse([x, 114.0], [11.0, (12.0 * open).max(1.6)]);
        canvas.fill(eye, LIME, FillRule::NonZero);
        canvas.fill(
            Path::ellipse([x + look, 114.0], [3.4, 9.0 * open]),
            NIGHT,
            FillRule::NonZero,
        );
    }
    let mut nose = Path::builder();
    nose.move_to([106.0, 146.0])
        .quad_to([113.0, 155.0], [120.0, 146.0])
        .quad_to([127.0, 155.0], [134.0, 146.0]);
    tube(canvas, &nose.build(), ROSE, 3.0);
    shine(
        world,
        canvas,
        "CAT CAFE",
        [120.0, 203.0],
        Letters::new(29.0, 700).apart(0.1),
        LIME,
    );
}

pub(super) fn market(world: &World, canvas: &mut Canvas, at: f32) {
    let price = |x: f32| {
        (x * 0.31).sin() * 13.0 + (x * 0.83 + 1.0).sin() * 8.0 + (x * 2.1).sin() * 4.0 - x * 0.55
    };
    let start = at * 2.4;
    let point = |step: i32| {
        let x = step as f32 * 0.5;
        [
            18.0 + step as f32 * 7.1,
            152.0 + price(start + x) + start * 0.55,
        ]
    };
    for row in 0..5 {
        let y = 86.0 + row as f32 * 28.0;
        canvas.stroke(
            Path::line([18.0, y], [302.0, y]),
            Color::WHITE.with_alpha(0.1),
            Stroke::solid(1.0),
        );
    }
    let line: Vec<_> = (0..=40).map(point).collect();
    let mut under = line.clone();
    under.extend([[302.0, 214.0], [18.0, 214.0]]);
    canvas.fill(
        Path::polygon(&under),
        LIME.with_alpha(0.16),
        FillRule::NonZero,
    );
    let mut path = Path::builder();
    path.move_to(line[0]);
    for at in &line[1..] {
        path.line_to(*at);
    }
    tube(canvas, &path.build(), LIME, 3.2);
    write(
        world,
        canvas,
        "RNDR",
        [18.0, 40.0],
        Side::Right,
        Letters::new(40.0, 800),
        PALE,
    );
    let up = 4.2 + (at * 0.7).sin() * 0.6;
    write(
        world,
        canvas,
        &format!("+{up:.2}%"),
        [302.0, 40.0],
        Side::Left,
        Letters::new(32.0, 600),
        LIME,
    );
}

pub(super) fn arcade(world: &World, canvas: &mut Canvas, at: f32) {
    const SHAPES: [[u16; 8]; 2] = [
        [
            0b001_0000_0100,
            0b000_1000_1000,
            0b001_1111_1100,
            0b011_0111_0110,
            0b111_1111_1111,
            0b101_1111_1101,
            0b101_0000_0101,
            0b000_1101_1000,
        ],
        [
            0b001_0000_0100,
            0b100_1000_1001,
            0b101_1111_1101,
            0b111_0111_0111,
            0b111_1111_1111,
            0b011_1111_1110,
            0b001_0000_0100,
            0b010_0000_0010,
        ],
    ];
    edge(canvas, [320.0, 180.0], ROSE);
    let step = (at * 3.0) as usize;
    for (which, color) in [CYAN, LIME, ROSE].into_iter().enumerate() {
        let x = 36.0 + which as f32 * 88.0 + [0.0, 6.0, 12.0, 6.0][step % 4];
        for (row, bits) in SHAPES[(step + which) % 2].iter().enumerate() {
            for column in (0..11).filter(|column| bits >> column & 1 == 1) {
                let at = part(x + column as f32 * 6.0, 30.0 + row as f32 * 6.0, 5.4, 5.4);
                canvas.fill(Path::round_rect(at, 0.0), color, FillRule::NonZero);
            }
        }
    }
    shine(
        world,
        canvas,
        "ARCADE",
        [160.0, 128.0],
        Letters::new(54.0, 900).apart(0.12),
        PALE,
    );
}

/// Letters of small lamps that run past.
pub(super) fn ticker(world: &World, canvas: &mut Canvas, at: f32) {
    const WORDS: &str =
        "LAST TRAIN 00:12   •   TAKE YOUR UMBRELLA   •   CLEAR SKIES BY MIDNIGHT   •   ";
    let letters = Letters::new(44.0, 700).apart(0.06);
    let step = (at * 110.0) % 1980.0;
    for turn in 0..2 {
        let at = [20.0 - step + turn as f32 * 1980.0, 32.0];
        write(world, canvas, WORDS, at, Side::Right, letters, AMBER);
    }
    // The dark between the lamps.
    let line = NIGHT.with_alpha(0.75);
    for x in 0..110 {
        let x = x as f32 * 6.0;
        canvas.stroke(Path::line([x, 0.0], [x, 64.0]), line, Stroke::solid(1.6));
    }
    for y in 0..11 {
        let y = y as f32 * 6.0;
        canvas.stroke(Path::line([0.0, y], [640.0, y]), line, Stroke::solid(1.6));
    }
}

pub(super) fn records(world: &World, canvas: &mut Canvas, at: f32) {
    edge(canvas, [240.0, 240.0], ROSE);
    canvas.push_transform(Affine::rotate(at * 1.9).then(Affine::translate(120.0, 106.0)));
    for ring in 0..5 {
        let path = Path::ellipse([0.0, 0.0], [66.0 - ring as f32 * 8.0; 2]);
        let color = Color::WHITE.with_alpha(if ring == 0 { 0.9 } else { 0.28 });
        canvas.stroke(
            path,
            color,
            Stroke::solid(if ring == 0 { 4.0 } else { 1.6 }),
        );
    }
    canvas.fill(
        Path::ellipse([0.0, 0.0], [22.0; 2]),
        ROSE,
        FillRule::NonZero,
    );
    let mut glint = Path::builder();
    for step in 0..=8 {
        let turn = 0.2 + step as f32 / 8.0 * TAU * 0.14;
        let at = [turn.cos() * 48.0, turn.sin() * 48.0];
        if step == 0 {
            glint.move_to(at);
        } else {
            glint.line_to(at);
        }
    }
    tube(canvas, &glint.build(), CYAN, 5.0);
    canvas.pop_transform();
    shine(
        world,
        canvas,
        "RECORDS",
        [120.0, 206.0],
        Letters::new(30.0, 800).apart(0.12),
        PALE,
    );
}

/// A wall with windows. Someone is home behind some of them.
pub(super) fn windows(seed: u32) -> FaceCanvas {
    const SIDE: [f32; 2] = [420.0, 700.0];
    let mut canvas = Canvas::new();
    let all = Path::polygon(&[[0.0, 0.0], [SIDE[0], 0.0], SIDE, [0.0, SIDE[1]]]);
    canvas.fill(
        all,
        ink([0x17141d, 0x141820, 0x1b1517][seed as usize % 3]),
        FillRule::NonZero,
    );
    for floor in 0..8 {
        for column in 0..5 {
            let which = seed * 97 + floor * 11 + column;
            let place = part(
                20.0 + column as f32 * 80.0,
                18.0 + floor as f32 * 86.0,
                58.0,
                54.0,
            );
            let home = chance(which) < 0.34;
            let glass = if home {
                [ink(0xffc27a), ink(0xffdca8), ink(0x9fd0ff)][(which * 7 % 3) as usize]
                    .with_alpha(mix(0.45, 1.0, chance(which + 5)))
            } else {
                ink(0x0b0e16)
            };
            canvas.fill(Path::round_rect(place, 2.0), glass, FillRule::NonZero);
            if home {
                // Curtains.
                let cloth = mix(8.0, 26.0, chance(which + 9));
                for x in [place.x, place.x + place.w - cloth] {
                    canvas.fill(
                        Path::round_rect(part(x, place.y, cloth, 54.0), 0.0),
                        ink(0x4a2a1c).with_alpha(0.6),
                        FillRule::NonZero,
                    );
                }
            }
            let frame = ink(0x2c2a33);
            canvas.stroke(Path::round_rect(place, 2.0), frame, Stroke::solid(4.0));
            let middle = place.x + place.w * 0.5;
            canvas.stroke(
                Path::line([middle, place.y], [middle, place.y + 54.0]),
                frame,
                Stroke::solid(2.6),
            );
        }
    }
    FaceCanvas::new(canvas.into_scene(), SIDE[0], SIDE[1])
}

/// The front of a shop, seen from the street.
pub(super) fn shop(seed: u32) -> FaceCanvas {
    const SIDE: [f32; 2] = [480.0, 260.0];
    let light = [ink(0xffc27e), ink(0xffa860), ink(0xa8d8ff), ink(0xffb48c)][seed as usize % 4];
    let mut canvas = Canvas::new();
    let block = |canvas: &mut Canvas, x: f32, y: f32, wide: f32, high: f32, color: Color| {
        canvas.fill(
            Path::round_rect(part(x, y, wide, high), 0.0),
            color,
            FillRule::NonZero,
        );
    };
    // Brightest under the ceiling.
    let shade = |share: f32| blend(ink(0x140c10), light, share);
    let stop = |offset, share| GradientStop {
        offset,
        color: shade(share),
    };
    let stops = vec![stop(0.0, 0.9), stop(0.35, 0.62), stop(1.0, 0.2)];
    let all = Path::polygon(&[[0.0, 0.0], [SIDE[0], 0.0], SIDE, [0.0, SIDE[1]]]);
    let air = PathGradient::linear([0.0, 0.0], [0.0, SIDE[1]], stops);
    canvas.fill_gradient(all, air, FillRule::NonZero);
    if seed == 0 {
        // Shelves, full of things.
        for shelf in 0..5 {
            let y = 62.0 + shelf as f32 * 38.0;
            block(&mut canvas, 0.0, y, SIDE[0], 3.0, ink(0x2a1a16));
            let mut x = 4.0;
            let mut which = seed * 131 + shelf * 37;
            while x < SIDE[0] {
                which += 1;
                let wide = mix(4.0, 11.0, chance(which));
                let high = mix(12.0, 27.0, chance(which + 400));
                let color = [0x6d2f3a, 0x2c4a5b, 0x8f6a3a, 0x3f5b46, 0x4a3f62, 0x7c7468]
                    [(which * 5 % 6) as usize];
                let color = blend(ink(0x0d090c), ink(color), 0.9 - shelf as f32 * 0.13);
                block(&mut canvas, x, y - high, wide, high, color);
                x += wide
                    + if chance(which + 800) < 0.15 {
                        14.0
                    } else {
                        1.0
                    };
            }
        }
    } else if seed == 2 {
        // Washing machines, all in a row.
        for machine in 0..6 {
            let x = 12.0 + machine as f32 * 78.0;
            for y in [44.0, 138.0] {
                block(&mut canvas, x, y, 70.0, 88.0, ink(0x8ea3b4));
                block(&mut canvas, x, y, 70.0, 14.0, ink(0x53677a));
                let middle = [x + 35.0, y + 50.0];
                canvas.fill(
                    Path::ellipse(middle, [27.0; 2]),
                    ink(0x2a3947),
                    FillRule::NonZero,
                );
                let wet = [0x3a6f94, 0x8a4a5e, 0x23303c][((machine * 5 + y as u32) % 3) as usize];
                canvas.fill(
                    Path::ellipse(middle, [21.0; 2]),
                    ink(wet),
                    FillRule::NonZero,
                );
                canvas.fill(
                    Path::ellipse([x + 27.0, y + 42.0], [5.0; 2]),
                    Color::WHITE.with_alpha(0.5),
                    FillRule::NonZero,
                );
            }
        }
    } else {
        // A bar: lamps over it, and people who sit at it.
        for lamp in 0..6 {
            let x = 44.0 + lamp as f32 * 80.0;
            canvas.stroke(
                Path::line([x, 0.0], [x, 62.0]),
                ink(0x1a1014),
                Stroke::solid(2.0),
            );
            canvas.push_layer(SceneLayer::default().with_blur(16.0));
            canvas.fill(
                Path::ellipse([x, 76.0], [30.0, 24.0]),
                PALE.with_alpha(0.75),
                FillRule::NonZero,
            );
            canvas.pop_layer();
            canvas.fill(
                Path::ellipse([x, 72.0], [11.0, 11.0]),
                PALE,
                FillRule::NonZero,
            );
        }
        let dark = ink(0x190f13);
        for guest in 0..9 {
            let which = seed * 53 + guest;
            if chance(which) < 0.6 {
                let x = 30.0 + guest as f32 * 52.0 + mix(-6.0, 6.0, chance(which + 20));
                let y = mix(134.0, 146.0, chance(which + 40));
                canvas.fill(Path::ellipse([x, y], [11.0, 13.0]), dark, FillRule::NonZero);
                canvas.fill(
                    Path::round_rect(part(x - 21.0, y + 14.0, 42.0, 70.0), 15.0),
                    dark,
                    FillRule::NonZero,
                );
            }
        }
        block(&mut canvas, 0.0, 186.0, SIDE[0], 60.0, ink(0x2a1712));
    }
    // Panes, and a door.
    for x in [0.0, 118.0, 236.0, 354.0, 470.0] {
        block(&mut canvas, x, 0.0, 10.0, SIDE[1], ink(0x120e12));
    }
    block(&mut canvas, 0.0, 0.0, SIDE[0], 12.0, ink(0x120e12));
    block(&mut canvas, 0.0, 232.0, SIDE[0], 28.0, ink(0x120e12));
    FaceCanvas::new(canvas.into_scene(), SIDE[0], SIDE[1])
}

/// Rounds of a train at night, all lit.
pub(super) fn train() -> FaceCanvas {
    let mut canvas = Canvas::new();
    let block = |canvas: &mut Canvas, x: f32, y: f32, wide: f32, high: f32, color: Color| {
        canvas.fill(
            Path::round_rect(part(x, y, wide, high), 6.0),
            color,
            FillRule::NonZero,
        );
    };
    block(&mut canvas, 0.0, 0.0, 900.0, 150.0, ink(0x23262e));
    block(&mut canvas, 0.0, 108.0, 900.0, 12.0, ink(0x2f8f6a));
    for window in 0..10 {
        let x = 16.0 + window as f32 * 88.0;
        block(&mut canvas, x, 28.0, 72.0, 62.0, ink(0xffefcf));
        // People on their way home.
        for seat in 0..3 {
            if chance(window * 7 + seat) < 0.55 {
                let middle = [x + 14.0 + seat as f32 * 21.0, 66.0];
                canvas.fill(
                    Path::ellipse(middle, [7.0, 9.0]),
                    ink(0x2a2630),
                    FillRule::NonZero,
                );
                block(
                    &mut canvas,
                    middle[0] - 10.0,
                    73.0,
                    20.0,
                    17.0,
                    ink(0x2a2630),
                );
            }
        }
    }
    FaceCanvas::new(canvas.into_scene(), 900.0, 150.0)
}
