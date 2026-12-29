//! Inside a watch. Its parts come out of the dark, go together, and it runs: every wheel
//! turns as fast as its teeth say.

use std::f32::consts::{PI, TAU};

use rndr_core::{Color, GradientStop, World};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    Corner, Cube, Face, FaceCanvas, Floor, Light, LocalLight, Look, Make, PostProcess, Scene3d,
    Shape, Sky, SkyKind, Spark, Speck,
};
use rndr_paint::{Affine, Canvas, Cap, FillRule, Path, PathGradient, Scene, Stroke};

use crate::film::{write, Film, Frame, Letters, Side, Title};
use crate::making::{
    between, block, camera, chance, during, land, matte, metal, mix, ring, smooth, solid, way,
    Piece,
};
use crate::score::Score;
use crate::style::ink;

pub(super) const TITLE: Title = Title {
    id: "movement",
    poster: include_bytes!("../../posters/movement.jpg"),
    name: "Movement",
    line: "A hundred parts, drawn and cut in code, find their place and tick.",
    made_with: "Solids, metals and a very small depth of field",
    seconds: 26.0,
    best: 11.0,
    make: || Box::new(Movement::new()),
    music,
};

/// The balance goes back and forth this often, and each time the watch ticks.
const BEATS: f32 = 5.0;

const BRASS: Color = ink(0xe2b469);
const GOLD: Color = ink(0xf0c489);
const STEEL: Color = ink(0xc9ced6);
const BLUED: Color = ink(0x2743a8);
const RUBY: Color = ink(0xc4123f);
const PLATE: Color = ink(0x8d9099);

/// A wheel with the one on its axle that the next wheel drives.
struct Wheel {
    at: [f32; 2],
    /// How high above the plate.
    up: f32,
    teeth: f32,
    /// Turns in a second, clockwise from above.
    pace: f32,
    /// How far it is turned when the film starts, so that teeth meet.
    set: f32,
    large: Piece,
    small: Option<Piece>,
    color: Color,
}

struct Movement {
    wheels: Vec<Wheel>,
    plate: Piece,
    rim: Piece,
    bridges: Vec<(Piece, [f32; 2], f32)>,
    screw: Piece,
    jewel: Piece,
    setting: Piece,
    balance: Piece,
    spring: Piece,
    fork: Piece,
    escape: Piece,
    ring: Piece,
    hands: [Piece; 3],
    marker: Piece,
    stripes: FaceCanvas,
    /// Printed with the first picture, as that brings the letters.
    dial: Option<FaceCanvas>,
    front: bool,
}

/// The size of a tooth, the same for all, or they couldn't turn each other.
const TOOTH: f32 = 0.052;

fn reach(teeth: f32) -> f32 {
    teeth * TOOTH / 2.0
}

/// A wheel with `teeth`, and `arms` between its rim and its middle.
fn gear(teeth: usize, arms: usize, thick: f32) -> Piece {
    let out = reach(teeth as f32);
    let step = TAU / teeth as f32;
    let mut outline = Vec::new();
    for tooth in 0..teeth {
        let at = tooth as f32 * step;
        for (turn, far) in [
            (-0.28, -0.036),
            (-0.13, 0.032),
            (0.13, 0.032),
            (0.28, -0.036),
        ] {
            let (sin, cos) = (at + turn * step).sin_cos();
            outline.push(Corner::sharp([cos * (out + far), sin * (out + far)]));
        }
    }
    let (inner, outer) = (out * 0.24 + 0.03, out * 0.84);
    let holes = (0..arms).map(|arm| {
        let part = TAU / arms as f32;
        let from = arm as f32 * part;
        let at = |turn: f32, far: f32| {
            let (sin, cos) = (from + turn * part).sin_cos();
            [cos * far, sin * far]
        };
        let narrow = 0.06 / inner / part;
        let wide = 0.045 / outer / part;
        let mut hole = vec![Corner {
            at: at(narrow, inner),
            round: 0.3,
        }];
        hole.push(Corner {
            at: at(1.0 - narrow, inner),
            round: 0.3,
        });
        for along in 0..=4 {
            let turn = mix(1.0 - wide, wide, along as f32 / 4.0);
            // Longer in the middle of each part, so the rim is round.
            hole.push(Corner {
                at: at(turn, outer),
                round: if along % 4 == 0 { 0.25 } else { 0.9 },
            });
        }
        hole
    });
    Piece::cut(outline, holes.collect(), Make::Lying, thick, 0.12)
}

/// A bar with round ends that is `wide` at the start and narrower at the end.
fn hand(long: f32, tail: f32, wide: f32, end: f32) -> Piece {
    let outline = vec![
        Corner::round([-wide, -tail]),
        Corner::round([wide, -tail]),
        Corner::sharp([wide, 0.0]),
        Corner::sharp([end, long]),
        Corner::sharp([-end, long]),
        Corner::sharp([-wide, 0.0]),
    ];
    Piece::cut(outline, Vec::new(), Make::Lying, 0.03, 0.5)
}

/// A band along a line, `wide` to each side.
fn band(line: &[[f32; 2]], wide: f32) -> Vec<Corner> {
    let side = |by: f32| {
        (0..line.len()).map(move |at| {
            let (a, b) = (
                line[at.saturating_sub(1)],
                line[(at + 1).min(line.len() - 1)],
            );
            let along = [b[0] - a[0], b[1] - a[1]];
            let long = along[0].hypot(along[1]).max(1e-6);
            let [x, y] = line[at];
            Corner::sharp([x - along[1] / long * by, y + along[0] / long * by])
        })
    };
    side(wide).chain(side(-wide).rev()).collect()
}

/// The lines that a milling cutter leaves on plates of good watches.
fn stripes() -> FaceCanvas {
    const SIDE: f32 = 512.0;
    let mut canvas = Canvas::new();
    let turn = Affine::rotate(0.6).then(Affine::translate(SIDE * 0.5, SIDE * 0.5));
    canvas.push_transform(turn);
    for stripe in -12..12 {
        let x = stripe as f32 * 32.0;
        let bar = Path::polygon(&[
            [x, -400.0],
            [x + 32.5, -400.0],
            [x + 32.5, 400.0],
            [x, 400.0],
        ]);
        let stop = |offset, color| GradientStop { offset, color };
        let stops = vec![
            stop(0.0, ink(0x74777f)),
            stop(0.5, ink(0xa9acb4)),
            stop(1.0, ink(0x74777f)),
        ];
        let shine = PathGradient::linear([x, 0.0], [x + 32.0, 0.0], stops);
        canvas.fill_gradient(bar, shine, FillRule::NonZero);
    }
    canvas.pop_transform();
    FaceCanvas::new(canvas.into_scene(), SIDE, SIDE)
}

/// The dial, printed.
fn dial(world: &World) -> Scene {
    const SIDE: f32 = 1024.0;
    let mut canvas = Canvas::new();
    let middle = SIDE * 0.5;
    let all = Path::polygon(&[[0.0, 0.0], [SIDE, 0.0], [SIDE, SIDE], [0.0, SIDE]]);
    let stop = |offset, color| GradientStop { offset, color };
    let stops = vec![
        stop(0.0, ink(0x1d2c52)),
        stop(0.62, ink(0x101a36)),
        stop(1.0, ink(0x070b18)),
    ];
    let blue = PathGradient::radial([middle, middle * 0.86], middle * 1.1, stops);
    canvas.fill_gradient(all, blue, FillRule::NonZero);
    for minute in 0..240 {
        let (sin, cos) = (minute as f32 / 240.0 * TAU).sin_cos();
        let whole = minute % 4 == 0;
        let from = if whole { 0.905 } else { 0.925 };
        let line = Path::line(
            [middle + sin * middle * from, middle - cos * middle * from],
            [middle + sin * middle * 0.95, middle - cos * middle * 0.95],
        );
        let color = Color::WHITE.with_alpha(if whole { 0.85 } else { 0.35 });
        canvas.stroke(
            line,
            color,
            Stroke::solid(if whole { 2.6 } else { 1.4 }).with_cap(Cap::Butt),
        );
    }
    let white = Color::WHITE.with_alpha(0.92);
    let name = Letters::new(54.0, 600).apart(0.02);
    write(
        world,
        &mut canvas,
        "rndr",
        [middle, 300.0],
        Side::Middle,
        name,
        white,
    );
    let small = Letters::new(17.0, 500).apart(0.28);
    write(
        world,
        &mut canvas,
        "AUTOMATIC",
        [middle, 348.0],
        Side::Middle,
        small,
        white,
    );
    write(
        world,
        &mut canvas,
        "DRAWN IN RUST",
        [middle, 742.0],
        Side::Middle,
        small,
        white,
    );
    canvas.into_scene()
}

impl Movement {
    fn new() -> Self {
        let mut wheels = Vec::new();
        // From the barrel with the mainspring to the wheel that is let go tooth by tooth.
        // Each one's large wheel turns the small one of the next.
        let train: [([f32; 2], f32, usize, usize, usize, Color); 4] = [
            ([-1.05, 0.62], 0.16, 80, 0, 5, BRASS),
            ([0.0, 0.0], 0.34, 64, 10, 5, GOLD),
            ([0.98, 0.72], 0.2, 60, 8, 5, BRASS),
            ([1.42, -0.62], 0.38, 56, 8, 5, GOLD),
        ];
        let mut last: Option<([f32; 2], f32, f32, f32)> = None;
        let mut pace = 0.004;
        for (place, up, teeth, pinion, arms, color) in train {
            let mut at = place;
            let mut set = 0.0;
            if let Some((from, before, big, turned)) = last {
                // As far from the last one as their teeth want.
                let way = [place[0] - from[0], place[1] - from[1]];
                let far = way[0].hypot(way[1]);
                let apart = reach(big) + reach(pinion as f32);
                at = [
                    from[0] + way[0] / far * apart,
                    from[1] + way[1] / far * apart,
                ];
                pace = -before * big / pinion as f32;
                let toward = way[1].atan2(way[0]);
                // A tooth of one is between two teeth of the other.
                let ratio = big / pinion as f32;
                set = toward + PI - PI / pinion as f32 - (turned - toward) * ratio;
            }
            wheels.push(Wheel {
                at,
                up,
                teeth: teeth as f32,
                pace,
                set,
                large: gear(teeth, arms, 0.05),
                small: (pinion > 0).then(|| gear(pinion, 0, 0.2)),
                color,
            });
            last = Some((at, pace, teeth as f32, set));
        }
        let arm = |from: [f32; 2], to: [f32; 2], wide: f32| {
            let way = [to[0] - from[0], to[1] - from[1]];
            let long = way[0].hypot(way[1]);
            let (x, y) = (way[0] / long * wide, way[1] / long * wide);
            let corner = |at: [f32; 2], a: f32, b: f32| Corner {
                at: [at[0] + x * a - y * b, at[1] + y * a + x * b],
                round: 0.75,
            };
            let outline = vec![
                corner(from, -1.3, -1.0),
                corner(from, -1.3, 1.0),
                corner(to, 1.3, 1.0),
                corner(to, 1.3, -1.0),
            ];
            Piece::cut(outline, Vec::new(), Make::Lying, 0.12, 0.22)
        };
        let spiral: Vec<[f32; 2]> = (0..150)
            .map(|step| {
                let turn = step as f32 / 150.0 * TAU * 5.5;
                let far = 0.1 + 0.36 * step as f32 / 150.0;
                [turn.cos() * far, turn.sin() * far]
            })
            .collect();
        let spokes = |middle: f32| {
            let half = |from: f32| {
                (0..=6)
                    .map(|step| {
                        let turn = from + 0.12 + (PI - 0.24) * step as f32 / 6.0;
                        Corner {
                            at: [turn.cos() * middle, turn.sin() * middle],
                            round: if step % 6 == 0 { 0.1 } else { 0.9 },
                        }
                    })
                    .collect::<Vec<_>>()
            };
            vec![half(0.0), half(PI)]
        };
        let mut teeth = Vec::new();
        for tooth in 0..20 {
            let at = tooth as f32 / 20.0 * TAU;
            for (turn, far) in [(0.0, 0.27), (0.04, 0.4), (0.09, 0.4), (0.16, 0.27)] {
                let (sin, cos) = (at + turn).sin_cos();
                teeth.push(Corner::sharp([cos * far, sin * far]));
            }
        }
        let anchor = band(
            &[
                [-0.32, 0.12],
                [-0.26, 0.02],
                [-0.1, 0.02],
                [0.0, 0.05],
                [0.1, 0.02],
                [0.26, 0.02],
                [0.32, 0.12],
            ],
            0.035,
        );
        let lathe = |outline: &[[f32; 2]]| {
            Piece::spun(outline.iter().map(|at| Corner::sharp(*at)).collect())
        };
        Self {
            plate: Piece::cut(ring([0.0; 2], 2.75, 40), Vec::new(), Make::Lying, 0.16, 0.2),
            rim: Piece::cut(
                ring([0.0; 2], 3.1, 48),
                vec![ring([0.0; 2], 2.78, 48)],
                Make::Lying,
                0.95,
                0.18,
            ),
            bridges: vec![
                (arm([-2.1, 0.95], [-0.9, 0.55], 0.42), [0.0; 2], 0.62),
                (arm([0.35, 1.95], [0.95, 0.68], 0.32), [0.0; 2], 0.62),
                (arm([2.25, 0.1], [1.35, -0.65], 0.28), [0.0; 2], 0.62),
            ],
            screw: lathe(&[
                [0.0, 0.0],
                [0.13, 0.0],
                [0.13, 0.05],
                [0.11, 0.075],
                [0.0, 0.08],
            ]),
            jewel: lathe(&[
                [0.03, 0.0],
                [0.1, 0.0],
                [0.1, 0.03],
                [0.07, 0.055],
                [0.03, 0.035],
            ]),
            setting: lathe(&[
                [0.1, 0.0],
                [0.15, 0.0],
                [0.15, 0.03],
                [0.13, 0.045],
                [0.1, 0.03],
            ]),
            balance: Piece::cut(
                ring([0.0; 2], 0.82, 36),
                spokes(0.7),
                Make::Lying,
                0.1,
                0.25,
            ),
            spring: Piece::cut(band(&spiral, 0.007), Vec::new(), Make::Lying, 0.05, 0.0),
            fork: Piece::cut(anchor, Vec::new(), Make::Lying, 0.06, 0.2),
            escape: Piece::cut(
                teeth,
                vec![ring([0.0; 2], 0.19, 12)],
                Make::Lying,
                0.05,
                0.1,
            ),
            ring: Piece::cut(
                ring([0.0; 2], 0.19, 16),
                vec![ring([0.0; 2], 0.03, 8)],
                Make::Lying,
                0.03,
                0.1,
            ),
            hands: [
                hand(1.45, 0.3, 0.085, 0.03),
                hand(2.2, 0.34, 0.07, 0.022),
                hand(2.42, 0.7, 0.02, 0.008),
            ],
            marker: Piece::cut(
                block([0.0; 2], [0.1, 0.42], 0.1),
                Vec::new(),
                Make::Lying,
                0.07,
                0.4,
            ),
            wheels,
            stripes: stripes(),
            dial: None,
            front: false,
        }
    }

    /// The side that is seen through the back: all that turns.
    fn works(&self, at: f32, out: &mut Vec<Cube>) {
        // Each part has its own time to come down, the lowest first.
        let fall = |order: f32| {
            let from = 1.0 + order * 0.42;
            let down = land(from, from + 3.0, at);
            (
                4.6 * (1.0 - down) * (1.0 + order * 0.12),
                (1.0 - down) * 1.7,
            )
        };
        let run = smooth(7.6, 9.4, at) * (at - 8.4).max(0.0);
        // It goes on in steps, as the balance lets it.
        let beat = run * BEATS;
        let ticked = (beat.floor() + smooth(0.0, 0.32, beat.fract())) / BEATS;

        let mut plate = self
            .plate
            .at(Vec3::Y * -0.16, Quat::IDENTITY, 1.0, PLATE, metal(0.34));
        plate.canvases.insert(Face::Top, self.stripes.clone());
        out.push(plate);
        out.push(
            self.rim
                .at(Vec3::Y * -0.16, Quat::IDENTITY, 1.0, STEEL, metal(0.2)),
        );

        let gem = Look {
            clearcoat: 1.0,
            glow: 0.06,
            ..matte(0.06)
        };
        for (order, wheel) in self.wheels.iter().enumerate() {
            let (up, spin) = fall(order as f32 * 1.6);
            let place = Vec3::new(wheel.at[0], wheel.up + up, -wheel.at[1]);
            let turn = Quat::from_rotation_y(wheel.set - wheel.pace * TAU * ticked * 6.0 + spin);
            let (color, look) = (wheel.color, metal(0.24));
            out.push(wheel.large.at(place, turn, 1.0, color, look));
            if let Some(small) = &wheel.small {
                let under = place - Vec3::Y * 0.19;
                out.push(small.at(under, turn, 1.0, STEEL, metal(0.18)));
            }
            let axle = Vec3::new(0.09, 0.72, 0.09);
            out.push(solid(
                Shape::Cylinder,
                Vec3::new(place.x, 0.3 + up, place.z),
                axle,
                STEEL,
                metal(0.15),
            ));
            out.push(self.ring.at(
                place + Vec3::Y * 0.05,
                turn,
                reach(wheel.teeth) * 0.7,
                STEEL,
                metal(0.2),
            ));
        }

        // The wheel that is let go, the fork that lets it, and the balance that tells it when.
        let last = &self.wheels[3];
        let escape = Vec3::new(0.62, 0.42, 1.22);
        let (up, spin) = fall(6.4);
        let turn = Quat::from_rotation_y(-ticked * BEATS * TAU / 40.0 - spin);
        out.push(
            self.escape
                .at(escape + Vec3::Y * up, turn, 1.0, STEEL, metal(0.12)),
        );
        let link = (Vec3::new(last.at[0], 0.42, -last.at[1]) + escape) * 0.5;
        out.push(self.ring.at(
            link + Vec3::Y * (up - 0.1),
            turn.inverse(),
            1.3,
            GOLD,
            metal(0.2),
        ));
        let swing = (beat * PI).sin() * smooth(8.4, 9.6, at);
        let side = if (beat as i32) % 2 == 0 { 1.0 } else { -1.0 };
        let (up, _) = fall(7.4);
        let tilt = Quat::from_rotation_y(0.9 + side * 0.07 * smooth(8.4, 9.0, at));
        let fork = escape + Vec3::new(-0.38, 0.02, 0.24);
        out.push(
            self.fork
                .at(fork + Vec3::Y * up, tilt, 1.0, STEEL, metal(0.1)),
        );
        for end in [-1.0, 1.0] {
            let at = fork + tilt * Vec3::new(end * 0.3, 0.05 + up, -0.09);
            out.push(Cube {
                rotation: tilt,
                ..solid(Shape::Cube, at, Vec3::new(0.05, 0.07, 0.12), RUBY, gem)
            });
        }

        let (up, spin) = fall(8.6);
        let hub = Vec3::new(-0.78, 0.62, 1.32) + Vec3::Y * up;
        let turn = Quat::from_rotation_y(swing * 2.3 + spin * 2.0);
        out.push(self.balance.at(hub, turn, 1.0, GOLD, metal(0.16)));
        for screw in 0..12 {
            let at = turn * Quat::from_rotation_y(screw as f32 * TAU / 12.0 + 0.26);
            let place = hub + at * Vec3::new(0.86, 0.05, 0.0);
            let head = Vec3::new(0.09, 0.1, 0.09);
            let lie = at * Quat::from_rotation_z(TAU / 4.0);
            out.push(Cube {
                rotation: lie,
                ..solid(Shape::Cylinder, place, head, GOLD, metal(0.2))
            });
        }
        // The spring breathes with it.
        let mut spring = self.spring.at(
            hub + Vec3::Y * 0.17,
            Quat::from_rotation_y(swing * 0.5),
            1.0 + swing * 0.05,
            BLUED,
            metal(0.2),
        );
        spring.scale.y = 0.05;
        out.push(spring);
        out.push(solid(
            Shape::Cylinder,
            hub + Vec3::Y * 0.05,
            Vec3::new(0.1, 0.7, 0.1),
            STEEL,
            metal(0.12),
        ));
        let cock = hub + Vec3::Y * 0.36;
        out.push(self.jewel.at(cock, Quat::IDENTITY, 1.2, RUBY, gem));
        out.push(
            self.setting
                .at(cock, Quat::IDENTITY, 1.2, GOLD, metal(0.15)),
        );

        for (order, (bridge, at, high)) in self.bridges.iter().enumerate() {
            let (up, _) = fall(10.0 + order as f32 * 0.8);
            let mut arm = bridge.at(
                Vec3::new(at[0], high + up, -at[1]),
                Quat::IDENTITY,
                1.0,
                PLATE,
                metal(0.3),
            );
            arm.canvases.insert(Face::Top, self.stripes.clone());
            out.push(arm);
        }
        // A jewel where each axle ends, and screws at the other end of the bridges.
        let (up, _) = fall(12.6);
        for wheel in [&self.wheels[0], &self.wheels[2], &self.wheels[3]] {
            let place = Vec3::new(wheel.at[0], 0.735 + up, -wheel.at[1]);
            out.push(self.jewel.at(place, Quat::IDENTITY, 1.0, RUBY, gem));
            out.push(
                self.setting
                    .at(place, Quat::IDENTITY, 1.0, GOLD, metal(0.15)),
            );
        }
        let (up, spin) = fall(13.6);
        let ends = [[-2.05, 0.93], [0.4, 1.86], [2.17, 0.06]];
        for (order, [x, z]) in ends.into_iter().enumerate() {
            let place = Vec3::new(x, 0.735 + up, -z);
            let turn = Quat::from_rotation_y(spin * 6.0 + order as f32);
            out.push(self.screw.at(place, turn, 1.0, BLUED, metal(0.16)));
            let slot = Vec3::new(0.27, 0.02, 0.035);
            let at = place + Vec3::Y * 0.073;
            out.push(Cube {
                rotation: turn,
                ..solid(Shape::Cube, at, slot, ink(0x0b0f24), matte(0.6))
            });
        }
    }

    /// The other side, which tells the time.
    fn face(&self, at: f32, out: &mut Vec<Cube>) {
        let mut plate = self.plate.at(
            Vec3::ZERO,
            Quat::IDENTITY,
            1.01,
            ink(0x101a36),
            Look {
                clearcoat: 0.25,
                ..matte(0.5)
            },
        );
        if let Some(dial) = &self.dial {
            plate.canvases.insert(Face::Top, dial.clone());
        }
        out.push(plate);
        out.push(
            self.rim
                .at(Vec3::Y * -0.55, Quat::IDENTITY, 1.0, STEEL, metal(0.14)),
        );
        for hour in 0..12 {
            let turn = Quat::from_rotation_y(-(hour as f32) * TAU / 12.0);
            let twin: &[f32] = if hour == 0 { &[-0.09, 0.09] } else { &[0.0] };
            for x in twin {
                let place = turn * Vec3::new(*x, 0.16, -2.18);
                out.push(self.marker.at(place, turn, 1.0, STEEL, metal(0.1)));
            }
        }
        // Nine past ten, as on every picture of a watch.
        let second =
            30.0 + (at * BEATS).floor() / BEATS + smooth(0.0, 0.3, (at * BEATS).fract()) / BEATS;
        let minute = 9.0 + second / 60.0;
        let hour = 10.0 + minute / 60.0;
        let look = metal(0.12);
        for (hand, share, high, color) in [
            (0, hour / 12.0, 0.26, STEEL),
            (1, minute / 60.0, 0.32, STEEL),
            (2, second / 60.0, 0.38, ink(0xe2502c)),
        ] {
            let turn = Quat::from_rotation_y(-share * TAU);
            out.push(self.hands[hand].at(Vec3::Y * high, turn, 1.0, color, look));
        }
        out.push(solid(
            Shape::Cylinder,
            Vec3::Y * 0.36,
            Vec3::new(0.22, 0.12, 0.22),
            STEEL,
            look,
        ));
        let crown = Cube {
            rotation: Quat::from_rotation_z(TAU / 4.0),
            ..solid(
                Shape::Cylinder,
                Vec3::new(3.28, -0.08, 0.0),
                Vec3::new(0.52, 0.42, 0.52),
                STEEL,
                metal(0.22),
            )
        };
        out.push(crown);
        // Its strap.
        for end in [-1.0, 1.0] {
            let look = matte(0.75);
            for link in 0..7 {
                let away = 3.0 + link as f32 * 0.62;
                let low = -0.12 - (link as f32 * 0.21).powi(2) * 0.35;
                let at = Vec3::new(0.0, low, end * away);
                let turn = Quat::from_rotation_x(end * (0.05 + link as f32 * 0.075));
                let size = Vec3::new(2.5 - link as f32 * 0.05, 0.22, 0.8);
                out.push(Cube {
                    rotation: turn,
                    ..solid(Shape::Cube, at, size, ink(0x1b1512), look)
                });
            }
        }
    }
}

impl Film for Movement {
    fn shoot(&mut self, at: f32, world: &World, scene: &mut Scene3d) {
        if self.dial.is_none() {
            self.dial = Some(FaceCanvas::new(dial(world), 1024.0, 1024.0));
        }
        // The last picture is of the front.
        const TURN: f32 = 18.4;
        let front = at >= TURN;
        scene.camera_cut |= front != self.front;
        self.front = front;
        scene.sky = Some(Sky {
            kind: SkyKind::Day,
            // What the metal mirrors: a bright ceiling in a dark room.
            top: ink(0xe9d9c4),
            horizon: ink(0x0a0c13),
            ground: ink(0x040508),
            fog: 0.0,
        });
        scene.light = Light {
            color: ink(0xfff0dc),
            intensity: 1.15 * smooth(0.3, 3.0, at),
            ambient: 0.55,
            softness: 0.05,
            ..Light::default()
        }
        .at_angles([-48.0 + at * 1.5, 38.0]);
        let sweep = (at * 0.3).sin();
        scene.lights = vec![
            LocalLight::area(
                Vec3::new(-4.0, 5.0, -3.0 + sweep * 2.0),
                Vec3::X,
                Vec3::Z,
                4.0,
                1.2,
                ink(0xffd9a8),
                9.0,
                14.0,
            )
            .without_shadows(),
            LocalLight::area(
                Vec3::new(5.0, 3.0, 4.0),
                Vec3::Z,
                Vec3::Y,
                3.0,
                1.0,
                ink(0x86a8ff),
                6.0,
                13.0,
            )
            .without_shadows(),
        ];
        scene.floor = Floor::None;
        scene.ao_strength = 0.9;
        scene.ssr_strength = 0.0;
        scene.soft_penumbra = 1.0;
        scene.cubes.clear();
        scene.sparks.clear();

        let (eye, target, view, blur);
        if front {
            self.face(at, &mut scene.cubes);
            let t = at - TURN;
            eye = way(
                &[
                    (0.0, Vec3::new(2.6, 1.5, 3.4)),
                    (3.6, Vec3::new(1.2, 7.4, 6.4)),
                    (7.6, Vec3::new(-1.1, 11.8, 5.6)),
                ],
                t,
            );
            target = way(
                &[
                    (0.0, Vec3::new(1.0, 0.1, 0.2)),
                    (3.6, Vec3::new(0.2, 0.0, 0.0)),
                    (7.6, Vec3::new(-1.1, 0.0, 0.15)),
                ],
                t,
            );
            view = 33.0;
            blur = mix(0.9, 0.12, smooth(0.0, 5.0, t));
        } else {
            self.works(at, &mut scene.cubes);
            eye = way(
                &[
                    (0.0, Vec3::new(-4.6, 2.3, 4.4)),
                    (5.0, Vec3::new(-2.2, 3.3, 5.6)),
                    (8.6, Vec3::new(-2.6, 1.9, 3.7)),
                    (12.4, Vec3::new(0.2, 1.75, 3.9)),
                    (15.4, Vec3::new(2.9, 2.0, 2.0)),
                    (18.4, Vec3::new(2.4, 5.0, 3.2)),
                ],
                at,
            );
            target = way(
                &[
                    (0.0, Vec3::new(0.0, 0.5, 0.0)),
                    (5.0, Vec3::new(0.0, 0.5, 0.2)),
                    (8.6, Vec3::new(-0.75, 0.6, 1.2)),
                    (12.4, Vec3::new(0.1, 0.5, 1.0)),
                    (15.4, Vec3::new(0.5, 0.4, 0.0)),
                    (18.4, Vec3::new(0.0, 0.3, 0.0)),
                ],
                at,
            );
            view = 28.0;
            blur = mix(0.35, 0.8, smooth(6.0, 9.0, at));
            // Dust, seen where it is out of focus.
            for mote in 0..70_u32 {
                let drift = at * between(mote, 0.02, 0.09) + chance(mote + 100);
                let place = Vec3::new(
                    between(mote + 200, -4.0, 4.0) + (at * 0.2 + mote as f32).sin() * 0.2,
                    drift.fract() * 4.0,
                    between(mote + 300, -3.5, 4.0),
                );
                scene.sparks.push(Spark {
                    at: place,
                    size: between(mote + 400, 0.006, 0.02),
                    color: ink(0xffd7a0).with_alpha(0.55),
                    glow: 1.6,
                    speck: Speck::Soft,
                    turn: 0.0,
                });
            }
        }
        scene.camera = camera(eye, target, view);
        scene.post = PostProcess {
            dof_focus_distance: eye.distance(target),
            dof_aperture: blur,
            dof_max_blur: 14.0,
            vignette: 0.45,
            film_grain: 0.03,
            contrast: 1.1,
            saturation: 1.08,
            grain_time: at,
            ..PostProcess::neutral()
        };
        scene.exposure = -0.1;
    }

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        // It is dark for a moment before the front.
        frame.wash(Color::BLACK.with_alpha(during(17.7, 19.1, 0.6, at)));
        let shown = during(21.4, 25.6, 1.2, at);
        let letters = Letters::new(40.0, 300).apart(0.34);
        let white = Color::WHITE.with_alpha(0.92 * shown);
        frame.write("MOVEMENT", [-900.0, 0.0], Side::Right, letters, white);
    }
}

fn music(score: &mut Score) {
    let ticks = ((25.5 - 8.4) * BEATS) as usize;
    for tick in 0..ticks {
        let at = 8.4 + tick as f32 / BEATS;
        let (pitch, loud) = if tick % 2 == 0 {
            (3100.0, 0.34)
        } else {
            (2650.0, 0.24)
        };
        score.tick(at, pitch, loud, if tick % 2 == 0 { -0.25 } else { 0.25 });
    }
    // A click for each part that arrives.
    for order in 0..14 {
        let at = 1.0 + order as f32 * 0.42 + 1.35;
        score.tick(
            at,
            1200.0 + 130.0 * order as f32,
            0.3,
            (order as f32 * 1.7).sin() * 0.6,
        );
        score.bell(
            72.0 + [0.0, 3.0, 7.0, 10.0, 14.0][order % 5],
            at,
            0.16,
            (order as f32).cos() * 0.6,
        );
    }
    score.pad(&[36.0, 48.0, 55.0], 0.0, 11.0, 0.55, 0.2);
    score.pad(&[51.0, 58.0, 62.0, 67.0], 6.0, 8.0, 0.45, 0.5);
    score.pad(&[44.0, 51.0, 60.0, 63.0, 67.0], 11.0, 8.0, 0.5, 0.55);
    score.pad(&[39.0, 51.0, 58.0, 62.0, 67.0, 70.0], 17.6, 8.4, 0.7, 0.75);
    // The melody goes with the ticks.
    let line = [
        63.0, 67.0, 70.0, 74.0, 72.0, 70.0, 67.0, 65.0, 63.0, 67.0, 72.0, 75.0, 74.0, 70.0, 67.0,
        62.0,
    ];
    for (note, number) in line.into_iter().enumerate() {
        score.pluck(
            number,
            8.4 + note as f32 * 0.6,
            0.34,
            (note as f32 * 0.9).sin() * 0.4,
        );
    }
    score.drum(8.4, 0.7);
    score.drum(18.9, 0.9);
}
