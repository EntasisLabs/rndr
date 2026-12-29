//! How hair goes over a head: strips of strands that grow, are combed, and fall.

use glam::Vec3;

use super::strands::{Strip, Tuft};
use super::{noise, on_line, ramp, Chance};
use crate::hair::{scalp, Beard, Hair};
use crate::mesh::Weights;
use crate::near::Surface;
use crate::people::People;

/// The head of the data, for hair to lie on.
pub(crate) struct Head {
    pub surface: Surface,
    pub normals: Vec<Vec3>,
    /// Places on the skin of the head and neck, each with how large its triangle is.
    skin: Vec<([Vec3; 3], f32)>,
}

/// How far inside of where hair grows it is. It is nearer to the ears than what is made of one
/// piece.
pub(crate) fn hairline(at: Vec3) -> f32 {
    let ear = Vec3::new(
        (at.x.abs() - 0.082) * 2.0,
        at.y - 0.717,
        (at.z - 0.06) * 1.6,
    );
    // How low it goes, from the back to the front: lower beside the ears.
    const LINE: [(f32, f32); 9] = [
        (-0.10, 0.648),
        (-0.02, 0.658),
        (0.025, 0.690),
        (0.045, 0.735),
        (0.076, 0.733),
        (0.088, 0.752),
        (0.098, 0.777),
        (0.115, 0.796),
        (0.200, 0.806),
    ];
    let low = on_line(&LINE, at.z);
    (at.y - low).min(ear.length() - 0.040)
}

/// What hair does on its way.
struct Growth {
    from: Vec3,
    long: f32,
    /// How far off the head it goes, by how far along it is.
    lift: Box<dyn Fn(f32) -> f32>,
    /// Which way it would like to go where it is.
    way: Box<dyn Fn(Vec3, Vec3) -> Vec3>,
    /// How soon it does: from 0, never, to 1.
    soft: f32,
    /// Whether it stays on the head, or hangs from it.
    clings: bool,
    start: Vec3,
}

/// Where a tail is tied, and a bun, on the skin.
const TIE: Vec3 = Vec3::new(0.0, 0.797, -0.060);
const BUN: Vec3 = Vec3::new(0.0, 0.842, -0.040);

impl Head {
    pub fn new(people: &People) -> Self {
        let body = people.whole("body", &people.points, |_| Weights::default());
        let normals = body.normals(&people.points);
        let near = |at: Vec3| at.y > 0.40 && at.x.abs() < 0.26;
        let is_near = |face: &crate::mesh::Face| {
            let all = face.corners.iter();
            all.clone().any(|c| near(people.points[c.point.0 as usize]))
        };
        let skin = people.mesh("body").iter().flat_map(|quad| {
            let at = quad.map(|c| people.points[c[0] as usize]);
            [[at[0], at[1], at[2]], [at[0], at[2], at[3]]]
        });
        let skin = skin.filter(|at| at[0].y > 0.58).map(|at| {
            let area = (at[1] - at[0]).cross(at[2] - at[0]).length();
            (at, area)
        });
        Self {
            surface: Surface::new(&body, is_near),
            normals,
            skin: skin.collect(),
        }
    }

    /// Which way is out where it is the nearest, and how far out `at` is.
    pub fn out(&self, at: Vec3) -> (Vec3, f32) {
        let Some(spot) = self.surface.nearest(at) else {
            return (Vec3::Y, 1.0);
        };
        let corners = self.surface.corners[spot.triangle];
        let shares = corners.iter().zip(spot.shares.to_array());
        let out: Vec3 = shares
            .map(|(c, share)| self.normals[c.0 as usize] * share)
            .sum();
        let out = out.normalize_or(Vec3::Y);
        (out, (at - spot.at).dot(out))
    }

    /// Places spread evenly over where `wanted` isn't negative.
    fn roots(&self, count: usize, start: u32, wanted: impl Fn(Vec3) -> f32) -> Vec<Vec3> {
        let mut chance = Chance::new(start);
        let on = |[a, b, c]: &[Vec3; 3]| (*a + *b + *c) / 3.0;
        let near = self.skin.iter().filter(|(at, _)| wanted(on(at)) > -0.01);
        let near: Vec<_> = near.collect();
        let mut sums = Vec::with_capacity(near.len());
        let mut all = 0.0;
        for (_, area) in &near {
            all += area;
            sums.push(all);
        }
        let mut pick = || {
            for _ in 0..40 {
                let at = sums.partition_point(|sum| *sum < chance.next() * all);
                let (corners, _) = near.get(at.min(near.len().checked_sub(1)?))?;
                let (mut a, mut b) = (chance.next(), chance.next());
                if a + b > 1.0 {
                    (a, b) = (1.0 - a, 1.0 - b);
                }
                let [p, q, r] = *corners;
                let at = p + (q - p) * a + (r - p) * b;
                if wanted(at) >= 0.0 {
                    return Some(at);
                }
            }
            None
        };
        let mut roots: Vec<Vec3> = Vec::with_capacity(count);
        for _ in 0..count {
            // The one of a few that is the farthest from all others.
            let mut best: Option<(Vec3, f32)> = None;
            for _ in 0..7 {
                let Some(at) = pick() else { break };
                let far = roots.iter().map(|other| other.distance_squared(at));
                let far = far.fold(f32::INFINITY, f32::min);
                if best.is_none_or(|(_, least)| far > least) {
                    best = Some((at, far));
                }
            }
            roots.extend(best.map(|(at, _)| at));
        }
        roots
    }

    fn grow(&self, growth: &Growth, wide: f32, tuft: Tuft) -> Strip {
        let steps = (growth.long / 0.011).ceil().clamp(5.0, 26.0) as usize;
        let step = growth.long / steps as f32;
        let (mut out, _) = self.out(growth.from);
        let mut at = growth.from;
        let mut way = growth.start;
        let mut line = vec![(at - out * 0.001, out)];
        for n in 1..=steps {
            let along = n as f32 / steps as f32;
            let wish = (growth.way)(at, out).normalize_or(way);
            way = way.lerp(wish, growth.soft).normalize_or(wish);
            at += way * step;
            let (now, off) = self.out(at);
            // Clothes are between it and the shoulders.
            let shoulder = ramp(0.645, 0.565, at.y) * 0.042;
            let least = (growth.lift)(along) + shoulder;
            if off < least {
                at += now * (least - off);
            } else if growth.clings {
                at += now * (least - off) * 0.55;
            }
            out = out.lerp(now, 0.6).normalize_or(now);
            line.push((at, out));
        }
        // Without the corners that pushing it out makes.
        for _ in 0..2 {
            let old = line.clone();
            for n in 1..line.len() - 1 {
                line[n].0 = (old[n - 1].0 + old[n].0 * 2.0 + old[n + 1].0) * 0.25;
            }
        }
        Strip { line, wide, tuft }
    }

    /// The hair of someone. `fringe` is how far it comes down over the forehead, and `locks`
    /// how far in front of the ears, from 0 to 1.
    pub fn comb(&self, hair: Hair, fringe: f32, locks: f32) -> Vec<Strip> {
        let mut strips = Vec::new();
        if hair != Hair::Buzz {
            self.cover(hair, fringe, &mut strips);
        }
        match hair {
            Hair::Ponytail => self.tail(&mut strips),
            Hair::Bun => bun(self.tie(BUN), &mut strips),
            _ => {}
        }
        if fringe > 0.02 && !matches!(hair, Hair::Buzz | Hair::Spiky) {
            self.fringe(fringe, &mut strips);
        }
        if locks > 0.02 && hair != Hair::Buzz {
            self.locks(locks, &mut strips);
        }
        strips
    }

    /// Where hair is tied together: a bit off the skin near there.
    fn tie(&self, near: Vec3) -> Vec3 {
        let spot = self.surface.nearest(near);
        spot.map_or(near, |spot| spot.at + self.out(spot.at).0 * 0.012)
    }

    /// What covers the head, in layers.
    fn cover(&self, hair: Hair, fringe: f32, strips: &mut Vec<Strip>) {
        let layers = [
            (190, 0.0, Tuft::Under, 0.0165, 0.007),
            (210, 1.0, Tuft::Full, 0.0140, 0.004),
            (150, 1.7, Tuft::Loose, 0.0135, 0.001),
            (44, 2.4, Tuft::Stray, 0.0150, 0.0),
        ];
        // What isn't tied to one place has more to cover, and what is short does so less.
        let more = match hair {
            Hair::Ponytail | Hair::Bun => 1.0,
            Hair::Bob | Hair::Long => 1.35,
            _ => 1.9,
        };
        for (at, (count, layer, tuft, wide, from_rim)) in layers.into_iter().enumerate() {
            let count = (count as f32 * more) as usize;
            let inside = |at: Vec3| hairline(at) - from_rim - (noise(at * 90.0) - 0.4) * 0.008;
            let mut chance = Chance::new(at as u32 * 71 + 3);
            for from in self.roots(count, at as u32 + 1, inside) {
                let growth = self.growth(hair, fringe, from, layer, &mut chance);
                let narrow = if from.y < 0.74 { 0.72 } else { 1.0 };
                let short = (growth.long / 0.05).clamp(0.55, 1.0);
                strips.push(self.grow(&growth, wide * narrow * short, tuft));
            }
        }
        // Where it begins it is thin and lies on the skin.
        let rim = |at: Vec3| (hairline(at) + 0.003).min(0.009 - hairline(at));
        let mut chance = Chance::new(808);
        for (n, from) in self.roots(230, 45, rim).into_iter().enumerate() {
            let growth = self.growth(hair, fringe, from, -0.5, &mut chance);
            let tuft = if n % 3 == 0 { Tuft::Stray } else { Tuft::Loose };
            strips.push(self.grow(&growth, 0.0085, tuft));
        }
    }

    fn growth(
        &self,
        hair: Hair,
        fringe: f32,
        from: Vec3,
        layer: f32,
        chance: &mut Chance,
    ) -> Growth {
        let (out, _) = self.out(from);
        let top = ramp(0.775, 0.825, from.y);
        let front = ramp(0.02, 0.11, from.z);
        let wild = Vec3::new(
            chance.within(-1.0, 1.0),
            chance.within(-1.0, 1.0),
            chance.within(-1.0, 1.0),
        ) * (0.10 + 0.05 * layer);
        let vary = chance.within(0.82, 1.08);
        let layer = 0.0022 + 0.0024 * layer;
        match hair {
            Hair::Buzz | Hair::Short => {
                // Around a whorl at the back, and forward at the front.
                let whorl = Vec3::new(0.008, 0.846, -0.035);
                let long = (0.020 + 0.026 * top) * vary;
                let high = layer + 0.004 + 0.005 * top;
                Growth {
                    from,
                    long,
                    lift: Box::new(move |along| high * (along * 3.0).min(1.0)),
                    way: Box::new(move |at, out| {
                        let away = (at - whorl) * Vec3::new(1.0, 0.6, 1.0);
                        let away = away.normalize_or(Vec3::Z);
                        let turned = away + out.cross(away) * 0.45 + wild;
                        turned - out * turned.dot(out)
                    }),
                    soft: 0.6,
                    clings: true,
                    start: (out + (from - whorl).normalize_or(Vec3::Z)).normalize(),
                }
            }
            Hair::Swept => {
                let high = layer + 0.004 + top * (0.010 + 0.020 * front);
                Growth {
                    from,
                    long: (0.030 + 0.075 * top) * vary,
                    lift: Box::new(move |along| {
                        high * (along * 4.0).min(1.0) * (1.0 - 0.55 * along * along)
                    }),
                    way: Box::new(move |at, out| {
                        let way = Vec3::new(at.x * 2.2, -0.25, -1.0) + wild;
                        way - out * way.dot(out)
                    }),
                    soft: 0.42,
                    clings: true,
                    start: (out * (1.2 + front) + Vec3::NEG_Z * 0.4).normalize(),
                }
            }
            Hair::Spiky => {
                // Those near each other end at the same point.
                let cell = (from / 0.021).round() * 0.021;
                let lean = Vec3::new(noise(cell * 77.0) - 0.5, 0.5, noise(cell * 91.0) - 0.3);
                let (middle, _) = self.out(cell);
                let tip = cell + (middle + lean * top).normalize_or(middle) * (0.018 + 0.052 * top);
                Growth {
                    from,
                    long: from.distance(tip) * vary,
                    lift: Box::new(|_| 0.002),
                    way: Box::new(move |at, _| tip - at),
                    soft: 0.8,
                    clings: false,
                    start: (tip - from + out * 0.01).normalize_or(out),
                }
            }
            Hair::Bob | Hair::Long => {
                let part = 0.013;
                let side = if from.x > part { 1.0 } else { -1.0 };
                let low = if hair == Hair::Bob { 0.625 } else { 0.475 };
                let low = low + chance.within(-0.012, 0.022);
                let down = (from.y - low).max(0.04);
                let long = down + (0.072 - from.x.abs()).max(0.0) * 0.75;
                let high = layer + 0.007;
                let ends = if hair == Hair::Bob { 0.55 } else { 0.12 };
                Growth {
                    from,
                    long,
                    lift: Box::new(move |along| high * (along * 9.0).min(1.0)),
                    way: Box::new(move |at, out| {
                        let above = ramp(0.765, 0.815, at.y);
                        // Around the face, and not over it.
                        let face = ramp(0.03, 0.075, at.z) * ramp(0.079, 0.066, at.x.abs());
                        let back = ramp(0.02, 0.10, at.z) * (0.25 + 0.55 * face);
                        let aside = side * (above * 1.1 + face * 1.5);
                        // A bob goes in at the ends.
                        let ends = ends * ramp(0.68, 0.63, at.y);
                        let inward = Vec3::new(-side * ends, 0.0, 0.0);
                        let way = Vec3::new(aside, -1.0, -back) + inward + wild * 0.7;
                        way - out * way.dot(out).min(0.0)
                    }),
                    soft: 0.45,
                    clings: from.y > 0.70,
                    start: (out + Vec3::X * side * 0.8).normalize(),
                }
            }
            Hair::Ponytail | Hair::Bun => {
                let tie = self.tie(if hair == Hair::Bun { BUN } else { TIE });
                let tie = tie + (from - tie).normalize_or(Vec3::Y) * 0.008;
                let far = from.distance(tie);
                // As tight as it is tied.
                let high = layer + 0.0035 + fringe * 0.002;
                Growth {
                    from,
                    long: far * 1.12,
                    lift: Box::new(move |along| high * (along * 6.0).min(1.0)),
                    way: Box::new(move |at, out| {
                        let way = tie - at;
                        // Over the skin until it is there.
                        let on = (way.length() / 0.035).min(1.0);
                        way.normalize_or(Vec3::Y) - out * way.normalize_or(Vec3::Y).dot(out) * on
                            + wild * 0.35 * on
                    }),
                    soft: 0.7,
                    clings: true,
                    start: (out * 0.5 + (tie - from).normalize_or(Vec3::Y)).normalize(),
                }
            }
        }
    }

    /// Hair that is tied and hangs down.
    fn tail(&self, strips: &mut Vec<Strip>) {
        let tie = self.tie(TIE);
        let mut chance = Chance::new(411);
        for n in 0..96 {
            let tuft = match n {
                0..34 => Tuft::Under,
                34..76 => Tuft::Full,
                _ => Tuft::Loose,
            };
            let turn = n as f32 * 2.399;
            let wide = if n < 34 { 0.008 } else { 0.018 };
            let around = Vec3::new(turn.cos(), turn.sin(), 0.0);
            let from = tie + Vec3::NEG_Z * 0.004 + around * 0.006;
            let spread = around.with_y(0.0) * wide + Vec3::NEG_Z * (around.y * 0.5 + 0.5) * wide;
            let vary = chance.within(-0.012, 0.012);
            let growth = Growth {
                from,
                long: chance.within(0.25, 0.33),
                lift: Box::new(|_| 0.004),
                way: Box::new(move |at, _| {
                    // Out from the tie, over, and down with the others.
                    let middle = Vec3::new(0.0, at.y, tie.z - 0.050) + spread + Vec3::X * vary;
                    let pull = (middle - at).with_y(0.0) * 9.0;
                    let falls =
                        ramp(tie.z - 0.010, tie.z - 0.040, at.z).max(ramp(0.79, 0.76, at.y));
                    Vec3::new(0.0, 0.35 - 1.35 * falls, -1.0 + falls) + pull * falls
                }),
                soft: 0.5,
                clings: false,
                start: (Vec3::NEG_Z + around * 0.5).normalize(),
            };
            strips.push(self.grow(&growth, 0.015, tuft));
        }
        // What holds it.
        wrap(strips, tie + Vec3::NEG_Z * 0.012, Vec3::NEG_Z, 0.0125, 14);
    }

    /// Hair over the forehead, parted a bit to the side.
    fn fringe(&self, fringe: f32, strips: &mut Vec<Strip>) {
        let mut chance = Chance::new(77);
        let layers = [
            (34, Tuft::Under, 0.0040, 0.014),
            (50, Tuft::Full, 0.0064, 0.011),
            (34, Tuft::Loose, 0.0088, 0.012),
            (10, Tuft::Stray, 0.0110, 0.013),
        ];
        for (at, (count, tuft, high, wide)) in layers.into_iter().enumerate() {
            let band = |at: Vec3| {
                (scalp(at) + 0.003)
                    .min(0.036 - scalp(at))
                    .min(at.z - 0.075)
                    .min(0.062 - at.x.abs())
            };
            for from in self.roots(count, at as u32 + 31, band) {
                // Points, with the longest beside the part.
                let part = 0.014 + chance.within(-0.009, 0.009);
                let side = if from.x > part { 1.0 } else { -1.0 };
                let off = (from.x - part).abs();
                let points = noise(Vec3::new(from.x * 105.0, 3.0, 0.0));
                let points = 0.7 * points + 0.3 * noise(Vec3::new(from.x * 330.0, 8.0, 0.0));
                let low = 0.792 - fringe * (0.046 - 0.016 * ramp(0.012, 0.0, off) + 0.034 * points);
                let long = (from.y - low).max(0.012) * chance.within(0.95, 1.12) + 0.012;
                let sweep =
                    side * (0.03 + 0.38 * ramp(0.0, 0.05, off)) + chance.within(-0.14, 0.14);
                let growth = Growth {
                    from,
                    long,
                    lift: Box::new(move |along| {
                        high * (along * 5.0).min(1.0) + 0.006 * (along * std::f32::consts::PI).sin()
                    }),
                    way: Box::new(move |_, out| {
                        let way = Vec3::new(sweep, -1.0, 0.12);
                        way - out * way.dot(out).min(0.0)
                    }),
                    soft: 0.5,
                    clings: true,
                    start: Vec3::new(sweep, 0.25, 1.0).normalize(),
                };
                strips.push(self.grow(&growth, wide, tuft));
            }
        }
    }

    /// Hair that hangs in front of the ears.
    fn locks(&self, locks: f32, strips: &mut Vec<Strip>) {
        let mut chance = Chance::new(513);
        for left in [1.0_f32, -1.0] {
            for n in 0..30 {
                let tuft = match n {
                    0..6 => Tuft::Under,
                    6..18 => Tuft::Full,
                    18..27 => Tuft::Loose,
                    _ => Tuft::Stray,
                };
                let from = Vec3::new(
                    left * chance.within(0.056, 0.074),
                    chance.within(0.772, 0.800),
                    chance.within(0.086, 0.100),
                );
                let Some(spot) = self.surface.nearest(from) else {
                    continue;
                };
                let from = spot.at;
                let low = 0.755 - locks * chance.within(0.115, 0.165);
                let high = 0.003 + 0.0045 * chance.next();
                let ahead = chance.within(0.0, 0.22);
                let growth = Growth {
                    from,
                    long: (from.y - low).max(0.03),
                    lift: Box::new(move |along| {
                        high * (along * 6.0).min(1.0) + 0.005 * (along * 4.0).sin().max(0.0)
                    }),
                    way: Box::new(move |at, out| {
                        // In below the cheek, as it isn't straight.
                        let inward = -left * 0.24 * ramp(0.71, 0.64, at.y);
                        let way = Vec3::new(inward + left * 0.05, -1.0, ahead);
                        way - out * way.dot(out).min(0.0)
                    }),
                    soft: 0.4,
                    clings: false,
                    start: Vec3::new(left * 0.7, -0.5, 0.5).normalize(),
                };
                strips.push(self.grow(&growth, 0.0085, tuft));
            }
        }
    }

    /// A beard, or a moustache.
    pub fn beard(&self, beard: Beard) -> Vec<Strip> {
        let mut strips = Vec::new();
        let mut chance = Chance::new(230);
        let (count, long) = match beard {
            Beard::Moustache => (260, 0.011),
            Beard::Goatee => (440, 0.011),
            Beard::Short => (1000, 0.008),
            Beard::Full => (1500, 0.021),
        };
        let layers = [(0.3, Tuft::Under), (0.4, Tuft::Full), (0.3, Tuft::Loose)];
        for (at, (share, tuft)) in layers.into_iter().enumerate() {
            let count = (count as f32 * share) as usize;
            let wanted = |at: Vec3| beard.covers(at) + 0.0005;
            // A lip is so small that it would get few of them.
            let lip = |at: Vec3| {
                let is_lip = at.y > 0.664 && at.x.abs() < 0.03;
                wanted(at).min(if is_lip { 0.0 } else { -1.0 })
            };
            let mut from = self.roots(count, at as u32 + 61, wanted);
            if beard != Beard::Moustache {
                from.extend(self.roots(60, at as u32 + 71, lip));
            }
            for from in from {
                let deep = (beard.covers(from) / 0.012).clamp(0.0, 1.0);
                let chin = ((0.665 - from.y) / 0.04).clamp(0.0, 1.0);
                let side = from.x.signum();
                let is_lip = from.y > 0.664 && from.x.abs() < 0.03;
                let wild = chance.within(-0.35, 0.35);
                let long =
                    long * (0.45 + 0.35 * deep + 0.45 * chin * deep) * chance.within(0.8, 1.15);
                let (out, _) = self.out(from);
                let way = if is_lip {
                    Vec3::new(side * (0.5 + from.x.abs() * 26.0) + wild, -0.8, 0.0)
                } else {
                    Vec3::new(wild - side * 0.25 * chin, -1.0, 0.15 + 0.3 * chin)
                };
                let high = 0.0012 + at as f32 * 0.0010 + 0.002 * chin * deep;
                let growth = Growth {
                    from,
                    long,
                    lift: Box::new(move |along| high * (along * 3.0).min(1.0)),
                    way: Box::new(move |_, out| way - out * way.dot(out).min(0.0)),
                    soft: 0.55,
                    clings: false,
                    start: (out * if is_lip { 0.25 } else { 0.7 } + way.normalize()).normalize(),
                };
                strips.push(self.grow(&growth, 0.0048, tuft));
            }
        }
        strips
    }
}

/// Strands that go around a line.
fn wrap(strips: &mut Vec<Strip>, middle: Vec3, along: Vec3, wide: f32, count: usize) {
    let (a, b) = along.any_orthonormal_pair();
    for n in 0..count {
        let off = (n as f32 / (count - 1) as f32 - 0.5) * 0.016;
        let line = (0..=16).map(|step| {
            let turn = step as f32 / 16.0 * 4.2 + n as f32 * 1.7;
            let out = a * turn.cos() + b * turn.sin();
            (middle + along * off + out * wide, out)
        });
        strips.push(Strip {
            line: line.collect(),
            wide: 0.007,
            tuft: Tuft::Full,
        });
    }
}

/// A ball of hair, wound around itself.
fn bun(tie: Vec3, strips: &mut Vec<Strip>) {
    let mut chance = Chance::new(99);
    let up = Vec3::new(0.0, 0.88, -0.47).normalize();
    let middle = tie + up * 0.019;
    for n in 0..150 {
        let (tuft, size) = match n {
            0..50 => (Tuft::Under, 0.027),
            50..112 => (Tuft::Full, 0.0305),
            112..142 => (Tuft::Loose, 0.0325),
            _ => (Tuft::Stray, 0.0365),
        };
        // Each goes around its own way, but mostly around the middle.
        let lean = Vec3::new(chance.within(-1.0, 1.0), 0.0, chance.within(-1.0, 1.0));
        let axis = (up + lean * chance.within(0.1, 0.85)).normalize();
        let (a, b) = axis.any_orthonormal_pair();
        let start = chance.within(0.0, std::f32::consts::TAU);
        let off = chance.within(-0.75, 0.75);
        let turns = chance.within(1.6, 3.0);
        let line = (0..=14).map(|step| {
            let turn = start + step as f32 / 14.0 * turns;
            let level = off + 0.25 * (turn * 0.7).sin();
            let ring = (1.0 - level * level).max(0.05).sqrt();
            let out = (a * turn.cos() + b * turn.sin()) * ring + axis * level;
            (middle + out * size * Vec3::new(1.06, 0.92, 1.0), out)
        });
        strips.push(Strip {
            line: line.collect(),
            wide: 0.0135,
            tuft,
        });
    }
    wrap(strips, tie - up * 0.003, up, 0.017, 12);
}
