//! A night at sea, cut from paper. Nothing in it is 3D: sheets lie on each other, and each
//! throws a shadow on the one below.

use std::f32::consts::{PI, TAU};

use rndr_core::{Color, GradientStop, World};
use rndr_motion::Scene3d;
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, PathGradient, Stroke};

use crate::film::{Film, Frame, Letters, Side, Title};
use crate::making::{between, blend, chance, during, land, mix, smooth, wave};
use crate::score::Score;
use crate::style::ink;

pub(super) const TITLE: Title = Title {
    id: "paper-sea",
    poster: include_bytes!("../../posters/paper-sea.jpg"),
    name: "Paper Sea",
    line: "A little boat meets something very large. Cut from paper, sheet by sheet.",
    made_with: "Only the 2D canvas: paths, gradients and soft shadows",
    seconds: 28.0,
    best: 13.2,
    make: || Box::new(PaperSea),
    music,
};

struct PaperSea;

/// When the whale comes up, and when it is gone.
const COMES: f32 = 10.4;
const GONE: f32 = 18.6;

/// Lay a sheet on what is there. `high` is how far it is above it.
fn sheet(canvas: &mut Canvas, path: Path, top: Color, low: Color, high: f32) {
    let Some(size) = path.bounds() else { return };
    // Wider and wider lines in very thin ink, which together are as soft as a blur and
    // cost next to nothing.
    const LINES: usize = 7;
    canvas.push_transform(Affine::translate(high * 0.25, -high * 0.35));
    for line in 1..=LINES {
        let wide = high * 4.2 * line as f32 / LINES as f32;
        let stroke = Stroke::solid(wide).with_join(Join::Bevel);
        canvas.stroke(path.clone(), ink(0x04061a).with_alpha(0.055), stroke);
    }
    canvas.pop_transform();
    let stop = |offset, color| GradientStop { offset, color };
    let fade = PathGradient::linear(
        [0.0, size.y],
        [0.0, size.y + size.h],
        vec![stop(0.0, top), stop(1.0, low)],
    );
    canvas.fill_gradient(path.clone(), fade, FillRule::NonZero);
    // The cut edge catches the light.
    canvas.stroke(
        path,
        blend(top, Color::WHITE, 0.35).with_alpha(0.5),
        Stroke::solid(1.3).with_join(Join::Round),
    );
}

/// A small piece on a larger one. Its shadow has a hard edge, as there are many of these.
fn scrap(canvas: &mut Canvas, path: Path, color: Color, high: f32) {
    canvas.push_transform(Affine::translate(high * 0.3, high * 0.5));
    canvas.fill(
        path.clone(),
        ink(0x04061a).with_alpha(0.22),
        FillRule::NonZero,
    );
    canvas.pop_transform();
    canvas.fill(path.clone(), color, FillRule::NonZero);
    let edge = blend(color, Color::WHITE, 0.4).with_alpha(0.5 * color.a);
    canvas.stroke(path, edge, Stroke::solid(1.2).with_join(Join::Round));
}

/// A closed curve through `points`.
fn round(points: &[[f32; 2]]) -> Path {
    let count = points.len();
    let at = |index: usize| points[index % count];
    let mut path = Path::builder();
    path.move_to(points[0]);
    for index in 0..count {
        let (before, from, to, after) = (
            at(index + count - 1),
            at(index),
            at(index + 1),
            at(index + 2),
        );
        let near = |a: f32, b: f32, c: f32| b + (c - a) / 6.0;
        path.cubic_to(
            [
                near(before[0], from[0], to[0]),
                near(before[1], from[1], to[1]),
            ],
            [
                near(after[0], to[0], from[0]),
                near(after[1], to[1], from[1]),
            ],
            to,
        );
    }
    path.close();
    path.build()
}

/// How high the water of a sheet of waves is at `x`.
fn swell(layer: usize, x: f32, at: f32) -> f32 {
    let n = layer as f32;
    let long = 330.0 + n * 46.0;
    let drift = at * (16.0 + n * 11.0) * if layer.is_multiple_of(2) { 1.0 } else { -1.0 };
    let turn = (x + drift + n * 137.0) / long * TAU;
    // Round below and pointed above, as paper waves are.
    let crest = 1.0 - (turn * 0.5).sin().abs();
    crest * (20.0 + n * 4.5) + (at * 0.8 + n * 1.7).sin() * (3.0 + n * 1.6)
}

const LAYERS: usize = 8;

fn level(layer: usize) -> f32 {
    120.0 + layer as f32 * 56.0
}

fn waves(canvas: &mut Canvas, layer: usize, at: f32, half: [f32; 2]) {
    let depth = layer as f32 / (LAYERS - 1) as f32;
    let top = blend(ink(0x3f6fb5), ink(0x0c1c4a), depth.powf(0.8));
    let low = blend(ink(0x2a4f93), ink(0x060d2c), depth.powf(0.8));
    let wide = half[0] + 60.0;
    let mut path = Path::builder();
    path.move_to([-wide, half[1] + 80.0]);
    let steps = 240;
    for step in 0..=steps {
        let x = mix(-wide, wide, step as f32 / steps as f32);
        path.line_to([x, level(layer) - swell(layer, x, at)]);
    }
    path.line_to([wide, half[1] + 80.0]).close();
    sheet(canvas, path.build(), top, low, 16.0 + depth * 10.0);
}

fn sky(canvas: &mut Canvas, at: f32, half: [f32; 2]) {
    let [x, y] = half;
    let all = Path::polygon(&[[-x, -y], [x, -y], [x, y], [-x, y]]);
    let stop = |offset, color| GradientStop { offset, color };
    let night = vec![
        stop(0.0, ink(0x0b1038)),
        stop(0.45, ink(0x2b2768)),
        stop(0.72, ink(0x8a4a86)),
        stop(1.0, ink(0xe98a7a)),
    ];
    canvas.fill_gradient(
        all,
        PathGradient::linear([0.0, -y], [0.0, 190.0], night),
        FillRule::NonZero,
    );
    for star in 0..110_u32 {
        let place = [between(star, -x, x), between(star + 200, -y, 40.0)];
        let blink = 0.55 + 0.45 * (at * between(star + 400, 0.6, 2.4) + star as f32).sin();
        let color = ink(0xfff2d6).with_alpha(blink * mix(0.9, 0.1, smooth(-300.0, 40.0, place[1])));
        canvas.fill(
            Path::ellipse(place, [between(star + 600, 0.9, 2.5); 2]),
            color,
            FillRule::NonZero,
        );
    }
    // One of them falls.
    let fall = smooth(4.2, 5.3, at);
    if fall > 0.0 && fall < 1.0 {
        let head = [mix(-250.0, -700.0, fall), mix(-470.0, -260.0, fall)];
        let tail = [head[0] + 150.0, head[1] - 70.0];
        let line = Stroke::solid(2.6).with_cap(Cap::Round);
        canvas.stroke(
            Path::line(head, tail),
            ink(0xfff2d6).with_alpha(0.75 * (fall * PI).sin()),
            line,
        );
    }
}

fn moon(canvas: &mut Canvas, at: f32) {
    let middle = [330.0, mix(-60.0, -215.0, land(0.0, 12.0, at))];
    // Rings of ever lighter paper around it.
    for (reach, color) in [
        (330.0, 0x4d3a82),
        (262.0, 0x6d4a93),
        (200.0, 0xa06a9f),
        (146.0, 0xffe9bd),
    ] {
        let breath = 1.0 + 0.012 * (at * 0.8 + reach).sin();
        let color = ink(color);
        sheet(
            canvas,
            Path::ellipse(middle, [reach * breath; 2]),
            blend(color, Color::WHITE, 0.08),
            color,
            20.0,
        );
    }
    for (x, y, reach) in [
        (-46.0, -38.0, 24.0),
        (38.0, 22.0, 34.0),
        (-22.0, 56.0, 15.0),
        (52.0, -54.0, 12.0),
    ] {
        let place = [middle[0] + x, middle[1] + y];
        canvas.fill(
            Path::ellipse(place, [reach; 2]),
            ink(0xe6c596).with_alpha(0.65),
            FillRule::NonZero,
        );
    }
}

fn cloud(canvas: &mut Canvas, at: [f32; 2], size: f32, seed: u32, color: Color) {
    let puffs = 5 + seed % 3;
    let wide = size * 1.7;
    let mut path = Path::builder();
    let base = at[1] + size * 0.22;
    path.move_to([at[0] - wide, base]);
    let mut x = at[0] - wide;
    for puff in 0..puffs {
        let share = (puff as f32 + 0.5) / puffs as f32;
        let step = wide * 2.0 / puffs as f32;
        let high = size * (0.25 + 0.75 * (share * PI).sin()) * between(seed * 17 + puff, 0.75, 1.1);
        let next = x + step;
        path.cubic_to(
            [x - step * 0.14, base - high],
            [next + step * 0.14, base - high],
            [
                next,
                base - if puff + 1 == puffs { 0.0 } else { size * 0.1 },
            ],
        );
        x = next;
    }
    path.close();
    sheet(
        canvas,
        path.build(),
        blend(color, Color::WHITE, 0.18),
        color,
        15.0,
    );
}

fn hills(canvas: &mut Canvas, half: [f32; 2]) {
    for (row, (high, color)) in [(150.0, 0x57407f), (92.0, 0x3d3a78)]
        .into_iter()
        .enumerate()
    {
        let mut path = Path::builder();
        path.move_to([-half[0] - 40.0, 260.0]);
        for step in 0..=60 {
            let x = mix(-half[0] - 40.0, half[0] + 40.0, step as f32 / 60.0);
            let peak = (wave([x * 0.0042, row as f32 * 9.0], 4) * 0.5 + 0.5).powi(2)
                + 0.12 * wave([x * 0.02, 2.0], 5);
            path.line_to([x, 150.0 - high * peak * 1.5]);
        }
        path.line_to([half[0] + 40.0, 260.0]).close();
        let color = ink(color);
        sheet(
            canvas,
            path.build(),
            blend(color, Color::WHITE, 0.1),
            color,
            14.0,
        );
    }
}

/// The boat, its sail, and who is in it.
fn boat(canvas: &mut Canvas, at: f32, layer: usize) {
    let x = mix(-1120.0, 1240.0, smooth(-8.0, 36.0, at));
    // It goes up when the whale does.
    let lift = 34.0 * during(COMES + 0.6, GONE, 2.0, at);
    let here = |x: f32| level(layer) - swell(layer, x, at);
    let lean = ((here(x + 60.0) - here(x - 60.0)) / 120.0).atan() * 0.7 + (at * 1.3).sin() * 0.03;
    let water = (here(x - 50.0) + here(x) + here(x + 50.0)) / 3.0;
    canvas.push_transform(Affine::rotate(lean).then(Affine::translate(x, water - 6.0 - lift)));
    // The light it carries, on the paper around it.
    let glow = 1.0 + 0.08 * (at * 9.0).sin();
    let stop = |offset, alpha| GradientStop {
        offset,
        color: ink(0xffc46a).with_alpha(alpha),
    };
    let halo = PathGradient::radial(
        [78.0, -92.0],
        190.0 * glow,
        vec![stop(0.0, 0.55), stop(0.4, 0.16), stop(1.0, 0.0)],
    );
    canvas.fill_gradient(
        Path::ellipse([78.0, -92.0], [190.0 * glow; 2]),
        halo,
        FillRule::NonZero,
    );
    canvas.stroke(
        Path::line([0.0, -10.0], [0.0, -196.0]),
        ink(0x5a3326),
        Stroke::solid(6.0).with_cap(Cap::Round),
    );
    let belly = 14.0 + 6.0 * (at * 1.1).sin();
    let mut main = Path::builder();
    main.move_to([7.0, -190.0])
        .quad_to([66.0 + belly, -112.0], [84.0, -38.0])
        .quad_to([44.0, -28.0], [7.0, -36.0])
        .close();
    let mut fore = Path::builder();
    fore.move_to([-7.0, -178.0])
        .quad_to([-40.0 + belly * 0.6, -104.0], [-64.0, -36.0])
        .quad_to([-32.0, -30.0], [-7.0, -38.0])
        .close();
    sheet(canvas, main.build(), ink(0xfff1dc), ink(0xf6c9a4), 9.0);
    sheet(canvas, fore.build(), ink(0xff7a6b), ink(0xd94f5c), 9.0);
    let flag = |x: f32| (at * 5.0 - x * 0.12).sin() * 4.0;
    let mut flutter = Path::builder();
    flutter
        .move_to([0.0, -212.0])
        .quad_to([-18.0, -214.0 + flag(18.0)], [-38.0, -203.0 + flag(38.0)])
        .line_to([0.0, -196.0])
        .close();
    scrap(canvas, flutter.build(), ink(0xffc857), 5.0);
    // Someone small at the front, with a lantern.
    canvas.stroke(
        Path::line([70.0, -32.0], [80.0, -112.0]),
        ink(0x5a3326),
        Stroke::solid(3.4).with_cap(Cap::Round),
    );
    let mut coat = Path::builder();
    coat.move_to([46.0, -64.0])
        .quad_to([66.0, -50.0], [68.0, -16.0])
        .line_to([28.0, -16.0])
        .quad_to([30.0, -52.0], [46.0, -64.0])
        .close();
    scrap(canvas, coat.build(), ink(0xffcb52), 5.0);
    scrap(
        canvas,
        Path::ellipse([48.0, -72.0], [12.0; 2]),
        ink(0xffd9b8),
        4.0,
    );
    let mut hat = Path::builder();
    hat.move_to([30.0, -76.0])
        .quad_to([48.0, -104.0], [66.0, -76.0])
        .close();
    scrap(canvas, hat.build(), ink(0xffd35c), 4.0);
    scrap(
        canvas,
        Path::ellipse([80.0, -92.0], [9.0, 12.0]),
        ink(0xffe7a0),
        5.0,
    );
    let mut hull = Path::builder();
    hull.move_to([-96.0, -30.0])
        .quad_to([0.0, -10.0], [104.0, -36.0])
        .quad_to([84.0, 26.0], [40.0, 30.0])
        .line_to([-44.0, 30.0]);
    hull.quad_to([-84.0, 24.0], [-96.0, -30.0]).close();
    sheet(canvas, hull.build(), ink(0xc4553f), ink(0x7a2b32), 12.0);
    let mut stripe = Path::builder();
    stripe
        .move_to([-89.0, -12.0])
        .quad_to([0.0, 8.0], [96.0, -18.0]);
    canvas.stroke(
        stripe.build(),
        ink(0xffe2c0),
        Stroke::solid(5.0).with_cap(Cap::Round),
    );
    canvas.pop_transform();
}

/// It comes up in front of the moon, looks, and goes down again.
fn whale(canvas: &mut Canvas, at: f32) {
    let along = (at - COMES) / (GONE - COMES);
    if !(0.0..=1.0).contains(&along) {
        return;
    }
    // A long bow over the water.
    let bow = |t: f32| [mix(-640.0, 660.0, t), 420.0 - 560.0 * (t * PI).sin()];
    let place = bow(along);
    let next = bow(along + 0.01);
    let lean = (next[1] - place[1]).atan2(next[0] - place[0]);
    let sway = (at * 1.7).sin();
    canvas.push_transform(Affine::rotate(lean * 0.72).then(Affine::translate(place[0], place[1])));
    // Its tail.
    let tail = 26.0 * sway;
    let fluke = round(&[
        [-430.0, 10.0 + tail],
        [-498.0, -34.0 + tail * 1.5],
        [-580.0, -68.0 + tail * 1.8],
        [-548.0, -8.0 + tail * 1.7],
        [-590.0, 62.0 + tail * 1.8],
        [-500.0, 46.0 + tail * 1.5],
    ]);
    sheet(canvas, fluke, ink(0x4a63b8), ink(0x2c3f8c), 16.0);
    let body = round(&[
        [372.0, 34.0],
        [340.0, -58.0],
        [210.0, -118.0],
        [20.0, -128.0],
        [-180.0, -78.0],
        [-340.0, -14.0 + tail * 0.5],
        [-452.0, -4.0 + tail],
        [-452.0, 30.0 + tail],
        [-320.0, 52.0 + tail * 0.5],
        [-120.0, 104.0],
        [80.0, 134.0],
        [262.0, 116.0],
    ]);
    sheet(canvas, body, ink(0x6c8ae0), ink(0x34489c), 24.0);
    // The pale side below, with its folds.
    let belly = round(&[
        [364.0, 44.0],
        [250.0, 46.0],
        [90.0, 70.0],
        [-90.0, 82.0],
        [-150.0, 92.0],
        [40.0, 126.0],
        [250.0, 110.0],
        [344.0, 78.0],
    ]);
    sheet(canvas, belly, ink(0xe9edff), ink(0xb9c4f2), 8.0);
    for fold in 0..5 {
        let y = 58.0 + fold as f32 * 11.0;
        let mut line = Path::builder();
        line.move_to([330.0 - fold as f32 * 12.0, y])
            .quad_to([170.0, y + 6.0], [20.0 - fold as f32 * 22.0, y + 21.0]);
        canvas.stroke(
            line.build(),
            ink(0x7f90d6).with_alpha(0.8),
            Stroke::solid(2.6).with_cap(Cap::Round),
        );
    }
    let fin = round(&[
        [120.0, 74.0],
        [70.0, 150.0 + sway * 16.0],
        [-34.0, 214.0 + sway * 34.0],
        [-10.0, 140.0 + sway * 12.0],
        [44.0, 72.0],
    ]);
    sheet(canvas, fin, ink(0x5672cc), ink(0x2f4291), 16.0);
    // A kind eye.
    let eye = [258.0, 14.0];
    canvas.fill(
        Path::ellipse(eye, [13.0; 2]),
        ink(0x141a3c),
        FillRule::NonZero,
    );
    canvas.fill(
        Path::ellipse([eye[0] + 4.0, eye[1] - 5.0], [4.4; 2]),
        Color::WHITE,
        FillRule::NonZero,
    );
    let mut lid = Path::builder();
    lid.move_to([237.0, 8.0])
        .quad_to([248.0, -14.0], [277.0, -11.0]);
    canvas.stroke(
        lid.build(),
        ink(0x26356f),
        Stroke::solid(4.0).with_cap(Cap::Round),
    );
    // Stars, on its back.
    for star in 0..26_u32 {
        let x = between(star, -260.0, 290.0);
        let y = between(star + 30, -92.0, 6.0) + x.abs() * 0.08;
        let light = 0.5 + 0.5 * (at * 2.0 + star as f32 * 2.1).sin();
        canvas.fill(
            Path::ellipse([x, y], [between(star + 60, 1.6, 4.2); 2]),
            ink(0xfff2d6).with_alpha(0.35 + 0.5 * light),
            FillRule::NonZero,
        );
    }
    canvas.pop_transform();
}

/// Drops of paper that fly up from the water where it comes out and goes in.
fn splash(canvas: &mut Canvas, at: f32) {
    // When, where, over how wide a place, and for how long.
    for (when, x, wide, long) in [
        (COMES + 0.3, -430.0, 230.0, 1.4),
        (GONE - 2.0, 540.0, 190.0, 1.6),
    ] {
        for drop in 0..80_u32 {
            let since = at - when - chance(drop + 200) * long;
            if !(0.0..1.7).contains(&since) {
                continue;
            }
            // Those in the middle go up, and those at the sides go out.
            let side = between(drop, -1.0, 1.0);
            let speed = [
                side * between(drop + 20, 60.0, 230.0),
                between(drop + 40, -620.0, -300.0) * (1.0 - 0.5 * side.abs()),
            ];
            let place = [
                x + side * wide + speed[0] * since,
                290.0 + speed[1] * since + 420.0 * since * since,
            ];
            let size = between(drop + 80, 5.0, 17.0) * (1.0 - since / 1.8);
            let color = blend(ink(0x9fc4ff), Color::WHITE, chance(drop + 120));
            let drop = Path::ellipse(place, [size, size * 1.25]);
            scrap(canvas, drop, color, 6.0);
        }
    }
}

/// Lanterns that go up at the end, for the one who left.
fn lanterns(canvas: &mut Canvas, at: f32) {
    for lamp in 0..22_u32 {
        let from = 17.6 + between(lamp, 0.0, 3.4);
        let up = at - from;
        if up < 0.0 {
            continue;
        }
        let near = between(lamp + 30, 0.45, 1.15);
        let x = between(lamp + 60, -820.0, 820.0) + (at * 0.7 + lamp as f32).sin() * 16.0;
        let y = 330.0 - up * 74.0 * near - up * up * 1.6;
        let shown = smooth(0.0, 1.0, up);
        let glow = 0.85 + 0.15 * (at * 6.0 + lamp as f32 * 1.9).sin();
        canvas.push_transform(Affine::scale(near).then(Affine::translate(x, y)));
        let stop = |offset, alpha| GradientStop {
            offset,
            color: ink(0xffb45c).with_alpha(alpha * shown),
        };
        let halo = PathGradient::radial(
            [0.0, 0.0],
            92.0,
            vec![stop(0.0, 0.5 * glow), stop(1.0, 0.0)],
        );
        canvas.fill_gradient(
            Path::ellipse([0.0, 0.0], [92.0; 2]),
            halo,
            FillRule::NonZero,
        );
        let mut paper = Path::builder();
        paper
            .move_to([-19.0, 26.0])
            .quad_to([-34.0, -8.0], [-23.0, -30.0])
            .quad_to([0.0, -44.0], [23.0, -30.0])
            .quad_to([34.0, -8.0], [19.0, 26.0])
            .close();
        let fade = |offset, color: Color| GradientStop {
            offset,
            color: color.with_alpha(shown),
        };
        let fire = vec![fade(0.0, ink(0xffe7a6)), fade(1.0, ink(0xff8a4a))];
        let fire = PathGradient::linear([0.0, -40.0], [0.0, 26.0], fire);
        canvas.fill_gradient(paper.build(), fire, FillRule::NonZero);
        canvas.fill(
            Path::ellipse([0.0, 27.0], [19.0, 4.0]),
            ink(0xa8442e).with_alpha(shown),
            FillRule::NonZero,
        );
        canvas.pop_transform();
    }
}

impl Film for PaperSea {
    fn shoot(&mut self, _: f32, _: &World, _: &mut Scene3d) {}

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        let half = frame.half;
        let canvas = &mut *frame.canvas;
        // The nearer a sheet is, the further it moves as the look goes along.
        let look = mix(70.0, -70.0, at / TITLE.seconds);
        let slid = |canvas: &mut Canvas, near: f32, paint: &mut dyn FnMut(&mut Canvas)| {
            canvas.push_transform(Affine::translate(look * near, 0.0));
            paint(canvas);
            canvas.pop_transform();
        };
        let wider = [half[0] + 80.0, half[1]];
        sky(canvas, at, half);
        slid(canvas, 0.15, &mut |canvas| moon(canvas, at));
        slid(canvas, 0.3, &mut |canvas| {
            for (seed, (x, y, size, color)) in [
                (-720.0, -330.0, 88.0, 0x3b3479),
                (690.0, -88.0, 104.0, 0x6f4a8c),
                (-330.0, -120.0, 66.0, 0x5a4386),
                (820.0, -400.0, 62.0, 0x322d70),
                (-880.0, -20.0, 96.0, 0x8d5690),
            ]
            .into_iter()
            .enumerate()
            {
                let x = x + at * (5.0 + seed as f32 * 1.4);
                cloud(canvas, [x, y], size, seed as u32 + 3, ink(color));
            }
        });
        slid(canvas, 0.4, &mut |canvas| hills(canvas, wider));
        for layer in 0..LAYERS {
            let near = 0.5 + layer as f32 * 0.14;
            slid(canvas, near, &mut |canvas| {
                match layer {
                    2 => whale(canvas, at),
                    3 => splash(canvas, at),
                    4 => boat(canvas, at, layer),
                    _ => {}
                }
                if layer == 6 {
                    lanterns(canvas, at);
                }
                waves(canvas, layer, at, wider);
            });
        }
        let shown = during(22.0, 27.2, 1.4, at);
        let letters = Letters::new(60.0, 300).apart(0.34);
        frame.write(
            "PAPER SEA",
            [0.0, -20.0],
            Side::Middle,
            letters,
            ink(0xfff1dc).with_alpha(shown),
        );
    }
}

fn music(score: &mut Score) {
    score.noise([90.0, 900.0], 0.0, 15, |t| 0.06 + 0.045 * (t * 0.8).sin());
    // A music box in three.
    let tune = [
        74.0, 77.0, 81.0, 79.0, 77.0, 74.0, 72.0, 74.0, 77.0, 74.0, 70.0, 69.0, 70.0, 74.0, 79.0,
        77.0, 76.0, 73.0, 74.0, 81.0, 86.0, 84.0, 81.0, 77.0, 79.0, 82.0, 86.0, 84.0, 81.0, 79.0,
        77.0, 74.0, 77.0, 76.0, 74.0, 73.0, 74.0, 81.0, 77.0, 74.0,
    ];
    for (note, number) in tune.into_iter().enumerate() {
        let at = 1.0 + note as f32 * 0.6;
        score.bell(
            number,
            at,
            if note % 3 == 0 { 0.3 } else { 0.2 },
            (note as f32 * 1.1).sin() * 0.45,
        );
    }
    for (bar, number) in [
        50.0, 46.0, 55.0, 45.0, 50.0, 46.0, 43.0, 45.0, 50.0, 46.0, 55.0, 45.0, 50.0, 50.0,
    ]
    .into_iter()
    .enumerate()
    {
        score.pluck(number, 1.0 + bar as f32 * 1.8, 0.45, 0.0);
    }
    // The large one sings.
    for (at, number, long) in [
        (COMES + 0.4, 38.0, 3.4),
        (COMES + 3.0, 45.0, 3.0),
        (COMES + 5.4, 41.0, 3.4),
    ] {
        score.pad(&[number, number + 12.0], at, long, 0.7, 0.3);
    }
    score.noise([300.0, 5000.0], -0.4, 21, |t| {
        0.3 * during(COMES + 0.7, COMES + 3.2, 0.7, t)
    });
    score.noise([300.0, 5000.0], 0.4, 22, |t| {
        0.3 * during(GONE - 1.4, GONE + 1.2, 0.6, t)
    });
    score.pad(&[50.0, 57.0, 62.0, 65.0, 69.0], 18.4, 8.8, 0.6, 0.5);
}
