//! Keeps a HUD alive between steps: numbers go to where they should be, bars show what
//! was lost, and what is new comes in from the side.

use std::collections::HashMap;
use std::time::Duration;

use rndr_motion::glam::Vec3;
use rndr_motion::{ObjectId, Play, PlayEvent};

use super::parts::{Keys, Kind};
use super::{Hud, HudSpot, Mark};
use rndr_core::Color;

/// How long numbers fly, in seconds.
pub(super) const FLIES: f32 = 0.9;
/// How long what was lost stays, before it runs out.
const STAYS: f32 = 0.45;

/// A number that is on its way to another one.
#[derive(Clone, Copy, Debug)]
pub struct Track {
    /// What it goes to.
    goal: f32,
    /// What to show.
    pub now: f32,
    /// What it was until a moment ago, when that was more.
    pub before: f32,
    stays: f32,
    /// From 1 to 0 after it got more.
    pub pop: f32,
    /// From 1 to 0 after it got less.
    pub hurt: f32,
}

impl Track {
    pub fn new(at: f32) -> Self {
        Self {
            goal: at,
            now: at,
            before: at,
            stays: 0.0,
            pop: 0.0,
            hurt: 0.0,
        }
    }

    pub fn follow(&mut self, goal: f32, passed: f32) {
        self.pop = (self.pop - passed / 0.28).max(0.0);
        self.hurt = (self.hurt - passed / 0.35).max(0.0);
        if goal > self.goal + 1e-4 {
            self.pop = 1.0;
        } else if goal < self.goal - 1e-4 {
            self.hurt = 1.0;
            self.stays = STAYS;
        }
        self.goal = goal;
        let near = 1.0 - (-passed * 16.0).exp();
        self.now += (goal - self.now) * near;
        if (goal - self.now).abs() < 1e-3 {
            self.now = goal;
        }
        self.stays -= passed;
        if self.stays <= 0.0 {
            self.before += (self.now - self.before) * (1.0 - (-passed * 7.0).exp());
        }
        self.before = self.before.max(self.now);
    }
}

/// How the numbers of a part are now, in the order of [`Kind::values`].
#[derive(Clone, Debug)]
pub struct Moved {
    tracks: Vec<Track>,
    /// How long it has been there, in seconds.
    pub age: f32,
    /// A clock for what goes on and on.
    pub time: f32,
}

impl Moved {
    /// How something is that is just there.
    pub fn still(age: f32) -> Self {
        Self {
            tracks: Vec::new(),
            age,
            time: 0.0,
        }
    }

    pub fn at(&self, n: usize) -> Track {
        self.tracks.get(n).copied().unwrap_or(Track::new(0.0))
    }
}

/// What a part is told apart by: where it is, what kind it is, and which one of those.
type PartKey = (HudSpot, std::mem::Discriminant<Kind>, usize);

/// A number that flies off someone who was hit.
#[derive(Clone, Debug)]
pub(super) struct Flying {
    pub from: Vec3,
    pub words: String,
    /// Off a hero.
    pub is_hero: bool,
    pub is_last: bool,
    pub age: f32,
    /// To which side.
    pub side: f32,
}

/// A part, with how far it is.
#[derive(Clone)]
pub(super) struct Living {
    pub spot: HudSpot,
    pub kind: Kind,
    pub moved: Moved,
}

/// The health above someone's head.
#[derive(Clone, Debug)]
pub(super) struct Body {
    pub health: Track,
    pub most: f32,
    head: Vec3,
    is_hero: bool,
    seen: bool,
}

/// A HUD, and all that it remembers.
#[derive(Clone, Default)]
pub(super) struct Live {
    pub parts: Vec<Living>,
    pub marks: Vec<(Vec3, Mark)>,
    pub edge: Option<(Color, f32)>,
    pub flying: Vec<Flying>,
    pub bodies: HashMap<ObjectId, Body>,
    pub time: f32,
    /// From 0 to 1 while everything makes room for people who talk.
    pub away: f32,
    /// For which side the next number flies to.
    thrown: u32,
}

impl Live {
    /// Show `hud` from now on.
    pub fn follow(&mut self, hud: Hud, play: &Play, passed: Duration, away: bool, keys: Keys) {
        let passed = passed.as_secs_f32();
        self.time += passed;
        let goal = f32::from(away);
        let step = passed / 0.22;
        self.away += (goal - self.away).clamp(-step, step);
        self.follow_hits(play, passed, hud.hits);
        self.marks = hud.marks;
        self.edge = hud.edge;

        let mut before: HashMap<PartKey, Moved> = HashMap::new();
        let mut keyed = Numbered::default();
        for part in std::mem::take(&mut self.parts) {
            before.insert(keyed.key(part.spot, &part.kind), part.moved);
        }
        let mut keyed = Numbered::default();
        for (spot, part) in hud.parts {
            let mut kind = part.0;
            kind.find_keys(keys);
            let values = kind.values();
            let moved = before.remove(&keyed.key(spot, &kind));
            // With other numbers it is something else.
            let moved = moved.filter(|moved| moved.tracks.len() == values.len());
            let mut moved = moved.unwrap_or_else(|| {
                let from = |value: &f32| if kind.fills() { 0.0 } else { *value };
                Moved {
                    tracks: values.iter().map(|value| Track::new(from(value))).collect(),
                    age: 0.0,
                    time: 0.0,
                }
            });
            for (track, value) in moved.tracks.iter_mut().zip(values) {
                track.follow(value, passed);
            }
            moved.age += passed;
            moved.time = self.time;
            self.parts.push(Living { spot, kind, moved });
        }
    }

    /// Follow everyone's health, and throw a number off whoever was hit.
    fn follow_hits(&mut self, play: &Play, passed: f32, shows: bool) {
        for flying in &mut self.flying {
            flying.age += passed;
        }
        self.flying.retain(|flying| flying.age < FLIES);
        let heroes = play.heroes().into_iter().map(|id| (id, true));
        let everyone = heroes.chain(play.enemies().into_iter().map(|id| (id, false)));
        let mut hits = Vec::new();
        for body in self.bodies.values_mut() {
            body.seen = false;
        }
        for (id, is_hero) in everyone {
            let Some(strength) = play.strength(id) else {
                continue;
            };
            let (Some(feet), Some(tall)) = (play.feet_of(id), play.tall_of(id)) else {
                continue;
            };
            let head = feet + Vec3::Y * tall;
            let health = play.health(id);
            let body = self.bodies.entry(id).or_insert_with(|| Body {
                health: Track::new(health),
                most: strength.health,
                head,
                is_hero,
                seen: true,
            });
            let lost = body.health.goal - health;
            // Of someone who falls with the first hit, a number says nothing.
            if lost > 1e-3 && body.most > 1.0 {
                hits.push((head, lost, is_hero, false));
            }
            body.health.follow(health, passed);
            (body.most, body.head, body.seen) = (strength.health, head, true);
        }
        let beaten = play.events().contains(&PlayEvent::Beaten);
        self.bodies.retain(|_, body| {
            if !body.seen && !body.is_hero && beaten && body.most > 1.0 {
                hits.push((body.head, body.health.goal, false, true));
            }
            body.seen
        });
        for (from, lost, is_hero, is_last) in hits.into_iter().filter(|_| shows) {
            self.thrown = self.thrown.wrapping_add(1);
            let side = [-0.6, 0.7, 0.1, -1.0, 1.0][self.thrown as usize % 5];
            self.flying.push(Flying {
                from,
                words: number(lost),
                is_hero,
                is_last,
                age: 0.0,
                side,
            });
        }
    }
}

/// How much that is, without more digits than it takes.
fn number(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    }
}

/// Counts how many of a kind there were in a place.
#[derive(Default)]
struct Numbered(HashMap<(HudSpot, std::mem::Discriminant<Kind>), usize>);

impl Numbered {
    fn key(&mut self, spot: HudSpot, kind: &Kind) -> PartKey {
        let kind = std::mem::discriminant(kind);
        let count = self.0.entry((spot, kind)).or_default();
        *count += 1;
        (spot, kind, *count)
    }
}
