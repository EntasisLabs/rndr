//! The parts a HUD is made of. Each says what there is to show, and how it is painted.

use std::rc::Rc;

use rndr_core::{Color, World};
use rndr_kit::View;
use rndr_motion::glam::{Vec2, Vec3};
use rndr_motion::{ObjectId, Play};
use rndr_paint::{Canvas, Path};

use super::live::{Moved, Track};
use super::look::HudShape;
use super::pen::{clear, mix, At, Font, Pen, Words};
use super::picture::Picture;
use super::sign::Sign;
use crate::PlayerAct;

/// Less health than this is little.
const LITTLE: f32 = 0.3;

/// Something to put in a [`Hud`](super::Hud): one of the parts here, something
/// [painted](Drawn), or any view of `rndr_kit` with buttons that send a [`PlayerAct`].
#[derive(Clone)]
pub struct HudPart(pub(super) Kind);

#[derive(Clone)]
pub(super) enum Kind {
    Hero(HeroCard),
    Boss(BossBar),
    Moves(Moves),
    Combo(Combo),
    Clock(Clock),
    Count(Count),
    Goals(Goals),
    Radar(Radar),
    Meter(Meter),
    Tip(KeyTip),
    Drawn(Drawn),
    View(Box<View<PlayerAct>>),
}

macro_rules! kinds {
    ($($part:ident as $kind:ident),*) => {$(
        impl From<$part> for HudPart {
            fn from(part: $part) -> Self {
                Self(Kind::$kind(part))
            }
        }
    )*};
}
kinds!(
    HeroCard as Hero,
    BossBar as Boss,
    Moves as Moves,
    Combo as Combo,
    Clock as Clock,
    Count as Count,
    Goals as Goals,
    Radar as Radar,
    Meter as Meter,
    KeyTip as Tip,
    Drawn as Drawn
);

impl From<View<PlayerAct>> for HudPart {
    fn from(view: View<PlayerAct>) -> Self {
        Self(Kind::View(Box::new(view)))
    }
}

/// Finds what is on the key or the button for an action, by its name and the player.
pub(super) type Keys<'a> = &'a dyn Fn(&str, usize) -> Option<String>;

impl Kind {
    /// How wide and high it is. Some widths go by the words in it.
    pub fn size(&self, pen: &Pen) -> [f32; 2] {
        match self {
            Self::Hero(card) => [380.0, card.tall()],
            Self::Boss(_) => [640.0, 52.0],
            Self::Moves(moves) => {
                let count = moves.slots.len() as f32;
                [
                    count * SLOT + (count - 1.0).max(0.0) * 10.0 + 14.0,
                    SLOT + 26.0,
                ]
            }
            Self::Combo(_) => [260.0, 128.0],
            Self::Clock(clock) => [148.0, if clock.name.is_empty() { 62.0 } else { 86.0 }],
            Self::Count(count) => [count.wide(pen), 36.0],
            Self::Goals(goals) => [300.0, 40.0 + 28.0 * goals.all.len() as f32],
            Self::Radar(_) => [172.0; 2],
            Self::Meter(_) => [240.0, 40.0],
            Self::Tip(tip) => [tip.wide(pen), 40.0],
            Self::Drawn(drawn) => drawn.size,
            Self::View(_) => [0.0; 2],
        }
    }

    /// The numbers that are followed, so that they go there and don't jump.
    pub fn values(&self) -> Vec<f32> {
        match self {
            Self::Hero(card) => vec![card.health.unwrap_or(1.0), card.power.unwrap_or(0.0)],
            Self::Boss(bar) => vec![bar.health],
            Self::Moves(moves) => {
                let slots = moves.slots.iter();
                slots
                    .flat_map(|slot| [f32::from(slot.waits <= 0.0), slot.full.unwrap_or(1.0)])
                    .collect()
            }
            Self::Combo(combo) => vec![combo.hits as f32],
            Self::Clock(clock) => vec![clock.seconds.ceil()],
            Self::Count(count) => vec![count.number()],
            Self::Goals(goals) => goals.all.iter().map(Goal::part).collect(),
            Self::Meter(meter) => vec![meter.full],
            Self::Radar(_) | Self::Tip(_) | Self::Drawn(_) | Self::View(_) => Vec::new(),
        }
    }

    /// Whether it fills up when it comes.
    pub fn fills(&self) -> bool {
        matches!(self, Self::Boss(_))
    }

    /// Whether several of them go beside each other.
    pub fn is_small(&self) -> bool {
        matches!(self, Self::Count(_))
    }

    pub fn find_keys(&mut self, keys: Keys) {
        match self {
            Self::Moves(moves) => {
                for slot in &mut moves.slots {
                    slot.key = keys(&slot.action, moves.player).unwrap_or_default();
                }
            }
            Self::Tip(tip) => {
                tip.key = keys(&tip.action, tip.player).unwrap_or_else(|| tip.action.clone());
            }
            _ => {}
        }
    }

    /// All that is written in it, as it was given.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn words(&self) -> Vec<&str> {
        match self {
            Self::Hero(card) => vec![&card.name],
            Self::Boss(bar) => vec![&bar.name, &bar.title],
            Self::Combo(combo) => vec!["hits", combo.cheer()],
            Self::Clock(clock) => vec![&clock.name],
            Self::Count(count) => vec![&count.name, &count.value],
            Self::Goals(goals) => {
                let all = goals.all.iter().map(|goal| goal.words.as_str());
                std::iter::once(goals.title.as_str()).chain(all).collect()
            }
            Self::Meter(meter) => vec![&meter.name],
            Self::Tip(tip) => vec![&tip.words],
            Self::Moves(_) | Self::Radar(_) | Self::Drawn(_) | Self::View(_) => Vec::new(),
        }
    }

    /// What it says, for whoever can't see it.
    pub fn told(&self) -> String {
        let percent = |part: f32| (part * 10.0).round() * 10.0;
        match self {
            Self::Hero(card) => match card.health {
                Some(_) if card.down => format!("{} is down", card.name),
                Some(health) => format!("{}: {}% health", card.name, percent(health)),
                None => card.name.clone(),
            },
            Self::Boss(bar) => format!("{}: {}% health", bar.name, percent(bar.health)),
            Self::Combo(combo) if combo.hits > 1 => format!("{} hits", combo.hits),
            Self::Clock(clock) => format!("{} {:.0}", clock.name, clock.seconds.ceil()),
            Self::Count(count) => format!("{} {}", count.name, count.value),
            Self::Goals(goals) => {
                let all = goals.all.iter().map(|goal| match goal.of {
                    1 if goal.done == 1 => format!("{}, done", goal.words),
                    1 => goal.words.clone(),
                    of => format!("{}, {} of {of}", goal.words, goal.done),
                });
                format!("{}: {}", goals.title, all.collect::<Vec<_>>().join("; "))
            }
            Self::Meter(meter) => format!("{}: {}%", meter.name, percent(meter.full)),
            Self::Tip(tip) => format!("{}: {}", tip.key, tip.words),
            _ => String::new(),
        }
        .trim()
        .to_owned()
    }

    pub fn picture(&self) -> Option<&Picture> {
        match self {
            Self::Hero(card) => card.picture.as_ref(),
            _ => None,
        }
    }

    pub fn paint(&self, pen: &mut Pen, moved: &Moved) {
        match self {
            Self::Hero(card) => card.paint(pen, moved),
            Self::Boss(bar) => bar.paint(pen, moved),
            Self::Moves(moves) => moves.paint(pen, moved),
            Self::Combo(combo) => combo.paint(pen, moved),
            Self::Clock(clock) => clock.paint(pen, moved),
            Self::Count(count) => count.paint(pen, moved),
            Self::Goals(goals) => goals.paint(pen, moved),
            Self::Radar(radar) => radar.paint(pen, moved),
            Self::Meter(meter) => meter.paint(pen, moved),
            Self::Tip(tip) => tip.paint(pen),
            Self::Drawn(drawn) => (drawn.paint)(pen.world, pen.canvas, pen.size),
            Self::View(_) => {}
        }
    }
}

fn large(text: &str, size: f32, color: Color) -> Words<'_> {
    Words {
        text,
        size,
        color,
        font: Font::Large,
        at: At::Start,
    }
}

fn small(text: &str, size: f32, color: Color) -> Words<'_> {
    Words {
        font: Font::Small,
        ..large(text, size, color)
    }
}

/// A hero: their face, their name, their health, and whatever else they have.
///
/// ```
/// use rndr_motion_ui::{HeroCard, Sign};
///
/// let card = HeroCard::new("Teo").health(0.8).power(0.35).lives(3);
/// # let _ = card.badge(Sign::Shield, 0.5);
/// ```
#[derive(Clone, Debug)]
pub struct HeroCard {
    name: String,
    player: usize,
    color: Option<Color>,
    picture: Option<Picture>,
    sign: Option<Sign>,
    health: Option<f32>,
    power: Option<f32>,
    lives: Option<u32>,
    badges: Vec<(Sign, f32)>,
    down: bool,
}

impl HeroCard {
    /// A card with this name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            player: 0,
            color: None,
            picture: None,
            sign: None,
            health: None,
            power: None,
            lives: None,
            badges: Vec::new(),
            down: false,
        }
    }

    /// The card of a hero in `game`, with their name, their health and the colour of
    /// their player.
    pub fn of(game: &Play, who: ObjectId) -> Self {
        let player = game.heroes().iter().position(|hero| *hero == who);
        let most = game.strength(who).map_or(1.0, |strength| strength.health);
        Self {
            player: player.unwrap_or(0),
            health: Some((game.health(who) / most.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)),
            down: game.is_down(who),
            ..Self::new(game.name_of(who).unwrap_or_default())
        }
    }

    /// How much health is left, from 0 to 1.
    pub fn health(mut self, part: f32) -> Self {
        self.health = Some(part.clamp(0.0, 1.0));
        self
    }

    /// How full a second bar is, from 0 to 1, such as for a special move.
    pub fn power(mut self, part: f32) -> Self {
        self.power = Some(part.clamp(0.0, 1.0));
        self
    }

    /// How many lives are left.
    pub fn lives(mut self, lives: u32) -> Self {
        self.lives = Some(lives);
        self
    }

    /// A picture of their face. Without one there is the first letter of their name.
    pub fn picture(mut self, picture: &Picture) -> Self {
        self.picture = Some(picture.clone());
        self
    }

    /// A sign where their face would be.
    pub fn sign(mut self, sign: impl Into<Sign>) -> Self {
        self.sign = Some(sign.into());
        self
    }

    /// Something that goes on with them for a while, such as being on fire. `left` is
    /// how much of its time is, from 0 to 1.
    pub fn badge(mut self, sign: impl Into<Sign>, left: f32) -> Self {
        self.badges.push((sign.into(), left.clamp(0.0, 1.0)));
        self
    }

    /// Another colour than that of their player.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Whether they are knocked out.
    pub fn down(mut self, down: bool) -> Self {
        self.down = down;
        self
    }

    fn tall(&self) -> f32 {
        if self.badges.is_empty() {
            78.0
        } else {
            112.0
        }
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let color = self.color.unwrap_or_else(|| look.player(self.player));
        let color = if self.down {
            mix(color, look.back.with_alpha(1.0), 0.6)
        } else {
            color
        };
        let health = moved.at(0);
        let left = health.now;
        let is_low = self.health.is_some() && left < LITTLE && !self.down;
        // A hit shakes it.
        let shake = (moved.time * 70.0).sin() * health.hurt * 5.0;
        pen.within([shake, 0.0], [pen.size[0], 78.0], pen.flip, |pen| {
            self.paint_face(pen, color, moved, is_low, health.hurt);
            let ink = if self.down { look.faint } else { look.ink };
            pen.write(large(&self.name, 27.0, ink), 102.0, 14.0);
            if self.down {
                let words = Words {
                    at: At::End,
                    ..large("Down", 20.0, look.low[0])
                };
                pen.write(words, 366.0, 15.0);
            } else if let Some(lives) = self.lives {
                for life in 0..lives.min(5) {
                    pen.sign(
                        Sign::Heart,
                        360.0 - 19.0 * life as f32,
                        15.0,
                        16.0,
                        look.low[0],
                    );
                }
            }
            if self.health.is_some() {
                let colors = if is_low { look.low } else { look.health };
                let flash = health.hurt * 0.8 + health.pop * 0.4;
                let colors = colors.map(|color| mix(color, Color::WHITE, flash));
                pen.bar([84.0, 30.0, 280.0, 23.0], left, health.before, colors);
            }
            if self.power.is_some() {
                let power = moved.at(1);
                let is_full = power.now > 0.995;
                let beat = if is_full {
                    0.5 + 0.5 * (moved.time * 7.0).sin()
                } else {
                    0.0
                };
                let colors = look
                    .power
                    .map(|color| mix(color, look.gold, f32::from(is_full)));
                let colors =
                    colors.map(|color| mix(color, Color::WHITE, beat * 0.5 + power.pop * 0.2));
                pen.bar([84.0, 59.0, 200.0, 12.0], power.now, power.now, colors);
            }
        });
        for (n, (sign, left)) in self.badges.iter().enumerate() {
            let (x, y) = (98.0 + 34.0 * n as f32, 94.0);
            pen.sign(*sign, x, y, 20.0, clear(look.ink, 0.25));
            ring(pen, [x, y], 14.0, 2.5, *left, color);
            pen.sign(*sign, x, y, 15.0, look.ink);
        }
    }

    fn paint_face(&self, pen: &mut Pen, color: Color, moved: &Moved, is_low: bool, hurt: f32) {
        let look = pen.look;
        let place = pen.slab(0.0, 0.0, 74.0, 74.0);
        let beat = if is_low {
            0.5 + 0.5 * (moved.time * 8.0).sin()
        } else {
            0.0
        };
        let edge = mix(color, look.low[1], beat);
        pen.glow(&place, edge, 0.8 + hurt);
        let dark = mix(color, Color::BLACK, 0.72);
        pen.fade(
            place.clone(),
            [mix(color, Color::BLACK, 0.25), dark],
            0.0,
            74.0,
        );
        let lean = if look.shape == HudShape::Slanted {
            8.0
        } else {
            0.0
        };
        let middle = [37.0 + lean, 37.0];
        if let Some(picture) = &self.picture {
            let a = if self.down { 0.35 } else { 1.0 };
            picture.paint(pen, &place, [lean - 9.0, 0.0, 92.0, 74.0], a);
        } else if let Some(sign) = self.sign {
            pen.sign(sign, middle[0], middle[1], 44.0, look.ink);
        } else {
            let first: String = self.name.chars().take(1).collect();
            let words = Words {
                at: At::Middle,
                ..large(&first, 50.0, look.ink)
            };
            pen.write(words, middle[0], middle[1]);
        }
        if hurt > 0.05 {
            pen.fill(place.clone(), clear(look.low[1], hurt * 0.55));
        }
        pen.line(place, edge, 2.5);
    }
}

/// A part of a ring around `at`, from the top.
fn ring(pen: &mut Pen, at: [f32; 2], r: f32, wide: f32, part: f32, color: Color) {
    let steps = (part * 40.0).ceil().max(1.0) as usize;
    let points: Vec<[f32; 2]> = (0..=steps)
        .map(|step| {
            let turn = part * step as f32 / steps as f32 * std::f32::consts::TAU;
            [at[0] + turn.sin() * r, at[1] - turn.cos() * r]
        })
        .collect();
    if part > 0.0 {
        pen.stroke(&points, color, wide);
    }
}

/// The health of someone important, all across.
#[derive(Clone, Debug)]
pub struct BossBar {
    name: String,
    title: String,
    health: f32,
    parts: u32,
}

impl BossBar {
    /// Someone with this name and all of their health.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: String::new(),
            health: 1.0,
            parts: 1,
        }
    }

    /// The bar of an enemy in `game`. `None` once they are beaten.
    pub fn of(game: &Play, who: ObjectId) -> Option<Self> {
        let most = game.strength(who)?.health.max(f32::MIN_POSITIVE);
        let left = game.health(who) / most;
        (left > 0.0).then(|| Self::new(game.name_of(who).unwrap_or_default()).health(left))
    }

    /// Another name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// What they are known for: "Lord of the docks".
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// How much health is left, from 0 to 1.
    pub fn health(mut self, part: f32) -> Self {
        self.health = part.clamp(0.0, 1.0);
        self
    }

    /// Marks that cut the bar into so many parts, such as for a fight that gets harder.
    pub fn parts(mut self, parts: u32) -> Self {
        self.parts = parts.clamp(1, 20);
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let health = moved.at(0);
        let shake = (moved.time * 70.0).sin() * health.hurt * 4.0;
        pen.within([shake, 0.0], pen.size, false, |pen| {
            pen.sign(Sign::Skull, 26.0, 13.0, 24.0, look.foe[0]);
            let wide = pen.write(large(&self.name, 25.0, look.ink), 46.0, 13.0);
            pen.write(small(&self.title, 16.0, look.faint), 58.0 + wide, 15.0);
            let colors = look
                .foe
                .map(|color| mix(color, Color::WHITE, health.hurt * 0.7));
            pen.bar([4.0, 29.0, 626.0, 20.0], health.now, health.before, colors);
            for part in 1..self.parts {
                let x = 4.0 + 626.0 * part as f32 / self.parts as f32;
                let cut = pen.slab(x - 1.5, 30.0, 3.0, 18.0);
                pen.fill(cut, look.back.with_alpha(0.95));
            }
        });
    }
}

const SLOT: f32 = 60.0;

/// What a player can do, each with its key, and how long until they can again.
///
/// ```
/// use rndr_motion_ui::{Moves, Sign, Slot};
///
/// // For the first player, with what `Player::action` calls "kick" and "spin".
/// let moves = Moves::new(0)
///     .slot(Slot::new(Sign::Boot, "kick").waits(1.2, 3.0))
///     .slot(Slot::new(Sign::Spin, "spin"));
/// # let _ = moves;
/// ```
#[derive(Clone, Debug)]
pub struct Moves {
    player: usize,
    slots: Vec<Slot>,
}

impl Moves {
    /// Those of a player, by their number from 0.
    pub fn new(player: usize) -> Self {
        Self {
            player,
            slots: Vec::new(),
        }
    }

    /// Add one.
    pub fn slot(mut self, slot: Slot) -> Self {
        self.slots.push(slot);
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        for (n, slot) in self.slots.iter().enumerate() {
            let place = [n as f32 * (SLOT + 10.0), 0.0];
            let place = if pen.flip {
                [pen.size[0] - place[0] - SLOT - 14.0, 0.0]
            } else {
                place
            };
            let (ready, full) = (moved.at(2 * n), moved.at(2 * n + 1));
            pen.within(place, [SLOT + 14.0, SLOT], pen.flip, |pen| {
                slot.paint(pen, pen.look.player(self.player), ready, full, moved.time);
            });
            // Not mirrored: a key is read as it is.
            pen.within(place, [SLOT + 14.0, SLOT + 26.0], pen.flip, |pen| {
                if !slot.key.is_empty() {
                    pen.key(&slot.key, SLOT / 2.0, SLOT + 12.0, At::Middle, 22.0);
                }
            });
        }
    }
}

/// One of the [`Moves`].
#[derive(Clone, Debug)]
pub struct Slot {
    sign: Sign,
    action: String,
    /// What is on the key.
    key: String,
    waits: f32,
    of: f32,
    left: Option<u32>,
    full: Option<f32>,
}

impl Slot {
    /// A move with this sign. `action` is what it is called in
    /// [`Player::action`](crate::Player::action), and its key shows below.
    pub fn new(sign: impl Into<Sign>, action: impl Into<String>) -> Self {
        Self {
            sign: sign.into(),
            action: action.into(),
            key: String::new(),
            waits: 0.0,
            of: 1.0,
            left: None,
            full: None,
        }
    }

    /// How many seconds it can't be used yet, `of` how many there were.
    pub fn waits(mut self, seconds: f32, of: f32) -> Self {
        self.waits = seconds.max(0.0);
        self.of = of.max(f32::MIN_POSITIVE);
        self
    }

    /// How often it can still be used.
    pub fn left(mut self, count: u32) -> Self {
        self.left = Some(count);
        self
    }

    /// How far it is charged, from 0 to 1. Once it is full, it shines.
    pub fn full(mut self, part: f32) -> Self {
        self.full = Some(part.clamp(0.0, 1.0));
        self
    }

    fn paint(&self, pen: &mut Pen, color: Color, ready: Track, full: Track, time: f32) {
        let look = pen.look;
        let is_ready = self.waits <= 0.0 && self.left != Some(0) && self.full.unwrap_or(1.0) >= 1.0;
        let shines = self.full.is_some() && is_ready;
        let color = if shines { look.gold } else { color };
        let lean = if look.shape == HudShape::Slanted {
            6.6
        } else {
            0.0
        };
        let middle = [SLOT / 2.0 + lean, SLOT / 2.0];
        pen.scaled(middle, 1.0 + ready.pop * 0.12, |pen| {
            pen.back(0.0, 0.0, SLOT, SLOT);
            let place = pen.slab(0.0, 0.0, SLOT, SLOT);
            if is_ready {
                pen.fade(
                    place.clone(),
                    [clear(color, 0.10), clear(color, 0.42)],
                    0.0,
                    SLOT,
                );
            }
            if self.full.is_some() && !is_ready {
                let high = SLOT * full.now;
                let part = pen.slab(0.0, SLOT - high, SLOT, high);
                pen.fill(part, clear(color, 0.38));
            }
            let ink = if is_ready {
                look.ink
            } else {
                clear(look.faint, if self.waits > 0.0 { 0.16 } else { 0.45 })
            };
            pen.sign(self.sign, middle[0], middle[1], 33.0, ink);
            if self.waits > 0.0 {
                let high = SLOT * (self.waits / self.of).min(1.0);
                let part = pen.slab(0.0, 0.0, SLOT, high);
                pen.fill(part, Color::BLACK.with_alpha(0.55));
                let told = if self.waits < 9.95 {
                    format!("{:.1}", self.waits)
                } else {
                    format!("{:.0}", self.waits)
                };
                let words = Words {
                    at: At::Middle,
                    ..large(&told, 25.0, look.ink)
                };
                pen.write(words, middle[0], middle[1]);
            }
            let beat = if shines {
                0.6 + 0.4 * (time * 6.0).sin()
            } else {
                0.0
            };
            if is_ready {
                pen.glow(&place, color, 0.45 + beat);
                pen.line(place.clone(), mix(color, Color::WHITE, beat * 0.5), 2.0);
            }
            if ready.pop > 0.02 {
                pen.fill(place, Color::WHITE.with_alpha(ready.pop * 0.6));
            }
            if let Some(left) = self.left {
                let told = left.to_string();
                let words = Words {
                    at: At::End,
                    ..large(&told, 20.0, look.gold)
                };
                pen.write(words, SLOT - 4.0, SLOT - 11.0);
            }
        });
    }
}

/// How many hits came one after the other. With less than two there is nothing to see.
#[derive(Clone, Debug)]
pub struct Combo {
    hits: u32,
    left: Option<f32>,
    cheer: Option<String>,
}

impl Combo {
    /// So many hits.
    pub fn new(hits: u32) -> Self {
        Self {
            hits,
            left: None,
            cheer: None,
        }
    }

    /// How much of the time for the next hit is left, from 0 to 1.
    pub fn left(mut self, part: f32) -> Self {
        self.left = Some(part.clamp(0.0, 1.0));
        self
    }

    /// Other words than "Nice", "Great" and so on, which come with more hits.
    pub fn cheers(mut self, words: impl Into<String>) -> Self {
        self.cheer = Some(words.into());
        self
    }

    fn cheer(&self) -> &str {
        match (&self.cheer, self.hits) {
            (Some(cheer), _) => cheer,
            (None, 0..5) => "",
            (None, 5..10) => "Nice",
            (None, 10..20) => "Great",
            (None, 20..40) => "Amazing",
            (None, _) => "Unstoppable",
        }
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        if self.hits < 2 {
            return;
        }
        let look = pen.look;
        let hits = moved.at(0);
        // It gets hotter and hotter.
        let heat = self.hits as f32 / 20.0;
        let color = if heat < 0.5 {
            mix(look.ink, look.gold, heat * 2.0)
        } else {
            mix(look.gold, look.low[1], heat * 2.0 - 1.0)
        };
        let told = self.hits.to_string();
        let number = large(&told, 88.0, color);
        let wide = pen.wide(&number);
        pen.scaled([wide / 2.0 + 8.0, 46.0], 1.0 + hits.pop * 0.35, |pen| {
            pen.write(number, 8.0, 46.0);
        });
        pen.write(large("Hits", 34.0, look.ink), 18.0 + wide, 62.0);
        if let Some(left) = self.left {
            pen.bar([8.0, 88.0, 190.0, 8.0], left, left, [look.gold, color]);
        }
        pen.scaled([60.0, 112.0], 1.0 + hits.pop * 0.2, |pen| {
            pen.write(large(self.cheer(), 26.0, look.gold), 6.0, 113.0);
        });
    }
}

/// The time that is left, in large numbers. The last ten seconds are red.
#[derive(Clone, Debug)]
pub struct Clock {
    seconds: f32,
    name: String,
}

impl Clock {
    /// So many seconds.
    pub fn new(seconds: f32) -> Self {
        Self {
            seconds: seconds.max(0.0),
            name: String::new(),
        }
    }

    /// Something above it, such as "Round 2".
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let mut top = 0.0;
        let middle = pen.size[0] / 2.0;
        if !self.name.is_empty() {
            let words = Words {
                at: At::Middle,
                ..large(&self.name, 21.0, look.gold)
            };
            pen.write(words, middle, 11.0);
            top = 24.0;
        }
        let is_late = self.seconds <= 10.0;
        let color = if is_late { look.low[0] } else { look.ink };
        pen.within([0.0, top], [pen.size[0], 62.0], false, |pen| {
            let lean = if look.shape == HudShape::Slanted {
                6.8
            } else {
                0.0
            };
            pen.back(16.0 - lean, 0.0, 116.0, 62.0);
            let edge = pen.slab(16.0 - lean, 0.0, 116.0, 62.0);
            pen.glow(
                &edge,
                color,
                if is_late {
                    0.5 + moved.at(0).hurt
                } else {
                    0.25
                },
            );
            let whole = self.seconds.ceil() as u32;
            let told = if whole < 100 {
                format!("{whole}")
            } else {
                format!("{}:{:02}", whole / 60, whole % 60)
            };
            let size = if whole < 100 { 58.0 } else { 44.0 };
            let beat = if is_late {
                moved.at(0).hurt * 0.18
            } else {
                0.0
            };
            pen.scaled([middle, 31.0], 1.0 + beat, |pen| {
                let words = Words {
                    at: At::Middle,
                    ..large(&told, size, color)
                };
                pen.write(words, middle, 31.0);
            });
        });
    }
}

/// A number or a word with a name or a sign, which jumps when it changes. Several in the
/// same place are beside each other.
#[derive(Clone, Debug)]
pub struct Count {
    sign: Option<Sign>,
    name: String,
    value: String,
}

impl Count {
    pub(super) fn is_named(&self, name: &str) -> bool {
        self.name == name
    }

    /// With a sign: `Count::new(Sign::Coin, 12)`.
    pub fn new(sign: impl Into<Sign>, value: impl ToString) -> Self {
        Self {
            sign: Some(sign.into()),
            name: String::new(),
            value: value.to_string(),
        }
    }

    /// With a name: `Count::named("Wave", 3)`.
    pub fn named(name: impl Into<String>, value: impl ToString) -> Self {
        Self {
            sign: None,
            name: name.into(),
            value: value.to_string(),
        }
    }

    /// A sign before its name.
    pub fn sign(mut self, sign: impl Into<Sign>) -> Self {
        self.sign = Some(sign.into());
        self
    }

    /// The first number in it, or something else that changes when it does.
    fn number(&self) -> f32 {
        let digits = |c: char| c.is_ascii_digit();
        let first = self.value.trim_start_matches(|c| !digits(c));
        let end = first.find(|c| !digits(c)).unwrap_or(first.len());
        let number = first[..end].parse();
        // A clock isn't something that happens.
        let is_time = self.value.contains(':');
        number.ok().filter(|_| !is_time).unwrap_or(0.0)
    }

    fn words<'a>(&'a self, pen: &Pen) -> [Words<'a>; 2] {
        [
            small(&self.name, 17.0, pen.look.faint),
            large(&self.value, 23.0, pen.look.ink),
        ]
    }

    fn wide(&self, pen: &Pen) -> f32 {
        let [name, value] = self.words(pen);
        let mut wide = 32.0 + pen.wide(&value);
        if self.sign.is_some() {
            wide += 26.0;
        }
        if !self.name.is_empty() {
            wide += pen.wide(&name) + if self.value.is_empty() { 0.0 } else { 9.0 };
        }
        wide.ceil()
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let lean = if look.shape == HudShape::Slanted {
            7.9
        } else {
            0.0
        };
        pen.back(0.0, 0.0, pen.size[0] - lean, 36.0);
        let changed = moved.at(0);
        let changed = changed.pop.max(changed.hurt);
        let [name, value] = self.words(pen);
        // It is read from left to right on both sides.
        let mut x = 16.0;
        let flip = std::mem::replace(&mut pen.flip, false);
        if let Some(sign) = self.sign {
            pen.sign(sign, x + 9.0, 18.0, 19.0, look.gold);
            x += 26.0;
        }
        if !self.name.is_empty() {
            x += pen.write(name, x, 18.0) + 9.0;
        }
        let about = [x + pen.wide(&value) / 2.0, 18.0];
        let color = mix(value.color, look.gold, changed);
        pen.scaled(about, 1.0 + changed * 0.35, |pen| {
            pen.write(Words { color, ..value }, x, 18.0);
        });
        pen.flip = flip;
    }
}

/// What there is to do.
///
/// ```
/// use rndr_motion_ui::Goals;
///
/// let goals = Goals::new("Save Nix")
///     .goal("Find the key", true)
///     .count("Beat the guards", 2, 5);
/// # let _ = goals;
/// ```
#[derive(Clone, Debug)]
pub struct Goals {
    title: String,
    all: Vec<Goal>,
}

#[derive(Clone, Debug)]
struct Goal {
    words: String,
    done: u32,
    of: u32,
}

impl Goal {
    fn part(&self) -> f32 {
        self.done as f32 / self.of as f32
    }
}

impl Goals {
    /// A list with this title.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            all: Vec::new(),
        }
    }

    /// Something to do, and whether it is done.
    pub fn goal(self, words: impl Into<String>, done: bool) -> Self {
        self.count(words, u32::from(done), 1)
    }

    /// Something to do several times.
    pub fn count(mut self, words: impl Into<String>, done: u32, of: u32) -> Self {
        let of = of.max(1);
        self.all.push(Goal {
            words: words.into(),
            done: done.min(of),
            of,
        });
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        pen.write(large(&self.title, 23.0, look.gold), 4.0, 14.0);
        let line = pen.rect(4.0, 30.0, 270.0, 2.0);
        pen.fill(Path::round_rect(line, 1.0), clear(look.gold, 0.6));
        for (n, goal) in self.all.iter().enumerate() {
            let y = 50.0 + 28.0 * n as f32;
            let is_done = goal.done == goal.of;
            let new = moved.at(n).pop;
            let color = if is_done { look.health[0] } else { look.ink };
            pen.scaled([14.0, y], 1.0 + new * 0.6, |pen| {
                if is_done {
                    pen.stroke(&[[8.0, y], [12.5, y + 5.0], [21.0, y - 6.0]], color, 3.5);
                } else {
                    let points = [[14.0, y - 6.0], [20.0, y], [14.0, y + 6.0], [8.0, y]];
                    let points = [points[0], points[1], points[2], points[3], points[0]];
                    pen.stroke(&points, look.gold, 2.0);
                }
            });
            let color = mix(if is_done { look.faint } else { look.ink }, look.gold, new);
            let mut x = 32.0;
            x += pen.write(small(&goal.words, 17.0, color), x, y) + 10.0;
            if goal.of > 1 {
                let told = format!("{}/{}", goal.done, goal.of);
                pen.write(large(&told, 18.0, color), x, y);
            }
        }
    }
}

/// A small map around a place, with what is there. Up on it is where the camera looks.
#[derive(Clone, Debug)]
pub struct Radar {
    middle: Vec3,
    /// How far the camera is turned.
    yaw: f32,
    far: f32,
    dots: Vec<Dot>,
}

#[derive(Clone, Copy, Debug)]
struct Dot {
    at: Vec3,
    kind: DotKind,
}

#[derive(Clone, Copy, Debug)]
enum DotKind {
    Player(usize),
    Foe,
    Sign(Sign, Option<Color>),
}

impl Radar {
    /// Around the heroes of `game`, with them and all enemies on it. `far` is how far it
    /// is to its edge.
    pub fn around(game: &Play, far: f32) -> Self {
        let heroes = game.heroes();
        let places: Vec<Vec3> = heroes
            .iter()
            .filter_map(|hero| game.feet_of(*hero))
            .collect();
        let middle = places.iter().sum::<Vec3>() / places.len().max(1) as f32;
        let enemies = game.enemies().into_iter();
        let foes = enemies.filter_map(|enemy| game.feet_of(enemy));
        let foes = foes.map(|at| Dot {
            at,
            kind: DotKind::Foe,
        });
        let players = places.iter().enumerate();
        let players = players.map(|(n, at)| Dot {
            at: *at,
            kind: DotKind::Player(n),
        });
        Self {
            middle,
            yaw: game.camera().yaw,
            far: far.max(0.1),
            dots: foes.chain(players).collect(),
        }
    }

    /// Something else on it. It stays on the edge when it is further away.
    pub fn sign(mut self, sign: impl Into<Sign>, at: Vec3) -> Self {
        let kind = DotKind::Sign(sign.into(), None);
        self.dots.push(Dot { at, kind });
        self
    }

    /// The same, in a colour.
    pub fn colored(mut self, sign: impl Into<Sign>, at: Vec3, color: Color) -> Self {
        let kind = DotKind::Sign(sign.into(), Some(color));
        self.dots.push(Dot { at, kind });
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let middle = pen.size[0] / 2.0;
        let r = middle - 6.0;
        let whole = |r: f32| Path::ellipse([middle; 2], [r; 2]);
        pen.fade(
            whole(r),
            [mix(look.back, look.power[1], 0.18), look.back],
            0.0,
            2.0 * middle,
        );
        for part in [0.36, 0.7] {
            pen.line(whole(r * part), clear(look.edge, 0.55), 1.0);
        }
        // What goes around it now and then.
        let wave = (moved.time * 0.45).fract();
        pen.line(
            whole(r * wave.max(0.02)),
            clear(look.power[0], (1.0 - wave) * 0.5),
            1.5,
        );
        pen.glow(&whole(r), look.power[1], 0.6);
        pen.line(whole(r), mix(look.edge, look.ink, 0.3), 2.0);
        let (sin, cos) = self.yaw.sin_cos();
        for Dot { at, kind } in &self.dots {
            let to = *at - self.middle;
            let to = Vec2::new(to.x * cos - to.z * sin, to.x * sin + to.z * cos) / self.far;
            let is_near = to.length() <= 1.0;
            let to = to.clamp_length_max(1.0) * (r - 9.0);
            let (x, y) = (middle + to.x, middle + to.y);
            match kind {
                DotKind::Player(n) => {
                    let color = look.player(*n);
                    pen.fill(Path::ellipse([x, y], [7.5; 2]), Color::WHITE);
                    pen.fill(Path::ellipse([x, y], [5.5; 2]), color);
                }
                DotKind::Foe if is_near => {
                    let dot = Path::ellipse([x, y], [4.5; 2]);
                    pen.glow(&dot, look.foe[1], 0.8);
                    pen.fill(dot, look.foe[0]);
                }
                DotKind::Foe => pen.fill(Path::ellipse([x, y], [2.5; 2]), clear(look.foe[0], 0.7)),
                DotKind::Sign(sign, color) => {
                    pen.sign(*sign, x, y, 17.0, color.unwrap_or(look.gold));
                }
            }
        }
    }
}

/// A bar with a name, for anything that fills up or runs out.
#[derive(Clone, Debug)]
pub struct Meter {
    name: String,
    sign: Option<Sign>,
    full: f32,
    colors: Option<Color>,
}

impl Meter {
    /// A bar that is `full` from 0 to 1.
    pub fn new(name: impl Into<String>, full: f32) -> Self {
        Self {
            name: name.into(),
            sign: None,
            full: full.clamp(0.0, 1.0),
            colors: None,
        }
    }

    /// A sign before its name.
    pub fn sign(mut self, sign: impl Into<Sign>) -> Self {
        self.sign = Some(sign.into());
        self
    }

    /// A colour of its own.
    pub fn color(mut self, color: Color) -> Self {
        self.colors = Some(color);
        self
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let colors = self
            .colors
            .map(|color| [mix(color, Color::WHITE, 0.3), color]);
        let mut x = 8.0;
        if let Some(sign) = self.sign {
            pen.sign(sign, x + 9.0, 11.0, 18.0, colors.unwrap_or(look.power)[0]);
            x += 26.0;
        }
        pen.write(large(&self.name, 19.0, look.ink), x, 11.0);
        let full = moved.at(0);
        let colors = colors.unwrap_or(look.power);
        let colors = colors.map(|color| mix(color, Color::WHITE, full.hurt.max(full.pop) * 0.4));
        pen.bar([2.0, 24.0, 228.0, 14.0], full.now, full.before, colors);
    }
}

/// A key and what it does here: **E** Open the door.
#[derive(Clone, Debug)]
pub struct KeyTip {
    action: String,
    player: usize,
    key: String,
    words: String,
}

impl KeyTip {
    /// The key of an [action](crate::Player::action), for the first player.
    pub fn new(action: impl Into<String>, words: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            player: 0,
            key: String::new(),
            words: words.into(),
        }
    }

    /// For another player, by their number from 0.
    pub fn player(mut self, player: usize) -> Self {
        self.player = player;
        self
    }

    fn words(&self, pen: &Pen) -> [Words<'_>; 2] {
        [
            small(&self.key, 18.0, pen.look.ink),
            large(&self.words, 21.0, pen.look.ink),
        ]
    }

    fn wide(&self, pen: &Pen) -> f32 {
        let [key, words] = self.words(pen);
        let key = (pen.wide(&key) + 14.0).max(27.0);
        (key + pen.wide(&words) + 50.0).ceil()
    }

    fn paint(&self, pen: &mut Pen) {
        let lean = if pen.look.shape == HudShape::Slanted {
            8.8
        } else {
            0.0
        };
        pen.back(0.0, 0.0, pen.size[0] - lean, 40.0);
        let flip = std::mem::replace(&mut pen.flip, false);
        let wide = pen.key(&self.key, 18.0, 19.0, At::Start, 27.0);
        let [_, words] = self.words(pen);
        pen.write(words, 28.0 + wide, 20.0);
        pen.flip = flip;
    }
}

type Paints = Rc<dyn Fn(&World, &mut Canvas, [f32; 2])>;

/// Something painted by hand, for what none of the parts can do.
///
/// ```
/// use rndr_core::Color;
/// use rndr_motion_ui::Drawn;
/// use rndr_paint::{FillRule, Path};
///
/// let moon = Drawn::new([80.0, 80.0], |_, canvas, [wide, high]| {
///     let round = Path::ellipse([wide / 2.0, high / 2.0], [30.0, 30.0]);
///     canvas.fill(round, Color::WHITE, FillRule::NonZero);
/// });
/// # let _ = moon;
/// ```
#[derive(Clone)]
pub struct Drawn {
    size: [f32; 2],
    paint: Paints,
}

impl Drawn {
    /// Something of this `size`. `paint` gets the size too, and starts at the top left.
    pub fn new(size: [f32; 2], paint: impl Fn(&World, &mut Canvas, [f32; 2]) + 'static) -> Self {
        Self {
            size,
            paint: Rc::new(paint),
        }
    }
}
