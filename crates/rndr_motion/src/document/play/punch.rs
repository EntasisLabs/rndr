//! What the player does with the fists.

use super::enemies::lunge;
use super::*;

/// Seconds from a punch until it hits what is there, and for how long someone who
/// comes into it is hit too. Then until the next can follow, and until it is over.
const HITS: f32 = 0.1;
const STAYS: f32 = 0.1;
const AGAIN: f32 = 0.32;
const OVER: f32 = 0.5;
/// One asked for this long before it can be is thrown then.
const SOON: f32 = 0.25;
/// How far it reaches, in heights, and from how far the player turns to an enemy.
const REACH: f32 = 0.55;
const TURNS: f32 = 0.9;
/// How fast what is loose goes, in heights a second, and which part of that is up.
const KICK: f32 = 5.0;
const LIFT: f32 = 0.35;
/// How fast the player goes ahead with it.
const STEPS: f32 = 1.3;

/// How a punch is going.
pub struct Fists {
    /// Seconds since one was asked for.
    asked: f32,
    /// Seconds since the last one began.
    passed: f32,
    /// Whether it can still hit an enemy.
    open: bool,
}

impl Default for Fists {
    fn default() -> Self {
        Self {
            asked: f32::INFINITY,
            passed: f32::INFINITY,
            open: false,
        }
    }
}

impl Fists {
    pub fn ask(&mut self) {
        self.asked = 0.0;
    }

    /// How far it is, as [`Cast::punch`] has it.
    pub fn swing(&self) -> Option<f32> {
        let along = if self.passed < HITS {
            // There is no time to draw back far.
            0.5 + 1.5 * self.passed / HITS
        } else {
            2.0 + (self.passed - HITS) / (OVER - HITS)
        };
        (along < 3.0).then_some(along)
    }

    /// How far to lean and go ahead with it.
    pub fn lunge(&self, has_punch: bool) -> (f32, f32) {
        self.swing().map_or((0.0, 0.0), |s| lunge(s, has_punch))
    }
}

impl Play {
    /// Have a punch go on, or begin when it was asked for.
    pub(super) fn punch(&mut self, passed: f32) {
        let was = self.fists.passed;
        self.fists.passed += passed;
        self.fists.asked += passed;
        let front = Quat::from_rotation_y(self.facing) * Vec3::Z;
        if self.fists.asked < SOON && was >= AGAIN {
            self.fists = Fists {
                asked: f32::INFINITY,
                passed: 0.0,
                open: true,
            };
            // Whoever is near is meant.
            let far = TURNS * self.tall;
            let near = self
                .enemies
                .nearest(self.feet, self.wide, far, front, self.tall);
            if let Some(near) = near {
                let off = self.enemies.middle(near) - self.feet;
                self.facing = off.x.atan2(off.z);
            }
            let front = Quat::from_rotation_y(self.facing) * Vec3::Z;
            if self.ground.is_some() {
                let goes = self.speed.dot(front);
                self.speed += front * (STEPS * self.tall - goes).max(0.0);
            }
            let fist = self.feet + (Vec3::Y * 0.65 + front * 0.4) * self.tall;
            self.tell(PlayEvent::Punched, fist);
            return;
        }
        if was < HITS && self.fists.passed >= HITS {
            self.kick(front);
        }
        let hits = (HITS..HITS + STAYS).contains(&self.fists.passed);
        if self.fists.open && hits {
            self.hit(front);
        }
    }

    /// Hit the enemy ahead, when there is one.
    fn hit(&mut self, front: Vec3) {
        let far = REACH * self.tall;
        let enemy = self
            .enemies
            .nearest(self.feet, self.wide, far, front, self.tall);
        if let Some(at) = enemy {
            let middle = self.enemies.middle(at);
            let way = (middle - self.feet).with_y(0.0).normalize_or(front);
            self.fists.open = false;
            self.strike(at, way);
        }
    }

    /// Hit what is loose ahead.
    fn kick(&mut self, front: Vec3) {
        let far = REACH * self.tall;
        let Some(bodies) = &mut self.bodies else {
            return;
        };
        // Everything loose that touches an upright rod ahead, each once.
        let wide = (self.wide + far) * 0.55;
        let rod = self.feet + front * wide;
        let ends = [wide, (self.tall * 0.9 - wide).max(wide)].map(|up| self.feet.y + up);
        let way = (front + Vec3::Y * LIFT).normalize();
        let fist = self.feet + Vec3::Y * self.tall * 0.6;
        let mut hit: Vec<(ObjectId, Vec3)> = Vec::new();
        for solid in bodies.solids() {
            if solid.away_from(rod, ends, wide).is_none() {
                continue;
            }
            let whole = bodies.whole(solid.id);
            if hit.iter().all(|(other, _)| *other != whole) {
                hit.push((whole, solid.nearest(fist)));
            }
        }
        for (id, at) in hit {
            bodies.punch(id, at, way, KICK * self.tall);
        }
    }

    /// Have the punch of the player hit an enemy.
    pub(super) fn strike(&mut self, at: usize, way: Vec3) {
        let middle = self.enemies.middle(at);
        let (is_last, is_new) = self.enemies.strike(at, way, self.frame);
        if is_new {
            self.tell(PlayEvent::Noticed, middle);
        }
        self.tell(PlayEvent::Struck, middle);
        if !is_last {
            return;
        }
        let mut bodies = match self.bodies.take() {
            Some(bodies) => bodies,
            None => self.make_bodies(),
        };
        // As it looks now, and not as it did when it was last seen.
        self.enemies.show(&mut self.stage, self.frame, 1.0);
        let (own, id, speed) = self.enemies.beat(at, way);
        for object in &mut self.stage.objects {
            // What it held can't hurt any more.
            if own.contains(&object.id) && object.role == Role::Danger {
                object.role = Role::Scenery;
            }
        }
        bodies.collapse(at + 1, &self.stage, own, id, self.frame, speed);
        self.bodies = Some(bodies);
        self.beaten(middle);
    }
}
