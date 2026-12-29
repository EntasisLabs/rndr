//! How strong someone is, what they can do to others, and what is left of them.

use super::*;

/// How long who is hit can't do anything when some of their health is left.
const REELS: f32 = 0.35;
/// How much of a hit gets through to who guards against it.
const THROUGH: f32 = 0.2;
/// How fast a hit throws someone who stays up, in heights a second.
const SHOVE: f32 = 3.0;

/// How far who was hit leans back, in radians, with so much of that left.
pub fn reels(left: f32) -> f32 {
    0.35 * ((1.0 - left / REELS).clamp(0.0, 1.0) * std::f32::consts::PI).sin()
}

/// How strong a hero or an enemy is. See [`Play::set_strength`].
///
/// A hero has a health of 1 at first and an enemy one of 2, and a punch takes 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// How much it takes to knock them out.
    pub health: f32,
    /// What each of their hits takes, times [`Attack::damage`].
    pub damage: f32,
    /// How fast they go, times how fast they would.
    pub speed: f32,
}

impl Default for Strength {
    fn default() -> Self {
        Self {
            health: 1.0,
            damage: 1.0,
            speed: 1.0,
        }
    }
}

/// A way to hit someone, for [`Play::attack`]. Change what should be different:
///
/// ```
/// use rndr_motion::Attack;
///
/// let stomp = Attack { damage: 3.0, all_around: true, ..Attack::kick() };
/// assert!(stomp.damage > Attack::punch().damage);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Attack {
    /// A word in the name of the animation that shows it. Without one, it looks like a
    /// punch. Who is made of shapes has a `punch`, a `kick` and a `spin`.
    pub animation: &'static str,
    /// What it takes from the health of who is hit.
    pub damage: f32,
    /// Seconds until it hits.
    pub starts: f32,
    /// Seconds until it is over.
    pub lasts: f32,
    /// How far it reaches, in the heights of who does it.
    pub reach: f32,
    /// How hard it throws who is hit, times a punch.
    pub push: f32,
    /// Whether it hits everyone in reach, and not only who is nearest ahead.
    pub all_around: bool,
}

impl Attack {
    /// What the punch button does, unless [`Play::set_punch`] says otherwise.
    pub const fn punch() -> Self {
        Self {
            animation: "punch",
            damage: 1.0,
            starts: 0.1,
            lasts: 0.5,
            reach: 0.55,
            push: 1.0,
            all_around: false,
        }
    }

    /// Slower than a punch, and further, and harder.
    pub const fn kick() -> Self {
        Self {
            animation: "kick",
            damage: 1.5,
            starts: 0.2,
            lasts: 0.7,
            reach: 0.7,
            push: 1.6,
            all_around: false,
        }
    }

    /// Hits everyone around.
    pub const fn spin() -> Self {
        Self {
            animation: "spin",
            damage: 1.0,
            starts: 0.25,
            lasts: 0.9,
            reach: 0.7,
            push: 1.8,
            all_around: true,
        }
    }

    /// The same with numbers that make sense.
    pub(super) fn sane(self) -> Self {
        let sane = |number: f32, low: f32, high: f32| {
            if number.is_finite() {
                number.clamp(low, high)
            } else {
                low
            }
        };
        let starts = sane(self.starts, 0.02, 10.0);
        Self {
            damage: sane(self.damage, 0.0, 1e6),
            starts,
            lasts: sane(self.lasts, starts + 0.1, 20.0),
            reach: sane(self.reach, 0.0, 50.0),
            push: sane(self.push, 0.0, 10.0),
            ..self
        }
    }

    /// How far it is after so many seconds, as [`Cast::strike`] has it.
    pub(super) fn swing(&self, passed: f32) -> Option<f32> {
        let along = if passed >= self.starts {
            2.0 + (passed - self.starts) / (self.lasts - self.starts)
        } else if self.starts <= 0.15 {
            // There is no time to draw back far.
            0.5 + 1.5 * passed / self.starts
        } else {
            // It is ready soon, and stays that way for a moment that anyone can see.
            let draws = (passed / (self.starts * 0.5)).min(1.0);
            draws + ((passed - self.starts) / 0.1 + 1.0).clamp(0.0, 1.0)
        };
        (along < 3.0).then_some(along)
    }
}

/// Who someone is in a game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Who {
    Hero(usize),
    Enemy(usize),
}

impl Play {
    /// Who `id` is or is a part of.
    pub(super) fn who(&self, id: ObjectId) -> Option<Who> {
        let hero = self.heroes.iter().position(|h| h.own.contains(&id));
        let hero = hero.filter(|at| !self.heroes[*at].gone).map(Who::Hero);
        hero.or_else(|| self.enemies.which(id).map(Who::Enemy))
    }

    /// Everyone who is played, in the order of the controls they go by. Who was taken
    /// out with [`remove`](Self::remove) isn't in it.
    pub fn heroes(&self) -> Vec<ObjectId> {
        let here = self.heroes.iter().filter(|hero| !hero.gone);
        here.map(|hero| hero.player).collect()
    }

    /// Every enemy that isn't beaten.
    pub fn enemies(&self) -> Vec<ObjectId> {
        self.enemies.standing().collect()
    }

    /// Where a hero or an enemy stands. `None` for anything else.
    pub fn feet_of(&self, who: ObjectId) -> Option<Vec3> {
        Some(match self.who(who)? {
            Who::Hero(at) => self.heroes[at].feet,
            Who::Enemy(at) => self.enemies.figure(at).feet,
        })
    }

    /// Which way a hero or an enemy looks, one unit long.
    pub fn front_of(&self, who: ObjectId) -> Option<Vec3> {
        let facing = match self.who(who)? {
            Who::Hero(at) => self.heroes[at].facing,
            Who::Enemy(at) => self.enemies.figure(at).facing,
        };
        Some(Quat::from_rotation_y(facing) * Vec3::Z)
    }

    /// Have a hero or an enemy stand somewhere else at once. Returns whether they
    /// could: nobody does who lies there.
    pub fn place(&mut self, who: ObjectId, feet: Vec3) -> bool {
        if !feet.is_finite() {
            return false;
        }
        let feet = feet.with_y(feet.y.max(0.0));
        match self.who(who) {
            Some(Who::Hero(at)) if self.heroes[at].is_up() && !self.is_down(who) => {
                let hero = &mut self.heroes[at];
                (hero.feet, hero.was, hero.speed) = (feet, feet, Vec3::ZERO);
                hero.ground = None;
                true
            }
            Some(Who::Enemy(at)) => self.enemies.place(at, feet, self.frame),
            _ => false,
        }
    }

    /// The enemies that stand no further than `far` from `place`, with the nearest
    /// first.
    pub fn enemies_near(&self, place: Vec3, far: f32) -> Vec<ObjectId> {
        let near = self.enemies().into_iter().filter_map(|id| {
            let away = self.feet_of(id)?.distance(place);
            (away <= far).then_some((away, id))
        });
        let mut near: Vec<(f32, ObjectId)> = near.collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|(_, id)| id).collect()
    }

    /// How strong a hero or an enemy is.
    pub fn strength(&self, who: ObjectId) -> Option<Strength> {
        Some(match self.who(who)? {
            Who::Hero(at) => self.heroes[at].strength,
            Who::Enemy(at) => self.enemies.strength(at),
        })
    }

    /// Make a hero or an enemy as strong as that, and give them all of their health
    /// back. It is forgotten when the game starts over.
    pub fn set_strength(&mut self, who: ObjectId, strength: Strength) -> bool {
        let sane = |number: f32, least: f32| {
            if number.is_finite() {
                number.max(least)
            } else {
                1.0
            }
        };
        let strength = Strength {
            health: sane(strength.health, 1e-3),
            damage: sane(strength.damage, 0.0),
            speed: sane(strength.speed, 0.0).min(5.0),
        };
        match self.who(who) {
            Some(Who::Hero(at)) => {
                let hero = &mut self.heroes[at];
                hero.strength = strength;
                if hero.is_up() {
                    hero.left = strength.health;
                }
            }
            Some(Who::Enemy(at)) => self.enemies.set_strength(at, strength),
            None => return false,
        }
        true
    }

    /// How much health a hero or an enemy has left. Who is knocked out or beaten has
    /// none.
    pub fn health(&self, who: ObjectId) -> f32 {
        match self.who(who) {
            Some(Who::Hero(at)) => self.heroes[at].left,
            Some(Who::Enemy(at)) => self.enemies.health(at),
            None => 0.0,
        }
    }

    /// Give a hero or an enemy some health back, but no more than they had at first.
    pub fn heal(&mut self, who: ObjectId, health: f32) {
        let health = if health.is_finite() {
            health.max(0.0)
        } else {
            0.0
        };
        match self.who(who) {
            Some(Who::Hero(at)) if self.heroes[at].is_up() => {
                let hero = &mut self.heroes[at];
                hero.left = (hero.left + health).min(hero.strength.health);
            }
            Some(Who::Enemy(at)) => self.enemies.heal(at, health),
            _ => {}
        }
    }

    /// Take health from a hero or an enemy, and push them `way`. With none left they are
    /// knocked out, as by a hit. Returns whether it hurt them. Nothing hurts
    /// a hero who was just hit or has just got up, or anyone once the game is over.
    pub fn hurt(&mut self, who: ObjectId, damage: f32, way: Vec3) -> bool {
        if !damage.is_finite() || damage < 0.0 || self.rules.is_over() {
            return false;
        }
        let way = if way.is_finite() { way } else { Vec3::ZERO };
        match self.who(who) {
            Some(Who::Hero(at)) if self.can_be_hurt(at) => {
                self.hit_hero(at, damage, way, 1.0, None);
                true
            }
            Some(Who::Enemy(at)) if self.enemies.stands(at) => {
                let flat = way.with_y(0.0).try_normalize();
                let back = -(Quat::from_rotation_y(self.enemies.figure(at).facing) * Vec3::Z);
                self.strike(at, flat.unwrap_or(back), damage, 1.0);
                true
            }
            _ => false,
        }
    }

    /// Whether a hero lies there, for a moment or until someone
    /// [revives](Self::revive) them.
    pub fn is_down(&self, who: ObjectId) -> bool {
        let hero = self.heroes.iter().find(|hero| hero.player == who);
        hero.is_some_and(|hero| !hero.gone && !hero.is_up())
    }

    /// Have a hero who is [down](Self::is_down) get up where they lie, with all of their
    /// health. Returns whether they were.
    pub fn revive(&mut self, who: ObjectId) -> bool {
        let at = self.heroes.iter().position(|hero| hero.player == who);
        let Some(at) = at.filter(|_| self.is_down(who) && !self.rules.is_over()) else {
            return false;
        };
        self.stand_up(at);
        true
    }

    /// What the punch button does for a hero, and what an enemy hits with.
    pub fn set_punch(&mut self, who: ObjectId, attack: Attack) -> bool {
        let attack = attack.sane();
        self.learn(who, attack.animation);
        match self.who(who) {
            Some(Who::Hero(at)) => self.heroes[at].fists.usual = attack,
            Some(Who::Enemy(at)) => self.enemies.set_punch(at, attack),
            None => return false,
        }
        true
    }

    /// Have a hero or an enemy hit with `attack` now. Returns whether they do: nobody
    /// does who is hurt, guards or is in the middle of another one.
    pub fn attack(&mut self, who: ObjectId, attack: Attack) -> bool {
        if self.rules.is_over() {
            return false;
        }
        let attack = attack.sane();
        self.learn(who, attack.animation);
        match self.who(who) {
            Some(Who::Hero(at)) => {
                let hero = &self.heroes[at];
                let can = matches!(hero.health, Health::Well | Health::Safe(_));
                if !can || hero.guards || !hero.fists.is_ready() {
                    return false;
                }
                self.heroes[at].fists.next(attack);
                true
            }
            Some(Who::Enemy(at)) => self.enemies.attack(at, attack, self.frame),
            None => false,
        }
    }

    /// How tall a hero or an enemy is.
    pub fn tall_of(&self, who: ObjectId) -> Option<f32> {
        match self.who(who)? {
            Who::Hero(at) => Some(self.heroes[at].tall),
            Who::Enemy(at) => Some(self.enemies.figure(at).tall),
        }
    }

    /// Whether a hero holds their arms up, which keeps most of a hit from ahead off.
    pub fn is_guarding(&self, who: ObjectId) -> bool {
        let hero = self.heroes.iter().find(|hero| hero.player == who);
        hero.is_some_and(|hero| hero.guards)
    }

    /// Have someone show an animation once, by a word in its name: a cheer, say. Going
    /// anywhere ends it. Returns whether they have one, which only a character from a
    /// file does.
    pub fn perform(&mut self, who: ObjectId, animation: &str) -> bool {
        let (cast, stage) = self.cast_of(who);
        cast.is_some_and(|cast| cast.perform(stage, animation))
    }

    fn cast_of(&mut self, who: ObjectId) -> (Option<&mut Cast>, &Document) {
        let cast = match self.who(who) {
            Some(Who::Hero(at)) => self.heroes[at].cast.as_mut(),
            Some(Who::Enemy(at)) => self.enemies.figure_mut(at).cast.as_mut(),
            None => None,
        };
        (cast, &self.stage)
    }

    /// Have someone find the animation for a hit before they need it.
    fn learn(&mut self, who: ObjectId, animation: &'static str) {
        let (cast, stage) = self.cast_of(who);
        if let Some(cast) = cast {
            cast.learn(stage, animation);
        }
    }

    /// Whether heroes can hit each other. They can't at first.
    pub fn set_rivals(&mut self, rivals: bool) {
        self.rivals = rivals;
    }

    /// Whether anything would hurt a hero now.
    pub(super) fn can_be_hurt(&self, at: usize) -> bool {
        let hero = &self.heroes[at];
        let is_well = !hero.gone && hero.health == Health::Well;
        is_well && !self.rules.is_over() && !self.is_talking()
    }

    /// Have a hero take a hit that goes `out`, or back when that is no way at all. `from`
    /// is who it was, if anyone.
    pub(super) fn hit_hero(
        &mut self,
        at: usize,
        damage: f32,
        out: Vec3,
        push: f32,
        from: Option<ObjectId>,
    ) {
        let hero = &mut self.heroes[at];
        let who = Some(hero.player);
        let flat = out.with_y(0.0).try_normalize();
        let way = flat.unwrap_or(-hero.front());
        // Only what comes from ahead, where the arms are.
        let guards = hero.guards && from.is_some() && way.dot(hero.front()) < 0.0;
        hero.left -= if guards { damage * THROUGH } else { damage };
        if hero.left <= 1e-4 {
            self.knock_out(at, out);
            return;
        }
        let much = if guards { 0.3 } else { 1.0 };
        hero.speed += way * SHOVE * push * hero.tall * much;
        let middle = hero.middle();
        let event = if guards {
            PlayEvent::Blocked
        } else {
            hero.health = Health::Reels(REELS);
            hero.fists.stop();
            if let Some(cast) = &mut hero.cast {
                cast.perform(&self.stage, gait::FLINCH);
            }
            PlayEvent::Hit
        };
        self.tell_of(event, middle, 1.0, who);
    }
}
