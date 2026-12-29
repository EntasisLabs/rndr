//! Pictures of skin: where there is blood under it, lips, freckles, and hair that is short.

use glam::{Vec3, Vec4};
use rndr_core::Color;
use serde::{Deserialize, Serialize};

use super::canvas::{each_dot, Canvas};
use super::comb::hairline;
use super::strands::{arch, lid};
use super::{noise, on_line, ramp, rough_noise};
use crate::hair::Hair;
use crate::material::{to_linear, Finish, Maps};
use crate::people::People;
use crate::person::Person;

/// What is on the skin of a face, from 0, for none, to 1. It shows on someone
/// [real](crate::Style::Real).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Complexion {
    /// Freckles, on the nose and the cheeks the most.
    pub freckles: f32,
    /// How red the cheeks are.
    pub blush: f32,
    /// A dark line around the eyes.
    pub liner: f32,
    /// How much of [`Self::lip_color`] is on the lips.
    pub lipstick: f32,
    /// Red, green and blue of the lipstick.
    pub lip_color: [f32; 3],
}

impl Default for Complexion {
    fn default() -> Self {
        Self {
            freckles: 0.0,
            blush: 0.3,
            liner: 0.0,
            lipstick: 0.0,
            lip_color: [0.72, 0.16, 0.22],
        }
    }
}

const SIZE: usize = 1024;

pub(crate) fn linear(color: Color) -> Vec3 {
    Vec3::new(color.r, color.g, color.b).map(to_linear)
}

/// The rim of the red of the lips on the right half, above and below where they meet.
const LIPS_ABOVE: [(f32, f32); 5] = [
    (0.0, 0.6670),
    (0.0078, 0.6694),
    (0.0170, 0.6664),
    (0.0225, 0.6630),
    (0.0258, 0.6612),
];
const LIPS_BELOW: [(f32, f32); 5] = [
    (0.0, 0.6494),
    (0.0090, 0.6500),
    (0.0160, 0.6532),
    (0.0218, 0.6576),
    (0.0258, 0.6608),
];

/// How far inside of the red of the lips it is.
fn lips(at: Vec3) -> f32 {
    let x = at.x.abs();
    let high = on_line(&LIPS_ABOVE, x) - at.y;
    let low = at.y - on_line(&LIPS_BELOW, x);
    // The inside of the mouth is behind them.
    high.min(low).min(0.0262 - x).min((at.z - 0.10) * 0.5)
}

/// Whoever it is that skin is painted for.
struct Painter<'a> {
    person: &'a Person,
    skin: Vec3,
    hair: Vec3,
    lips: Vec3,
    lids: Vec<Vec3>,
    is_dark: f32,
}

/// The colour of the skin, and how it shines.
pub(crate) fn maps(person: &Person) -> Maps {
    let people = People::get();
    let finish = person.skin.sane();
    let skin = linear(finish.color);
    let hair = linear(person.hair_color.sane().color);
    let [r, g, b] = person.complexion.lip_color.map(|n| n.clamp(0.0, 1.0));
    let sides = [(true, true), (true, false), (false, true), (false, false)];
    let luma = skin.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    let painter = Painter {
        person,
        skin,
        hair,
        lips: Vec3::new(r, g, b).map(to_linear),
        lids: sides
            .into_iter()
            .flat_map(|(left, upper)| {
                let rim = lid(people, left, upper);
                let between = rim.windows(2).flat_map(|ends| {
                    (0..8)
                        .map(|n| ends[0].lerp(ends[1], n as f32 / 8.0))
                        .collect::<Vec<_>>()
                });
                between.collect::<Vec<_>>()
            })
            .collect(),
        is_dark: 1.0 - ramp(0.05, 0.35, luma),
    };
    let mut color = Canvas::new(SIZE, SIZE, skin.extend(1.0));
    let mut surface = Canvas::new(SIZE, SIZE, Vec4::ONE);
    each_dot(
        people,
        people.mesh("body"),
        SIZE,
        |_| 0.0,
        |dot, at, _| {
            let (shown, rough) = painter.dot(at);
            color.dots[dot] = shown.extend(1.0);
            surface.dots[dot] = Vec4::new(1.0, rough, 1.0, 1.0);
        },
    );
    Maps {
        color: Some(color.picture(true, false)),
        surface: Some(surface.picture(false, false)),
        ..Maps::default()
    }
}

/// The colour of brows beside skin of that one: the hair, but darker than the skin, or nobody
/// would see them.
pub(crate) fn brow_color(hair: Vec3, skin: Vec3) -> Vec3 {
    let luma = |color: Vec3| color.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    let most = luma(skin) * 0.22;
    let brown = Vec3::new(0.10, 0.055, 0.04);
    let tone = hair.lerp(brown, 0.45 * (luma(hair) / most.max(1e-3)).min(1.0));
    tone * (most / luma(tone).max(1e-3)).min(1.0)
}

/// White, so that a picture alone says what colour it is, and as rough as the skin is.
pub(crate) fn finish(finish: Finish) -> Finish {
    Finish::new(1.0, 1.0, 1.0, finish.metallic, finish.roughness)
}

impl Painter<'_> {
    /// The colour at a place of the data, and how rough it is, times what all of it is.
    fn dot(&self, at: Vec3) -> (Vec3, f32) {
        let x = at.x.abs();
        let is_face = ramp(0.60, 0.64, at.y);
        let ball = |x0: f32, y: f32, z: f32, wide: f32| {
            let off = Vec3::new(x - x0, at.y - y, at.z - z).length();
            1.0 - ramp(0.0, wide, off)
        };
        // A bit uneven, as all skin is.
        let mut color = self.skin * (0.94 + 0.12 * rough_noise(at * 42.0));
        // Some places are more yellow, and some more red.
        let tone = rough_noise(at * 31.0 + 5.0) - 0.5;
        color *= Vec3::ONE + Vec3::new(0.05, -0.05, -0.09) * tone;
        // Pores are a bit darker.
        color *= 1.0 - 0.10 * ramp(0.62, 0.90, noise(at * 1500.0));
        let spots = noise(at * 160.0) * noise(at * 95.0 + 3.0);
        let look = &self.person.complexion;

        // Blood shows where the skin is thin. Less of it does in dark skin.
        let cheeks = ball(0.040, 0.695, 0.115, 0.030);
        let nose = ball(0.0, 0.692, 0.153, 0.020) + 0.6 * ball(0.014, 0.688, 0.135, 0.012);
        let ears = ramp(0.071, 0.081, x) * is_face;
        let chin = ball(0.0, 0.633, 0.13, 0.022);
        let patchy = 0.75 + 0.5 * noise(at * 75.0 + 9.0);
        let red = (0.32 * cheeks + 0.42 * nose + 0.42 * ears + 0.22 * chin) * patchy + spots * 0.12;
        let red = (red + look.blush.clamp(0.0, 1.0) * cheeks * 0.75) * (1.0 - 0.5 * self.is_dark);
        let blood = Vec3::new(1.02, 0.62, 0.60);
        color *= Vec3::ONE.lerp(blood, red.clamp(0.0, 1.0));
        // The forehead has the least, and the lids are thin and dark.
        color *= Vec3::ONE.lerp(
            Vec3::new(1.02, 1.01, 0.93),
            ball(0.0, 0.785, 0.12, 0.05) * 0.6,
        );
        let socket = ball(0.031, 0.7285, 0.135, 0.021);
        color *= Vec3::ONE.lerp(Vec3::new(0.86, 0.70, 0.70), socket * 0.42);

        self.freckles(
            at,
            is_face * (cheeks + nose * 0.8 + 0.12).min(1.0),
            &mut color,
        );

        let mut rough = 1.0 + 0.14 * (noise(at * 210.0) - 0.5);
        // The nose, the forehead and the chin are the most oily.
        rough *= 1.0 - 0.17 * (nose + chin + ball(0.0, 0.775, 0.125, 0.05)).min(1.0);

        let lip = ramp(-0.0009, 0.0011, lips(at));
        if lip > 0.0 {
            // Thin folds from the outside in.
            let folds = noise(Vec3::new(at.x * 1150.0, at.y * 90.0, 0.0));
            let bare =
                color * Vec3::new(0.88, 0.50, 0.53).lerp(Vec3::new(0.80, 0.56, 0.58), self.is_dark);
            let meets = 1.0 - 0.5 * ramp(0.0022, 0.0, (at.y - 0.6610).abs());
            let much = look.lipstick.clamp(0.0, 1.0) * 0.88;
            let painted = bare.lerp(self.lips, much) * (0.84 + 0.2 * folds) * meets;
            color = color.lerp(painted, lip * (0.8 + 0.2 * much));
            rough = rough + (0.46 + 0.30 * folds - rough) * lip;
        }

        // It is dark in a mouth.
        let inside = ramp(0.126, 0.120, at.z).min(ramp(0.028, 0.024, x));
        let inside = inside * ramp(0.628, 0.634, at.y) * ramp(0.690, 0.684, at.y);
        color = color.lerp(Vec3::new(0.055, 0.012, 0.010), inside * 0.95);

        self.lids_and_brows(at, &mut color);
        self.short_hair(at, &mut color, &mut rough);
        (color, rough)
    }

    fn freckles(&self, at: Vec3, where_on: f32, color: &mut Vec3) {
        let much = self.person.complexion.freckles.clamp(0.0, 1.0);
        let brown = Vec3::new(0.66, 0.44, 0.34);
        for (size, wide) in [(0.0036, 0.00075), (0.0061, 0.0011)] {
            let cell = (at / size).floor();
            for n in 0..8 {
                let near =
                    cell + Vec3::new((n & 1) as f32, (n >> 1 & 1) as f32, (n >> 2) as f32) - 0.5;
                let near = near.round();
                let own = |by: f32| noise(near * 0.77 + by * 13.7);
                if own(1.0) > 0.32 + much * where_on * 0.35 || much < 0.01 {
                    continue;
                }
                let spot = (near + Vec3::new(own(2.0), own(3.0), own(4.0))) * size;
                let wide = wide * (0.6 + 0.8 * own(5.0));
                let shows = 1.0 - ramp(wide * 0.35, wide, spot.distance(at));
                *color *= Vec3::ONE.lerp(brown, shows * much * where_on.sqrt());
            }
        }
    }

    fn lids_and_brows(&self, at: Vec3, color: &mut Vec3) {
        if (at.y - 0.735).abs() > 0.035 || at.z < 0.08 {
            return;
        }
        let near = self.lids.iter().map(|rim| rim.distance_squared(at));
        let near = near.fold(f32::INFINITY, f32::min).sqrt();
        // What is put on goes on the upper lid.
        let above = ramp(0.7275, 0.7325, at.y);
        // The roots of lashes are dark by themselves.
        let liner = self.person.complexion.liner.clamp(0.0, 1.0);
        let line = 1.0 - ramp(0.0006, 0.0019 + 0.0012 * liner, near);
        *color = color.lerp(
            Vec3::new(0.035, 0.022, 0.02),
            line * (0.34 + 0.6 * liner) * (0.35 + 0.65 * above),
        );
        let smoky = (1.0 - ramp(0.001, 0.0095, near)) * liner * above;
        *color *= Vec3::ONE.lerp(Vec3::new(0.60, 0.44, 0.42), smoky * 0.6);

        let grain = noise(at * 700.0) * 0.6 + 0.6;
        let under = ramp(-0.0016, 0.0026, arch(at)) * grain;
        *color = color.lerp(brow_color(self.hair, self.skin), under * 0.58);
    }

    fn short_hair(&self, at: Vec3, color: &mut Vec3, rough: &mut f32) {
        let person = self.person;
        if at.y < 0.58 {
            return;
        }
        let grain = noise(at * 900.0) * 0.6 + noise(at * 430.0) * 0.4;
        if let Some(hair) = person.hair {
            let rim = (noise(at * 260.0) - 0.5) * 0.010;
            let full = ramp(-0.002, 0.022, hairline(at) + rim);
            // Between longer hair there is only shade.
            let (shown, tone) = if hair == Hair::Buzz {
                (0.86 - 0.35 * grain, 0.62)
            } else {
                (0.97, 0.34 + 0.12 * grain)
            };
            *color = color.lerp(self.hair * tone, full * shown);
            *rough += (1.35 - *rough) * full * 0.8;
        }
        if let Some(beard) = person.beard {
            let full = ramp(-0.002, 0.008, beard.covers(at) + (grain - 0.5) * 0.004);
            *color = color.lerp(self.hair * 0.5, full * (0.90 - 0.30 * grain));
        }
    }
}
