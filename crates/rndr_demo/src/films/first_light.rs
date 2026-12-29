//! Dawn over a lake. A boat crosses it, to a ring of stone that the sun rises through.

use std::f32::consts::TAU;
use std::sync::Arc;

use rndr_core::{Color, World};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    BakedPbrMaps, Corner, Cube, Face, Floor, Fog, GroundMist, Light, LocalLight, Look, Make,
    PaintCanvas3d, PostProcess, Scene3d, Shape, Sky, SkyKind, Spark, Speck, Terrain,
    VolumetricAtmosphere,
};

use crate::film::{Film, Frame, Letters, Side, Title};
use crate::making::{
    between, blend, camera, chance, during, lit, matte, metal, mix, ring, smooth, solid, wave, way,
    Piece,
};
use crate::score::Score;
use crate::style::ink;

pub(super) const TITLE: Title = Title {
    id: "first-light",
    poster: include_bytes!("../../posters/first-light.jpg"),
    name: "First Light",
    line: "A boat, a lake, and the ring the sun rises through.",
    made_with: "Terrain, mist, light and water",
    seconds: 24.0,
    best: 15.0,
    make: || Box::new(FirstLight::new()),
    music,
};

/// How far away the ring is, and how large.
const RING: Vec3 = Vec3::new(0.0, 13.0, -120.0);
const REACH: f32 = 22.0;

struct FirstLight {
    land: Terrain,
    /// All that stays where it is.
    still: Vec<Cube>,
    birds: Piece,
    hull: Piece,
    floor: Piece,
}

/// How high the land is. A lake lies in the middle, open to the front.
fn height(x: f32, z: f32) -> f32 {
    let mut noise = 0.0;
    let mut size = 1.0;
    let mut at = [x * 0.018 + 3.7, z * 0.018 - 1.3];
    for octave in 0..6 {
        noise += (1.0 - wave(at, octave).abs()) * size;
        size *= 0.48;
        at = [at[0] * 1.62 - at[1] * 1.18, at[0] * 1.18 + at[1] * 1.62];
    }
    let away = (x * 0.92).hypot((z + 60.0) * 0.58);
    let shore = smooth(48.0, 150.0, away);
    let peaks = noise * noise * 15.0 * shore;
    // The valley that the sun comes up in.
    let valley = 1.0 - 0.72 * (-(x / 46.0).powi(2)).exp() * smooth(-60.0, -170.0, z);
    peaks * valley - 6.0 * (1.0 - smooth(30.0, 74.0, away)) - 0.6
}

fn land() -> Terrain {
    const SIDE: u32 = 384;
    const SIZE: f32 = 460.0;
    let place = |at: u32| (at as f32 / (SIDE - 1) as f32 - 0.5) * SIZE;
    let heights = (0..SIDE).flat_map(|z| (0..SIDE).map(move |x| height(place(x), place(z))));
    Terrain {
        size: SIZE,
        resolution: SIDE,
        height_scale: 60.0,
        heights: Some(heights.collect()),
        grass_color: ink(0x2c3a35),
        rock_color: ink(0x3a3d4c),
        snow_color: ink(0xc9cfe0),
        snow_height: 34.0,
        rock_slope: 0.3,
        ..Terrain::default()
    }
}

/// The surface of the lake, with ripples that catch the light.
fn water() -> PaintCanvas3d {
    const SIDE: u32 = 1024;
    let texels = (SIDE * SIDE) as usize;
    let at = |texel: usize| [texel as u32 % SIDE, texel as u32 / SIDE].map(|side| side as f32);
    let ripple = |texel| {
        let [x, y] = at(texel);
        // Longer from left to right, as wind makes them.
        wave([x * 0.05, y * 0.21], 5) * 0.6 + wave([x * 0.13, y * 0.37], 6) * 0.4
    };
    PaintCanvas3d::from_baked(&BakedPbrMaps {
        width: SIDE,
        height: SIDE,
        albedo_rgba8: [11, 26, 38, 255].repeat(texels),
        // Green is how rough it is.
        metallic_roughness_rgba8: [255, 12, 0, 255].repeat(texels),
        height_field: (0..texels).map(ripple).collect(),
        normal_strength: 0.12,
    })
}

/// An outline that is pointed at both ends.
fn leaf(wide: f32, long: f32) -> Vec<Corner> {
    let side = |x: f32| [[x, -0.45], [x, 0.45]].map(|[x, y]| Corner::round([x * wide, y * long]));
    let mut leaf = vec![Corner::sharp([0.0, -long])];
    leaf.extend(side(1.12));
    leaf.push(Corner::sharp([0.0, long]));
    leaf.extend(side(-1.12).into_iter().rev());
    leaf
}

impl FirstLight {
    fn new() -> Self {
        let mut still = Vec::new();
        let stone = matte(0.82);
        let gate = Piece::cut(
            ring([0.0; 2], REACH, 80),
            vec![ring([0.0; 2], REACH * 0.86, 80)],
            Make::Standing,
            3.4,
            0.12,
        );
        still.push(gate.at(RING, Quat::IDENTITY, 1.0, ink(0x2c2934), stone));
        // A pine is a few skirts on a pole.
        let skirt = |low: f32, wide: f32, high: f32| {
            Piece::spun(vec![
                Corner::sharp([0.0, low]),
                Corner::sharp([wide, low - 0.18]),
                Corner::sharp([wide * 0.45, low + (high - low) * 0.42]),
                Corner::sharp([0.0, high]),
            ])
        };
        let skirts = [
            skirt(0.6, 1.5, 3.2),
            skirt(2.1, 1.15, 4.6),
            skirt(3.5, 0.8, 6.2),
        ];
        let mut planted = 0;
        for seed in 0..6000 {
            if planted == 190 {
                break;
            }
            let x = between(seed * 5, -118.0, 118.0);
            let z = between(seed * 5 + 1, -170.0, 34.0);
            let ground = height(x, z);
            let slope = (height(x + 1.0, z) - ground).abs() + (height(x, z + 1.0) - ground).abs();
            // In groups, where it isn't steep.
            let wood = wave([x * 0.05, z * 0.05], 91);
            if !(0.3..13.0).contains(&ground) || slope > 1.1 || wood < 0.05 || x.abs() < 16.0 {
                continue;
            }
            planted += 1;
            let times = between(seed * 5 + 2, 0.75, 1.7);
            let turn = Quat::from_rotation_y(chance(seed * 5 + 3) * TAU);
            let green = blend(ink(0x15251f), ink(0x24382c), chance(seed * 5 + 4));
            for skirt in &skirts {
                still.push(skirt.at(Vec3::new(x, ground, z), turn, times, green, matte(0.95)));
            }
        }
        let mut lake = solid(
            Shape::Plane,
            Vec3::new(0.0, 0.0, -20.0),
            Vec3::new(420.0, 1.0, 420.0),
            ink(0x0b1a26),
            Look {
                clearcoat: 1.0,
                ..matte(0.06)
            },
        );
        lake.surface_paint.insert(Face::Top, Arc::new(water()));
        still.push(lake);
        let wing = Piece::cut(
            [[0.0, -0.1], [1.0, 0.12], [0.55, 0.16], [0.0, 0.14]]
                .map(Corner::sharp)
                .to_vec(),
            Vec::new(),
            Make::Lying,
            0.02,
            0.0,
        );
        Self {
            land: land(),
            still,
            birds: wing,
            hull: Piece::cut(
                leaf(0.72, 2.9),
                vec![leaf(0.6, 2.55)],
                Make::Lying,
                0.62,
                0.1,
            ),
            floor: Piece::cut(leaf(0.62, 2.6), Vec::new(), Make::Lying, 0.12, 0.0),
        }
    }

    /// The boat, with someone standing in it who holds a lantern on a pole.
    fn boat(&self, at: Vec3, sway: f32, out: &mut Vec<Cube>) -> Vec3 {
        let turn = Quat::from_rotation_y(0.18) * Quat::from_rotation_z(sway * 0.03);
        let place = |x: f32, y: f32, z: f32| at + turn * Vec3::new(x, y, z);
        let wood = ink(0x2a1c18);
        let mut part = |shape, middle: Vec3, size: Vec3, color, look| {
            out.push(Cube {
                rotation: turn,
                ..solid(shape, middle, size, color, look)
            });
        };
        // The one in it: a long coat, a head and a hat.
        let coat = ink(0x6d2224);
        let robe = Vec3::new(0.62, 1.5, 0.54);
        part(Shape::Sphere, place(0.0, 1.0, 0.6), robe, coat, matte(0.95));
        part(
            Shape::Sphere,
            place(0.0, 1.62, 0.6),
            Vec3::new(0.52, 0.5, 0.42),
            coat,
            matte(0.95),
        );
        part(
            Shape::Sphere,
            place(0.0, 1.98, 0.6),
            Vec3::splat(0.3),
            ink(0x3a2a24),
            matte(0.8),
        );
        part(
            Shape::Cylinder,
            place(0.0, 2.1, 0.6),
            Vec3::new(0.78, 0.03, 0.78),
            ink(0x8c7048),
            matte(0.9),
        );
        part(
            Shape::Sphere,
            place(0.0, 2.14, 0.6),
            Vec3::new(0.44, 0.24, 0.44),
            ink(0x8c7048),
            matte(0.9),
        );
        for (piece, high) in [(&self.hull, 0.24), (&self.floor, 0.06)] {
            out.push(piece.at(place(0.0, high, 0.0), turn, 1.0, wood, matte(0.7)));
        }
        let (foot, top) = (place(0.3, 0.1, -1.5), place(0.3, 2.5, -2.0));
        out.push(crate::making::rod(foot, top, 0.045, wood, matte(0.8)));
        let lamp = top - Vec3::Y * 0.28;
        out.push(solid(
            Shape::Sphere,
            lamp,
            Vec3::new(0.26, 0.32, 0.26),
            ink(0xffb45c),
            lit(5.0),
        ));
        out.push(solid(
            Shape::Cylinder,
            lamp + Vec3::Y * 0.18,
            Vec3::new(0.2, 0.05, 0.2),
            ink(0x201612),
            metal(0.5),
        ));
        lamp
    }
}

impl Film for FirstLight {
    fn shoot(&mut self, at: f32, _: &World, scene: &mut Scene3d) {
        // From the last of the night to the sun in the ring.
        let dawn = smooth(1.0, 15.0, at);
        let sun = smooth(5.0, 16.5, at);
        scene.sky = Some(Sky {
            kind: SkyKind::Sunset,
            top: blend(ink(0x0c1733), ink(0x3c5a96), dawn),
            horizon: blend(ink(0x35446e), ink(0xffb27a), dawn),
            ground: ink(0x16202c),
            fog: 0.05,
        });
        scene.light = Light {
            color: blend(ink(0x8090c8), ink(0xff9a55), dawn),
            intensity: mix(0.1, 1.9, sun),
            ambient: mix(0.3, 0.5, dawn),
            softness: 0.4,
            ..Light::default()
        }
        .at_angles([180.0, mix(-5.0, 5.4, sun)]);
        scene.fog = Some(Fog {
            density: mix(0.0045, 0.0026, dawn),
            height_falloff: 0.09,
            base_height: 0.0,
            inscattering: 0.55,
            color: Some(blend(ink(0x3b4c78), ink(0xf0a585), dawn)),
            shafts: 0.0,
        });
        scene.volumetrics = Some(VolumetricAtmosphere {
            mist: GroundMist {
                enabled: true,
                density: mix(0.03, 0.012, dawn),
                ceiling_height: 4.5,
                scroll_offset: [at * 0.5, at * 0.2],
                color: [0.55, 0.52, 0.62],
                sun_scatter: 0.9,
                max_distance: 160.0,
                ..GroundMist::default()
            },
            ..VolumetricAtmosphere::default()
        });
        scene.floor = Floor::None;
        if scene.terrain.is_none() {
            scene.terrain = Some(self.land.clone());
        }
        scene.ssr_strength = 1.0;
        scene.ao_strength = 0.5;
        scene.exposure = mix(0.1, 0.25, dawn);
        scene.post = PostProcess {
            vignette: 0.35,
            film_grain: 0.03,
            contrast: 1.12,
            saturation: 1.1,
            grain_time: at,
            ..PostProcess::neutral()
        };

        let eye = way(
            &[
                (0.0, Vec3::new(-15.0, 1.6, 26.0)),
                (9.0, Vec3::new(-8.0, 2.6, 17.0)),
                (17.0, Vec3::new(0.0, 3.4, 9.0)),
                (24.0, Vec3::new(0.0, 4.6, 5.0)),
            ],
            at,
        );
        let target = way(
            &[
                (0.0, Vec3::new(4.0, 3.5, -40.0)),
                (9.0, Vec3::new(1.0, 7.0, -60.0)),
                (17.0, Vec3::new(0.0, 11.0, -90.0)),
                (24.0, Vec3::new(0.0, 12.0, -100.0)),
            ],
            at,
        );
        scene.camera = camera(eye, target, 34.0);

        scene.cubes.clone_from(&self.still);
        let sway = (at * 0.9).sin();
        let boat = Vec3::new(1.9 - at * 0.06, sway * 0.03, 6.0 - at * 1.0);
        let lamp = self.boat(boat, sway, &mut scene.cubes);
        let flicker = 1.0 + 0.06 * (at * 11.0).sin() + 0.05 * (at * 17.3).sin();
        let warm = mix(3.4, 1.4, dawn) * flicker;
        scene.lights = vec![LocalLight::point(lamp, ink(0xffa24a), warm, 14.0).without_shadows()];
        scene.sparks = vec![Spark {
            at: lamp,
            size: 1.5,
            color: ink(0xff9a45).with_alpha(0.32),
            glow: 1.4 * flicker,
            speck: Speck::Soft,
            turn: 0.0,
        }];

        // Birds go by when the sun is up.
        let flown = at - 11.0;
        for bird in 0..13_u32 {
            let row = bird as f32 - 6.0;
            let from = Vec3::new(-64.0, 21.0, -88.0);
            let place = from
                + Vec3::new(
                    flown * 6.2 - row.abs() * 2.6,
                    flown * 0.7 + between(bird, -0.7, 0.7),
                    row * 2.3,
                );
            let flap = (at * between(bird + 40, 6.4, 7.6) + chance(bird + 80) * TAU).sin();
            for side in [-1.0, 1.0] {
                let turn = Quat::from_rotation_y(TAU * 0.25)
                    * Quat::from_rotation_z(side * (0.2 + 0.55 * flap))
                    * Quat::from_rotation_y(if side < 0.0 { TAU * 0.5 } else { 0.0 });
                let wing = self.birds.at(place, turn, 1.9, ink(0x14131a), matte(0.9));
                scene.cubes.push(wing);
            }
        }
    }

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        let shown = during(17.0, 23.0, 1.8, at);
        let apart = 0.3 + 0.012 * (at - 17.0);
        let ink = Color::WHITE.with_alpha(0.94 * shown);
        let letters = Letters::new(58.0, 300).apart(apart);
        frame.write("FIRST LIGHT", [0.0, -432.0], Side::Middle, letters, ink);
    }
}

fn music(score: &mut Score) {
    // Water at the boat, and the air over the lake.
    score.noise([120.0, 700.0], -0.4, 3, |t| 0.05 + 0.03 * (t * 0.9).sin());
    score.noise([300.0, 1800.0], 0.5, 8, |t| {
        0.012 + 0.008 * (t * 0.37).sin()
    });
    score.pad(&[38.0, 50.0, 57.0], 0.0, 14.0, 0.55, 0.15);
    score.pad(&[53.0, 60.0, 64.0], 3.0, 10.0, 0.4, 0.25);
    score.pad(&[46.0, 53.0, 58.0, 62.0, 65.0], 9.5, 8.5, 0.55, 0.45);
    score.pad(&[41.0, 53.0, 60.0, 65.0, 69.0, 72.0], 14.0, 10.0, 0.75, 0.8);
    for (at, number, pan) in [
        (2.0, 69.0, -0.3),
        (3.5, 72.0, 0.2),
        (5.0, 77.0, 0.4),
        (7.0, 76.0, -0.2),
        (8.5, 72.0, 0.1),
        (10.0, 74.0, -0.4),
        (11.5, 77.0, 0.3),
        (13.0, 81.0, 0.0),
        (15.0, 84.0, 0.2),
        (16.5, 81.0, -0.3),
        (18.0, 77.0, 0.3),
        (20.0, 72.0, 0.0),
    ] {
        score.bell(number, at, 0.34, pan);
    }
    for (at, number) in [
        (0.6, 38.0),
        (6.0, 38.0),
        (10.0, 34.0),
        (14.8, 29.0),
        (19.0, 41.0),
    ] {
        score.pluck(number, at, 0.7, 0.0);
    }
    score.drum(15.0, 0.6);
}
