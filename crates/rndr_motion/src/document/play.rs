//! Walking around in a scene as one of its characters.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::blocks::{smooth, Limb, Pose};
use super::*;

mod around;
mod bodies;
mod changes;
mod enemies;
mod fade;
mod figure;
mod gait;
mod limbs;
mod noises;
mod punch;
mod rules;
mod solid;
mod sparks;
#[cfg(test)]
mod tests;

use bodies::{Bodies, PLAYER};
use enemies::Enemies;
use figure::Figure;
use gait::Cast;
use limbs::Limbs;
pub use noises::Moment;
use punch::Fists;
use rules::Rules;
pub use rules::{Happening, Phase, PlayEvent, Score};
use solid::{everything, Solid};
use sparks::Sparks;

/// The longest a step takes. One this short can't get through a wall. When things
/// are loose or there are enemies, every step takes this long.
const STEP: f32 = 1.0 / 120.0;
/// How fast something without animations goes, in its heights a second.
const WALK: f32 = 0.9;
const RUN: f32 = 2.4;
/// In heights: how high a character jumps, and anything else, which gets onto what
/// is as high as itself.
const JUMP: f32 = 0.68;
const HOP: f32 = 1.05;
/// What it falls faster by each second, in heights.
const GRAVITY: f32 = 11.0;
/// A slope is ground when its way up is at least this much up.
const LEVEL: f32 = 0.6;
/// A jump asked for this long before landing, or this long after an edge, is
/// still a jump.
const LENIENT: f32 = 0.12;
/// How much of its height it goes down at once to stay on the ground.
const STAIR: f32 = 0.12;
/// How long what it stands on takes to get used to its weight.
const SETTLES: f32 = 0.5;
/// How long it takes to get up.
const RISE: f32 = 0.45;
/// How long the view stays where it was turned to by hand.
const HANDS_OFF: f32 = 1.5;
/// In heights: how far below its feet it still touches what is flat on the floor.
const SOLE: f32 = 0.02;

/// What the player does with the controls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// Where to go, as seen by the camera: right along X, and ahead along Y. One
    /// longer than 1 counts as 1.
    pub go: Vec2,
    /// Run instead of walking.
    pub run: bool,
    /// Jump was just pressed.
    pub jump: bool,
    /// Punch was just pressed.
    pub punch: bool,
}

/// A character that walks around in a copy of a [`Document`], which itself stays
/// as it is.
///
/// Its animations are found by their names: one for `idle`, `walk`, `run` and
/// `jump`. Someone made of shapes needs none when the parts have names: `Left thigh`,
/// `Left shin` and `Left foot`, `Left upper arm` and `Left forearm`, the same with
/// `Right`, and `Chest`. Everything else goes on as the timeline has it, again and again, and is
/// solid. What the character stands on takes it along. What is
/// [loose](Role::Loose) falls, and goes where it is pushed.
///
/// What happens throws up [sparks](crate::Spark) and dust, and coins and the goal
/// glow, unless they were given a [`Look`].
///
/// The [`Role`]s of its objects make it a game. Coins are taken, and the last one
/// opens the doors. A danger costs a life, and then it goes on from the last
/// checkpoint. The goal wins. [`Self::score`] says how it stands.
///
/// An [enemy](Role::Enemy) does what the timeline has it do, or stands about, until
/// it sees the player. Then it comes closer, on ways around walls and ledges, and
/// draws back before it hits, which costs a life unless the player gets away. It has
/// animations by the same names, and one with `punch`, `attack` or `hit` in its name.
/// The player hits it with [`Controls::punch`], and twice is enough.
///
/// ```
/// use std::time::Duration;
/// use rndr_motion::{glam::Vec2, Controls, Object, Play, Project};
/// use rndr_core::Color;
///
/// let mut project = Project::default();
/// project.add(Object::cube("Hero", Color::WHITE)).unwrap();
/// let mut play = Play::new(project.document(), None, 0.0).unwrap();
/// let start = play.feet();
/// let go = Controls { go: Vec2::Y, ..Controls::default() };
/// play.step(Duration::from_millis(500), go);
/// assert!(play.feet().distance(start) > 0.05);
/// ```
pub struct Play {
    /// The copy.
    stage: Document,
    frame: f32,
    /// What all the rest of the player is attached to.
    player: ObjectId,
    /// All of the player.
    own: HashSet<ObjectId>,
    /// The same with all of the enemies. None of it is in the player's way like the
    /// rest of the scene.
    walkers: HashSet<ObjectId>,
    /// How much is seen of what is in front of the camera.
    faded: HashMap<ObjectId, f32>,
    /// Animations, and how it is posed without them.
    cast: Option<Cast>,
    /// The arms and legs of a player made of shapes.
    limbs: Option<Limbs>,
    /// Where `player` is, from the feet, and its turn, when it faces +Z.
    root: Place,
    tall: f32,
    /// Half its width.
    wide: f32,
    feet: Vec3,
    speed: Vec3,
    /// Radians about the Y axis. Zero is toward +Z.
    facing: f32,
    /// What it touches that isn't solid.
    touching: Vec<ObjectId>,
    /// What it stands on. `Some(None)` is the floor.
    ground: Option<Option<Solid>>,
    /// Seconds since it stood on something, and since a jump was asked for.
    off_ground: f32,
    asked: f32,
    camera: OrbitCamera,
    /// How far the camera would like to be, when nothing is in between.
    away: f32,
    /// Seconds since the view was turned by hand.
    turned: f32,
    rules: Rules,
    enemies: Enemies,
    fists: Fists,
    /// What is loose, when anything is.
    bodies: Option<Bodies>,
    /// Time that has gone by, but not yet in a step.
    owed: f32,
    /// Where `feet` was a step before.
    was: Vec3,
    /// Seconds since it got onto something.
    stood: f32,
    /// How it gets up after it was limp, until it stands.
    rising: Option<Rising>,
    sparks: Sparks,
    /// Where something loose hit something since the last time that was told, and how
    /// hard.
    bumps: Vec<(Vec3, f32)>,
    swings: noises::Swings,
    /// How long the last step was, and what a rule said in it.
    lately: Duration,
    said: Option<String>,
}

/// Getting up.
struct Rising {
    /// How it lay, from its feet, when it faces +Z.
    root: Place,
    /// The same with all of its bones, if it has any.
    pose: Option<Pose>,
    /// Seconds.
    passed: f32,
}

impl Play {
    /// Start where things are on `frame`.
    ///
    /// The player is the character that `picked` is a part of, or else the first
    /// character. Without any, it is what `picked` is a part of, or the first
    /// object. What isn't [solid](Role::is_solid), such as a danger, is never the
    /// player. `None` when there is nothing.
    pub fn new(document: &Document, picked: Option<ObjectId>, frame: f32) -> Option<Self> {
        let mut stage = document.clone();
        let characters = &document.characters;
        let of = |id: ObjectId| {
            let mut chain = document.chain(Some(id));
            chain.find_map(|part| characters.iter().position(|c| c.bones.contains(&part.id)))
        };
        // Someone who is a danger, say, is there for the player to meet.
        let plays = |at: &usize| document.role(characters[*at].bones[0]).is_solid();
        let character = picked
            .and_then(of)
            .filter(plays)
            .or_else(|| (0..characters.len()).find(plays));
        let player = match character {
            Some(at) => *characters[at].bones.first()?,
            None => {
                let plays = |id: &ObjectId| document.role(*id).is_solid();
                let picked = picked.filter(|id| document.object(*id).is_some() && plays(id));
                let mut all = document.objects.iter().map(|o| o.id);
                let any = picked.or_else(|| all.find(plays))?;
                document.chain(Some(any)).last()?.id
            }
        };

        let character = character.map(|at| &characters[at]);
        let Figure {
            own,
            cast,
            limbs,
            root,
            tall,
            wide,
            feet,
            facing,
            ..
        } = Figure::free(&mut stage, player, character, frame)?;
        let enemies = Enemies::new(&mut stage, &own, frame);
        let walkers: HashSet<_> = own.iter().copied().chain(enemies.parts()).collect();
        let camera = OrbitCamera {
            yaw: facing + std::f32::consts::PI,
            pitch: 0.28,
            distance: tall.max(0.5) * 2.7,
            target: feet + Vec3::Y * tall * EYES,
            ..OrbitCamera::default()
        };
        let start = (document.clone(), picked, frame);
        let rules = Rules::new(start, &own, enemies.len(), feet, facing);
        let sparks = Sparks::new(&stage, &walkers);
        let mut play = Self {
            root,
            stage,
            frame,
            player,
            own,
            walkers,
            faded: HashMap::new(),
            cast,
            limbs,
            tall,
            wide,
            feet,
            speed: Vec3::ZERO,
            facing,
            touching: Vec::new(),
            ground: None,
            off_ground: 0.0,
            asked: f32::INFINITY,
            away: camera.distance,
            camera,
            turned: f32::INFINITY,
            rules,
            enemies,
            fists: Fists::default(),
            bodies: None,
            owed: 0.0,
            was: feet,
            stood: 0.0,
            rising: None,
            sparks,
            bumps: Vec::new(),
            swings: noises::Swings::default(),
            lately: Duration::ZERO,
            said: None,
        };
        if Bodies::are_in(&play.stage, &play.walkers) {
            play.bodies = Some(play.make_bodies());
        }
        play.get_out();
        let (mut solids, _) = play.shapes();
        solids.extend(play.bodies.iter().flat_map(|bodies| bodies.solids()));
        play.enemies.get_out(&solids);
        play.camera.target.y += play.feet.y - feet.y;
        play.was = play.feet;
        play.mark_start();
        play.step(Duration::ZERO, Controls::default());
        Some(play)
    }

    /// What everything else of the player is attached to.
    pub fn player(&self) -> ObjectId {
        self.player
    }

    /// Where the player stands.
    pub fn feet(&self) -> Vec3 {
        self.feet
    }

    /// Whether the player stands on something.
    pub fn is_on_ground(&self) -> bool {
        self.ground.is_some()
    }

    /// What the player touches that isn't [solid](Role::is_solid). Of another
    /// character it is the first bone. A coin is touched once, and then gone. Enemies
    /// aren't in it.
    pub fn touching(&self) -> &[ObjectId] {
        &self.touching
    }

    /// The names of the animations that a character should have and hasn't.
    pub fn missing(&self) -> Vec<&'static str> {
        self.cast.as_ref().map_or(Vec::new(), Cast::missing)
    }

    /// Turn the view, by radians.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.camera.orbit(yaw, pitch);
        self.camera.pitch = self.camera.pitch.clamp(-0.5, 1.35);
        self.turned = 0.0;
    }

    /// Multiply how far away the camera is by `factor`.
    pub fn zoom(&mut self, factor: f32) {
        self.away = (self.away * factor).clamp(self.tall * 0.8, self.tall * 8.0);
    }

    /// The scene now, seen from behind the player.
    pub fn scene(&self) -> Scene3d {
        let mut scene = self.stage.scene(self.shown(), self.camera);
        self.dress(&mut scene);
        self.show_faded(&mut scene);
        self.blink(&mut scene);
        scene
    }

    /// Let time go by.
    pub fn step(&mut self, passed: Duration, controls: Controls) {
        self.lately = passed;
        self.said = None;
        self.go_on(passed, controls);
        self.sparkle(passed.as_secs_f32());
    }

    fn go_on(&mut self, passed: Duration, controls: Controls) {
        let passed = passed.as_secs_f32();
        let controls = self.rules.begin(controls);
        if controls.jump {
            self.asked = 0.0;
        }
        if controls.punch {
            self.fists.ask();
        }
        let others = if self.is_even() {
            self.go_steps(passed, controls)
        } else {
            self.pass(passed);
            let (solids, others) = self.shapes();
            self.ride(&solids);
            let steps = (passed / STEP).ceil();
            for _ in 0..steps as u32 {
                self.walk(passed / steps, controls, &solids);
                self.punch(passed / steps);
            }
            others
        };
        let top = if self.is_limp() {
            self.wide
        } else {
            self.tall - self.wide
        };
        let sole = self.feet.y - self.tall * SOLE;
        let ends = [self.wide, top].map(|up| sole + up);
        let near = others.iter().filter(|other| {
            let out = other.away_from(self.feet, ends, self.wide);
            out.is_some()
        });
        self.touching = near.map(|other| other.id).collect();
        self.swish(passed, &others);
        self.judge(passed, &others);
        for (at, hard) in self.enemies.go_on(passed) {
            self.tell_how(PlayEvent::Stepped, at, hard);
        }
        for (at, hard) in std::mem::take(&mut self.bumps) {
            self.tell_how(PlayEvent::Bumped, at, hard);
        }
        let (frame, along) = (self.shown(), self.along());
        self.enemies.show(&mut self.stage, frame, along);
        let (flat, up) = (self.speed.with_y(0.0).length(), self.speed.y);
        if let Some(rising) = &mut self.rising {
            rising.passed += passed;
            if rising.passed >= RISE {
                self.rising = None;
            }
        }
        if self.is_limp() {
            self.follow(passed, Controls::default());
            return;
        }
        // Nobody sees the moment between two stairs.
        let air = self.ground.is_none() && self.off_ground > 0.05;
        let leaves = (2.0 * GRAVITY * self.jump()).sqrt() * self.tall;
        // A jump goes from its way up to the same way down.
        let flight = air.then(|| (0.5 - 0.5 * up / leaves).clamp(0.0, 1.0));
        let trod = match (&mut self.cast, &mut self.limbs) {
            (Some(cast), _) => cast.go_on(passed, flat, flight),
            (None, Some(limbs)) => limbs.go_on(passed, flat, flight),
            (None, None) => None,
        };
        if let Some(hard) = trod {
            self.tell_how(PlayEvent::Stepped, self.feet, hard);
        }
        self.pose();
        self.follow(passed, controls);
    }

    /// Have the timeline go on. Whether it started over.
    fn pass(&mut self, passed: f32) -> bool {
        self.frame += passed * self.stage.fps as f32;
        let over = self.frame > self.stage.last_frame as f32;
        if over {
            self.frame %= self.stage.last_frame as f32;
        }
        over
    }

    /// Whether all steps take as long.
    fn is_even(&self) -> bool {
        self.bodies.is_some() || !self.enemies.is_empty()
    }

    fn make_bodies(&mut self) -> Bodies {
        if !self.is_even() {
            self.owed = 0.0;
            self.was = self.feet;
        }
        let mut sizes = vec![[self.tall, self.wide]];
        sizes.extend(self.enemies.sizes());
        let mut bodies = Bodies::new(&mut self.stage, &self.walkers, self.frame, &sizes);
        for (at, stands) in self.enemies.stand().enumerate() {
            bodies.stop_things(at + 1, stands);
        }
        bodies
    }

    /// Whether the player has [collapsed](Self::collapse).
    pub fn is_limp(&self) -> bool {
        self.bodies.as_ref().is_some_and(|b| b.is_limp(PLAYER))
    }

    /// Have the player fall limp, from its pose and speed now. The controls do
    /// nothing until it [recovers](Self::recover), and [`Self::feet`] is the place
    /// under it.
    pub fn collapse(&mut self) {
        if self.is_limp() {
            return;
        }
        let mut bodies = match self.bodies.take() {
            Some(bodies) => bodies,
            None => self.make_bodies(),
        };
        let (stage, frame) = (&self.stage, self.frame);
        bodies.collapse(PLAYER, stage, &self.own, self.player, frame, self.speed);
        self.bodies = Some(bodies);
        self.rising = None;
        self.ground = None;
        self.fists = Fists::default();
    }

    /// Have the player that collapsed get up, where its feet are now.
    pub fn recover(&mut self) {
        let Some(bodies) = self.bodies.as_mut().filter(|b| b.is_limp(PLAYER)) else {
            return;
        };
        let lay = bodies.lies(PLAYER).unwrap_or(self.feet);
        bodies.recover(PLAYER);
        self.bodies.take_if(|bodies| !bodies.are_needed());
        let moved = lay.distance(self.feet) > self.tall * 0.01;
        let root = self.stage.places(self.frame)[&self.player];
        if !moved {
            // It gets up over its feet, and doesn't spin round.
            let front = self.cast.as_ref().map_or(0.0, Cast::front);
            let was = Place {
                at: Vec3::ZERO,
                turn: Quat::from_rotation_y(-front) * self.root.turn,
            };
            let left = root.turn * (was.turn.inverse() * Vec3::X);
            let ahead = left.cross(Vec3::Y);
            if ahead.length() > 0.3 {
                self.facing = ahead.x.atan2(ahead.z);
            }
        }
        self.speed = Vec3::ZERO;
        self.asked = f32::INFINITY;
        self.ground = None;
        self.get_out();
        self.was = self.feet;
        let from = Place {
            at: if moved { lay } else { self.feet },
            turn: Quat::from_rotation_y(self.facing),
        };
        let root = from.to(root);
        let pose = self.cast.as_ref().map(|cast| {
            let mut pose = cast.held(&self.stage, self.frame);
            (pose[0].at, pose[0].turn) = (root.at, root.turn);
            pose
        });
        self.rising = Some(Rising {
            root,
            pose,
            passed: 0.0,
        });
        self.pose();
    }

    /// Get out of what it is in the middle of, on top of that.
    fn get_out(&mut self) {
        let (mut solids, _) = self.shapes();
        solids.extend(self.bodies.iter().flat_map(|bodies| bodies.solids()));
        for _ in 0..1000 {
            let from = self.feet;
            if self.push(&solids) {
                break;
            }
            // Between two things it wouldn't get anywhere.
            if self.feet.y <= from.y {
                self.feet = from + Vec3::Y * self.tall * 0.1;
            }
        }
    }

    /// Take steps of the same length however often this is called, since what is
    /// loose would end up elsewhere otherwise. What isn't solid is returned.
    fn go_steps(&mut self, passed: f32, controls: Controls) -> Vec<Solid> {
        // After a long pause it would never catch up.
        self.owed = (self.owed + passed).min(0.5);
        while self.owed >= STEP {
            self.owed -= STEP;
            let over = self.pass(STEP);
            let (mut solids, _) = self.shapes();
            if let Some(bodies) = &mut self.bodies {
                bodies.steer(&solids, over);
                solids.extend(bodies.solids());
            }
            self.was = self.feet;
            let walks = !self.is_limp();
            if walks {
                self.ride(&solids);
                self.walk(STEP, controls, &solids);
                self.punch(STEP);
            }
            self.fight(&solids);
            if let Some(bodies) = self.bodies.as_mut().filter(|_| walks) {
                if let Some(Some(on)) = self.ground {
                    self.stood += STEP;
                    let stands = self.stood > SETTLES && self.speed == Vec3::ZERO;
                    bodies.carry(on.id, self.feet, stands);
                } else {
                    self.stood = 0.0;
                }
            }
            if let Some(bodies) = &mut self.bodies {
                bodies.step([self.feet].into_iter().chain(self.enemies.feet()));
                self.bumps.append(&mut bodies.bumps);
                self.feet = bodies.lies(PLAYER).unwrap_or(self.feet);
            }
            self.clear_away();
        }
        let along = self.along();
        if let Some(bodies) = &self.bodies {
            bodies.show(&mut self.stage, along);
        }
        self.shapes().1
    }

    /// How far things look to be from the step before to the last one.
    fn along(&self) -> f32 {
        if self.is_even() {
            self.owed / STEP
        } else {
            1.0
        }
    }

    /// Where the timeline looks to be.
    fn shown(&self) -> f32 {
        let behind = (1.0 - self.along()) * STEP * self.stage.fps as f32;
        if behind > self.frame {
            // It has just started over, or not even started.
            return self.frame;
        }
        self.frame - behind
    }

    /// Where the player looks to be.
    fn stands(&self) -> Vec3 {
        self.was.lerp(self.feet, self.along())
    }

    /// Everything that is in the way, and everything else. What is loose isn't in
    /// it when it moves by itself.
    fn shapes(&self) -> (Vec<Solid>, Vec<Solid>) {
        let places = self.stage.places(self.frame);
        let bodies = self.bodies.as_ref();
        let is_solid = |solid: &Solid| self.stage.role(solid.id).is_solid();
        let (mut solids, others): (Vec<_>, Vec<_>) =
            everything(&self.stage, &self.walkers, self.frame, &places)
                .filter(|solid| bodies.is_none_or(|bodies| !bodies.has(solid.id)))
                .partition(is_solid);
        self.fence(&mut solids, &others);
        (solids, others)
    }

    /// Go along with what it stands on.
    fn ride(&mut self, solids: &[Solid]) {
        let Some(Some(was)) = self.ground else {
            return;
        };
        let Some(now) = solids.iter().find(|s| s.id == was.id) else {
            return;
        };
        let (to, turn) = was.carries(now, self.feet);
        // When the timeline starts over, things are somewhere else at once.
        if to.distance(self.feet) < self.tall * 0.5 {
            self.feet = to;
            self.facing += turn;
        }
        self.ground = Some(Some(*now));
    }

    fn paces(&self) -> [f32; 2] {
        let cast = self.cast.as_ref().and_then(Cast::paces);
        cast.unwrap_or([WALK * self.tall, RUN * self.tall])
    }

    /// How high it jumps, in its heights.
    fn jump(&self) -> f32 {
        if self.cast.is_some() {
            JUMP
        } else {
            HOP
        }
    }

    /// The way ahead and to the right, over the floor.
    fn ways(&self) -> [Vec3; 2] {
        let (sin, cos) = self.camera.yaw.sin_cos();
        [Vec3::new(-sin, 0.0, -cos), Vec3::new(cos, 0.0, -sin)]
    }

    fn walk(&mut self, passed: f32, controls: Controls, solids: &[Solid]) {
        let [ahead, right] = self.ways();
        let go = controls.go.clamp_length_max(1.0);
        let go = ahead * go.y + right * go.x;
        let [walk, run] = self.paces();
        let wanted = go * if controls.run { run } else { walk };
        let stands = self.ground.is_some();
        let flat = self.speed.with_y(0.0);
        let near = |rate: f32| 1.0 - (-rate * passed).exp();
        let mut flat = flat.lerp(wanted, near(if stands { 12.0 } else { 3.0 }));
        if wanted == Vec3::ZERO && flat.length() < self.tall * 0.01 {
            flat = Vec3::ZERO;
        }
        if go.length() > 0.01 {
            self.facing += wrap(go.x.atan2(go.z) - self.facing) * near(12.0);
        }

        let mut up = self.speed.y - GRAVITY * self.tall * passed;
        self.asked += passed;
        self.off_ground += passed;
        let mut stays = stands;
        if self.asked < LENIENT && self.off_ground < LENIENT {
            up = (2.0 * GRAVITY * self.jump()).sqrt() * self.tall;
            (self.asked, self.off_ground, stays) = (f32::INFINITY, f32::INFINITY, false);
            self.tell(PlayEvent::Jumped, self.feet);
        }
        // Falling faster, it could get through something thin.
        let most = self.wide / STEP;
        self.speed = flat.with_y(up).clamp(Vec3::splat(-most), Vec3::splat(most));
        self.feet += self.speed * passed;
        self.ground = None;
        self.push(solids);
        if stays && self.ground.is_none() {
            // Down a stair or a slope it doesn't fall.
            let (feet, speed) = (self.feet, self.speed);
            self.feet.y -= self.tall * STAIR;
            self.push(solids);
            if self.ground.is_none() {
                (self.feet, self.speed) = (feet, speed);
            }
        }
        if self.ground.is_some() {
            self.off_ground = 0.0;
        }
    }

    /// Get out of everything it is in. Whether it is out.
    fn push(&mut self, solids: &[Solid]) -> bool {
        for _ in 0..4 {
            let mut clear = true;
            if self.feet.y <= 0.0 {
                self.feet.y = 0.0;
                self.land(None);
            }
            for solid in solids {
                let ends = [self.wide, self.tall - self.wide].map(|up| self.feet.y + up);
                let Some(out) = solid.away_from(self.feet, ends, self.wide) else {
                    continue;
                };
                let was_clear = std::mem::replace(&mut clear, false);
                let bodies = self.bodies.as_ref();
                let is_loose = bodies.is_some_and(|bodies| bodies.has(solid.id));
                let far = out.length();
                let way = out / far.max(1e-6);
                let beside = out.with_y(0.0);
                // To where the end of it just touches.
                let over = (self.wide.powi(2) - beside.length_squared())
                    .max(0.0)
                    .sqrt();
                if far < 1e-4 {
                    // It is inside, as when a thing appears there. The top is out.
                    self.feet.y += self.tall * 0.05;
                    self.speed.y = self.speed.y.max(0.0);
                } else if way.y > LEVEL {
                    self.feet.y += over - out.y;
                    if let Some(bodies) = &mut self.bodies {
                        bodies.land(solid.id, self.feet, -self.speed.y);
                    }
                    self.land(Some(*solid));
                } else if way.y < -LEVEL && is_loose {
                    // That moves, and the player doesn't have to.
                    clear = was_clear;
                    let up = self.speed.y;
                    let bodies = self.bodies.as_mut();
                    let at = self.feet + Vec3::Y * self.tall;
                    let left = bodies.and_then(|b| b.shove(solid.id, at, Vec3::Y, up));
                    self.speed.y = left.unwrap_or(up).min(up);
                } else if way.y < -LEVEL {
                    self.feet.y -= over + out.y;
                    self.speed.y = self.speed.y.min(0.0);
                } else {
                    let flat = beside.normalize_or_zero();
                    self.feet += flat * (self.wide - far) / flat.dot(way).max(0.1);
                    let speed = -self.speed.dot(flat);
                    let bodies = self.bodies.as_mut();
                    // What gives way only slows it down.
                    let left = bodies.and_then(|bodies| {
                        let level = solid.at.y.clamp(ends[0], ends[1].max(ends[0]));
                        let at = solid.nearest(self.feet.with_y(level));
                        bodies.shove(solid.id, at, -flat, speed)
                    });
                    self.speed += flat * (speed - left.unwrap_or(0.0)).max(0.0);
                }
            }
            if clear {
                return true;
            }
        }
        false
    }

    fn land(&mut self, on: Option<Solid>) {
        if self.speed.y <= 0.0 {
            self.speed.y = 0.0;
            self.ground = Some(on);
        }
    }

    /// Put the player's objects where it is.
    fn pose(&mut self) {
        let has_punch = match (&self.cast, &self.limbs) {
            (Some(cast), _) => cast.can_punch(),
            (None, limbs) => limbs.as_ref().is_some_and(Limbs::can_punch),
        };
        let (tilt, ahead) = self.fists.lunge(has_punch);
        let turn = Quat::from_rotation_y(self.facing);
        let on = Place {
            at: self.stands() + turn * Vec3::Z * ahead * self.tall,
            turn: turn * Quat::from_rotation_x(tilt),
        };
        let rising = self.rising.as_ref();
        let up = rising.map_or(1.0, |rising| smooth(rising.passed / RISE));
        let Some(cast) = &self.cast else {
            let root = rising.map_or(self.root, |rising| rising.root.mix(self.root, up));
            let place = on.on(root.at, root.turn);
            let root = self.stage.objects.iter_mut().find(|o| o.id == self.player);
            if let Some(root) = root {
                root.position = Track::new(place.at);
                root.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
            if let Some(limbs) = &self.limbs {
                limbs.show(&mut self.stage.objects, self.fists.swing());
            }
            return;
        };
        let mut pose = cast.pose();
        if let Some(swing) = self.fists.swing() {
            cast.punch(&mut pose, swing);
        }
        if let Some(lay) = rising.and_then(|rising| rising.pose.as_ref()) {
            pose = cast.mix(lay, &pose, up);
        }
        let root = on.on(pose[0].at, pose[0].turn);
        (pose[0].at, pose[0].turn) = (root.at, root.turn);
        for object in &mut self.stage.objects {
            if let Some(bone) = cast.bone(object.id) {
                let limb = pose[bone];
                object.position = Track::new(limb.at);
                object.rotation = Track::new(degrees_near(limb.turn, Vec3::ZERO));
                object.scale = Track::new(limb.size.max(Vec3::splat(SMALLEST)));
            }
        }
    }

    /// Have the camera look at the player, with nothing in between.
    fn follow(&mut self, passed: f32, controls: Controls) {
        let near = |rate: f32| 1.0 - (-rate * passed).exp();
        self.turned += passed;
        if controls.go != Vec2::ZERO && self.turned > HANDS_OFF {
            // It comes round to behind the player, unless they walk toward it.
            let behind = wrap(self.facing + std::f32::consts::PI - self.camera.yaw);
            self.camera.yaw += behind.sin() * passed * 0.8;
        }
        let (high, soon) = if self.is_limp() {
            (0.3, 4.0)
        } else {
            (EYES, 14.0)
        };
        let eyes = self.stands() + Vec3::Y * self.tall * high;
        let up = self.camera.target.y;
        // Stairs don't shake it.
        self.camera.target = eyes.with_y(up + (eyes.y - up) * near(soon));

        let from = self.camera.target;
        let back = (self.camera.eye() - from).normalize_or_zero();
        let mut room = self.away;
        if back.y < 0.0 {
            room = room.min((from.y - 0.08) / -back.y);
        }
        let frame = self.shown();
        let places = self.stage.places(frame);
        // What tumbles past would shake it.
        let is_wall = |id| {
            let bodies = self.bodies.as_ref();
            self.stage.role(id).is_solid() && bodies.is_none_or(|bodies| !bodies.has(id))
        };
        for object in self
            .stage
            .objects
            .iter()
            .filter(|o| !self.walkers.contains(&o.id) && is_wall(o.id))
        {
            let cube = self.stage.place(object, frame, &places).cube;
            if let Some((_, _, far)) = cube.hit(from, back) {
                room = room.min(far - 0.12);
            }
        }
        let room = room.max(self.tall * 0.25);
        let away = self.camera.distance;
        // In at once, or it would see through a wall, and out slowly.
        self.camera.distance = room.min(away + (room - away) * near(4.0));
        self.fade(passed);
    }
}

/// How far a shape goes from its middle along each axis of the scene.
pub(super) fn reach(cube: &Cube) -> Vec3 {
    Solid::new(ObjectId(0), cube).reach()
}

/// How high the camera looks, in heights.
const EYES: f32 = 0.75;

/// The same turn, at most half way round.
fn wrap(turn: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    turn - (turn / whole).round() * whole
}
