//! Someone who is played. There can be several, who play together.

use super::*;

/// Whether someone can be hurt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Health {
    Well,
    /// They lie there, for this many more seconds.
    Hurt(f32),
    /// They were hit, and can't do anything for this many more seconds.
    Reels(f32),
    /// Nothing hurts them again for this many more seconds.
    Safe(f32),
    /// They lie there, and there is no life left to go on with.
    Out,
}

pub struct Hero {
    /// What all the rest is attached to.
    pub player: ObjectId,
    /// All of them.
    pub own: HashSet<ObjectId>,
    /// Animations, and how it is posed without them.
    pub cast: Option<Cast>,
    /// The arms and legs of someone made of shapes.
    pub limbs: Option<Limbs>,
    /// Where `player` is, from the feet, and its turn, when it faces +Z.
    pub root: Place,
    pub tall: f32,
    /// Half its width.
    pub wide: f32,
    pub feet: Vec3,
    pub speed: Vec3,
    /// Radians about the Y axis. Zero is toward +Z.
    pub facing: f32,
    /// What it touches that isn't solid.
    pub touching: Vec<ObjectId>,
    /// What it stands on. `Some(None)` is the floor.
    pub ground: Option<Option<Solid>>,
    /// Seconds since it stood on something, and since a jump was asked for.
    pub off_ground: f32,
    pub asked: f32,
    /// Seconds since it got onto something.
    pub stood: f32,
    /// Where `feet` was a step before.
    pub was: Vec3,
    /// How it gets up after it was limp, until it stands.
    pub rising: Option<Rising>,
    pub fists: Fists,
    pub health: Health,
    pub strength: Strength,
    /// What is left of [`Strength::health`].
    pub left: f32,
    /// It holds its arms up, and keeps most of a hit off.
    pub guards: bool,
    /// Seconds in the air.
    pub air: f32,
    /// How far it ran since the last puff of dust.
    pub ran: f32,
    /// It was taken out of the game.
    pub gone: bool,
}

/// Getting up.
pub struct Rising {
    /// How it lay, from its feet, when it faces +Z.
    pub root: Place,
    /// The same with all of its bones, if it has any.
    pub pose: Option<Pose>,
    /// Seconds.
    pub passed: f32,
}

impl Hero {
    pub fn new(figure: Figure) -> Self {
        let strength = Strength::default();
        Self {
            player: figure.id,
            own: figure.own,
            cast: figure.cast,
            limbs: figure.limbs,
            root: figure.root,
            tall: figure.tall,
            wide: figure.wide,
            was: figure.feet,
            feet: figure.feet,
            speed: Vec3::ZERO,
            facing: figure.facing,
            touching: Vec::new(),
            ground: None,
            off_ground: 0.0,
            asked: f32::INFINITY,
            stood: 0.0,
            rising: None,
            fists: Fists::new(Attack::punch()),
            health: Health::Well,
            left: strength.health,
            strength,
            guards: false,
            air: 0.0,
            ran: 0.0,
            gone: false,
        }
    }

    /// Whether they do what the controls say.
    pub fn is_up(&self) -> bool {
        !self.gone && !matches!(self.health, Health::Hurt(_) | Health::Out)
    }

    /// The way ahead.
    pub fn front(&self) -> Vec3 {
        Quat::from_rotation_y(self.facing) * Vec3::Z
    }

    pub fn middle(&self) -> Vec3 {
        self.feet + Vec3::Y * self.tall * 0.6
    }

    /// The heights of the ends of the rod that bumps into things.
    pub fn ends(&self) -> [f32; 2] {
        [self.wide, self.tall - self.wide].map(|up| self.feet.y + up)
    }

    pub fn land(&mut self, on: Option<Solid>) {
        if self.speed.y <= 0.0 {
            self.speed.y = 0.0;
            self.ground = Some(on);
        }
    }
}
