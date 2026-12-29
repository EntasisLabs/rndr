//! Keeps a HUD alive between steps: numbers go to where they should be, bars show what
//! was lost, and what is new comes in from the side.

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{ObjectId, Play, PlayEvent};

use super::given::Put;
use super::parts::{Given, HudPart, Keys, Part};
use super::shooter::Crosshair;
use super::story::Title;
use super::{Hud, HudSpot, Mark};
use rndr_core::Color;

/// How long numbers fly, in seconds.
pub(super) const FLIES: f32 = 0.9;
/// How long what was lost stays, before it runs out.
const STAYS: f32 = 0.45;
/// How long what isn't there any more takes to leave.
const LEAVES: f32 = 0.2;
/// How long a title takes to go, and the bars of a film.
const FADES: f32 = 0.6;
/// How long the way to a danger shows.
const WARNS: f32 = 1.3;
/// How far away two dangers are at least.
const APART: f32 = 1.5;
/// How far everything can be behind when the camera turns, in points.
const SWAY: f32 = 15.0;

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

/// How the numbers of a part are now, in the order of [`Part::values`].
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

    /// How something is that has had these values for a while.
    #[cfg(feature = "editor")]
    pub fn at_rest(values: &[f32]) -> Self {
        Self {
            tracks: values.iter().map(|value| Track::new(*value)).collect(),
            ..Self::still(10.0)
        }
    }

    pub fn at(&self, n: usize) -> Track {
        self.tracks.get(n).copied().unwrap_or(Track::new(0.0))
    }
}

/// What a part is told apart by: where it is or which one of a design, what kind it is, and
/// which one of those.
type PartKey = (Result<HudSpot, u32>, TypeId, usize);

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
    pub part: Rc<dyn Part>,
    /// How far off it is, when it isn't in line with the others.
    pub off: Option<[f32; 2]>,
    pub scale: f32,
    pub behind: bool,
    /// Which one of a design it is.
    pub id: Option<u32>,
    pub moved: Moved,
    /// The game doesn't have it any more.
    pub leaves: bool,
    /// How much of it is gone, from 0 to 1.
    pub gone: f32,
}

/// What is there to aim with.
#[derive(Clone, Default)]
pub(super) struct Aim {
    pub given: Option<Crosshair>,
    pub spread: f32,
    /// How long ago an enemy was hit, and whether that was the last time.
    pub struck: Option<(f32, bool)>,
}

/// Large words, how long they have been there, and how much of them is.
#[derive(Clone)]
pub(super) struct Titled {
    pub title: Title,
    pub age: f32,
    pub shown: f32,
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
    pub aim: Aim,
    /// Where something bad came from, and how long ago.
    pub dangers: Vec<(Vec3, f32)>,
    pub titled: Option<Titled>,
    /// How far the bars of a film are in.
    pub cinema: f32,
    /// How far everything is behind the camera.
    pub sway: Vec2,
    /// How the camera was turned.
    turned: Option<Vec2>,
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
        self.follow_aim(play, passed, hud.aim, &hud.dangers);
        self.follow_title(passed, hud.title);
        let step = passed / FADES;
        self.cinema += (f32::from(hud.cinema) - self.cinema).clamp(-step, step);
        self.follow_camera(play, passed);
        self.marks = hud.marks;
        self.edge = hud.edge;

        let mut before: HashMap<PartKey, (usize, Living)> = HashMap::new();
        let mut keyed = Numbered::default();
        for (n, part) in std::mem::take(&mut self.parts).into_iter().enumerate() {
            before.insert(keyed.key(part.spot, part.id, &*part.part), (n, part));
        }
        let mut keyed = Numbered::default();
        for Put {
            spot,
            part,
            off,
            id,
        } in hud.parts
        {
            let HudPart {
                given: Given::Painted(part),
                scale,
                behind,
            } = part
            else {
                continue;
            };
            let part = part.with_keys(keys).unwrap_or(part);
            let values = part.values();
            let old = before.remove(&keyed.key(spot, id, &*part));
            // With other numbers it is something else.
            let old = old.filter(|(_, old)| old.moved.tracks.len() == values.len());
            let gone = old.as_ref().map_or(0.0, |(_, old)| old.gone);
            let moved = old.map(|(_, old)| old.moved);
            let mut moved = moved.unwrap_or_else(|| {
                let from = |value: &f32| if part.fills() { 0.0 } else { *value };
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
            self.parts.push(Living {
                spot,
                part,
                off,
                scale,
                behind,
                id,
                moved,
                leaves: false,
                gone: (gone - passed / LEAVES).max(0.0),
            });
        }
        // What is left over leaves from where it was.
        let mut leaving: Vec<(usize, Living)> = before.into_values().collect();
        leaving.sort_by_key(|(n, _)| *n);
        for (n, mut part) in leaving {
            part.leaves = true;
            part.gone += passed / LEAVES;
            if part.gone < 1.0 {
                self.parts.insert(n.min(self.parts.len()), part);
            }
        }
    }

    fn follow_aim(&mut self, play: &Play, passed: f32, given: Option<Crosshair>, dangers: &[Vec3]) {
        let aim = &mut self.aim;
        let spread = given.as_ref().map_or(0.0, |aim| aim.spread);
        aim.spread += (spread - aim.spread) * (1.0 - (-passed * 14.0).exp());
        aim.given = given;
        if let Some((age, _)) = &mut aim.struck {
            *age += passed;
        }
        let is_last = play.events().contains(&PlayEvent::Beaten);
        if is_last || play.events().contains(&PlayEvent::Struck) {
            aim.struck = Some((0.0, is_last));
        }
        for (_, age) in &mut self.dangers {
            *age += passed;
        }
        for from in dangers {
            self.dangers.retain(|(old, _)| old.distance(*from) > APART);
            self.dangers.push((*from, 0.0));
        }
        self.dangers.retain(|(_, age)| *age < WARNS);
    }

    fn follow_title(&mut self, passed: f32, title: Option<Title>) {
        let step = passed / FADES;
        match (&mut self.titled, title) {
            (Some(titled), Some(title)) if titled.title == title => {
                titled.age += passed;
                titled.shown = (titled.shown + step).min(1.0);
            }
            (titled, Some(title)) => {
                // From one to the next it stays dark.
                let shown = titled.as_ref().map_or(0.0, |old| old.shown);
                *titled = Some(Titled {
                    title,
                    age: 0.0,
                    shown,
                });
            }
            (Some(titled), None) => {
                titled.age += passed;
                titled.shown -= step;
            }
            (None, None) => {}
        }
        self.titled.take_if(|titled| titled.shown < 0.0);
    }

    fn follow_camera(&mut self, play: &Play, passed: f32) {
        let camera = play.camera();
        let now = Vec2::new(camera.yaw, camera.pitch);
        let before = self.turned.replace(now).unwrap_or(now);
        let turn = now - before;
        let turn = Vec2::new(turn.x.sin(), -turn.y) / passed.max(1e-3);
        let goal = if play.is_reduced_motion() {
            Vec2::ZERO
        } else {
            (turn * 5.0).clamp_length_max(SWAY)
        };
        self.sway += (goal - self.sway) * (1.0 - (-passed * 9.0).exp());
    }

    /// How much of the way to a danger shows.
    pub fn warns(age: f32) -> f32 {
        (1.0 - age / WARNS).clamp(0.0, 1.0).sqrt()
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
struct Numbered(HashMap<(Result<HudSpot, u32>, TypeId), usize>);

impl Numbered {
    fn key(&mut self, spot: HudSpot, id: Option<u32>, part: &dyn Part) -> PartKey {
        let part: &dyn Any = part;
        let kind = part.type_id();
        let place = id.map_or(Ok(spot), Err);
        let count = self.0.entry((place, kind)).or_default();
        *count += 1;
        (place, kind, *count)
    }
}
