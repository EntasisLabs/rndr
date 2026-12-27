//! Ready-made pieces of a level. Each is made of ordinary objects.
//!
//! They are made for a character that is 1.8 high, and larger or smaller for
//! another. That one gets up a step of 0.11 or a slope of 50 degrees, and jumps 1.2
//! high, so stairs have low steps and everything to climb is 1 high.

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Ease, Key, Object, Role, Shape, Track};

/// How high the character is that pieces are made for.
const TALL: f32 = 1.8;
/// How much shorter one can be that still gets up the stairs.
const SHORTER: f32 = 0.87;
/// How high what can be climbed is.
const HIGH: f32 = 1.0;
/// How long the ramp and the stairs are, and how wide.
const LONG: f32 = 3.0;
const WIDE: f32 = 2.0;
/// Seconds for a platform to go there and back, for the hammer to swing there and
/// back, and for a coin to turn round.
const RIDE: f32 = 4.0;
const SWING: f32 = 2.0;
const SPIN: f32 = 2.0;

const STONE: &str = "#8d93a6";
const DARK: &str = "#3d4460";
const GRASS: &str = "#6f9a6b";
const BLUE: &str = "#6f7fb5";
const TEAL: &str = "#4fb39a";
const WOOD: &str = "#c08a55";
const BARK: &str = "#8a5a3a";
const GOLD: &str = "#f2c23e";
const RED: &str = "#e0483e";
const SKY: &str = "#3f9fd8";
const GREEN: &str = "#4cae5b";
const PAPER: &str = "#f4f1e8";

/// Something to build a level with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Too high to get over.
    Wall,
    /// To walk on, and only a little higher than the ground.
    Floor,
    /// Goes up to a platform.
    Ramp,
    /// The same, with steps.
    Stairs,
    /// As high as a jump.
    Platform,
    /// One that goes there and back, on a rail.
    Mover,
    /// Three crates that can be pushed over.
    Crates,
    /// Five coins in a line.
    CoinRow,
    /// Five coins to jump for.
    CoinArc,
    /// A gate with a hammer that swings in it.
    Hammer,
    /// A strip to jump over.
    Lava,
    /// A door in its frame.
    Door,
    /// A flag to go on from.
    Checkpoint,
    /// A gate to reach.
    Goal,
}

impl Piece {
    /// Every piece.
    pub const ALL: [Self; 14] = [
        Self::Floor,
        Self::Wall,
        Self::Platform,
        Self::Ramp,
        Self::Stairs,
        Self::Mover,
        Self::Crates,
        Self::Door,
        Self::CoinRow,
        Self::CoinArc,
        Self::Hammer,
        Self::Lava,
        Self::Checkpoint,
        Self::Goal,
    ];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wall => "Wall",
            Self::Floor => "Floor",
            Self::Ramp => "Ramp",
            Self::Stairs => "Stairs",
            Self::Platform => "Platform",
            Self::Mover => "Mover",
            Self::Crates => "Crates",
            Self::CoinRow => "Coin row",
            Self::CoinArc => "Coin arc",
            Self::Hammer => "Hammer",
            Self::Lava => "Lava",
            Self::Door => "Door",
            Self::Checkpoint => "Checkpoint",
            Self::Goal => "Goal",
        }
    }

    /// Its objects, for [`Project::add_group`](rndr_motion::Project::add_group). They fit
    /// the first character in `document` that is no enemy. The middle of its underside
    /// is where the axes meet, and its front is toward +Z.
    pub fn objects(self, document: &Document) -> Vec<(Object, Option<usize>)> {
        self.parts(Kit::fitting(document))
    }

    fn parts(self, kit: Kit) -> Vec<(Object, Option<usize>)> {
        match self {
            Self::Wall => vec![(kit.block("Wall", STONE, [4.0, 2.5, 0.5], Vec3::ZERO), None)],
            Self::Floor => vec![(kit.block("Floor", GRASS, [8.0, 0.1, 8.0], Vec3::ZERO), None)],
            Self::Platform => {
                let size = [3.0, HIGH, 3.0];
                vec![(kit.block("Platform", BLUE, size, Vec3::ZERO), None)]
            }
            Self::Ramp => kit.ramp(),
            Self::Stairs => kit.stairs(),
            Self::Mover => kit.mover(),
            Self::Crates => {
                let places = [[-0.5, 0.0], [0.5, 0.0], [0.05, 0.9]];
                let crates = places.into_iter().zip([WOOD, "#b57d49", "#cb9964"]);
                let one = |([x, y], color): ([f32; 2], &str)| {
                    let mut object = kit.block("Crate", color, [0.9; 3], Vec3::new(x, y, 0.0));
                    object.role = Role::Loose;
                    (object, None)
                };
                crates.map(one).collect()
            }
            Self::CoinRow => kit.coins(|_| 0.9),
            Self::CoinArc => kit.coins(|along| 0.9 + 1.1 * (1.0 - along * along)),
            Self::Hammer => kit.hammer(),
            Self::Lava => {
                let mut lava = kit.block("Lava", "#ee6a2c", [3.0, 0.06, 1.5], Vec3::ZERO);
                lava.role = Role::Danger;
                vec![(lava, None)]
            }
            Self::Door => kit.door(),
            Self::Checkpoint => kit.checkpoint(),
            Self::Goal => kit.goal(),
        }
    }
}

/// What pieces are made to fit.
#[derive(Clone, Copy, Debug)]
struct Kit {
    /// How many times as large they are.
    size: f32,
    /// Frames a second, and the last one.
    fps: u32,
    last: u32,
}

impl Kit {
    /// For the first character in `document` that is no enemy.
    fn fitting(document: &Document) -> Self {
        let mut bones = document.objects().iter().filter(|o| o.shape == Shape::Bone);
        let hero = bones.find(|o| document.role(o.id()) != Role::Enemy);
        let tall = hero.and_then(|bone| {
            let [low, high] = document.bounds(&[document.whole(bone.id())], 0.0)?;
            Some(high.y - low.y)
        });
        Self::new(tall, document.fps(), document.last_frame())
    }

    /// For a character that is this `tall`, in a document with so many frames.
    fn new(tall: Option<f32>, fps: u32, last: u32) -> Self {
        // By halves, so that they still meet on a grid.
        let size = tall.map_or(1.0, |tall| (tall / TALL / SHORTER * 2.0).floor() / 2.0);
        Self {
            size: size.clamp(0.5, 20.0),
            fps,
            last,
        }
    }

    /// A shape `size` large that stands with the middle of its underside `at`.
    fn shape(self, shape: Shape, name: &str, color: &str, size: [f32; 3], at: Vec3) -> Object {
        let color = read_color(color).unwrap_or(Color::WHITE);
        let mut object = Object::new(shape, name, color).at(at * self.size);
        object.scale = Track::new(Vec3::from(size) * self.size);
        object.joint = Vec3::Y * -0.5;
        object
    }

    fn block(self, name: &str, color: &str, size: [f32; 3], at: Vec3) -> Object {
        self.shape(Shape::Cube, name, color, size, at)
    }

    /// The same, with its joint where the axes meet, so that all that is attached to it
    /// moves on the grid and turns about there.
    fn anchor(self, name: &str, color: &str, size: [f32; 3], at: Vec3) -> Object {
        let mut object = self.block(name, color, size, Vec3::ZERO);
        object.joint -= at / Vec3::from(size);
        object
    }

    /// There and back, again and again until the end, where it is as it was at the
    /// start. Each time takes about `seconds`, and `waits` is the share of that which
    /// it stays at each end.
    fn swing(self, seconds: f32, ends: [Vec3; 2], waits: f32) -> Track {
        let all = self.last as f32 / self.fps as f32;
        let times = (all / seconds).round().max(1.0);
        let keys = [
            (0.0, ends[0]),
            (0.5 - waits, ends[1]),
            (0.5, ends[1]),
            (1.0 - waits, ends[0]),
        ];
        let key = |along: f32, value| Key {
            frame: (self.last as f32 * along / times).round() as u32,
            value,
            ease: Ease::Smooth,
        };
        let turns = (0..times as u32).flat_map(|turn| {
            let keys = keys.into_iter();
            keys.map(move |(along, value)| key(turn as f32 + along, value))
        });
        // In a very short one they can all be on one frame.
        Track::with_keys(turns.chain([key(0.0, ends[0]), key(times, ends[0])]))
    }

    fn ramp(self) -> Vec<(Object, Option<usize>)> {
        const THICK: f32 = 0.1;
        // The front edge of its top is over the front of it, and the back edge as
        // high as it goes.
        let (mut tilt, mut long) = (0.0_f32, LONG);
        for _ in 0..20 {
            tilt = ((HIGH - THICK * tilt.cos()) / long).asin();
            long = (LONG - THICK * tilt.sin()) / tilt.cos();
        }
        let (sin, cos) = tilt.sin_cos();
        let up = Vec3::new(0.0, sin, -cos);
        let front = Vec3::Z * (LONG / 2.0 - THICK * sin);
        let post = Vec3::NEG_Z * (LONG / 2.0 - 0.6);
        let foot = self.anchor("Ramp", DARK, [WIDE - 0.3, 0.6, 1.0], post);
        let mut board = self.block("Board", STONE, [WIDE, THICK, long], front + up * long / 2.0);
        board.rotation = Track::new(Vec3::X * tilt.to_degrees());
        vec![(foot, None), (board, Some(0))]
    }

    fn stairs(self) -> Vec<(Object, Option<usize>)> {
        const STEPS: u8 = 10;
        let [high, deep] = [HIGH, LONG].map(|all| all / f32::from(STEPS));
        let first = LONG / 2.0 - deep / 2.0;
        let step = |step: u8| {
            let number = f32::from(step);
            let size = [WIDE, high * (number + 1.0), deep];
            let at = Vec3::Z * (first - deep * number);
            if step == 0 {
                return (self.anchor("Stairs", STONE, size, at), None);
            }
            let color = if step.is_multiple_of(2) {
                STONE
            } else {
                "#7f8599"
            };
            (self.block("Step", color, size, at), Some(0))
        };
        (0..STEPS).map(step).collect()
    }

    fn mover(self) -> Vec<(Object, Option<usize>)> {
        // The rail stays, so all of it moves by that.
        let rail = self.block("Mover", DARK, [5.0, 0.1, 0.3], Vec3::ZERO);
        let size = [2.0, 0.25, 2.0];
        let mut platform = self.block("Moving platform", TEAL, size, Vec3::ZERO);
        let ends = [-1.5, 1.5].map(|x| Vec3::new(x, HIGH - size[1], 0.0) * self.size);
        platform.position = self.swing(RIDE, ends, 0.125);
        vec![(rail, None), (platform, Some(0))]
    }

    /// Five coins next to each other, each as high as `high` says, from one end at -1
    /// to the other at 1.
    fn coins(self, high: impl Fn(f32) -> f32) -> Vec<(Object, Option<usize>)> {
        let coin = |number: u8| {
            let along = f32::from(number) / 2.0 - 1.0;
            let at = Vec3::new(along * 2.0, high(along), 0.0);
            let mut coin = self.shape(Shape::Cylinder, "Coin", GOLD, [0.5, 0.08, 0.5], at);
            coin.joint = Vec3::ZERO;
            coin.role = Role::Coin;
            let round = [0.0, 360.0].map(|y| Vec3::new(90.0, y, 0.0));
            coin.rotation = self.spin(round);
            (coin, None)
        };
        (0..5).map(coin).collect()
    }

    /// Going on from the first value to the second, which looks the same, until the
    /// end.
    fn spin(self, [from, to]: [Vec3; 2]) -> Track {
        let all = self.last as f32 / self.fps as f32;
        // No number can be larger than 10000.
        let times = (all / SPIN).round().clamp(1.0, 27.0);
        let key = |frame, value| Key {
            frame,
            value,
            ease: Ease::Linear,
        };
        let to = from + (to - from) * times;
        Track::with_keys([key(0, from), key(self.last, to)])
    }

    fn hammer(self) -> Vec<(Object, Option<usize>)> {
        const PIVOT: f32 = 3.2;
        let up = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let sill = self.block("Hammer", DARK, [5.0, 0.06, 0.5], Vec3::ZERO);
        let post = |name, x| self.block(name, DARK, [0.2, PIVOT, 0.3], up(x, 0.0));
        let beam = self.block("Beam", DARK, [5.0, 0.2, 0.3], up(0.0, PIVOT));
        let mut arm = self.block("Arm", STONE, [0.12, 2.1, 0.12], up(0.0, PIVOT));
        arm.joint = Vec3::Y * 0.5;
        arm.role = Role::Danger;
        let ends = [-45.0, 45.0].map(|angle| Vec3::Z * angle);
        arm.rotation = self.swing(SWING, ends, 0.0);
        let size = [0.6, 0.9, 0.6];
        let mut head = self.shape(Shape::Cylinder, "Head", RED, size, up(0.0, -2.3));
        head.joint = Vec3::ZERO;
        head.rotation = Track::new(Vec3::Z * 90.0);
        vec![
            (sill, None),
            (post("Left post", -2.4), Some(0)),
            (post("Right post", 2.4), Some(0)),
            (beam, Some(0)),
            (arm, Some(0)),
            (head, Some(4)),
        ]
    }

    fn door(self) -> Vec<(Object, Option<usize>)> {
        let up = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let sill = self.block("Door", DARK, [2.0, 0.05, 0.5], Vec3::ZERO);
        let post = |name, x| self.block(name, DARK, [0.2, 2.5, 0.5], up(x, 0.0));
        let beam = self.block("Beam", DARK, [2.0, 0.2, 0.5], up(0.0, 2.3));
        let mut panel = self.block("Panel", BARK, [1.6, 2.25, 0.14], up(0.0, 0.05));
        panel.role = Role::Door;
        let knob = Vec3::new(0.6, 1.0, 0.1);
        let knob = self.shape(Shape::Sphere, "Knob", GOLD, [0.16; 3], knob);
        vec![
            (sill, None),
            (post("Left post", -0.9), Some(0)),
            (post("Right post", 0.9), Some(0)),
            (beam, Some(0)),
            (panel, Some(0)),
            (knob, Some(4)),
        ]
    }

    fn checkpoint(self) -> Vec<(Object, Option<usize>)> {
        let size = [1.6, 0.06, 1.6];
        let mut base = self.shape(Shape::Cylinder, "Checkpoint", SKY, size, Vec3::ZERO);
        base.role = Role::Checkpoint;
        let pole = self.shape(
            Shape::Cylinder,
            "Pole",
            PAPER,
            [0.08, 2.3, 0.08],
            Vec3::X * -0.6,
        );
        let flag = self.block("Flag", SKY, [0.8, 0.5, 0.04], Vec3::new(0.42, 1.75, 0.0));
        vec![(base, None), (pole, Some(0)), (flag, Some(1))]
    }

    fn goal(self) -> Vec<(Object, Option<usize>)> {
        let up = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let size = [2.4, 0.06, 2.4];
        let mut base = self.shape(Shape::Cylinder, "Goal", GREEN, size, Vec3::ZERO);
        base.role = Role::Goal;
        let post = |name, x| self.block(name, PAPER, [0.14, 2.4, 0.14], up(x, 0.0));
        let banner = self.block("Banner", GREEN, [2.0, 0.5, 0.18], up(0.0, 2.3));
        let ball = self.shape(Shape::Sphere, "Ball", GOLD, [0.5; 3], up(0.0, 2.75));
        vec![
            (base, None),
            (post("Left post", -0.93), Some(0)),
            (post("Right post", 0.93), Some(0)),
            (banner, Some(0)),
            (ball, Some(0)),
        ]
    }
}

/// The colour that `text` is, as in `#8d93a6`.
pub(crate) fn read_color(text: &str) -> Option<Color> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let all = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = all.to_be_bytes().map(|c| f32::from(c) / 255.0);
    Some(Color { r, g, b, a: 1.0 })
}

#[cfg(test)]
mod tests;
