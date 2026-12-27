//! Walking around in a scene as one of its characters.

use std::collections::HashSet;
use std::time::Duration;

use super::*;

mod gait;
mod rules;
mod solid;
#[cfg(test)]
mod tests;

use gait::Cast;
use rules::Rules;
pub use rules::{Phase, PlayEvent, Score};
use solid::Solid;

/// The longest a step takes. One this short can't get through a wall.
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
}

/// A character that walks around in a copy of a [`Document`], which itself stays
/// as it is.
///
/// Its animations are found by their names: one for `idle`, `walk`, `run` and
/// `jump`. Everything else goes on as the timeline has it, again and again, and is
/// solid. What the character stands on takes it along.
///
/// The [`Role`]s of its objects make it a game. Coins are taken, and the last one
/// opens the doors. A danger costs a life, and then it goes on from the last
/// checkpoint. The goal wins. [`Self::score`] says how it stands.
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
    /// Animations, and how it is posed without them.
    cast: Option<Cast>,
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

        // It walks off with everything on it, and away from what it is on.
        let own = stage.group(player);
        let still = frame.round() as u32;
        let planted = stage.objects.iter().filter(|o| o.is_planted());
        let planted: Vec<ObjectId> = planted.map(|o| o.id).collect();
        for id in planted.into_iter().filter(|id| own.contains(id)) {
            stage.let_go(id, still).ok()?;
        }
        let place = stage.places(frame)[&player];
        let facing = heading(place.turn);
        let root = stage.find(player).ok()?;
        root.parent = None;
        root.position = Track::new(place.at);
        root.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));

        let (feet, tall, wide, cast);
        if let Some(at) = character {
            let character = stage.characters[at].clone();
            let joint = stage.joints(&character).ok()?[0];
            tall = character.model.size().y.max(0.1);
            wide = tall * 0.16;
            let on = place.at - facing * joint.with_y(0.0);
            feet = on.with_y(stage.floor(&character, still).max(0.0));
            cast = Some(Cast::new(&stage, character, still, feet, facing));
        } else {
            let mut low = Vec3::INFINITY;
            let mut high = Vec3::NEG_INFINITY;
            let places = stage.places(frame);
            for object in stage.objects.iter().filter(|o| own.contains(&o.id)) {
                let solid = Solid::new(object.id, &stage.place(object, frame, &places).cube);
                let half = solid.reach();
                low = low.min(solid.at - half);
                high = high.max(solid.at + half);
            }
            let size = (high - low).max(Vec3::splat(0.1));
            tall = size.y;
            wide = (size.x.min(size.z) * 0.5).clamp(tall * 0.1, tall * 0.5);
            feet = ((low + high) * 0.5).with_y(low.y.max(0.0));
            cast = None;
        }
        let back = facing.inverse();
        let (sin, cos) = (2.0 * facing.w * facing.y, 1.0 - 2.0 * facing.y * facing.y);
        let facing = sin.atan2(cos) + cast.as_ref().map_or(0.0, Cast::front);
        let camera = OrbitCamera {
            yaw: facing + std::f32::consts::PI,
            pitch: 0.28,
            distance: tall.max(0.5) * 2.7,
            target: feet + Vec3::Y * tall * EYES,
            ..OrbitCamera::default()
        };
        let start = (document.clone(), picked, frame);
        let rules = Rules::new(start, &own, feet, facing);
        let mut play = Self {
            root: Place {
                at: back * (place.at - feet),
                turn: back * place.turn,
            },
            stage,
            frame,
            player,
            own,
            cast,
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
        };
        let (solids, _) = play.shapes();
        // It can be in the middle of something, and starts on top of that.
        let mut tries = 0..1000;
        while tries.next().is_some() && !play.push(&solids) {}
        play.camera.target.y += play.feet.y - feet.y;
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
    /// character it is the first bone. A coin is touched once, and then gone.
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
        let mut scene = self.stage.scene(self.frame, self.camera);
        self.blink(&mut scene);
        scene
    }

    /// Let time go by.
    pub fn step(&mut self, passed: Duration, controls: Controls) {
        let passed = passed.as_secs_f32();
        let controls = self.rules.begin(controls);
        self.frame += passed * self.stage.fps as f32;
        if self.frame > self.stage.last_frame as f32 {
            self.frame %= self.stage.last_frame as f32;
        }
        let (mut solids, others) = self.shapes();
        self.fence(&mut solids, &others);
        self.ride(&solids);
        if controls.jump {
            self.asked = 0.0;
        }
        let steps = (passed / STEP).ceil();
        for _ in 0..steps as u32 {
            self.walk(passed / steps, controls, &solids);
        }
        let sole = self.feet.y - self.tall * SOLE;
        let ends = [self.wide, self.tall - self.wide].map(|up| sole + up);
        let near = others.iter().filter(|other| {
            let out = other.away_from(self.feet, ends, self.wide);
            out.is_some()
        });
        self.touching = near.map(|other| other.id).collect();
        self.judge(passed, &others);
        let (flat, up) = (self.speed.with_y(0.0).length(), self.speed.y);
        if let Some(cast) = &mut self.cast {
            // Nobody sees the moment between two stairs.
            let air = self.ground.is_none() && self.off_ground > 0.05;
            let leaves = (2.0 * GRAVITY * JUMP).sqrt() * self.tall;
            // A jump goes from its way up to the same way down.
            let flight = air.then(|| (0.5 - 0.5 * up / leaves).clamp(0.0, 1.0));
            cast.go_on(passed, flat, flight);
        }
        self.pose();
        self.follow(passed, controls);
    }

    /// Everything that is in the way, and everything else.
    fn shapes(&self) -> (Vec<Solid>, Vec<Solid>) {
        let places = self.stage.places(self.frame);
        let others = self.stage.objects.iter();
        let others = others.filter(|o| !self.own.contains(&o.id) && o.shape != Shape::Bone);
        let mut solids: Vec<Solid> = others
            .map(|o| Solid::new(o.id, &self.stage.place(o, self.frame, &places).cube))
            .collect();
        // Other characters are as wide as this one would be.
        for character in &self.stage.characters {
            let first = character.bones[0];
            if self.own.contains(&first) {
                continue;
            }
            let ups = character.bones.iter().map(|id| places[id].at.y);
            let low = ups.clone().fold(f32::INFINITY, f32::min);
            let high = ups.fold(f32::NEG_INFINITY, f32::max);
            let hips = character.bones[character.model.hips().unwrap_or(0)];
            let width = character.model.size().y * 0.32;
            let body = Cube {
                shape: Shape::Cylinder,
                position: places[&hips].at.with_y((low + high) * 0.5),
                scale: Vec3::new(width, (high - low).max(0.1), width),
                ..Cube::default()
            };
            solids.push(Solid::new(first, &body));
        }
        let is_solid = |solid: &Solid| self.stage.role(solid.id).is_solid();
        solids.into_iter().partition(is_solid)
    }

    /// Go along with what it stands on.
    fn ride(&mut self, solids: &[Solid]) {
        let Some(Some(was)) = self.ground else {
            return;
        };
        let Some(now) = solids.iter().find(|s| s.id == was.id) else {
            return;
        };
        let turn = now.turn * was.turn.inverse();
        let to = now.at + turn * (self.feet - was.at);
        // When the timeline starts over, things are somewhere else at once.
        if to.distance(self.feet) < self.tall * 0.5 {
            self.feet = to;
            let ahead = turn * Vec3::Z;
            self.facing += ahead.x.atan2(ahead.z);
        }
        self.ground = Some(Some(*now));
    }

    fn paces(&self) -> [f32; 2] {
        let cast = self.cast.as_ref().and_then(Cast::paces);
        cast.unwrap_or([WALK * self.tall, RUN * self.tall])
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
            let jump = if self.cast.is_some() { JUMP } else { HOP };
            up = (2.0 * GRAVITY * jump).sqrt() * self.tall;
            (self.asked, self.off_ground, stays) = (f32::INFINITY, f32::INFINITY, false);
            self.rules.tell(PlayEvent::Jumped);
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
                clear = false;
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
                    self.land(Some(*solid));
                } else if way.y < -LEVEL {
                    self.feet.y -= over + out.y;
                    self.speed.y = self.speed.y.min(0.0);
                } else {
                    let flat = beside.normalize_or_zero();
                    self.feet += flat * (self.wide - far) / flat.dot(way).max(0.1);
                    self.speed -= flat * self.speed.dot(flat).min(0.0);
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
        let on = Place {
            at: self.feet,
            turn: Quat::from_rotation_y(self.facing),
        };
        let Some(cast) = &self.cast else {
            let place = on.on(self.root.at, self.root.turn);
            let root = self.stage.objects.iter_mut().find(|o| o.id == self.player);
            if let Some(root) = root {
                root.position = Track::new(place.at);
                root.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
            return;
        };
        let mut pose = cast.pose();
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
        let eyes = self.feet + Vec3::Y * self.tall * EYES;
        let up = self.camera.target.y;
        // Stairs don't shake it.
        self.camera.target = eyes.with_y(up + (eyes.y - up) * near(14.0));

        let from = self.camera.target;
        let back = (self.camera.eye() - from).normalize_or_zero();
        let mut room = self.away;
        if back.y < 0.0 {
            room = room.min((from.y - 0.08) / -back.y);
        }
        let places = self.stage.places(self.frame);
        for object in self
            .stage
            .objects
            .iter()
            .filter(|o| !self.own.contains(&o.id) && self.stage.role(o.id).is_solid())
        {
            let cube = self.stage.place(object, self.frame, &places).cube;
            if let Some((_, _, far)) = cube.hit(from, back) {
                room = room.min(far - 0.12);
            }
        }
        let room = room.max(self.tall * 0.25);
        let away = self.camera.distance;
        // In at once, or it would see through a wall, and out slowly.
        self.camera.distance = room.min(away + (room - away) * near(4.0));
    }
}

/// How high the camera looks, in heights.
const EYES: f32 = 0.75;

/// The same turn, at most half way round.
fn wrap(turn: f32) -> f32 {
    let whole = std::f32::consts::TAU;
    turn - (turn / whole).round() * whole
}
