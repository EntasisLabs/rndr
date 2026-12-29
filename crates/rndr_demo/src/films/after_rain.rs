//! A street at night. It rains, someone walks home under a red umbrella, and it stops.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use rndr_character::{Build, Cut, Finish, Garment, Hair, Person};
use rndr_core::{Color, World};
use rndr_motion::glam::{Quat, Vec3};
use rndr_motion::{
    BakedPbrMaps, Corner, Cube, Document, Edit, Face, FaceCanvas, Floor, Fog, Light, LocalLight,
    Look, Make, OrbitCamera, PaintCanvas3d, PostProcess, Project, Scene3d, Shape, Skin, Sky,
    SkyKind, Spark, Speck,
};

use crate::film::{Film, Frame, Letters, Side, Title};
use crate::making::{
    between, block, camera, chance, during, lit, matte, metal, mix, ring, rod, smooth, solid, wave,
    way, Piece,
};
use crate::score::Score;
use crate::style::ink;

mod signs;
use signs::Sign;

pub(super) const TITLE: Title = Title {
    id: "after-rain",
    poster: include_bytes!("../../posters/after-rain.jpg"),
    name: "After Rain",
    line: "Every sign on this street is a live screen, and nobody in it was drawn by hand.",
    made_with: "Made people, wet ground that mirrors, and 2D canvases on 3D walls",
    seconds: 28.0,
    best: 18.5,
    make: || Box::new(AfterRain::new()),
    music,
};

/// When the last drop falls.
const DRY: f32 = 15.0;
/// When she has stopped, and looks up.
const STOPS: f32 = 16.2;
/// How fast everyone walks.
const PACE: f32 = 1.1;

/// Something someone does over and over, and how many frames it takes.
struct Doing(Document, f32);

impl Doing {
    fn at(&self, at: f32) -> Scene3d {
        let frame = (at * self.0.fps() as f32) % self.1;
        self.0.scene(frame, OrbitCamera::default())
    }
}

/// Someone who can walk and stand.
struct Walker {
    walks: Doing,
    stands: Doing,
    /// Upper arm, elbow, hand and fingers of the arm that holds the umbrella.
    arm: Vec<usize>,
    /// The head, and what is on it.
    head: Vec<usize>,
}

impl Walker {
    fn new(person: &Person) -> Self {
        let model = Arc::new(person.model().expect("everyone here is sound"));
        let does = |name: &str| {
            let mut project = Project::default();
            let id = project.add_model(Arc::clone(&model), "Someone", Vec3::ZERO);
            let id = id.expect("there is room for one");
            let clip = model.clips().iter().position(|clip| clip.name() == name);
            let clip = clip.expect("everyone can do this");
            let edit = Edit::Perform {
                id,
                clip,
                frame: 0,
                repeat: false,
            };
            project.edit(edit).expect("it is their own");
            let frames = model.clips()[clip].seconds() * project.document().fps() as f32;
            Doing(project.document().clone(), frames)
        };
        let (walks, stands) = (does("Walk"), does("Idle"));
        let parts = |of: &[&str]| -> Vec<usize> {
            let all = walks.0.objects().iter().enumerate();
            let ours = all.filter(|(_, part)| of.iter().any(|name| part.name.starts_with(name)));
            ours.map(|(at, _)| at).collect()
        };
        let arm = parts(&["RightArm", "RightForeArm", "RightHand"]);
        let head = parts(&[
            "Head",
            "Hair",
            "LeftHair",
            "RightHair",
            "LeftEye",
            "RightEye",
        ]);
        Self {
            walks,
            stands,
            arm,
            head,
        }
    }

    /// Put them in the scene, `still` from 0 to 1. Returns where the hand of the arm that is
    /// up is, if it is.
    fn go(
        &self,
        at: f32,
        place: Vec3,
        turn: f32,
        still: f32,
        looks_up: f32,
        holds: bool,
        scene: &mut Scene3d,
    ) -> Vec3 {
        let doing = if still >= 1.0 {
            &self.stands
        } else {
            &self.walks
        };
        let Scene3d {
            mut cubes, skins, ..
        } = doing.at(at);
        if still > 0.0 && still < 1.0 {
            for (part, rests) in cubes.iter_mut().zip(self.stands.at(at).cubes) {
                part.position = part.position.lerp(rests.position, still);
                part.rotation = part.rotation.slerp(rests.rotation, still);
            }
        }
        let mut hand = Vec3::ZERO;
        if let ([shoulder, elbow, wrist, ..], true) = (self.arm.as_slice(), holds) {
            // The elbow at the side, and the hand in front of the chest.
            for (joint, end, way) in [
                (*shoulder, *elbow, Vec3::new(-0.25, -0.93, 0.22)),
                (*elbow, *wrist, Vec3::new(0.3, 0.62, 0.72)),
            ] {
                let from = cubes[joint].position;
                let bend = (cubes[end].position - from).normalize_or(Vec3::NEG_Y);
                let bend = Quat::from_rotation_arc(bend, way.normalize());
                for part in self.arm.iter().filter(|part| **part >= joint) {
                    let part = &mut cubes[*part];
                    part.position = from + bend * (part.position - from);
                    part.rotation = bend * part.rotation;
                }
            }
            hand = cubes[*wrist].position + Vec3::new(0.01, 0.07, 0.02);
        }
        if let Some(neck) = self.head.first().map(|head| cubes[*head].position) {
            let up = Quat::from_rotation_x(looks_up);
            for part in &self.head {
                let part = &mut cubes[*part];
                part.position = neck + up * (part.position - neck);
                part.rotation = up * part.rotation;
            }
        }
        let turn = Quat::from_rotation_y(turn);
        for part in &mut cubes {
            part.position = place + turn * part.position;
            part.rotation = turn * part.rotation;
        }
        let first = scene.cubes.len();
        scene.cubes.extend(cubes);
        scene.skins.extend(skins.into_iter().map(|skin| Skin {
            bones: skin.bones.iter().map(|bone| bone + first).collect(),
            ..skin
        }));
        place + turn * hand
    }
}

fn wears(clothes: &[(Cut, Finish)]) -> Vec<Garment> {
    clothes
        .iter()
        .map(|(cut, finish)| Garment::new(*cut, *finish))
        .collect()
}

/// Who is out tonight, the one with the red umbrella first.
fn people() -> Vec<Person> {
    let dark = Finish::cloth(0.06, 0.06, 0.08);
    let boots = Finish::leather(0.05, 0.045, 0.045);
    vec![
        Person {
            build: Build {
                man: 0.0,
                tall: 1.68,
                age: 28.0,
                ideal: 0.8,
                ..Build::default()
            },
            hair: Some(Hair::Bob),
            hair_color: Finish::new(0.05, 0.04, 0.05, 0.0, 0.35),
            clothes: wears(&[
                (Cut::Turtleneck, dark),
                (Cut::Jacket, Finish::cloth(0.72, 0.60, 0.42)),
                (Cut::Trousers, dark),
                (Cut::Boots, boots),
            ]),
            ..Person::default()
        },
        Person {
            build: Build {
                man: 1.0,
                tall: 1.82,
                age: 41.0,
                ..Build::default()
            },
            hair: Some(Hair::Short),
            clothes: wears(&[
                (Cut::Shirt, Finish::cloth(0.8, 0.8, 0.82)),
                (Cut::Tie, Finish::cloth(0.1, 0.16, 0.35)),
                (Cut::Blazer, Finish::cloth(0.09, 0.1, 0.14)),
                (Cut::Trousers, Finish::cloth(0.09, 0.1, 0.14)),
                (Cut::Shoes, boots),
                (Cut::Glasses, dark),
            ]),
            ..Person::default()
        },
        Person {
            build: Build {
                man: 0.9,
                tall: 1.76,
                age: 24.0,
                weight: 0.4,
                ..Build::default()
            },
            hair: Some(Hair::Swept),
            hair_color: Finish::new(0.72, 0.66, 0.55, 0.0, 0.5),
            clothes: wears(&[
                (Cut::Tee, dark),
                (Cut::Hoodie, Finish::cloth(0.14, 0.30, 0.34)),
                (Cut::Trousers, Finish::cloth(0.16, 0.17, 0.2)),
                (Cut::Shoes, Finish::cloth(0.8, 0.8, 0.8)),
                (Cut::Headphones, Finish::new(0.9, 0.9, 0.92, 0.0, 0.3)),
            ]),
            ..Person::default()
        },
    ]
}

/// Wet asphalt, with puddles in its low places.
fn asphalt() -> PaintCanvas3d {
    const SIDE: u32 = 768;
    // It goes on at its other side where it ends, so that slabs of it meet.
    let round = |x: f32, y: f32, times: f32, seed| {
        let share = |x: f32| smooth(0.75, 1.0, x);
        let at = |x: f32, y: f32| wave([x * times, y * times], seed);
        let row = |y: f32| mix(at(x, y), at(x - 1.0, y), share(x));
        mix(row(y), row(y - 1.0), share(y))
    };
    let mut albedo = Vec::new();
    let mut rough = Vec::new();
    let mut heights = Vec::new();
    for texel in 0..SIDE * SIDE {
        let [x, y] = [texel % SIDE, texel / SIDE].map(|side| side as f32 / SIDE as f32);
        let low = round(x, y, 3.0, 21) + 0.4 * round(x, y, 9.0, 22);
        let puddle = smooth(0.02, 0.16, low);
        let grain = chance(texel + 9);
        let tone = mix(24.0 + grain * 20.0, 9.0, puddle);
        albedo.extend([tone as u8, tone as u8, (tone * 1.12) as u8, 255]);
        rough.extend([255, mix(92.0 + grain * 14.0, 8.0, puddle) as u8, 0, 255]);
        heights.push(mix(grain * 0.12, 0.0, puddle));
    }
    PaintCanvas3d::from_baked(&BakedPbrMaps {
        width: SIDE,
        height: SIDE,
        albedo_rgba8: albedo,
        metallic_roughness_rgba8: rough,
        height_field: heights,
        normal_strength: 0.5,
    })
}

/// Where a sign hangs: the middle of it, how large it is, and what colour it throws on
/// the street.
type Hung = (Sign, Vec3, [f32; 2], Color);

struct AfterRain {
    people: Vec<Walker>,
    signs: Vec<Hung>,
    /// What doesn't move.
    still: Vec<Cube>,
    train: FaceCanvas,
    canopy: Piece,
    ripple: Piece,
}

/// Half as wide as the street.
const HALF: f32 = 3.6;

impl AfterRain {
    fn new() -> Self {
        let rose = ink(0xff3d7f);
        let cyan = ink(0x35c8ff);
        let amber = ink(0xffa640);
        let lime = ink(0x8dff70);
        let hung = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let signs = vec![
            (
                Sign::new([130.0, 440.0], 12.0, signs::noodles),
                hung(-2.75, 4.7, -2.5),
                [0.95, 3.2],
                rose,
            ),
            (
                Sign::new([240.0, 240.0], 12.0, signs::cat),
                hung(2.7, 4.0, -4.5),
                [1.5, 1.5],
                lime,
            ),
            (
                Sign::new([320.0, 200.0], 12.0, signs::jazz),
                hung(-2.45, 5.2, -9.5),
                [2.0, 1.25],
                amber,
            ),
            (
                Sign::new([120.0, 420.0], 12.0, signs::hotel),
                hung(2.8, 6.2, -11.0),
                [1.0, 3.5],
                cyan,
            ),
            (
                Sign::new([240.0, 240.0], 12.0, signs::records),
                hung(-2.65, 4.0, -15.5),
                [1.5, 1.5],
                rose,
            ),
            (
                Sign::new([320.0, 180.0], 6.0, signs::arcade),
                hung(2.3, 4.1, -18.0),
                [2.3, 1.3],
                rose,
            ),
            (
                Sign::new([320.0, 230.0], 12.0, signs::market),
                hung(-2.3, 6.9, -21.0),
                [2.4, 1.72],
                lime,
            ),
            (
                Sign::new([640.0, 64.0], 30.0, signs::ticker),
                hung(0.0, 6.1, -27.0),
                [6.6, 0.66],
                amber,
            ),
        ];
        // From the tip of the umbrella to its edge, and back on the inside.
        let mut dome: Vec<Corner> = (0..=8)
            .map(|step| {
                let turn = step as f32 / 8.0 * 1.18;
                Corner {
                    at: [turn.sin() * 0.62, turn.cos() * 0.42],
                    round: 0.8,
                }
            })
            .collect();
        dome.extend((0..=6).rev().map(|step| {
            let turn = step as f32 / 6.0 * 1.17;
            Corner {
                at: [turn.sin() * 0.61, turn.cos() * 0.405],
                round: 0.8,
            }
        }));
        Self {
            people: people().iter().map(Walker::new).collect(),
            signs,
            still: street(),
            train: signs::train(),
            canopy: Piece::spun(dome),
            ripple: Piece::cut(
                ring([0.0; 2], 0.5, 16),
                vec![ring([0.0; 2], 0.46, 16)],
                Make::Lying,
                0.02,
                0.0,
            ),
        }
    }

    fn umbrella(&self, hand: Vec3, tilt: Quat, color: Color, out: &mut Vec<Cube>) {
        let up = |high: f32| hand + tilt * (Vec3::Y * high);
        out.push(rod(up(-0.1), up(0.94), 0.016, ink(0xb8bcc4), metal(0.25)));
        out.push(rod(up(-0.12), up(0.02), 0.032, ink(0x2a1a12), matte(0.5)));
        let mut cloth = self.canopy.at(
            Vec3::ZERO,
            tilt,
            1.0,
            color,
            Look {
                clearcoat: 0.5,
                ..matte(0.45)
            },
        );
        let half = cloth.scale.y * 0.5;
        cloth.position = up(0.92) - tilt * (Vec3::Y * half);
        out.push(cloth);
    }

    fn rain(&self, at: f32, eye: Vec3, scene: &mut Scene3d) {
        let much = 1.0 - smooth(DRY - 4.5, DRY, at);
        let ahead = Vec3::new(0.0, 0.0, eye.z - 6.5);
        for drop in 0..(950.0 * much) as u32 {
            let speed = between(drop, 8.0, 10.5);
            let fallen = (chance(drop + 2000) * 8.0 + at * speed) % 8.0;
            let place = ahead
                + Vec3::new(
                    between(drop + 4000, -HALF, HALF),
                    7.6 - fallen,
                    between(drop + 6000, -8.0, 7.0),
                );
            let mut line = solid(
                Shape::Cube,
                place,
                Vec3::new(0.0028, 0.3, 0.0028),
                ink(0x8396bb),
                lit(0.05),
            );
            line.rotation = Quat::from_rotation_z(0.05);
            scene.cubes.push(line);
        }
        for drop in 0..(130.0 * much) as u32 {
            // Each ring is somewhere else the next time.
            let time = at * 1.7 + chance(drop + 7000);
            let (round, along) = (time.floor() as u32, time.fract());
            let seed = drop * 911 + round * 37;
            let place = ahead
                + Vec3::new(
                    between(seed, -HALF, HALF),
                    0.012,
                    between(seed + 1, -7.0, 6.0),
                );
            let color = ink(0x9fb4dc).with_alpha(0.13 * (1.0 - along));
            let size = 0.03 + along * 0.2;
            scene
                .cubes
                .push(self.ripple.at(place, Quat::IDENTITY, size, color, lit(0.1)));
        }
    }
}

/// The street and its houses.
fn street() -> Vec<Cube> {
    let mut all = Vec::new();
    let ground = Arc::new(asphalt());
    for slab in 0..12 {
        let side = HALF * 2.0;
        let place = Vec3::new(0.0, -0.05, 6.0 - slab as f32 * side);
        let turn = Quat::from_rotation_y(if slab % 2 == 0 { 0.0 } else { PI });
        let mut slab = solid(
            Shape::Cube,
            place,
            Vec3::new(side, 0.1, side),
            ink(0x1b1c22),
            matte(0.4),
        );
        slab.rotation = turn;
        slab.surface_paint.insert(Face::Top, Arc::clone(&ground));
        all.push(slab);
    }
    let walls: Vec<_> = (0..4).map(signs::windows).collect();
    let shops: Vec<_> = (0..4).map(signs::shop).collect();
    for (side, face) in [(-1.0, Face::Right), (1.0, Face::Left)] {
        let mut from = 9.0;
        let mut house = if side < 0.0 { 0 } else { 40 };
        while from > -66.0 {
            house += 1;
            let deep = between(house, 5.4, 8.4);
            let high = between(house + 100, 9.0, 21.0);
            let back = between(house + 200, 0.0, 0.3);
            let middle = from - deep * 0.5;
            from -= deep + 0.05;
            let x = side * (HALF + 3.0 + back);
            let stone = ink([0x1c1922, 0x1a1e27, 0x241c1c, 0x1d2222][house as usize % 4]);
            let mut wall = solid(
                Shape::Cube,
                Vec3::new(x, 3.2 + high * 0.5, middle),
                Vec3::new(6.0, high, deep),
                stone,
                Look {
                    glow: 0.16,
                    ..matte(0.85)
                },
            );
            wall.canvases
                .insert(face, walls[house as usize % 4].clone());
            all.push(wall);
            all.push(solid(
                Shape::Cube,
                Vec3::new(x, 1.6, middle),
                Vec3::new(5.9, 3.2, deep - 0.04),
                stone,
                matte(0.8),
            ));
            // Its shop, or a shutter that is down.
            let edge = side * (HALF + back + 0.06);
            if chance(house + 300) < 0.75 {
                let size = Vec3::new(0.06, 2.45, deep - 0.9);
                let mut shop = solid(
                    Shape::Cube,
                    Vec3::new(edge, 1.25, middle),
                    size,
                    ink(0x151018),
                    Look {
                        glow: 0.34,
                        ..matte(0.3)
                    },
                );
                shop.canvases
                    .insert(face, shops[(house * 7 % 4) as usize].clone());
                all.push(shop);
                // Cloth over the door.
                let cloth = ink([0x7a1f2c, 0x1f4a5a, 0x5a3a18, 0x23402c][(house * 3 % 4) as usize]);
                let mut roof = solid(
                    Shape::Cube,
                    Vec3::new(edge - side * 0.42, 2.72, middle),
                    Vec3::new(1.0, 0.05, deep - 0.8),
                    cloth,
                    matte(0.8),
                );
                roof.rotation = Quat::from_rotation_z(-side * -0.32);
                all.push(roof);
            } else {
                for slat in 0..12 {
                    let at = Vec3::new(edge, 0.12 + slat as f32 * 0.21, middle);
                    all.push(solid(
                        Shape::Cube,
                        at,
                        Vec3::new(0.07, 0.19, deep - 1.2),
                        ink(0x3a3f49),
                        Look {
                            metallic: 0.6,
                            ..matte(0.45)
                        },
                    ));
                }
            }
            // What hangs on every house: a ledge, a pipe, and boxes that keep it cool.
            all.push(solid(
                Shape::Cube,
                Vec3::new(edge - side * 0.1, 3.22, middle),
                Vec3::new(0.4, 0.16, deep),
                ink(0x15131a),
                matte(0.7),
            ));
            let pipe = Vec3::new(edge - side * 0.02, 0.0, middle + deep * 0.46);
            all.push(rod(
                pipe,
                pipe + Vec3::Y * (3.2 + high),
                0.09,
                ink(0x2a2c33),
                metal(0.5),
            ));
            for box_ in 0..3 {
                let seed = house * 13 + box_;
                let at = Vec3::new(
                    edge - side * 0.2,
                    between(seed, 4.2, high.min(11.0)),
                    middle + between(seed + 50, -0.4, 0.4) * deep,
                );
                all.push(solid(
                    Shape::Cube,
                    at,
                    Vec3::new(0.42, 0.56, 0.78),
                    ink(0x50535b),
                    matte(0.55),
                ));
                let fan = Quat::from_rotation_z(TAU / 4.0);
                all.push(Cube {
                    rotation: fan,
                    ..solid(
                        Shape::Cylinder,
                        at - Vec3::X * side * 0.2,
                        Vec3::new(0.44, 0.04, 0.44),
                        ink(0x17181c),
                        matte(0.6),
                    )
                });
            }
        }
    }
    // Cables from side to side.
    for cable in 0..16_u32 {
        let z = 4.0 - cable as f32 * 3.4 + between(cable + 900, -1.0, 1.0);
        let (from, to) = (
            between(cable + 910, 6.5, 10.5),
            between(cable + 930, 6.5, 10.5),
        );
        let drop = between(cable + 950, 0.3, 0.9);
        let point = |step: i32| {
            let along = step as f32 / 8.0;
            Vec3::new(
                mix(-HALF, HALF, along),
                mix(from, to, along) - drop * 4.0 * along * (1.0 - along),
                z + along * 1.4,
            )
        };
        for step in 0..8 {
            all.push(rod(
                point(step),
                point(step + 1),
                0.022,
                ink(0x08080a),
                matte(0.8),
            ));
        }
    }
    // Paper lanterns.
    for lamp in 0..7 {
        let at = Vec3::new(
            -3.05,
            2.5 + 0.05 * (lamp % 2) as f32,
            -0.2 - lamp as f32 * 0.62,
        );
        all.push(solid(
            Shape::Sphere,
            at,
            Vec3::new(0.3, 0.38, 0.3),
            ink(0xff4a2e),
            lit(1.5),
        ));
        for end in [-0.19, 0.19] {
            all.push(solid(
                Shape::Cylinder,
                at + Vec3::Y * end,
                Vec3::new(0.15, 0.03, 0.15),
                ink(0x120c0a),
                matte(0.7),
            ));
        }
    }
    // A machine that sells drinks.
    let machine = Vec3::new(3.1, 0.95, -6.8);
    all.push(solid(
        Shape::Cube,
        machine,
        Vec3::new(0.8, 1.9, 1.1),
        ink(0xb01f30),
        Look {
            clearcoat: 0.6,
            ..matte(0.4)
        },
    ));
    let front = machine + Vec3::new(-0.41, 0.3, 0.0);
    all.push(solid(
        Shape::Cube,
        front,
        Vec3::new(0.02, 0.95, 0.94),
        ink(0xe9f4ff),
        lit(1.1),
    ));
    for can in 0..15 {
        let color = ink([0xd8343c, 0x2f8f6a, 0xe8b23a, 0x3a6fd8, 0xe9e4da][can % 5]);
        let at = front
            + Vec3::new(
                -0.06,
                0.28 - (can / 5) as f32 * 0.29,
                0.36 - (can % 5) as f32 * 0.18,
            );
        all.push(solid(
            Shape::Cylinder,
            at,
            Vec3::new(0.11, 0.19, 0.11),
            color,
            metal(0.35),
        ));
    }
    bicycle(Vec3::new(-3.0, 0.0, -6.6), &mut all);
    // The bridge at the end of the street, for the train.
    let iron = ink(0x1f242b);
    all.push(solid(
        Shape::Cube,
        Vec3::new(0.0, 7.6, -38.0),
        Vec3::new(40.0, 0.9, 4.4),
        iron,
        metal(0.6),
    ));
    for x in [-3.2, 3.2] {
        all.push(solid(
            Shape::Cube,
            Vec3::new(x, 3.6, -38.0),
            Vec3::new(0.7, 7.2, 0.9),
            iron,
            metal(0.6),
        ));
    }
    all
}

fn bicycle(at: Vec3, all: &mut Vec<Cube>) {
    let wheel = Piece::cut(
        ring([0.0; 2], 0.34, 24),
        vec![ring([0.0; 2], 0.31, 24)],
        Make::Standing,
        0.03,
        0.3,
    );
    let side = Quat::from_rotation_y(TAU / 4.0);
    let lean = Quat::from_rotation_z(0.12);
    let place = |z: f32, y: f32| at + lean * Vec3::new(0.0, y, z);
    let (steel, black) = (ink(0x2f7f78), ink(0x0c0c0e));
    for z in [-0.52, 0.52] {
        all.push(wheel.at(place(z, 0.34), lean * side, 1.0, black, matte(0.6)));
        for spoke in 0..8 {
            let turn = spoke as f32 * TAU / 16.0;
            let (y, along) = (turn.sin() * 0.31, turn.cos() * 0.31);
            all.push(rod(
                place(z + along, 0.34 + y),
                place(z - along, 0.34 - y),
                0.005,
                ink(0xb8bcc4),
                metal(0.3),
            ));
        }
    }
    let (rear, crank, seat, head, front) = (
        (-0.52, 0.34),
        (-0.08, 0.3),
        (-0.2, 0.8),
        (0.34, 0.82),
        (0.52, 0.34),
    );
    for (from, to) in [
        (rear, crank),
        (crank, seat),
        (rear, seat),
        (seat, head),
        (crank, head),
        (head, front),
    ] {
        all.push(rod(
            place(from.0, from.1),
            place(to.0, to.1),
            0.032,
            steel,
            metal(0.35),
        ));
    }
    let bar = place(0.31, 0.98);
    all.push(rod(
        place(0.34, 0.82),
        bar,
        0.026,
        ink(0xb8bcc4),
        metal(0.3),
    ));
    all.push(rod(
        bar - Vec3::X * 0.26,
        bar + Vec3::X * 0.26,
        0.026,
        black,
        matte(0.6),
    ));
    let saddle = Piece::cut(
        block([0.0; 2], [0.13, 0.26], 0.6),
        Vec::new(),
        Make::Lying,
        0.05,
        0.5,
    );
    all.push(saddle.at(place(-0.21, 0.86), lean, 1.0, black, matte(0.5)));
}

impl Film for AfterRain {
    fn shoot(&mut self, at: f32, world: &World, scene: &mut Scene3d) {
        scene.sky = Some(Sky {
            kind: SkyKind::Night,
            top: ink(0x0a0f22),
            horizon: ink(0x3a2a4e),
            ground: ink(0x07070b),
            fog: 0.0,
        });
        scene.light = Light {
            color: ink(0x8ea4e8),
            intensity: 0.16,
            ambient: 0.42,
            softness: 0.5,
            ..Light::default()
        }
        .at_angles([30.0, 62.0]);
        scene.fog = Some(Fog {
            density: mix(0.03, 0.014, smooth(DRY - 3.0, DRY + 3.0, at)),
            height_falloff: 0.05,
            base_height: 0.0,
            inscattering: 0.3,
            color: Some(ink(0x3a2c55)),
            shafts: 0.0,
        });
        scene.floor = Floor::None;
        scene.ssr_strength = 1.0;
        scene.ao_strength = 0.8;
        scene.exposure = 0.35;
        scene.cubes.clone_from(&self.still);
        scene.skins.clear();
        scene.sparks.clear();
        scene.lights.clear();

        for (sign, middle, size, color) in &mut self.signs {
            let canvas = sign.at(at, world);
            let case = Vec3::new(size[0] + 0.08, size[1] + 0.08, 0.2);
            scene
                .cubes
                .push(solid(Shape::Cube, *middle, case, ink(0x121118), metal(0.5)));
            for (face, out) in [(Face::Front, 0.105), (Face::Back, -0.105)] {
                let at = *middle + Vec3::Z * out;
                let mut screen = solid(
                    Shape::Cube,
                    at,
                    Vec3::new(size[0], size[1], 0.01),
                    ink(0x07060c),
                    lit(1.5),
                );
                screen.canvases.insert(face, canvas.clone());
                scene.cubes.push(screen);
            }
            let from = *middle + Vec3::new(-middle.x * 0.25, -size[1] * 0.3, 0.7);
            scene
                .lights
                .push(LocalLight::point(from, *color, 2.6, 7.5).without_shadows());
            let arm = middle.x.signum() * (HALF + 0.3);
            let high = middle.y + size[1] * 0.3;
            scene.cubes.push(rod(
                Vec3::new(middle.x, high, middle.z),
                Vec3::new(arm, high, middle.z),
                0.05,
                ink(0x1a1a20),
                metal(0.5),
            ));
        }
        for (place, color, much) in [
            (Vec3::new(-2.7, 2.4, -2.0), ink(0xff5a34), 2.0),
            (Vec3::new(2.3, 1.3, -6.8), ink(0xd8ecff), 1.8),
            (Vec3::new(2.6, 1.9, 1.0), ink(0xffbf80), 1.7),
            (Vec3::new(-2.6, 1.9, -12.5), ink(0xffbf80), 1.8),
            (Vec3::new(2.6, 1.9, -15.0), ink(0xbfe0ff), 1.6),
        ] {
            scene
                .lights
                .push(LocalLight::point(place, color, much, 6.0).without_shadows());
        }

        // Two lamps that only the camera crew knows of.
        for (side, color, much) in [(-1.0, ink(0x9fc4ff), 1.5), (1.0, ink(0xffb48a), 1.9)] {
            let walked = at.min(STOPS) * PACE;
            let from = Vec3::new(0.35 + side * 1.5, 2.3, 3.6 - walked - side * 1.5);
            scene
                .lights
                .push(LocalLight::point(from, color, much, 4.5).without_shadows());
        }

        // She walks until it stops, and looks up.
        let still = smooth(STOPS - 0.5, STOPS + 0.3, at);
        let walked = at.min(STOPS - 0.1) * PACE;
        let place = Vec3::new(0.35, 0.0, 3.6 - walked);
        let hand = self.people[0].go(
            at,
            place,
            PI,
            still,
            -0.3 * smooth(STOPS + 0.6, STOPS + 2.0, at),
            true,
            scene,
        );
        // When it is over she lets the umbrella lean back on her shoulder.
        let lean = Quat::from_rotation_x(mix(0.16, 0.95, still))
            * Quat::from_rotation_z(mix(-0.1, -0.22, still));
        let sway = Quat::from_rotation_z((at * TAU).sin() * 0.015 * (1.0 - still));
        self.umbrella(hand, sway * lean, ink(0xe0182e), &mut scene.cubes);

        for (who, from, x, way, color) in [
            (1, -13.5, -1.25, 1.0, Some(ink(0x22252e))),
            (2, -24.0, 1.7, 1.0, None),
            (1, 9.5, -1.9, -1.0, Some(ink(0x2f7fa8))),
            (2, -30.0, -0.7, 1.0, Some(ink(0xd9d6cc))),
        ] {
            let pace = PACE * if way < 0.0 { 1.25 } else { 1.0 };
            let place = Vec3::new(x, 0.0, from + way * pace * at);
            let turn = if way > 0.0 { 0.0 } else { PI };
            let hand = self.people[who].go(
                at * pace / PACE + x + 9.0,
                place,
                turn,
                0.0,
                0.0,
                color.is_some(),
                scene,
            );
            if let Some(color) = color {
                let lean = Quat::from_rotation_x(way * -0.08);
                self.umbrella(hand, lean, color, &mut scene.cubes);
            }
        }

        // The train goes over.
        let along = -30.0 + (at - 15.5) * 13.0;
        for car in 0..5 {
            let x = along - car as f32 * 9.4;
            if x.abs() < 24.0 {
                let mut car = solid(
                    Shape::Cube,
                    Vec3::new(x, 9.0, -37.6),
                    Vec3::new(9.2, 1.75, 2.4),
                    ink(0x23262e),
                    Look {
                        glow: 0.8,
                        ..matte(0.3)
                    },
                );
                car.canvases.insert(Face::Front, self.train.clone());
                scene.cubes.push(car);
            }
        }

        let eye = way(
            &[
                (0.0, Vec3::new(-0.7, 0.22, 6.6)),
                (4.5, Vec3::new(-0.8, 0.5, 4.2)),
                (10.0, Vec3::new(-0.9, 1.35, -3.6)),
                (14.6, Vec3::new(-1.3, 1.5, -10.0)),
                (19.0, Vec3::new(-1.5, 1.25, -17.0)),
                (28.0, Vec3::new(-0.7, 3.4, -8.5)),
            ],
            at,
        );
        let target = way(
            &[
                (0.0, Vec3::new(0.0, 1.1, -3.0)),
                (4.5, Vec3::new(0.1, 1.7, -4.0)),
                (10.0, Vec3::new(0.35, 2.0, -11.0)),
                (14.6, Vec3::new(0.35, 1.7, -14.5)),
                (19.0, Vec3::new(0.3, 1.7, -14.0)),
                (28.0, Vec3::new(0.0, 5.2, -30.0)),
            ],
            at,
        );
        // Then from the front, as she looks up, and at last down the whole street.
        let shot = if at < STOPS - 0.6 {
            0
        } else if at < 21.6 {
            1
        } else {
            2
        };
        let since = at - 21.6;
        let (eye, target, view, blur) = match shot {
            0 => (eye, target, 40.0, 0.12),
            1 => {
                let round = (at - STOPS) * 0.09;
                let head = Vec3::new(place.x, 1.5, place.z);
                (
                    head + Vec3::new(-0.75 - round, -0.5, -3.3 + round),
                    head + Vec3::new(-0.3, 0.42, 0.0),
                    40.0,
                    0.3,
                )
            }
            _ => (
                Vec3::new(-0.4, 2.2 + since * 0.35, -6.4 + since * 0.5),
                Vec3::new(0.0, 3.6 + since * 0.1, -24.0),
                38.0,
                0.0,
            ),
        };
        let before = scene.camera;
        scene.camera = camera(eye, target, view);
        // A new shot starts somewhere else.
        scene.camera_cut |= before.eye().distance(eye) > 1.0;
        self.rain(at, eye, scene);
        // Warm air from the kitchens.
        for puff in 0..26_u32 {
            let along = (at * 0.16 + chance(puff + 60)).fract();
            let (x, z) = if puff % 2 == 0 {
                (-3.0, -4.6)
            } else {
                (3.0, -13.0)
            };
            let out = if puff % 2 == 0 { 1.0 } else { -1.0 };
            scene.sparks.push(Spark {
                at: Vec3::new(
                    x + out * along * 0.9 + (along * 6.0 + puff as f32).sin() * 0.12,
                    0.3 + along * 3.4,
                    z + between(puff, -0.25, 0.25),
                ),
                size: 0.35 + along * 1.5,
                color: ink(0xc8b8d8).with_alpha(0.07 * (1.0 - along) * smooth(0.0, 0.15, along)),
                glow: 0.0,
                speck: Speck::Soft,
                turn: 0.0,
            });
        }
        let away = eye.distance(Vec3::new(place.x, 1.4, place.z));
        scene.post = PostProcess {
            dof_focus_distance: away,
            dof_aperture: blur,
            dof_max_blur: 10.0,
            vignette: 0.42,
            film_grain: 0.04,
            contrast: 1.1,
            saturation: 1.12,
            grain_time: at,
            ..PostProcess::neutral()
        };
    }

    fn draw(&self, at: f32, frame: &mut Frame<'_>) {
        let shown = during(22.8, 27.4, 1.4, at);
        let letters = Letters::new(54.0, 300).apart(0.36 + 0.01 * (at - 22.0));
        frame.write(
            "AFTER RAIN",
            [0.0, -452.0],
            Side::Middle,
            letters,
            Color::WHITE.with_alpha(0.94 * shown),
        );
    }
}

fn music(score: &mut Score) {
    // Rain, on the street and on the cloth over her head.
    score.noise([900.0, 9000.0], -0.5, 4, |t| {
        0.10 * (1.0 - smooth(DRY - 4.5, DRY, t))
    });
    score.noise([500.0, 6000.0], 0.5, 9, |t| {
        0.09 * (1.0 - smooth(DRY - 4.0, DRY + 0.4, t))
    });
    score.noise([60.0, 260.0], 0.0, 12, |t| {
        0.05 + 0.22 * during(15.6, 21.0, 1.8, t)
    });
    for drop in 0..26_u32 {
        let at = DRY + between(drop, 0.0, 9.0);
        score.tick(
            at,
            between(drop + 40, 900.0, 2100.0),
            0.10,
            between(drop + 80, -0.8, 0.8),
        );
    }
    // An old piano in one of the bars.
    for (from, chord) in [
        (0.8, [46.0, 53.0, 57.0, 62.0, 65.0]),
        (4.4, [43.0, 53.0, 58.0, 62.0, 67.0]),
        (8.0, [48.0, 52.0, 58.0, 62.0, 67.0]),
        (11.6, [41.0, 53.0, 57.0, 60.0, 64.0]),
        (15.2, [46.0, 53.0, 57.0, 62.0, 69.0]),
        (18.8, [51.0, 55.0, 58.0, 62.0, 65.0]),
        (22.4, [41.0, 53.0, 57.0, 60.0, 67.0]),
    ] {
        score.pad(&chord[..3], from, 4.2, 0.4, 0.2);
        for (note, number) in chord.into_iter().enumerate() {
            score.pluck(
                number,
                from + note as f32 * 0.07,
                0.4,
                (note as f32 - 2.0) * 0.12,
            );
        }
        for (step, note) in [(1.35, 4), (1.8, 3), (2.7, 4)] {
            score.pluck(chord[note] + 12.0, from + step, 0.26, 0.25);
        }
    }
}
