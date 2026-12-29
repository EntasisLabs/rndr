//! Out of one spark comes a galaxy. Then all of its stars go where they are needed.

use std::f32::consts::{PI, TAU};

use rndr_core::{Color, World};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    Floor, Light, LocalLight, Look, Make, PostProcess, Scene3d, Shape, Sky, SkyKind, Spark, Speck,
};

use crate::film::{Film, Frame, Letters, Side, Title};
use crate::making::{
    between, blend, camera, chance, during, land, matte, mix, ring, smooth, solid, way, Piece,
};
use crate::score::Score;
use crate::style::ink;

pub(super) const TITLE: Title = Title {
    id: "stardust",
    poster: include_bytes!("../../posters/stardust.jpg"),
    name: "Stardust",
    line: "Eleven thousand stars make a galaxy, and then a name.",
    made_with: "Sparks, light, and a little arithmetic",
    seconds: 28.0,
    best: 7.0,
    make: || Box::new(Stardust::new()),
    music,
};

/// When the stars leave for the name.
const LEAVES: f32 = 15.0;

const STARS: u32 = 11_000;

/// A star, in both of its places.
struct Star {
    /// How far from the middle of the galaxy, at what angle, and how high.
    far: f32,
    angle: f32,
    high: f32,
    size: f32,
    color: Color,
    named: Vec3,
    late: f32,
}

struct Stardust {
    stars: Vec<Star>,
    rings: Piece,
}

/// The strokes of the name, each a line through these points.
fn strokes() -> Vec<Vec<[f32; 2]>> {
    let arc = |middle: [f32; 2], reach: [f32; 2], from: f32, to: f32| -> Vec<[f32; 2]> {
        let at = |step: i32| {
            let (sin, cos) = mix(from, to, step as f32 / 20.0).sin_cos();
            [middle[0] + cos * reach[0], middle[1] + sin * reach[1]]
        };
        (0..=20).map(at).collect()
    };
    let r = |x: f32| {
        let mut top = arc([x + 1.5, 2.3], [1.5, 1.7], PI, PI * 0.36);
        top.insert(0, [x, 1.6]);
        [vec![[x, 0.0], [x, 4.0]], top]
    };
    let mut all = Vec::new();
    all.extend(r(-9.2));
    all.push(vec![[-5.0, 0.0], [-5.0, 4.0]]);
    let mut bend = arc([-3.35, 2.35], [1.65, 1.65], PI, 0.0);
    bend.push([-1.7, 0.0]);
    all.push(bend);
    all.push(arc([1.9, 2.0], [2.0, 2.0], 0.0, TAU));
    all.push(vec![[3.9, 0.0], [3.9, 6.4]]);
    all.extend(r(6.3));
    all
}

/// Places all over the name, one for each star.
fn name() -> Vec<Vec3> {
    let strokes = strokes();
    let long = |a: &[f32; 2], b: &[f32; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let parts: Vec<_> = strokes
        .iter()
        .flat_map(|line| line.windows(2).map(|ends| (ends[0], ends[1])))
        .collect();
    let whole: f32 = parts.iter().map(|(a, b)| long(a, b)).sum();
    (0..STARS)
        .map(|star| {
            let mut left = (star as f32 + chance(star)) / STARS as f32 * whole;
            let mut at = [0.0; 2];
            for (a, b) in &parts {
                let here = long(a, b);
                if left <= here {
                    let along = left / here.max(1e-6);
                    at = [mix(a[0], b[0], along), mix(a[1], b[1], along)];
                    break;
                }
                left -= here;
            }
            // Thick, and densest in the middle of the line.
            let (sin, cos) = (chance(star + 50_000) * TAU).sin_cos();
            let out = 0.42 * chance(star + 60_000).powf(0.7);
            Vec3::new(
                at[0] + cos * out,
                at[1] - 2.6 + sin * out,
                between(star + 70_000, -0.35, 0.35),
            )
        })
        .collect()
}

impl Stardust {
    fn new() -> Self {
        const ARMS: u32 = 4;
        let stars = name().into_iter().zip(0..).map(|(named, star)| {
            let core = chance(star + 1) < 0.26;
            let far = if core {
                5.5 * chance(star + 2).powf(1.6)
            } else {
                mix(3.0, 34.0, chance(star + 2).powf(0.85))
            };
            // Arms that wind around the middle, and get wider further out.
            let arm = (star % ARMS) as f32 / ARMS as f32 * TAU;
            let stray = (chance(star + 3) + chance(star + 4) - 1.0) * if core { PI } else { 0.62 };
            let angle = arm + (far + 1.0).ln() * 2.35 + stray;
            let flat = if core { 1.7 * (1.0 - far / 6.0) } else { 0.5 };
            let warm = [ink(0xffd9a0), ink(0xffb06e), ink(0xfff1d8)];
            let cold = [
                ink(0x8fb4ff),
                ink(0xc4d6ff),
                ink(0xff8fc0),
                ink(0x9d8bff),
                ink(0xffffff),
            ];
            let color = if chance(star + 5) < smooth(16.0, 3.0, far) {
                warm[star as usize * 7 % 3]
            } else {
                cold[star as usize * 7 % 5]
            };
            Star {
                far,
                angle,
                high: (chance(star + 6) + chance(star + 7) - 1.0) * flat * 2.0,
                size: between(star + 8, 0.03, 0.085)
                    * if chance(star + 9) < 0.03 { 2.6 } else { 1.0 },
                color,
                named,
                late: chance(star + 10) * 1.5 + far * 0.035,
            }
        });
        Self {
            stars: stars.collect(),
            rings: Piece::cut(
                ring([0.0; 2], 1.0, 48),
                vec![ring([0.0; 2], 0.62, 48)],
                Make::Lying,
                0.012,
                0.0,
            ),
        }
    }
}

/// Where the planet is, on the way.
const PLANET: Vec3 = Vec3::new(21.0, 3.2, 21.0);

impl Film for Stardust {
    fn shoot(&mut self, at: f32, _: &World, scene: &mut Scene3d) {
        scene.sky = Some(Sky {
            kind: SkyKind::Space,
            top: ink(0x03040c),
            horizon: ink(0x080a1c),
            ground: ink(0x03030a),
            fog: 0.0,
        });
        scene.floor = Floor::None;
        // The light comes out of the middle of the galaxy.
        let away = PLANET.normalize();
        scene.light = Light {
            color: ink(0xffdcb0),
            intensity: 2.4,
            ambient: 0.05,
            ..Light::default()
        }
        .at_angles([away.x.atan2(away.z).to_degrees() + 180.0, 4.0]);
        scene.exposure = 0.2;
        scene.cubes.clear();
        scene.lights.clear();
        scene.sparks.clear();

        let grown = land(1.2, 7.5, at);
        let gone = smooth(LEAVES - 0.5, LEAVES + 2.5, at);
        let beat = 1.0 + 0.5 * during(1.0, 2.2, 0.5, at);
        for (star, seed) in self.stars.iter().zip(0_u32..) {
            // The nearer to the middle, the faster it goes round.
            let turned = star.angle + at * 1.15 / (star.far * 0.34 + 1.4) + (1.0 - grown) * 5.0;
            let far = star.far * grown;
            let (sin, cos) = turned.sin_cos();
            let home = Vec3::new(cos * far, star.high * grown, sin * far);
            let come = smooth(LEAVES + star.late, LEAVES + star.late + 3.0, at);
            let mut place = home.lerp(star.named, come);
            // It takes the way round.
            let bend = (come * PI).sin();
            place += Vec3::new(-place.z, 0.0, place.x) * bend * 0.3
                + Vec3::Y * bend * between(seed, -3.0, 5.0);
            place.z += come * (at * 1.3 + star.named.x * 0.5).sin() * 0.12;
            let twinkle = 0.75 + 0.25 * (at * between(seed + 20_000, 2.0, 6.0) + seed as f32).sin();
            let shown = smooth(0.9, 2.0, at + star.late * 0.3);
            scene.sparks.push(Spark {
                at: place,
                size: star.size * mix(1.0, 0.95, come),
                color: blend(star.color, ink(0xffe2b8), come * 0.35).with_alpha(shown),
                glow: twinkle * mix(2.4, 1.2, come),
                speck: Speck::Soft,
                turn: 0.0,
            });
        }
        // Gas, where new stars are made.
        for puff in 0..150_u32 {
            let far = mix(4.0, 30.0, chance(puff + 80_000)) * grown;
            let arm = (puff % 4) as f32 / 4.0 * TAU;
            let turned = arm
                + (far + 1.0).ln() * 2.35
                + between(puff + 80_200, -0.3, 0.3)
                + at * 1.15 / (far * 0.34 + 1.4);
            let (sin, cos) = turned.sin_cos();
            let color = [0x5a3cc8, 0xc8408f, 0x2f6fd8, 0x8a4fd0][(puff * 7 % 4) as usize];
            scene.sparks.push(Spark {
                at: Vec3::new(cos * far, between(puff + 80_400, -0.6, 0.6), sin * far),
                size: between(puff + 80_600, 4.0, 10.0),
                color: ink(color).with_alpha(0.038 * grown * (1.0 - gone)),
                glow: 1.0,
                speck: Speck::Soft,
                turn: 0.0,
            });
        }
        // The first spark, and what it becomes.
        for (size, alpha, color) in [
            (1.0, 0.95, 0xfff4dc),
            (3.4, 0.26, 0xffd08a),
            (13.0, 0.16, 0xff9a5a),
        ] {
            let size = size * mix(0.12, 1.0, land(0.2, 5.0, at)) * beat;
            scene.sparks.push(Spark {
                at: Vec3::ZERO,
                size: size * 1.4,
                color: ink(color).with_alpha(alpha * smooth(0.0, 0.8, at) * (1.0 - gone)),
                glow: 3.0,
                speck: Speck::Soft,
                turn: 0.0,
            });
        }

        // A world with rings, passed on the way in.
        let near = during(6.0, 16.5, 0.4, at);
        if near > 0.0 {
            let tilt = Quat::from_rotation_z(0.42) * Quat::from_rotation_x(0.24);
            let look = Look {
                clearcoat: 0.2,
                ..matte(0.7)
            };
            scene.cubes.push(solid(
                Shape::Sphere,
                PLANET,
                Vec3::splat(4.4),
                ink(0xc98a63),
                look,
            ));
            let dust = Look {
                opacity: 0.4,
                ..matte(0.9)
            };
            scene
                .cubes
                .push(self.rings.at(PLANET, tilt, 5.0, ink(0xd9b48c), dust));
            for grain in 0..1500_u32 {
                let far = between(grain + 90_000, 3.0, 5.4);
                let (sin, cos) = (chance(grain + 92_000) * TAU + at * 0.5 / far).sin_cos();
                scene.sparks.push(Spark {
                    at: PLANET
                        + tilt
                            * Vec3::new(cos * far, between(grain + 94_000, -0.04, 0.04), sin * far),
                    size: between(grain + 96_000, 0.02, 0.055),
                    color: ink(0xffe0ba).with_alpha(0.8),
                    glow: 0.8,
                    speck: Speck::Soft,
                    turn: 0.0,
                });
            }
            let (sin, cos) = (at * 0.16 + 2.2).sin_cos();
            let moon = PLANET + Vec3::new(cos * 7.4, 1.3, sin * 7.4);
            scene.cubes.push(solid(
                Shape::Sphere,
                moon,
                Vec3::splat(0.8),
                ink(0x9aa4b8),
                matte(0.9),
            ));
            scene.lights.push(
                LocalLight::point(PLANET + Vec3::new(5.0, 5.0, 7.0), ink(0x5a7cff), 1.6, 16.0)
                    .without_shadows(),
            );
        }

        // A wave of light, when the name is there.
        let since = at - 20.6;
        if (0.0..2.6).contains(&since) {
            for mote in 0..700_u32 {
                let (sin, cos) = (mote as f32 / 700.0 * TAU).sin_cos();
                let far = since * between(mote + 98_000, 8.0, 10.5);
                scene.sparks.push(Spark {
                    at: Vec3::new(cos * far, sin * far * 0.62, -1.0),
                    size: 0.09,
                    color: ink(0xffc890).with_alpha(1.0 - since / 2.6),
                    glow: 2.0,
                    speck: Speck::Soft,
                    turn: 0.0,
                });
            }
        }

        let eye = way(
            &[
                (0.0, Vec3::new(0.0, 5.0, 13.0)),
                (3.5, Vec3::new(-14.0, 21.0, 34.0)),
                (8.0, Vec3::new(4.0, 19.0, 47.0)),
                (12.0, Vec3::new(17.0, 5.6, 35.0)),
                (15.5, Vec3::new(27.0, 4.4, 27.5)),
                (20.0, Vec3::new(3.0, 1.2, 25.0)),
                (28.0, Vec3::new(-1.2, 0.4, 22.5)),
            ],
            at,
        );
        let target = way(
            &[
                (0.0, Vec3::ZERO),
                (3.5, Vec3::ZERO),
                (8.0, Vec3::new(2.0, 0.0, 4.0)),
                (12.0, Vec3::new(15.0, 2.6, 14.0)),
                (15.5, Vec3::new(4.0, 1.0, 2.0)),
                (20.0, Vec3::new(0.0, 0.0, 0.0)),
                (28.0, Vec3::new(0.0, -0.2, 0.0)),
            ],
            at,
        );
        scene.camera = camera(eye, target, 40.0);
        scene.post = PostProcess {
            vignette: 0.4,
            film_grain: 0.03,
            contrast: 1.08,
            saturation: 1.12,
            grain_time: at,
            ..PostProcess::neutral()
        };
    }

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        let shown = during(22.4, 27.2, 1.2, at);
        let letters = Letters::new(34.0, 300).apart(0.3);
        let words = "EVERY PICTURE HERE WAS MADE IN CODE";
        frame.write(
            words,
            [0.0, 330.0],
            Side::Middle,
            letters,
            Color::WHITE.with_alpha(0.85 * shown),
        );
    }
}

fn music(score: &mut Score) {
    score.noise([40.0, 220.0], 0.0, 31, |t| 0.16 * smooth(0.0, 6.0, t));
    score.bell(86.0, 0.4, 0.4, 0.0);
    score.drum(1.2, 1.0);
    score.pad(&[37.0, 49.0, 56.0], 0.6, 8.6, 0.7, 0.3);
    score.pad(&[56.0, 61.0, 65.0, 68.0], 4.0, 7.0, 0.5, 0.6);
    score.pad(&[42.0, 54.0, 61.0, 66.0, 70.0], 9.0, 7.6, 0.65, 0.5);
    score.pad(&[44.0, 56.0, 60.0, 63.0, 68.0], 14.6, 6.6, 0.7, 0.6);
    score.pad(
        &[37.0, 49.0, 56.0, 61.0, 65.0, 68.0, 73.0],
        20.4,
        7.4,
        0.95,
        0.85,
    );
    // The stars, each with its own small voice.
    let scale = [73.0, 75.0, 77.0, 80.0, 82.0, 85.0, 87.0, 89.0, 92.0];
    for note in 0..110_u32 {
        let at = 2.0 + note as f32 * 0.17;
        let number = scale[(chance(note + 7) * 8.99) as usize];
        let loud = mix(0.05, 0.16, smooth(2.0, 20.0, at));
        score.bell(number, at, loud, between(note + 300, -0.8, 0.8));
    }
    // It gathers, and there it is.
    score.noise([200.0, 7000.0], 0.0, 33, |t| {
        0.24 * smooth(LEAVES, 20.4, t).powi(2) * (1.0 - smooth(20.4, 21.4, t))
    });
    score.drum(20.6, 1.0);
    for (note, number) in [61.0, 68.0, 73.0, 77.0, 80.0, 85.0].into_iter().enumerate() {
        score.pluck(
            number,
            20.6 + note as f32 * 0.09,
            0.4,
            (note as f32 - 2.5) * 0.2,
        );
    }
}
