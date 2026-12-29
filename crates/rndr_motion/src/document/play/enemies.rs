//! Enemies, which notice the player, go after them, and hit.
//!
//! An enemy that the timeline moves goes on doing that until it notices the player,
//! and once it is back there. Any other stands about, and takes a few steps now and
//! then.

use super::around::{Around, Way};
use super::figure::{about, Figure};
use super::*;

#[cfg(test)]
mod tests;

/// How far it notices the player, in heights of the player, whichever way it looks.
/// Beyond the other it gives up.
const SIGHT: f32 = 6.0;
const LOSES: f32 = 8.0;
/// Seconds that it goes on without seeing the player.
const FORGETS: f32 = 4.0;
/// Seconds it takes to know what it has noticed.
const STARTLED: f32 = 0.35;
/// How far it reaches, in its heights, and how much further when it hits, since it
/// steps ahead then.
const REACH: f32 = 0.4;
const STRETCH: f32 = 0.15;
/// The last seconds before it hits, in which it doesn't turn any more, and how long it
/// takes to be ready again.
const AIMED: f32 = 0.2;
const RESTS: f32 = 0.8;
/// What it hits with when nobody says.
const HIT: Attack = Attack {
    starts: 0.6,
    lasts: 1.0,
    reach: REACH + STRETCH,
    ..Attack::punch()
};
/// Two of them don't hit at the same time. It couldn't be dodged.
const APART: f32 = 0.45;
/// How many punches it takes until it is beaten.
const HITS: f32 = 2.0;
/// Another hero has to be this much nearer for it to go after that one instead.
const RATHER: f32 = 0.7;
/// Seconds that it can't do anything after a hit.
const REELS: f32 = 0.5;
/// How fast it goes back when it is hit, in heights a second. And when it is beaten,
/// and up.
const SHOVED: f32 = 4.5;
const THROWN: [f32; 2] = [3.4, 2.6];
/// Seconds that it lies there, and then goes on and off before it is gone.
const LIES: f32 = 3.5;
const FADES: f32 = 1.1;
/// Its speed after the player, in those of a walking and a running player.
const SPEEDS: [f32; 2] = [1.15, 0.72];
/// The same back to where it belongs, and there, in those of a walking player.
const BACK: f32 = 1.5;
const STROLLS: f32 = 0.6;
/// How far it goes from where it was placed by itself, in heights, and how many
/// seconds it stands in between at least.
const ROAMS: f32 = 1.4;
const STANDS: f32 = 2.5;
/// Seconds between looking for a way, when there was one, and when there was none.
const LOOKS: [f32; 2] = [0.3, 1.0];
/// How long it takes from one thing it does to another.
const TURNS_TO: f32 = 0.25;

/// What it is up to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mood {
    /// It hasn't noticed anyone. It stands for this many more seconds.
    Calm(f32),
    /// Seconds since it noticed the player.
    Startled(f32),
    Chases,
    /// Seconds since it began to draw back.
    Hits(f32),
    /// Seconds since it was hit.
    Reels(f32),
    /// Seconds since it was beaten.
    Beaten(f32),
    /// It isn't in the scene any more.
    Gone,
}

pub struct Enemy {
    figure: Figure,
    /// What the timeline has it do, when it moves it.
    patrol: Option<Patrol>,
    /// It does that now.
    patrols: bool,
    mood: Mood,
    /// Where it was a step before.
    was: Vec3,
    /// Where its feet were when its limbs went on last.
    shown: Vec3,
    speed: Vec3,
    /// What it stands on. `Some(None)` is the floor.
    ground: Option<Option<Solid>>,
    home: (Vec3, f32),
    /// Where it goes when it is calm, on `way`.
    to: Option<Vec3>,
    way: Way,
    /// Seconds until it looks for a way again.
    looks: f32,
    /// Where it saw the player last, and how many seconds ago.
    seen: (Vec3, f32),
    strength: Strength,
    /// What is left of [`Strength::health`].
    left: f32,
    /// What it hits with, and with what it does now.
    usual: Attack,
    attack: Attack,
    /// Which hero it goes after.
    after: usize,
    /// It knows where they are, wherever that is.
    hunts: bool,
    /// How it was, in the scene, and how long ago it began to do something else.
    before: Option<(Pose, f32)>,
    /// It holds back, and looks at something.
    stays: Option<Option<Vec3>>,
    /// For what is up to chance, and the same each time.
    chance: u32,
}

/// What the timeline has an enemy do.
struct Patrol {
    /// The enemy and what it is attached to, and nothing else.
    stage: Document,
    id: ObjectId,
    character: Option<Character>,
    /// Where the feet are, from what the rest is attached to.
    feet: Place,
    front: f32,
}

/// What enemies know about the player.
#[derive(Clone, Copy)]
pub struct Target {
    pub feet: Vec3,
    pub tall: f32,
    pub wide: f32,
    /// How fast it walks and runs.
    pub paces: [f32; 2],
    /// Whether it can be hurt now.
    pub is_well: bool,
    /// Whether it is up.
    pub is_up: bool,
    /// Whether the game goes on for it.
    pub plays: bool,
}

/// What came of a step.
pub enum Did {
    Noticed(Vec3),
    /// It hit this hero, who goes this way.
    Hit(usize, Vec3),
}

/// All of them.
pub struct Enemies {
    all: Vec<Enemy>,
    /// By object, whose it is, and which bone when it is one that is posed.
    parts: HashMap<ObjectId, (usize, Option<usize>)>,
    /// Who looks for a way next. One at a time does.
    turn: usize,
    /// Seconds since one began to hit.
    hit: f32,
}

impl Patrol {
    /// `None` when the timeline doesn't move it.
    fn new(stage: &Document, id: ObjectId, character: Option<&Character>) -> Option<Self> {
        let mut own = stage.group(id);
        own.extend(stage.chain(Some(id)).map(|o| o.id));
        let objects = stage.objects.iter().filter(|o| own.contains(&o.id));
        let objects: Vec<Object> = objects.cloned().collect();
        let moves = |o: &Object| Property::ALL.iter().any(|p| !o.track(*p).keys().is_empty());
        if !objects.iter().any(moves) {
            return None;
        }
        Some(Self {
            stage: Document {
                objects,
                characters: character.into_iter().cloned().collect(),
                fps: stage.fps,
                last_frame: stage.last_frame,
                ..Document::default()
            },
            id,
            character: character.cloned(),
            feet: Place::SCENE,
            front: 0.0,
        })
    }

    /// Learn where its feet are on `frame`, where it was put as `figure`.
    fn stand(&mut self, figure: &Figure, frame: f32) {
        let root = self.stage.places(frame)[&self.id];
        self.front = figure.cast.as_ref().map_or(0.0, Cast::front);
        // They stay below it, however it is tilted.
        let on = Place {
            at: root.at,
            turn: heading(root.turn),
        };
        self.feet = on.to(Place {
            at: figure.feet,
            turn: on.turn,
        });
    }

    /// Where its feet are, and which way it faces.
    fn at(&self, frame: f32) -> (Vec3, f32) {
        let root = self.stage.places(frame)[&self.id];
        let on = heading(root.turn);
        let feet = root.at + on * self.feet.at;
        (feet.with_y(feet.y.max(0.0)), about(on) + self.front)
    }

    /// The same as [`Enemy::pose`].
    fn pose(&self, frame: f32) -> Pose {
        let root = self.stage.places(frame)[&self.id];
        let size = self.stage.object(self.id).map(|o| o.scale.at(frame));
        let mut pose = Pose::new();
        if let Some(character) = &self.character {
            let held = |frame: f32| self.stage.held(character, frame as u32);
            pose = character.mix(&held(frame), &held(frame + 1.0), frame.fract());
        }
        if pose.is_empty() {
            pose.push(Limb {
                at: root.at,
                turn: root.turn,
                size: size.unwrap_or(Vec3::ONE),
            });
        }
        (pose[0].at, pose[0].turn) = (root.at, root.turn);
        pose
    }
}

impl Enemy {
    fn new(figure: Figure, patrol: Option<Patrol>) -> Self {
        let home = (figure.feet, figure.facing);
        let chance = figure.id.0 as u32;
        Self {
            was: figure.feet,
            shown: figure.feet,
            patrols: patrol.is_some(),
            patrol,
            mood: Mood::Calm(STANDS * 0.5),
            speed: Vec3::ZERO,
            ground: None,
            home,
            to: None,
            way: Way::default(),
            looks: 0.0,
            seen: (figure.feet, 0.0),
            strength: Strength {
                health: HITS,
                ..Strength::default()
            },
            left: HITS,
            usual: HIT,
            attack: HIT,
            after: 0,
            hunts: false,
            before: None,
            stays: None,
            chance,
            figure,
        }
    }

    /// Whether it is up and about.
    fn stands(&self) -> bool {
        !matches!(self.mood, Mood::Beaten(_) | Mood::Gone)
    }

    fn around<'a>(&self, solids: &'a [Solid]) -> Around<'a> {
        Around {
            solids,
            tall: self.figure.tall,
            wide: self.figure.wide,
        }
    }

    /// From 0 to 1, another each time.
    fn chance(&mut self) -> f32 {
        let next = self.chance.wrapping_mul(1_664_525);
        self.chance = next.wrapping_add(1_013_904_223);
        (self.chance >> 16) as f32 / 65_535.0
    }

    /// Do something else from now on, from the pose it has.
    fn becomes(&mut self, mood: Mood, frame: f32) {
        if self.patrols {
            self.before = Some((self.pose(frame, 1.0), 0.0));
            self.patrols = false;
        }
        self.mood = mood;
        self.looks = 0.0;
        self.way = Way::default();
        self.to = None;
    }

    /// How far it is to the player, from one's side to that of the other.
    fn gap(&self, target: &Target) -> f32 {
        let off = (target.feet - self.figure.feet).with_y(0.0).length();
        off - self.figure.wide - target.wide
    }

    /// Whether they are as high, so that a hit gets there.
    fn is_level(&self, target: &Target) -> bool {
        let up = target.feet.y - self.figure.feet.y;
        up < self.figure.tall * 0.8 && -up < target.tall * 0.8
    }

    /// Whether it sees the player, and not a wall.
    fn sees(&self, target: &Target, solids: &[Solid]) -> bool {
        let far = self.figure.feet.distance(target.feet);
        if !target.plays || !self.hunts && far > LOSES * target.tall {
            return false;
        }
        let eyes = self.figure.feet + Vec3::Y * self.figure.tall * 0.85;
        let around = self.around(solids);
        let mut parts = [0.85, 0.4].into_iter();
        parts.any(|up| around.sees(eyes, target.feet + Vec3::Y * target.tall * up))
    }

    /// Whether it sees the player for the first time.
    fn notices(&self, target: &Target, solids: &[Solid]) -> bool {
        if self.hunts {
            return target.plays;
        }
        let far = self.figure.feet.distance(target.feet);
        target.is_well && far < SIGHT * target.tall && self.sees(target, solids)
    }

    /// Pick which of the heroes to go after: the nearest one who stands, but not
    /// another each moment.
    fn choose(&mut self, targets: &[Target]) {
        if matches!(self.mood, Mood::Hits(_)) {
            return;
        }
        let far = |target: &Target| self.figure.feet.distance(target.feet);
        let any_up = targets.iter().any(|t| t.is_up);
        let is_one = |t: &Target| t.plays && (t.is_up || !any_up);
        let all = targets.iter().enumerate().filter(|(_, t)| is_one(t));
        let nearest = all.min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
        let Some((at, nearest)) = nearest else {
            return;
        };
        let now = targets.get(self.after).filter(|now| is_one(now));
        if now.is_none_or(|now| far(nearest) < far(now) * RATHER) {
            self.after = at;
        }
    }

    /// Hit with `attack` from now on, until that is over.
    fn begins(&mut self, attack: Attack) {
        self.attack = attack;
        self.mood = Mood::Hits(0.0);
    }

    /// Let a step go by. Whether it looks for a way, which takes a while, is up to
    /// `may_look`, and whether it hits now to `may_hit`.
    fn step(
        &mut self,
        frame: f32,
        targets: &[Target],
        solids: &[Solid],
        may_look: bool,
        may_hit: bool,
    ) -> Option<Did> {
        let mut did = None;
        self.choose(targets);
        let target = &targets[self.after];
        self.was = self.figure.feet;
        if let Some((_, passed)) = &mut self.before {
            *passed += STEP;
            if *passed >= TURNS_TO {
                self.before = None;
            }
        }
        self.looks -= STEP;
        let [walk, run] = target.paces.map(|pace| pace * self.strength.speed);
        let mut wants = Vec3::ZERO;
        let mut faces = None;
        if let (Some(looks), Mood::Calm(_) | Mood::Startled(_) | Mood::Chases) =
            (self.stays, self.mood)
        {
            if let Some(patrol) = self.patrol.as_ref().filter(|_| self.patrols) {
                (self.figure.feet, self.figure.facing) = patrol.at(frame);
                return None;
            }
            let is_calm = matches!(self.mood, Mood::Calm(_));
            let after = (!is_calm).then_some(target.feet);
            self.walk(Vec3::ZERO, looks.or(after), solids);
            return None;
        }
        match &mut self.mood {
            Mood::Calm(_) => {
                if self.notices(target, solids) {
                    did = Some(Did::Noticed(self.figure.feet));
                    self.becomes(Mood::Startled(0.0), frame);
                    self.seen = (target.feet, 0.0);
                } else if self.patrols {
                    if let Some(patrol) = &self.patrol {
                        (self.figure.feet, self.figure.facing) = patrol.at(frame);
                    }
                    return None;
                } else {
                    wants = self.stroll(frame, solids, may_look) * walk;
                }
            }
            Mood::Startled(passed) => {
                *passed += STEP;
                if *passed > STARTLED {
                    self.mood = Mood::Chases;
                }
                faces = Some(target.feet);
            }
            Mood::Chases => {
                if self.sees(target, solids) {
                    self.seen = (target.feet, 0.0);
                } else {
                    self.seen.1 += STEP;
                }
                let far = self.figure.feet.distance(target.feet);
                if self.hunts {
                    self.seen = (target.feet, self.seen.1.min(STEP));
                }
                let lost = !self.hunts && (self.seen.1 > FORGETS || far > LOSES * target.tall);
                if lost || !target.plays {
                    self.becomes(Mood::Calm(0.0), frame);
                    self.to = Some(self.home.0);
                } else {
                    let gap = self.gap(target);
                    let reach = (self.usual.reach - STRETCH).max(0.1) * self.figure.tall;
                    let near = gap < reach && self.seen.1 == 0.0 && self.is_level(target);
                    // It waits a little way off for who can't be hurt.
                    let stops = if target.is_well { 0.6 } else { 2.0 };
                    if near && target.is_well && may_hit {
                        self.begins(self.usual);
                    } else if !(near || gap < reach * stops && self.is_level(target)) {
                        let to = self.seen.0;
                        let [slow, fast] = [walk * SPEEDS[0], run * SPEEDS[1]];
                        wants = self.go(to, solids, may_look) * slow.max(fast);
                    }
                    if self.seen.1 == 0.0 && gap < reach * 3.0 {
                        faces = Some(target.feet);
                    }
                }
            }
            Mood::Hits(passed) => {
                let was = *passed;
                *passed += STEP;
                let now = *passed;
                let Attack { starts, lasts, .. } = self.attack;
                if now < starts - AIMED {
                    faces = Some(target.feet);
                }
                let ahead = Quat::from_rotation_y(self.figure.facing) * Vec3::Z;
                if (starts - 0.1..starts).contains(&now) {
                    wants = ahead * self.figure.tall * 1.5;
                }
                if was < starts && now >= starts {
                    let off = (target.feet - self.figure.feet).with_y(0.0);
                    let off = off.normalize_or(ahead);
                    let gap = self.gap(target);
                    let is_ahead = self.attack.all_around || off.dot(ahead) > 0.5;
                    let hits = gap < self.attack.reach * self.figure.tall && is_ahead;
                    if hits && target.is_well && self.is_level(target) && self.sees(target, solids)
                    {
                        did = Some(Did::Hit(self.after, off));
                    }
                }
                if now > lasts.max(starts + RESTS) {
                    self.mood = Mood::Chases;
                }
            }
            Mood::Reels(passed) => {
                *passed += STEP;
                if *passed > REELS {
                    self.mood = Mood::Chases;
                }
            }
            Mood::Beaten(_) | Mood::Gone => return None,
        }
        self.walk(wants, faces, solids);
        did
    }

    /// Which way to go on the way to `to`, one unit long, or not at all.
    fn go(&mut self, to: Vec3, solids: &[Solid], may_look: bool) -> Vec3 {
        let feet = self.figure.feet;
        if self.looks <= 0.0 && may_look && self.ground.is_some() {
            self.way = self.around(solids).way(feet, to);
            self.looks = LOOKS[usize::from(!self.way.arrives)];
        }
        let stops = &mut self.way.stops;
        if stops.len() == 1 && self.way.arrives && feet.distance(to) < self.figure.tall * 2.0 {
            // It moves on in the meantime.
            stops[0] = to;
        }
        while let Some(stop) = stops.last() {
            let off = (*stop - feet).with_y(0.0);
            if off.length() > self.figure.wide * 0.4 {
                return off.normalize();
            }
            stops.pop();
        }
        Vec3::ZERO
    }

    /// Which way to go when nobody is there, back to where it belongs first, and how
    /// fast.
    fn stroll(&mut self, frame: f32, solids: &[Solid], may_look: bool) -> Vec3 {
        if let Some(patrol) = &self.patrol {
            // It goes on with that where the timeline has got to.
            let (feet, facing) = patrol.at(frame);
            if feet.distance(self.figure.feet) < self.figure.tall * 0.3 {
                self.before = Some((self.pose(frame, 1.0), 0.0));
                self.patrols = true;
                self.speed = Vec3::ZERO;
                (self.figure.feet, self.figure.facing) = (feet, facing);
                return Vec3::ZERO;
            }
            return self.go(feet, solids, may_look) * BACK;
        }
        if let Some(to) = self.to {
            let near = (to - self.figure.feet).with_y(0.0).length() < self.figure.wide * 0.5;
            let way = self.go(to, solids, may_look);
            // It may never get there.
            if near || way == Vec3::ZERO && self.looks > 0.0 {
                self.to = None;
                self.mood = Mood::Calm(STANDS * (1.0 + self.chance()));
            }
            let far = self.figure.feet.distance(self.home.0);
            let is_far = far > ROAMS * self.figure.tall * 1.5;
            return way * if is_far { BACK } else { STROLLS };
        }
        let Mood::Calm(stands) = &mut self.mood else {
            return Vec3::ZERO;
        };
        *stands -= STEP;
        if *stands <= 0.0 && may_look {
            *stands = 1.0;
            let turn = Quat::from_rotation_y(self.chance() * std::f32::consts::TAU);
            let far = self.figure.tall * ROAMS * self.chance();
            let to = self.home.0 + turn * Vec3::Z * far;
            let around = self.around(solids);
            if around.straight(self.figure.feet, to).is_some() {
                self.to = Some(to);
                self.looks = 0.0;
            }
        }
        Vec3::ZERO
    }

    /// Go at a speed, or fall, and get out of what is in the way.
    fn walk(&mut self, wants: Vec3, faces: Option<Vec3>, solids: &[Solid]) {
        let tall = self.figure.tall;
        let near = |rate: f32| 1.0 - (-rate * STEP).exp();
        // Along with what it stands on.
        if let Some(Some(was)) = &self.ground {
            if let Some(now) = solids.iter().find(|s| s.id == was.id) {
                let (to, turn) = was.carries(now, self.figure.feet);
                // When the timeline starts over, things are somewhere else at once.
                if to.distance(self.figure.feet) < tall * 0.5 {
                    if self.to.is_none() && matches!(self.mood, Mood::Calm(_)) {
                        self.home.0 = was.carries(now, self.home.0).0;
                    }
                    self.figure.feet = to;
                    self.figure.facing += turn;
                }
            }
        }
        let reels = matches!(self.mood, Mood::Reels(_));
        let stands = self.ground.is_some();
        let rate = match (stands, reels) {
            (true, false) => 10.0,
            (true, true) => 5.0,
            (false, _) => 1.0,
        };
        let mut flat = self.speed.with_y(0.0).lerp(wants, near(rate));
        if wants == Vec3::ZERO && flat.length() < tall * 0.01 {
            flat = Vec3::ZERO;
        }
        let way = match faces {
            Some(to) => to - self.figure.feet,
            None if reels => Vec3::ZERO,
            None => wants,
        };
        if way.with_y(0.0).length() > 1e-3 {
            let turn = wrap(way.x.atan2(way.z) - self.figure.facing);
            self.figure.facing += turn * near(9.0);
        }
        let around = self.around(solids);
        let feet = self.figure.feet;
        if stands && !reels && flat != Vec3::ZERO {
            // It stops at a ledge, or goes along it.
            let falls = |way: Vec3| {
                let next = feet + way * STEP + way.normalize_or_zero() * around.wide * 0.5;
                around.ground(next).0 < feet.y - around.climb()
            };
            if falls(flat) {
                let sides = [flat * Vec3::X, flat * Vec3::Z];
                let side = sides.into_iter().find(|side| !falls(*side));
                flat = side.unwrap_or_default();
            }
        }
        let up = self.speed.y - GRAVITY * tall * STEP;
        self.speed = flat.with_y(up.max(-around.wide / STEP));
        self.figure.feet += self.speed.with_y(0.0) * STEP;
        self.push_out(solids);

        let (floor, on) = around.ground(self.figure.feet);
        let feet = &mut self.figure.feet;
        let falls = feet.y + self.speed.y * STEP;
        let drop = if stands { around.climb() } else { 0.0 };
        if feet.y <= floor + drop && self.speed.y <= 0.0 || falls <= floor {
            // Up a stair and down it, but not at once.
            let most = tall * 3.0 * STEP;
            feet.y += (floor - feet.y).clamp(-most, most);
            self.speed.y = 0.0;
            self.ground = Some(on.cloned());
        } else {
            feet.y = falls.max(0.0);
            self.ground = None;
        }
    }

    fn push_out(&mut self, solids: &[Solid]) {
        let around = self.around(solids);
        let wide = around.wide;
        for _ in 0..3 {
            let mut clear = true;
            for solid in solids {
                let ends = around.ends().map(|up| self.figure.feet.y + up);
                let Some(out) = solid.away_from(self.figure.feet, ends, wide) else {
                    continue;
                };
                let far = out.length();
                let flat = out.with_y(0.0);
                // It is under something low, or in the middle of something.
                if flat.length() < far * 0.3 || far < 1e-4 {
                    continue;
                }
                clear = false;
                let flat = flat.normalize();
                self.figure.feet += flat * (wide - far) / (flat.dot(out) / far).max(0.3);
                self.speed -= flat * self.speed.dot(flat).min(0.0);
            }
            if clear {
                return;
            }
        }
    }

    /// Get out of the middle of something, on top of that.
    fn get_out(&mut self, solids: &[Solid]) {
        let around = self.around(solids);
        let up = Vec3::Y * self.figure.tall * 0.05;
        let from = self.figure.feet;
        for step in 0..200 {
            let feet = from + up * step as f32;
            let mut parts = solids.iter();
            let middle = feet + Vec3::Y * (around.climb() + around.wide);
            if parts.all(|solid| solid.nearest(middle).distance(middle) > 1e-3) {
                self.figure.feet = feet;
                break;
            }
        }
        let floor = around.ground(self.figure.feet).0;
        if self.figure.feet.y - floor < around.climb() {
            self.figure.feet.y = floor;
        }
        self.was = self.figure.feet;
        self.home.0 = self.figure.feet;
    }

    /// What it hits with, and how far it is, as [`Cast::strike`] has it.
    fn swing(&self) -> Option<Swing> {
        let Mood::Hits(passed) = self.mood else {
            return None;
        };
        Some((self.attack.animation, self.attack.swing(passed)?))
    }

    /// Where its first bone and all others are, or what isn't a character is, the
    /// first in the scene and the others on that. `along` the way from the step
    /// before to the last one.
    fn pose(&self, frame: f32, along: f32) -> Pose {
        let now = if self.patrols {
            match &self.patrol {
                Some(patrol) => patrol.pose(frame),
                None => Vec::new(),
            }
        } else {
            let figure = &self.figure;
            let swing = self.swing();
            let has_punch = match (&figure.cast, &figure.limbs) {
                (Some(cast), _) => cast.can_strike(),
                (None, limbs) => limbs.as_ref().is_some_and(Limbs::can_punch),
            };
            let lunges = swing.map(|(_, along)| lunge(along, has_punch));
            let (mut tilt, ahead) = lunges.unwrap_or_default();
            let flinches = figure.cast.as_ref().is_some_and(Cast::performs);
            if let (Mood::Reels(passed), false) = (self.mood, flinches) {
                tilt -= 0.35 * (passed / REELS * std::f32::consts::PI).sin();
            }
            let spins = swing.map_or(0.0, |swing| figure.spins(swing));
            let turn = Quat::from_rotation_y(figure.facing + spins) * Quat::from_rotation_x(tilt);
            let on = Place {
                at: self.was.lerp(figure.feet, along) + turn * Vec3::Z * ahead * figure.tall,
                turn,
            };
            figure.pose(on, swing)
        };
        match &self.before {
            Some((before, passed)) if before.len() == now.len() => {
                let along = smooth((passed / TURNS_TO).min(1.0));
                let limbs = before.iter().zip(&now);
                limbs.map(|(from, to)| from.to(*to, along)).collect()
            }
            _ => now,
        }
    }
}

/// How far someone who hits leans ahead, in radians, and goes ahead, in heights.
/// Without an animation for it that is all there is to see. `along` is as
/// [`Cast::strike`] has it.
pub fn lunge(along: f32, has_punch: bool) -> (f32, f32) {
    let [back, ahead, far] = if has_punch {
        [-0.2, 0.14, 0.0]
    } else {
        [-0.35, 0.45, 0.3]
    };
    if along < 1.0 {
        (back * smooth(along), 0.0)
    } else if along < 2.0 {
        let hits = along - 1.0;
        (back + (ahead - back) * hits, far * hits)
    } else {
        let left = 1.0 - smooth((along - 2.0).min(1.0));
        (ahead * left, far * left)
    }
}

/// How far someone has turned round in a spin that is so far along.
pub fn spins((animation, along): Swing) -> f32 {
    if animation == "spin" {
        std::f32::consts::TAU * smooth(((along - 0.6) / 1.9).clamp(0.0, 1.0))
    } else {
        0.0
    }
}

impl Figure {
    /// The same, unless an animation shows it.
    fn spins(&self, swing: Swing) -> f32 {
        let is_shown = self.cast.as_ref().is_some_and(|cast| cast.knows(swing.0));
        if is_shown {
            0.0
        } else {
            spins(swing)
        }
    }

    /// Its bones when it is at `on`, the first in the scene. What isn't a character
    /// only has the first.
    pub fn pose(&self, on: Place, swing: Option<Swing>) -> Pose {
        let mut pose = match &self.cast {
            Some(cast) => {
                let mut pose = cast.pose();
                if let Some(swing) = swing {
                    cast.strike(&mut pose, swing);
                }
                pose
            }
            None => vec![Limb {
                at: self.root.at,
                turn: self.root.turn,
                size: Vec3::ONE,
            }],
        };
        let root = on.on(pose[0].at, pose[0].turn);
        (pose[0].at, pose[0].turn) = (root.at, root.turn);
        pose
    }
}

impl Enemies {
    /// Take all of them out of `stage`, but for what is the player's `own`.
    pub fn new(stage: &mut Document, own: &HashSet<ObjectId>, frame: f32) -> Self {
        let mut ids = Vec::new();
        for object in &stage.objects {
            let id = object.id;
            if own.contains(&id) || stage.role(id) != Role::Enemy || !rules::is_body(stage, id) {
                continue;
            }
            let whole = rules::whole(stage, id, Role::Enemy);
            if !ids.contains(&whole) {
                ids.push(whole);
            }
        }
        let mut enemies = Self {
            all: Vec::new(),
            parts: HashMap::new(),
            turn: 0,
            hit: APART,
        };
        for id in ids {
            enemies.take(stage, id, frame);
        }
        enemies
    }

    /// Take one out of `stage`. Which it is now.
    pub fn take(&mut self, stage: &mut Document, id: ObjectId, frame: f32) -> Option<usize> {
        let mut characters = stage.characters.iter();
        let character = characters.find(|c| c.bones[0] == id).cloned();
        let mut patrol = Patrol::new(stage, id, character.as_ref());
        let figure = Figure::free(stage, id, character.as_ref(), frame)?;
        if let Some(patrol) = &mut patrol {
            patrol.stand(&figure, frame);
        }
        let at = self.all.len();
        // What has another role than it is a coin, say, that it carries.
        let own = figure.own.iter();
        for id in own.filter(|id| stage.role(**id) == Role::Enemy) {
            let bone = match &figure.cast {
                Some(cast) => cast.bone(*id),
                None => (*id == figure.id).then_some(0),
            };
            self.parts.insert(*id, (at, bone));
        }
        self.all.push(Enemy::new(figure, patrol));
        Some(at)
    }

    pub fn figure(&self, at: usize) -> &Figure {
        &self.all[at].figure
    }

    pub fn figure_mut(&mut self, at: usize) -> &mut Figure {
        &mut self.all[at].figure
    }

    /// Which one `id` is a part of, unless that is gone.
    pub fn which(&self, id: ObjectId) -> Option<usize> {
        let (at, _) = self.parts.get(&id)?;
        (self.all[*at].mood != Mood::Gone).then_some(*at)
    }

    /// Those that aren't beaten.
    pub fn standing(&self) -> impl Iterator<Item = ObjectId> + '_ {
        let standing = self.all.iter().filter(|enemy| enemy.stands());
        standing.map(|enemy| enemy.figure.id)
    }

    pub fn stands(&self, at: usize) -> bool {
        self.all[at].stands()
    }

    pub fn strength(&self, at: usize) -> Strength {
        self.all[at].strength
    }

    pub fn set_strength(&mut self, at: usize, strength: Strength) {
        let enemy = &mut self.all[at];
        enemy.strength = strength;
        if enemy.stands() {
            enemy.left = strength.health;
        }
    }

    pub fn health(&self, at: usize) -> f32 {
        self.all[at].left
    }

    pub fn heal(&mut self, at: usize, health: f32) {
        let enemy = &mut self.all[at];
        if enemy.stands() {
            enemy.left = (enemy.left + health).min(enemy.strength.health);
        }
    }

    pub fn set_punch(&mut self, at: usize, attack: Attack) {
        self.all[at].usual = attack;
    }

    /// Have one hit now, whoever is there.
    pub fn attack(&mut self, at: usize, attack: Attack, frame: f32) -> bool {
        let enemy = &mut self.all[at];
        let can = matches!(enemy.mood, Mood::Calm(_) | Mood::Startled(_) | Mood::Chases);
        if can {
            enemy.becomes(Mood::Chases, frame);
            enemy.begins(attack);
        }
        can
    }

    /// The hit one is in the middle of, and what it takes.
    pub fn blow(&self, at: usize) -> (f32, f32, ObjectId) {
        let enemy = &self.all[at];
        let damage = enemy.attack.damage * enemy.strength.damage;
        (damage, enemy.attack.push, enemy.figure.id)
    }

    /// Have one hold back, and look at something if there is anything, or go on.
    pub fn stay(&mut self, at: usize, stays: Option<Option<Vec3>>) {
        self.all[at].stays = stays;
    }

    /// Have one go after the heroes from wherever it is.
    pub fn rouse(&mut self, at: usize) {
        self.all[at].hunts = true;
    }

    pub fn place(&mut self, at: usize, feet: Vec3, frame: f32) -> bool {
        let enemy = &mut self.all[at];
        if !enemy.stands() {
            return false;
        }
        if enemy.patrols {
            enemy.becomes(Mood::Calm(0.0), frame);
        }
        enemy.before = None;
        enemy.speed = Vec3::ZERO;
        enemy.ground = None;
        (enemy.figure.feet, enemy.was, enemy.shown) = (feet, feet, feet);
        enemy.home.0 = feet;
        (enemy.to, enemy.looks) = (None, 0.0);
        true
    }

    /// Have one be gone at once.
    pub fn drop(&mut self, at: usize) {
        self.all[at].mood = Mood::Gone;
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// Everything that is a part of one, and of nothing else.
    pub fn parts(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.parts.keys().copied()
    }

    /// How tall and half as wide each is.
    pub fn sizes(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        self.all.iter().map(|e| [e.figure.tall, e.figure.wide])
    }

    pub fn feet(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.all.iter().map(|e| e.figure.feet)
    }

    /// Whether each still stops things.
    pub fn stand(&self) -> impl Iterator<Item = bool> + '_ {
        self.all.iter().map(Enemy::stands)
    }

    /// Have those that begin inside something begin on top of it.
    pub fn get_out(&mut self, solids: &[Solid]) {
        for enemy in self.all.iter_mut().filter(|e| !e.patrols) {
            enemy.get_out(solids);
        }
    }

    /// Let a step go by. What each did comes with which it is.
    pub fn step(&mut self, frame: f32, targets: &[Target], solids: &[Solid]) -> Vec<(usize, Did)> {
        let mut did = Vec::new();
        self.hit += STEP;
        let count = self.all.len();
        let hungry = |e: &Enemy| e.stands() && !e.patrols && e.looks <= STEP;
        let turns = (0..count).map(|at| (self.turn + at) % count);
        let looks = turns.into_iter().find(|at| hungry(&self.all[*at]));
        self.turn = looks.map_or(self.turn, |at| at + 1);
        for (at, enemy) in self.all.iter_mut().enumerate() {
            let is_ready = !matches!(enemy.mood, Mood::Hits(_));
            let may_hit = self.hit >= APART;
            let does = enemy.step(frame, targets, solids, looks == Some(at), may_hit);
            did.extend(does.map(|does| (at, does)));
            if is_ready && matches!(enemy.mood, Mood::Hits(_)) {
                self.hit = 0.0;
            }
        }
        self.keep_apart(targets, solids);
        did
    }

    /// Have none of them stand inside another, or inside the player.
    fn keep_apart(&mut self, targets: &[Target], solids: &[Solid]) {
        for at in 0..self.all.len() {
            let (before, rest) = self.all.split_at_mut(at);
            let own = &mut rest[0];
            if !own.stands() || own.patrols {
                continue;
            }
            let from = own.figure.feet;
            let [tall, wide] = [own.figure.tall, own.figure.wide];
            for target in targets.iter().filter(|target| target.plays) {
                let player = (target.feet, target.tall, target.wide);
                own.figure.feet += apart((from, tall, wide), player);
            }
            for other in before.iter_mut().filter(|e| e.stands()) {
                let figure = &mut other.figure;
                let one = (own.figure.feet, tall, wide);
                let off = apart(one, (figure.feet, figure.tall, figure.wide));
                if off != Vec3::ZERO {
                    let share = if other.patrols { 1.0 } else { 0.5 };
                    own.figure.feet += off * share;
                    figure.feet -= off * (1.0 - share);
                }
            }
            if own.figure.feet != from {
                own.push_out(solids);
                let around = own.around(solids);
                // Nobody is pushed off a ledge.
                if own.ground.is_some()
                    && around.ground(own.figure.feet).0 < from.y - around.climb()
                {
                    own.figure.feet = from;
                }
            }
        }
    }

    /// The way out of all of them for a player at `feet`.
    pub fn push(&self, feet: Vec3, tall: f32, wide: f32) -> Vec3 {
        let near = self.all.iter().filter(|e| e.stands());
        near.map(|e| {
            let other = (e.figure.feet, e.figure.tall, e.figure.wide);
            apart((feet, tall, wide), other)
        })
        .sum()
    }

    /// Where the middle of one is.
    pub fn middle(&self, at: usize) -> Vec3 {
        let figure = &self.all[at].figure;
        figure.feet + Vec3::Y * figure.tall * 0.6
    }

    /// Have one take a hit that goes `way`, as hard as that is long. Whether that was the
    /// last, and whether it hadn't noticed anything yet.
    pub fn strike(&mut self, at: usize, way: Vec3, damage: f32, frame: f32) -> (bool, bool) {
        let enemy = &mut self.all[at];
        let is_new = matches!(enemy.mood, Mood::Calm(_));
        enemy.becomes(Mood::Reels(0.0), frame);
        enemy.left = (enemy.left - damage).max(0.0);
        enemy.speed = way * SHOVED * enemy.figure.tall;
        enemy.seen.1 = 0.0;
        (enemy.left <= 1e-4, is_new)
    }

    /// Have one be beaten. All of it, what the rest is attached to, and how fast it
    /// flies `way`.
    pub fn beat(&mut self, at: usize, way: Vec3) -> (&HashSet<ObjectId>, ObjectId, Vec3) {
        let enemy = &mut self.all[at];
        enemy.mood = Mood::Beaten(0.0);
        enemy.left = 0.0;
        let [back, up] = THROWN;
        let speed = (way * back + Vec3::Y * up) * enemy.figure.tall;
        (&enemy.figure.own, enemy.figure.id, speed)
    }

    /// Have time go by for those that are beaten, which lie where `lies` says. Those
    /// that are gone now, and what each was attached to.
    pub fn fade(&mut self, lies: impl Fn(usize) -> Option<Vec3>) -> Vec<(usize, ObjectId)> {
        let mut gone = Vec::new();
        for (at, enemy) in self.all.iter_mut().enumerate() {
            let Mood::Beaten(passed) = &mut enemy.mood else {
                continue;
            };
            *passed += STEP;
            enemy.was = enemy.figure.feet;
            if let Some(feet) = lies(at) {
                enemy.figure.feet = feet;
            }
            if *passed > LIES + FADES {
                enemy.mood = Mood::Gone;
                gone.push((at, enemy.figure.id));
            }
        }
        gone
    }

    /// All that isn't seen for a moment, since it is about to be gone.
    pub fn hidden(&self) -> impl Iterator<Item = ObjectId> + '_ {
        let hides = |e: &&Enemy| match e.mood {
            Mood::Beaten(passed) if passed > LIES => {
                !(((passed - LIES) / rules::BLINK) as u32).is_multiple_of(2)
            }
            _ => false,
        };
        let hidden = self.all.iter().filter(hides);
        hidden.flat_map(|e| e.figure.own.iter().copied())
    }

    /// Have their animations go on. Where a foot came down, how hard, and whose.
    pub fn go_on(&mut self, passed: f32) -> Vec<(Vec3, f32, ObjectId)> {
        let mut trod = Vec::new();
        for enemy in self.all.iter_mut().filter(|e| e.stands()) {
            // On a patrol the timeline moves it, and may have it start over somewhere else.
            let went = (enemy.figure.feet - enemy.shown).with_y(0.0).length();
            enemy.shown = enemy.figure.feet;
            let speed = if !enemy.patrols {
                enemy.speed.with_y(0.0).length()
            } else if went < enemy.figure.tall * 0.5 {
                went / passed.max(1e-4)
            } else {
                0.0
            };
            // Who is hit back doesn't walk that way.
            let reels = matches!(enemy.mood, Mood::Reels(_));
            let speed = if reels { 0.0 } else { speed };
            let hard = match (&mut enemy.figure.cast, &mut enemy.figure.limbs) {
                (Some(cast), _) if !enemy.patrols => cast.go_on(passed, speed, None),
                (None, Some(limbs)) => limbs.go_on(passed, speed, None),
                _ => None,
            };
            trod.extend(hard.map(|hard| (enemy.figure.feet, hard, enemy.figure.id)));
        }
        trod
    }

    /// Put their objects where they are, `along` the way from the last step but one
    /// to the last.
    pub fn show(&self, stage: &mut Document, frame: f32, along: f32) {
        let poses = self.all.iter().map(|enemy| {
            let stands = enemy.stands();
            stands.then(|| enemy.pose(frame, along))
        });
        let poses: Vec<Option<Pose>> = poses.collect();
        if poses.iter().all(Option::is_none) {
            return;
        }
        for object in &mut stage.objects {
            let Some((at, Some(bone))) = self.parts.get(&object.id) else {
                continue;
            };
            let Some(limb) = poses[*at].as_ref().and_then(|pose| pose.get(*bone)) else {
                continue;
            };
            object.position = Track::new(limb.at);
            object.rotation = Track::new(degrees_near(limb.turn, Vec3::ZERO));
            if self.all[*at].figure.cast.is_some() {
                object.scale = Track::new(limb.size.max(Vec3::splat(SMALLEST)));
            }
        }
        for enemy in self.all.iter().filter(|e| e.stands()) {
            if let Some(limbs) = &enemy.figure.limbs {
                limbs.show(&mut stage.objects, enemy.swing(), false);
            }
            if let (Some(cast), false) = (&enemy.figure.cast, enemy.patrols) {
                cast.show_face(stage, enemy.swing());
            }
        }
    }
}

impl Play {
    /// Have the enemies go on for a step, and the heroes get out of their way.
    pub(super) fn fight(&mut self, solids: &[Solid]) {
        if self.enemies.is_empty() {
            return;
        }
        let over = self.rules.is_over();
        for at in self.here() {
            if self.limp(at) {
                continue;
            }
            let hero = &self.heroes[at];
            let off = self.enemies.push(hero.feet, hero.tall, hero.wide);
            self.shift(at, off, solids);
        }
        let targets = self.heroes.iter().enumerate().map(|(at, hero)| Target {
            feet: hero.feet,
            tall: hero.tall,
            wide: hero.wide,
            paces: self.usual_paces(at),
            is_well: self.can_be_hurt(at),
            is_up: hero.is_up(),
            plays: !hero.gone && hero.health != Health::Out && !over,
        });
        let targets: Vec<Target> = targets.collect();
        for (at, did) in self.enemies.step(self.frame, &targets, solids) {
            let (damage, push, id) = self.enemies.blow(at);
            match did {
                Did::Noticed(feet) => {
                    self.tell_of(PlayEvent::Noticed, feet, 1.0, Some(id));
                }
                // Only the first of two that hit at once.
                Did::Hit(hero, way) if self.can_be_hurt(hero) => {
                    self.hit_hero(hero, damage, way, push, Some(id));
                }
                Did::Hit(..) => {}
            }
        }
    }

    /// Have those who are beaten be gone after a while.
    pub(super) fn clear_away(&mut self) {
        let first = self.heroes.len();
        let bodies = self.bodies.as_ref();
        let gone = self.enemies.fade(|at| bodies?.lies(first + at));
        for (at, id) in gone {
            self.dismiss(first + at, id);
        }
        self.bodies.take_if(|bodies| !bodies.are_needed());
    }

    /// Take someone out of the scene, who is that walker.
    pub(super) fn dismiss(&mut self, walker: usize, id: ObjectId) {
        if let Some(bodies) = &mut self.bodies {
            bodies.recover(walker);
            bodies.stop_things(walker, false);
        }
        self.drop_things(id);
        self.take_away(id);
    }

    /// Have an enemy go after the heroes from wherever it is, and never lose them.
    pub fn rouse(&mut self, enemy: ObjectId) -> bool {
        let at = self.enemies.which(enemy);
        at.map(|at| self.enemies.rouse(at)).is_some()
    }

    /// Leave behind what someone carries that a game may need.
    fn drop_things(&mut self, id: ObjectId) {
        let places = self.stage.places(self.frame);
        let own = self.stage.group(id);
        for object in &mut self.stage.objects {
            let needed = matches!(object.role, Role::Coin | Role::Goal | Role::Checkpoint);
            if needed && object.parent.is_some() && own.contains(&object.id) {
                let place = places[&object.id];
                object.parent = None;
                object.planted = None;
                object.position = Track::new(place.at);
                object.rotation = Track::new(degrees_near(place.turn, Vec3::ZERO));
            }
        }
    }
}

/// How far one of two who stand has to go to be beside the other. Each is where its
/// feet are, how tall it is and half as wide. Their heads are round, so that nobody
/// stays on top of one.
pub fn apart(one: (Vec3, f32, f32), other: (Vec3, f32, f32)) -> Vec3 {
    let (feet, tall, wide) = one;
    let (at, high, broad) = other;
    let off = feet - at;
    let room = wide + broad;
    // From the end of one's middle line to that of the other.
    let over = (off.y + wide - (high - broad)).max(-off.y + broad - (tall - wide));
    let over = over.max(0.0);
    if over >= room {
        return Vec3::ZERO;
    }
    let room = (room * room - over * over).sqrt();
    let flat = off.with_y(0.0);
    let far = flat.length();
    if far >= room {
        return Vec3::ZERO;
    }
    let way = if far > 1e-4 { flat / far } else { Vec3::X };
    way * (room - far)
}
