//! What a hero does with the fists, and feet.

use super::enemies::lunge;
use super::fighter::Who;
use super::*;

/// For how long someone who comes into a hit is hit too, and in which part of it the
/// next can't follow yet.
const STAYS: f32 = 0.1;
const AGAIN: f32 = 0.64;
/// One asked for this long before it can be is thrown then.
const SOON: f32 = 0.25;
/// From how much further than it reaches a hero turns to an enemy, in heights.
const TURNS: f32 = 0.35;
/// How fast what is loose goes, in heights a second, and which part of that is up.
const KICK: f32 = 5.0;
const LIFT: f32 = 0.35;
/// How fast a hero goes ahead with it.
const STEPS: f32 = 1.3;

/// How a hit is going.
pub struct Fists {
    /// What it is when nobody says.
    pub usual: Attack,
    /// The last one, or the one that goes on.
    now: Attack,
    /// The one that was asked for, and seconds since then.
    next: Attack,
    asked: f32,
    /// Seconds since the last one began.
    passed: f32,
    /// Whether it can still hit someone.
    open: bool,
}

impl Fists {
    pub fn new(usual: Attack) -> Self {
        Self {
            usual,
            now: usual,
            next: usual,
            asked: f32::INFINITY,
            passed: f32::INFINITY,
            open: false,
        }
    }

    pub fn ask(&mut self) {
        self.next(self.usual);
    }

    /// Have that one follow as soon as it can.
    pub fn next(&mut self, attack: Attack) {
        (self.next, self.asked) = (attack, 0.0);
    }

    /// Whether another can follow.
    pub fn is_ready(&self) -> bool {
        self.passed >= self.now.lasts * AGAIN
    }

    pub fn stop(&mut self) {
        *self = Self::new(self.usual);
    }

    /// The one that goes on, and how far it is, as [`Cast::strike`] has it.
    pub fn swing(&self) -> Option<Swing> {
        let along = self.now.swing(self.passed)?;
        Some((self.now.animation, along))
    }

    /// How far to lean and go ahead with it.
    pub fn lunge(&self, is_shown: bool) -> (f32, f32) {
        let swing = self.swing();
        swing.map_or((0.0, 0.0), |(_, along)| lunge(along, is_shown))
    }
}

impl Play {
    /// Have a hit go on, or begin when it was asked for.
    pub(super) fn punch(&mut self, at: usize, passed: f32) {
        let hero = &mut self.heroes[at];
        let was = hero.fists.passed;
        let was_ready = hero.fists.is_ready();
        hero.fists.passed += passed;
        hero.fists.asked += passed;
        if hero.guards {
            return;
        }
        let front = hero.front();
        if hero.fists.asked < SOON && was_ready {
            let attack = hero.fists.next;
            hero.fists = Fists {
                now: attack,
                asked: f32::INFINITY,
                passed: 0.0,
                open: true,
                ..hero.fists
            };
            // Whoever is near is meant.
            let near = self.nearest(at, (attack.reach + TURNS) * self.heroes[at].tall);
            let near = near.filter(|_| !attack.all_around);
            let to = near.map(|who| self.middle_of(who));
            let hero = &mut self.heroes[at];
            if let Some(to) = to {
                let off = to - hero.feet;
                hero.facing = off.x.atan2(off.z);
            }
            let front = hero.front();
            if hero.ground.is_some() {
                let goes = hero.speed.dot(front);
                hero.speed += front * (STEPS * hero.tall - goes).max(0.0);
            }
            let fist = hero.feet + (Vec3::Y * 0.65 + front * 0.4) * hero.tall;
            let who = Some(hero.player);
            self.tell_of(PlayEvent::Punched, fist, 1.0, who);
            return;
        }
        let Attack { starts, .. } = hero.fists.now;
        let now = hero.fists.passed;
        let hits = hero.fists.open && (starts..starts + STAYS).contains(&now);
        if was < starts && now >= starts {
            self.kick(at, front);
        }
        if hits {
            self.hit(at, front);
        }
    }

    /// Who a hero can hit from no further than `far` from their side: enemies, and
    /// rivals, that `fits` the way to.
    fn in_reach(&self, at: usize, far: f32, fits: impl Fn(Vec3) -> bool) -> Vec<(f32, Who)> {
        let hero = &self.heroes[at];
        let others = 0..self.heroes.len();
        let others = others.filter(|other| self.rivals && *other != at && self.can_be_hurt(*other));
        let others = others.map(|other| {
            let hero = &self.heroes[other];
            (Who::Hero(other), hero.feet, hero.tall, hero.wide)
        });
        let enemies = (0..self.enemies.len()).filter(|at| self.enemies.stands(*at));
        let enemies = enemies.map(|at| {
            let figure = self.enemies.figure(at);
            (Who::Enemy(at), figure.feet, figure.tall, figure.wide)
        });
        let near = others.chain(enemies).filter_map(|(who, feet, tall, wide)| {
            let up = feet.y - hero.feet.y;
            let off = (feet - hero.feet).with_y(0.0);
            let gap = off.length() - hero.wide - wide;
            let is_level = up < hero.tall * 0.8 && -up < tall * 0.8;
            (is_level && gap < far && fits(off)).then_some((gap, who))
        });
        near.collect()
    }

    /// The nearest that a hero can hit ahead.
    fn nearest(&self, at: usize, far: f32) -> Option<Who> {
        let front = self.heroes[at].front();
        let near = self.in_reach(at, far, |off| off.normalize_or(front).dot(front) > 0.25);
        let nearest = near.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
        nearest.map(|(_, who)| who)
    }

    fn middle_of(&self, who: Who) -> Vec3 {
        match who {
            Who::Hero(at) => self.heroes[at].middle(),
            Who::Enemy(at) => self.enemies.middle(at),
        }
    }

    /// Hit who is ahead, or everyone around.
    fn hit(&mut self, at: usize, front: Vec3) {
        let hero = &self.heroes[at];
        let (attack, feet, id) = (hero.fists.now, hero.feet, hero.player);
        let far = attack.reach * hero.tall;
        let damage = attack.damage * hero.strength.damage;
        let all: Vec<Who> = if attack.all_around {
            let all = self.in_reach(at, far, |_| true);
            all.into_iter().map(|(_, who)| who).collect()
        } else {
            self.nearest(at, far).into_iter().collect()
        };
        if all.is_empty() {
            return;
        }
        self.heroes[at].fists.open = false;
        for who in all {
            let way = (self.middle_of(who) - feet).with_y(0.0);
            let way = way.normalize_or(front);
            match who {
                Who::Hero(other) => self.hit_hero(other, damage, way, attack.push, Some(id)),
                Who::Enemy(enemy) => self.strike(enemy, way, damage, attack.push),
            }
        }
    }

    /// Hit what is loose ahead.
    fn kick(&mut self, at: usize, front: Vec3) {
        let hero = &self.heroes[at];
        let (feet, tall) = (hero.feet, hero.tall);
        let far = hero.fists.now.reach * tall;
        let push = hero.fists.now.push;
        let Some(bodies) = &mut self.bodies else {
            return;
        };
        // Everything loose that touches an upright rod ahead, each once.
        let wide = (hero.wide + far) * 0.55;
        let rod = feet + front * wide;
        let ends = [wide, (tall * 0.9 - wide).max(wide)].map(|up| feet.y + up);
        let way = (front + Vec3::Y * LIFT).normalize();
        let fist = feet + Vec3::Y * tall * 0.6;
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
            bodies.punch(id, at, way, KICK * push * tall);
        }
    }

    /// Have an enemy take a hit.
    pub(super) fn strike(&mut self, at: usize, way: Vec3, damage: f32, push: f32) {
        let middle = self.enemies.middle(at);
        let who = Some(self.enemies.figure(at).id);
        let (is_last, is_new) = self.enemies.strike(at, way * push, damage, self.frame);
        if is_new {
            self.tell_of(PlayEvent::Noticed, middle, 1.0, who);
        }
        self.tell_of(PlayEvent::Struck, middle, 1.0, who);
        if let Some(cast) = &mut self.enemies.figure_mut(at).cast {
            cast.perform(&self.stage, gait::FLINCH);
        }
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
        let walker = self.heroes.len() + at;
        bodies.collapse(walker, &self.stage, own, id, self.frame, speed);
        self.bodies = Some(bodies);
        self.beaten(middle, who);
    }
}
