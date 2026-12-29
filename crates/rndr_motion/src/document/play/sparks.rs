//! What makes a game glitter: what is thrown up by what happens, and what coins,
//! goals and checkpoints look like when nobody said.
//!
//! Every fleck knows its whole way when it starts, so where it is follows from the
//! time alone, however that was cut into steps. Chance is always the same too.

use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

use super::*;
use crate::scene::{Spark, Speck};

/// The most flecks at once. When there are more, the oldest go.
const MOST: usize = 480;
/// The most that hover over goals and checkpoints.
const MOST_MOTES: usize = 160;
/// Radians a coin turns in a second.
const TURNS: f32 = 1.7;
/// How far someone runs from one puff of dust to the next, in heights.
const STRIDE: f32 = 0.42;

const GOLD: Color = Color::rgb(1.0, 0.78, 0.25); // design-lint: The colour of a thing in the scene.
const EMBER: Color = Color::rgb(1.0, 0.45, 0.18); // design-lint: The colour of a thing in the scene.
const FLASH: Color = Color::rgb(1.0, 0.9, 0.68); // design-lint: The colour of a thing in the scene.
const PARTY: [Color; 6] = [
    Color::rgb(0.96, 0.28, 0.36), // design-lint: The colour of a thing in the scene.
    Color::rgb(1.0, 0.75, 0.2),   // design-lint: The colour of a thing in the scene.
    Color::rgb(0.3, 0.82, 0.5),   // design-lint: The colour of a thing in the scene.
    Color::rgb(0.25, 0.62, 0.98), // design-lint: The colour of a thing in the scene.
    Color::rgb(0.72, 0.42, 0.96), // design-lint: The colour of a thing in the scene.
    Color::rgb(0.98, 0.95, 0.9),  // design-lint: The colour of a thing in the scene.
];

/// Something small that flies until it is gone.
#[derive(Clone, Copy)]
struct Fleck {
    /// When it starts, and for how many seconds it is there.
    born: f32,
    life: f32,
    from: Vec3,
    speed: Vec3,
    /// How soon the air stops it.
    drag: f32,
    /// How much faster it falls each second. Less than nothing rises.
    weight: f32,
    /// How large it is at first and at last.
    size: [f32; 2],
    color: Color,
    glow: f32,
    speck: Speck,
    /// Its turn at first, and how much that changes in a second.
    turn: [f32; 2],
}

impl Fleck {
    fn at(&self, now: f32) -> Option<Spark> {
        let age = now - self.born;
        if age < 0.0 || age >= self.life {
            return None;
        }
        // With drag, a speed and a pull add up to this.
        let slows = (1.0 - (-self.drag * age).exp()) / self.drag;
        let pull = Vec3::NEG_Y * self.weight / self.drag;
        let at = self.from + (self.speed - pull) * slows + pull * age;
        let part = age / self.life;
        let size = self.size[0] + (self.size[1] - self.size[0]) * part.sqrt();
        let fades = (1.0 - part.powi(3)) * (age / 0.03).min(1.0);
        Some(Spark {
            // On the floor, or one that grows would be cut off by it.
            at: at.with_y(at.y.max(size * 0.8)),
            size,
            color: Color {
                a: self.color.a * fades,
                ..self.color
            },
            glow: self.glow,
            speck: self.speck,
            turn: self.turn[0] + self.turn[1] * age,
        })
    }
}

/// How an object looks in the game, when that isn't how the document has it.
struct Dress {
    look: Look,
    /// What it turns with, when it is a coin or a part of one.
    turns: Option<ObjectId>,
}

pub(super) struct Sparks {
    /// Seconds since the start.
    now: f32,
    flecks: VecDeque<Fleck>,
    dice: u32,
    dressed: HashMap<ObjectId, Dress>,
}

impl Sparks {
    pub fn new(stage: &Document, own: &HashSet<ObjectId>) -> Self {
        let mut sparks = Self {
            now: 0.0,
            flecks: VecDeque::new(),
            dice: 0x9e37_79b9,
            dressed: HashMap::new(),
        };
        sparks.dress_up(stage, own);
        sparks
    }

    pub fn now(&self) -> f32 {
        self.now
    }

    /// Give a look to everything that needs one and has none yet.
    pub fn dress_up(&mut self, stage: &Document, own: &HashSet<ObjectId>) {
        for object in stage.objects.iter().filter(|o| !own.contains(&o.id)) {
            let role = stage.role(object.id);
            let look = Look::of(role);
            if look == Look::default() || stage.look(object.id).is_some() {
                continue;
            }
            let coin = (role == Role::Coin).then(|| rules::whole(stage, object.id, role));
            let coin = coin.and_then(|id| stage.object(id));
            // One that turns by itself does so as it was made to.
            let turns = coin.filter(|o| o.look.is_none() && o.rotation.keys().is_empty());
            let turns = turns.map(|o| o.id);
            self.dressed.insert(object.id, Dress { look, turns });
        }
    }

    /// From 0 to 1, as if by chance.
    fn roll(&mut self) -> f32 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 17;
        self.dice ^= self.dice << 5;
        (self.dice >> 8) as f32 / 16_777_216.0
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll()
    }

    /// Any way there is, one unit long.
    fn way(&mut self) -> Vec3 {
        let (up, around) = (self.between(-1.0, 1.0), self.between(0.0, TAU));
        let flat = (1.0 - up * up).max(0.0).sqrt();
        Vec3::new(around.cos() * flat, up, around.sin() * flat)
    }

    fn throw(&mut self, fleck: Fleck) {
        if self.flecks.len() >= MOST {
            self.flecks.pop_front();
        }
        self.flecks.push_back(fleck);
    }

    /// `count` puffs around `at`, that go out along the floor.
    fn dust(&mut self, at: Vec3, count: usize, tall: f32, color: Color, fast: f32) {
        let first = self.between(0.0, TAU);
        for one in 0..count {
            let around = first + TAU * one as f32 / count as f32 + self.between(-0.3, 0.3);
            let way = Vec3::new(around.cos(), 0.0, around.sin());
            let fast = tall * fast * self.between(0.6, 1.2);
            let size = tall * self.between(0.05, 0.09);
            let fleck = Fleck {
                born: self.now,
                life: self.between(0.45, 0.9),
                from: at + way * tall * 0.08 + Vec3::Y * size * 0.6,
                speed: way * fast + Vec3::Y * tall * self.between(0.1, 0.35),
                drag: 4.5,
                weight: -0.12 * tall,
                size: [size, size * 2.6],
                color,
                glow: 0.0,
                speck: Speck::Soft,
                turn: [0.0, 0.0],
            };
            self.throw(fleck);
        }
    }

    /// `count` lights that fly off all ways from `at`.
    fn lights(&mut self, at: Vec3, count: usize, tall: f32, color: Color, fast: f32) {
        for one in 0..count {
            let way = self.way();
            let size = tall * self.between(0.022, 0.05);
            let is_star = one % 3 == 0;
            let fleck = Fleck {
                born: self.now,
                life: self.between(0.35, 0.85),
                from: at + way * tall * 0.06,
                speed: (way + Vec3::Y * 0.35) * tall * fast * self.between(0.4, 1.0),
                drag: 3.5,
                weight: 2.2 * tall,
                size: [if is_star { size * 2.4 } else { size }, size * 0.3],
                color,
                glow: 2.0,
                speck: if is_star { Speck::Star } else { Speck::Soft },
                turn: [self.between(0.0, PI), self.between(-3.0, 3.0)],
            };
            self.throw(fleck);
        }
    }

    /// A short, bright spot.
    fn flash(&mut self, at: Vec3, size: f32, color: Color, speck: Speck) {
        let turn = self.between(0.0, PI);
        self.throw(Fleck {
            born: self.now,
            life: 0.2,
            from: at,
            speed: Vec3::ZERO,
            drag: 1.0,
            weight: 0.0,
            size: [size * 0.45, size],
            color: Color { a: 0.45, ..color },
            glow: 1.3,
            speck,
            turn: [turn, 1.0],
        });
    }

    /// Stars that rise from around `feet`.
    fn rise(&mut self, feet: Vec3, tall: f32, color: Color, count: usize) {
        for one in 0..count {
            let around = TAU * one as f32 / count as f32;
            let way = Vec3::new(around.cos(), 0.0, around.sin());
            let fleck = Fleck {
                born: self.now + self.between(0.0, 0.25),
                life: self.between(0.7, 1.3),
                from: feet + way * tall * 0.32 + Vec3::Y * tall * 0.05,
                speed: Vec3::Y * tall * self.between(0.5, 1.5),
                drag: 1.6,
                weight: 0.0,
                size: [tall * self.between(0.05, 0.1), tall * 0.01],
                color,
                glow: 2.2,
                speck: Speck::Star,
                turn: [0.0, self.between(-1.5, 1.5)],
            };
            self.throw(fleck);
        }
    }

    /// Scraps of coloured paper from both sides of `feet`, and more of it for a
    /// while.
    fn party(&mut self, feet: Vec3, tall: f32) {
        for one in 0..220_usize {
            let from_above = one >= 120;
            let (born, from, speed);
            if from_above {
                let around = self.between(0.0, TAU);
                let away = tall * 2.0 * self.roll().sqrt();
                born = self.between(0.3, 2.6);
                from = feet + Vec3::new(around.cos() * away, tall * 2.6, around.sin() * away);
                speed = self.way() * tall * 0.4;
            } else {
                let side = if one % 2 == 0 { 1.0 } else { -1.0 };
                let around = self.between(0.0, TAU);
                let out = Vec3::new(around.cos(), 0.0, around.sin());
                born = self.between(0.0, 0.25);
                from = feet + Vec3::new(side * tall * 0.7, tall * 0.1, 0.0);
                let up = self.between(3.2, 6.5);
                speed = (Vec3::Y * up + out * self.between(0.2, 1.6)) * tall;
            }
            let size = tall * self.between(0.022, 0.04);
            let fleck = Fleck {
                born: self.now + born,
                life: self.between(2.4, 4.0),
                from,
                speed,
                drag: 2.2,
                weight: 1.9 * tall,
                size: [size, size],
                color: PARTY[one % PARTY.len()],
                glow: 0.0,
                speck: Speck::Flake,
                turn: [self.between(0.0, TAU), self.between(-5.0, 5.0)],
            };
            self.throw(fleck);
        }
    }
}

/// The dust that comes off something of this colour.
fn dust_of(color: Color) -> Color {
    let pale = |c: f32, to: f32| c + (to - c) * 0.6;
    Color {
        r: pale(color.r, 0.88),
        g: pale(color.g, 0.85),
        b: pale(color.b, 0.8),
        a: 0.3,
    }
}

impl Play {
    /// Let what glitters go on, and add what the last step calls for.
    pub(super) fn sparkle(&mut self, passed: f32) {
        self.sparks.now += passed;
        let now = self.sparks.now;
        self.sparks.flecks.retain(|f| now - f.born < f.life);

        let tall = self.lead().tall;
        let on = self
            .lead()
            .ground
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|on| self.stage.object(on.id));
        let floor = self.stage.sky.map(|sky| sky.ground);
        let floor = floor.unwrap_or(Color::rgb(0.5, 0.5, 0.5)); // design-lint: The colour of a thing in the scene.
        let dust = dust_of(on.map_or(floor, |on| on.color));
        let happened = self.happened().to_vec();
        for Happening { event, at, .. } in happened {
            let middle = at + Vec3::Y * tall * 0.5;
            let sparks = &mut self.sparks;
            match event {
                PlayEvent::Coin => {
                    sparks.flash(at, tall * 0.26, GOLD, Speck::Soft);
                    sparks.lights(at, 16, tall, GOLD, 1.7);
                }
                PlayEvent::Landed => sparks.dust(at, 11, tall, dust, 1.3),
                PlayEvent::Jumped => sparks.dust(at, 5, tall, dust, 0.7),
                PlayEvent::Punched => sparks.dust(at, 3, tall, dust, 0.5),
                PlayEvent::Hurt => {
                    sparks.flash(middle, tall * 0.42, EMBER, Speck::Soft);
                    sparks.lights(middle, 18, tall, EMBER, 2.6);
                }
                PlayEvent::Struck | PlayEvent::Hit => {
                    sparks.flash(at, tall * 0.5, FLASH, Speck::Star);
                    sparks.lights(at, 14, tall, FLASH, 2.8);
                }
                PlayEvent::Beaten => {
                    sparks.flash(at, tall * 0.9, FLASH, Speck::Star);
                    sparks.flash(at, tall * 0.8, EMBER, Speck::Soft);
                    sparks.lights(at, 34, tall, GOLD, 4.2);
                    sparks.lights(at, 18, tall, EMBER, 2.6);
                    sparks.dust(at, 12, tall, dust, 2.0);
                }
                PlayEvent::Blocked => sparks.lights(at, 6, tall, FLASH, 1.8),
                PlayEvent::Revived => {
                    sparks.rise(at, tall, Color::rgb(0.55, 0.8, 1.0), 14); // design-lint: The colour of a thing in the scene.
                }
                PlayEvent::Checkpoint => {
                    sparks.rise(at, tall, Color::rgb(0.45, 0.95, 0.85), 22); // design-lint: The colour of a thing in the scene.
                }
                PlayEvent::Won => sparks.party(at, tall),
                PlayEvent::Door
                | PlayEvent::Lost
                | PlayEvent::Noticed
                | PlayEvent::Stepped
                | PlayEvent::Bumped
                | PlayEvent::Swung
                | PlayEvent::Talked => {}
            }
        }

        for at in self.here() {
            let [walk, run] = self.usual_paces(at);
            let hero = &mut self.heroes[at];
            let flat = hero.speed.with_y(0.0).length();
            let runs = hero.is_up() && hero.ground.is_some() && flat > (walk + run) * 0.5;
            hero.ran = if runs { hero.ran + flat * passed } else { 0.0 };
            if hero.ran > hero.tall * STRIDE {
                hero.ran = 0.0;
                let feet = hero.feet - hero.speed.with_y(0.0) * 0.05;
                self.sparks.dust(feet, 2, hero.tall, dust, 0.35);
            }
        }
    }

    /// Have the scene look like a game: what glitters, what coins and goals look
    /// like, and no lines on the floor under a sky.
    pub(super) fn dress(&self, scene: &mut Scene3d) {
        if scene.sky.is_some_and(|sky| sky.has_ground()) {
            scene.floor = Floor::Plain;
        }
        let sparks = &self.sparks;
        let objects = || self.stage.objects.iter().enumerate();
        let coins: HashSet<ObjectId> = sparks.dressed.values().filter_map(|d| d.turns).collect();
        let middles = objects().filter(|(_, o)| coins.contains(&o.id));
        let middles: HashMap<_, _> = middles
            .map(|(at, o)| (o.id, scene.cubes[at].position))
            .collect();
        for (at, object) in objects() {
            let Some(dress) = sparks.dressed.get(&object.id) else {
                continue;
            };
            let cube = &mut scene.cubes[at];
            cube.look = dress.look;
            let coin = dress
                .turns
                .and_then(|coin| Some((coin, middles.get(&coin)?)));
            if let Some((coin, middle)) = coin {
                // They would look odd if all of them faced the same way.
                let turn = sparks.now * TURNS + coin.0 as f32 * 0.9;
                let turn = Quat::from_rotation_y(turn % TAU);
                cube.position = *middle + turn * (cube.position - *middle);
                cube.rotation = turn * cube.rotation;
            }
        }
        scene.sparks = sparks
            .flecks
            .iter()
            .filter_map(|f| f.at(sparks.now))
            .collect();
        self.shimmer(scene);
    }

    /// Specks that rise from goals and checkpoints.
    fn shimmer(&self, scene: &mut Scene3d) {
        let mut left = MOST_MOTES;
        for (at, object) in self.stage.objects.iter().enumerate() {
            let count = match object.role {
                Role::Goal => 16,
                Role::Checkpoint => 8,
                _ => continue,
            };
            let cube = &scene.cubes[at];
            let solid = Solid::new(object.id, cube);
            let half = solid.reach();
            let pale = |c: f32| c + (1.0 - c) * 0.35;
            let color = Color {
                r: pale(cube.color.r),
                g: pale(cube.color.g),
                b: pale(cube.color.b),
                a: 1.0,
            };
            for one in 0..count.min(left) {
                let share = |by: f32| (one as f32 * by + 0.13).fract();
                let part = (self.sparks.now * (0.22 + 0.1 * share(0.37)) + share(0.618)).fract();
                let around = one as f32 * 2.4 + self.sparks.now * 0.35;
                let out = half.with_y(0.0) * (0.75 + 0.5 * share(0.27))
                    + Vec3::splat(self.lead().tall * 0.05);
                let up = -half.y + part * (half.y * 2.0 + self.lead().tall * 0.45);
                let fades = (part * PI).sin();
                scene.sparks.push(Spark {
                    at: solid.at + Vec3::new(around.cos() * out.x, up, around.sin() * out.z),
                    size: self.lead().tall * (0.022 + 0.03 * share(0.71)),
                    color: Color { a: fades, ..color },
                    glow: 1.8,
                    speck: if one % 2 == 0 {
                        Speck::Star
                    } else {
                        Speck::Soft
                    },
                    turn: around,
                });
            }
            left = left.saturating_sub(count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    fn ball(name: &str, at: Vec3, role: Role) -> Object {
        let mut object = Object::new(Shape::Cylinder, name, Color::rgb(0.9, 0.7, 0.1)).at(at);
        object.role = role;
        object
    }

    fn project(objects: Vec<Object>) -> Project {
        let mut project = Project::default();
        for object in objects {
            project.add(object).unwrap();
        }
        project
    }

    const GO: Controls = Controls {
        go: Vec2::Y,
        run: false,
        jump: false,
        punch: false,
        block: false,
    };

    fn go(play: &mut Play, controls: Controls, seconds: f32) {
        for _ in 0..(seconds * 60.0) as u32 {
            play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
        }
    }

    /// A game with a coin and a goal in the way.
    fn game() -> Project {
        project(vec![
            Object::cube("Hero", Color::WHITE),
            ball("Coin", Vec3::new(0.0, 0.5, 2.0), Role::Coin),
            ball("Goal", Vec3::new(0.0, 0.5, 5.0), Role::Goal),
        ])
    }

    #[test]
    fn a_coin_glitters_where_it_was_and_then_it_is_over() {
        let project = game();
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let before = play.scene().sparks.len();
        let mut most = 0;
        while play.score().coins == 0 {
            play.step(Duration::from_millis(16), GO);
            assert!(play.feet().z < 3.0, "it goes past the coin");
        }
        play.step(Duration::from_millis(16), Controls::default());
        let scene = play.scene();
        let near = |s: &&Spark| s.glow > 0.0 && s.at.distance(Vec3::new(0.0, 0.5, 2.0)) < 0.5;
        assert!(scene.sparks.iter().filter(near).count() > 10);
        for _ in 0..120 {
            play.step(Duration::from_millis(16), Controls::default());
            most = most.max(play.scene().sparks.len());
        }
        assert!(most > before);
        assert_eq!(
            play.scene().sparks.len(),
            before,
            "only the goal shimmers on"
        );
    }

    #[test]
    fn every_play_of_the_same_moves_glitters_the_same() {
        let project = game();
        let run = || {
            let mut play = Play::new(project.document(), None, 0.0).unwrap();
            let mut all = Vec::new();
            for at in 0..200 {
                let jump = at % 50 == 0;
                play.step(
                    Duration::from_millis(16),
                    Controls {
                        run: true,
                        jump,
                        ..GO
                    },
                );
                all.push(play.scene().sparks);
            }
            assert_eq!(play.score().phase, Phase::Won);
            all
        };
        let one = run();
        assert!(one
            .iter()
            .any(|sparks| sparks.iter().any(|s| s.speck == Speck::Flake)));
        assert_eq!(one, run());
    }

    #[test]
    fn there_are_never_too_many_and_all_of_them_go() {
        let project = game();
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        for _ in 0..40 {
            let feet = play.feet();
            // As if a whole crowd was beaten at once.
            play.rules.begin();
            play.tell(PlayEvent::Beaten, feet);
            play.tell(PlayEvent::Won, feet);
            play.sparkle(0.01);
            assert!(play.sparks.flecks.len() <= MOST);
            assert!(play.scene().sparks.len() <= MOST + MOST_MOTES);
        }
        for spark in play.scene().sparks {
            assert!(spark.at.is_finite() && spark.at.y >= 0.0 && spark.size > 0.0);
        }
        go(&mut play, Controls::default(), 8.0);
        assert!(play.sparks.flecks.is_empty());
    }

    #[test]
    fn coins_and_goals_look_like_it_unless_someone_said_otherwise() {
        let mut project = game();
        let ids: Vec<_> = project
            .document()
            .objects()
            .iter()
            .map(|o| o.id())
            .collect();
        let plain = project.document().scene(0.0, OrbitCamera::default());
        assert!(plain.cubes.iter().all(|c| c.look == Look::default()));
        let shown = |project: &Project| {
            let mut play = Play::new(project.document(), None, 0.0).unwrap();
            go(&mut play, Controls::default(), 0.5);
            play.scene().cubes
        };
        let cubes = shown(&project);
        assert_eq!(cubes[0].look, Look::default());
        assert!(cubes[1].look.glow > 0.0 && cubes[2].look.glow > 0.0);
        assert!(cubes[1].rotation.angle_between(plain.cubes[1].rotation) > 0.1);
        assert_eq!(cubes[2].rotation, plain.cubes[2].rotation);

        let own = Look::default();
        project.edit(Edit::SetLook(ids[1], Some(own))).unwrap();
        let cubes = shown(&project);
        assert_eq!(cubes[1].look, own);
        assert_eq!(cubes[1].rotation, plain.cubes[1].rotation);
        assert_eq!(project.document().object(ids[2]).unwrap().look, None);
    }

    #[test]
    fn running_and_landing_raise_dust() {
        let project = project(vec![Object::cube("Hero", Color::WHITE)]);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let dust = |play: &Play| play.scene().sparks.iter().filter(|s| s.glow == 0.0).count();
        go(&mut play, GO, 1.0);
        assert_eq!(dust(&play), 0, "nobody raises dust by walking");
        go(&mut play, Controls { run: true, ..GO }, 1.0);
        assert!(dust(&play) > 2);
        go(&mut play, Controls::default(), 1.5);
        assert_eq!(dust(&play), 0);
        play.step(
            Duration::from_millis(16),
            Controls {
                jump: true,
                ..Controls::default()
            },
        );
        let mut landed = false;
        while !landed {
            play.step(Duration::from_millis(16), Controls::default());
            landed = play.events().contains(&PlayEvent::Landed);
        }
        go(&mut play, Controls::default(), 0.1);
        assert!(dust(&play) >= 11);
    }
}
