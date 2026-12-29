//! Parts for games in which one aims.

use rndr_core::Color;
use rndr_motion::{NewsItem as Item, Play};
use rndr_paint::Path;

use super::live::Moved;
use super::look::HudShape;
use super::parts::Part;
use super::pen::{clear, large, mix, small, Pen};
use super::sign::Sign;
use crate::style::hud::SHADE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Cross,
    Dot,
    Ring,
    Scope,
}

/// What is in the middle of the picture to aim with, for [`Hud::aim`](super::Hud::aim).
///
/// ```
/// use rndr_motion_ui::Crosshair;
///
/// // Wide while one runs, and in another colour over an enemy.
/// let (runs, on_someone) = (true, false);
/// let aim = Crosshair::cross().spread(if runs { 0.6 } else { 0.1 }).on(on_someone);
/// # let _ = aim;
/// ```
#[derive(Clone, Debug)]
pub struct Crosshair {
    shape: Shape,
    pub(super) spread: f32,
    on: bool,
    color: Option<Color>,
    full: Option<f32>,
}

impl Crosshair {
    fn new(shape: Shape) -> Self {
        Self {
            shape,
            spread: 0.0,
            on: false,
            color: None,
            full: None,
        }
    }

    /// Four lines around a dot.
    pub fn cross() -> Self {
        Self::new(Shape::Cross)
    }

    /// Only a dot, for a game that isn't about aiming.
    pub fn dot() -> Self {
        Self::new(Shape::Dot)
    }

    /// A ring around a dot, for something that hits all around, or a bow.
    pub fn ring() -> Self {
        Self::new(Shape::Ring)
    }

    /// The view through a scope, with nothing around it.
    pub fn scope() -> Self {
        Self::new(Shape::Scope)
    }

    /// How far apart its lines are, from 0 to 1.
    pub fn spread(mut self, much: f32) -> Self {
        self.spread = much.clamp(0.0, 1.0);
        self
    }

    /// Whether there is someone to hit, as [`Play::aimed_at`] says.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// A colour of its own.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// A ring around it that is full from 0 to 1, such as for a bow that is drawn or a
    /// weapon that is loaded.
    pub fn fills(mut self, part: f32) -> Self {
        self.full = Some(part.clamp(0.0, 1.0));
        self
    }

    pub(super) fn paint(&self, pen: &mut Pen, spread: f32) {
        let look = pen.look;
        let middle = pen.size.map(|side| side / 2.0);
        let [x, y] = middle;
        let color = self.color.unwrap_or(look.ink);
        let color = if self.on { look.foe[0] } else { color };
        let shade = clear(SHADE, 0.55);
        let mut line = |points: [[f32; 2]; 2], wide: f32| {
            pen.stroke(&points, shade, wide + 2.0);
            pen.stroke(&points, color, wide);
        };
        match self.shape {
            Shape::Cross => {
                let near = 7.0 + spread * 26.0;
                for [across, down] in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
                    let on = |far: f32| [x + across * far, y + down * far];
                    line([on(near), on(near + 11.0)], 2.4);
                }
            }
            Shape::Ring => {
                let r = 17.0 + spread * 24.0;
                pen.arc(middle, r, 4.0, [0.0, 1.0], shade);
                pen.arc(middle, r, 2.2, [0.0, 1.0], color);
            }
            Shape::Dot => {}
            Shape::Scope => paint_scope(pen, color),
        }
        if self.shape != Shape::Scope {
            pen.fill(Path::ellipse(middle, [3.0; 2]), shade);
            pen.fill(Path::ellipse(middle, [2.0; 2]), color);
        }
        if let Some(full) = self.full {
            pen.arc(middle, 30.0, 6.0, [0.0, 1.0], clear(SHADE, 0.45));
            pen.ring(middle, 30.0, 3.5, full, look.gold);
        }
    }
}

fn paint_scope(pen: &mut Pen, color: Color) {
    let [wide, high] = pen.size;
    let [x, y] = [wide / 2.0, high / 2.0];
    let r = high * 0.42;
    // A ring that is wide enough for all of the rest.
    let far = wide.hypot(high) / 2.0;
    let dark = far - r;
    pen.arc([x, y], r + dark / 2.0, dark, [0.0, 1.0], SHADE);
    for (wide, a) in [(26.0, 0.35), (14.0, 0.45)] {
        pen.arc([x, y], r - wide / 2.0, wide, [0.0, 1.0], clear(SHADE, a));
    }
    pen.arc([x, y], r, 2.0, [0.0, 1.0], clear(color, 0.4));
    let faint = clear(color, 0.85);
    for [across, down] in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
        let on = |far: f32, side: f32| {
            [
                x + across * far + down * side,
                y + down * far + across * side,
            ]
        };
        pen.stroke(&[on(10.0, 0.0), on(r * 0.62, 0.0)], faint, 1.2);
        pen.stroke(&[on(r * 0.62, 0.0), on(r - 6.0, 0.0)], faint, 4.0);
        for step in 1..5 {
            let far = r * 0.12 * step as f32;
            pen.stroke(&[on(far, -4.0), on(far, 4.0)], faint, 1.2);
        }
    }
    pen.fill(Path::ellipse([x, y], [2.2; 2]), pen.look.foe[0]);
}

/// Four short lines over whoever was just hit, which are red for the last hit.
pub(super) fn paint_struck(pen: &mut Pen, age: f32, is_last: bool) {
    let long = if is_last { 0.45 } else { 0.25 };
    let gone = (age / long).min(1.0);
    if gone >= 1.0 {
        return;
    }
    let look = pen.look;
    let [x, y] = pen.size.map(|side| side / 2.0);
    let color = if is_last { look.foe[0] } else { look.ink };
    let near = 9.0 + gone * if is_last { 12.0 } else { 6.0 };
    let long = if is_last { 14.0 } else { 9.0 };
    for [across, down] in [[1.0, 1.0], [-1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]] {
        let on = |far: f32| [x + across * far, y + down * far];
        let line = [on(near), on(near + long)];
        pen.stroke(&line, clear(SHADE, 0.5 * (1.0 - gone)), 5.0);
        pen.stroke(&line, clear(color, 1.0 - gone), 3.0);
    }
}

/// Where something bad comes from: `turn` is how far to the right that is, in turns.
pub(super) fn paint_danger(pen: &mut Pen, turn: f32, much: f32) {
    let look = pen.look;
    let middle = pen.size.map(|side| side / 2.0);
    let r = pen.size[1] * 0.2;
    let half = 0.075;
    for (wide, a) in [(26.0, 0.14), (16.0, 0.25), (7.0, 0.95)] {
        // Thinner at its ends.
        let half = half * (1.0 - wide / 200.0);
        let color = clear(look.low[1], a * much);
        pen.arc(middle, r, wide, [turn - half, turn + half], color);
    }
}

/// What is left in a weapon, and for it.
///
/// ```
/// use rndr_motion_ui::{Ammo, Sign};
///
/// let ammo = Ammo::new(24, 30).spare(90).name("Rifle");
/// # let _ = ammo;
/// ```
#[derive(Clone, Debug)]
pub struct Ammo {
    now: u32,
    of: u32,
    spare: Option<u32>,
    name: String,
    loads: Option<f32>,
}

impl Ammo {
    /// So many shots `of` those that go in it.
    pub fn new(now: u32, of: u32) -> Self {
        Self {
            now,
            of: of.max(1),
            spare: None,
            name: String::new(),
            loads: None,
        }
    }

    /// How many there are besides those.
    pub fn spare(mut self, count: u32) -> Self {
        self.spare = Some(count);
        self
    }

    /// What it is.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// How far it is loaded again, from 0 to 1, while it is.
    pub fn loads(mut self, part: f32) -> Self {
        self.loads = Some(part.clamp(0.0, 1.0));
        self
    }
}

impl Part for Ammo {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [270.0, 112.0]
    }

    fn values(&self) -> Vec<f32> {
        vec![self.now as f32]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let shot = moved.at(0);
        let is_low = self.now * 4 <= self.of;
        let color = if is_low { look.low[0] } else { look.ink };
        pen.write(small(&self.name, 18.0, look.faint), 6.0, 9.0);
        let now = self.now.to_string();
        let spare = self.spare.map(|spare| spare.to_string());
        // It is read from left to right on both sides.
        let number = large(&now, 68.0, color);
        let rest = large(spare.as_deref().unwrap_or(""), 30.0, look.faint);
        let wide = [pen.wide(&number), pen.wide(&rest)];
        let flip = std::mem::replace(&mut pen.flip, false);
        let gap = if spare.is_some() { 26.0 } else { 0.0 };
        let mut x = if flip {
            pen.size[0] - 6.0 - wide[0] - wide[1] - gap
        } else {
            6.0
        };
        let about = [x + wide[0] / 2.0, 57.0];
        pen.scaled(about, 1.0 - shot.hurt * 0.07 + shot.pop * 0.15, |pen| {
            pen.write(number, x, 57.0);
        });
        x += wide[0] + 8.0;
        if spare.is_some() {
            let line = [[x + 9.0, 47.0], [x + 1.0, 79.0]];
            pen.stroke(&line, look.faint, 2.5);
            pen.write(rest, x + 18.0, 69.0);
        }
        pen.flip = flip;
        if let Some(part) = self.loads {
            pen.bar([6.0, 94.0, 220.0, 10.0], part, part, [look.gold; 2]);
        } else if self.of <= 40 {
            // One for each.
            let step = (220.0 / self.of as f32).min(12.0);
            for n in 0..self.of {
                let is_left = n < self.now;
                let shot = pen.slab(6.0 + step * n as f32, 93.0, (step - 2.5).max(1.5), 11.0);
                pen.fill(shot, clear(color, if is_left { 0.95 } else { 0.18 }));
            }
        } else {
            let part = self.now as f32 / self.of as f32;
            pen.bar([6.0, 94.0, 220.0, 10.0], part, part, [color; 2]);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.name]
    }

    fn told(&self) -> String {
        format!("{} {} of {}", self.name, self.now, self.of)
    }
}

/// What happened a moment ago, one below the other: who was beaten, what was found, what
/// there is to do now. It shows what [`Play::add_news`] adds, and each goes away by itself.
///
/// ```no_run
/// use rndr_motion_ui::{HudSpot, News, Player, Sign};
/// # let player: Player = todo!();
/// // Somewhere in a rule: game.add_news("found", "A rusty key");
/// player.hud(|game, hud| {
///     hud.put(HudSpot::TopRight, News::of(game).sign("found", Sign::Key));
/// });
/// ```
#[derive(Clone, Debug)]
pub struct News {
    items: Vec<Item>,
    now: f32,
    signs: Vec<(String, Sign)>,
}

/// How many show at most, for how long, and how long they take to go.
const MOST: usize = 5;
const SHOWS: f32 = 4.5;
const GOES: f32 = 0.4;

impl News {
    /// Those of a game.
    pub fn of(game: &Play) -> Self {
        let now = game.score().seconds;
        let news = game.news().iter();
        let lately = news.filter(|item| now - item.at < SHOWS + GOES);
        let mut items: Vec<Item> = lately.cloned().collect();
        items.drain(..items.len().saturating_sub(MOST));
        Self {
            items,
            now,
            signs: Vec::new(),
        }
    }

    /// Have a sign with those of a kind.
    pub fn sign(mut self, kind: impl Into<String>, sign: impl Into<Sign>) -> Self {
        self.signs.push((kind.into(), sign.into()));
        self
    }
}

impl Part for News {
    fn size(&self, _: &Pen) -> [f32; 2] {
        if self.items.is_empty() {
            return [0.0; 2];
        }
        [340.0, 38.0 * self.items.len() as f32 - 6.0]
    }

    fn paint(&self, pen: &mut Pen, _: &Moved) {
        let look = pen.look;
        let lean = if look.shape == HudShape::Slanted {
            7.1
        } else {
            0.0
        };
        for (n, item) in self.items.iter().enumerate() {
            let age = self.now - item.at;
            let come = 1.0 - (1.0 - (age / 0.25).clamp(0.0, 1.0)).powi(3);
            let gone = ((age - SHOWS) / GOES).clamp(0.0, 1.0);
            let sign = self.signs.iter().find(|(kind, _)| *kind == item.kind);
            let start = if sign.is_some() { 38.0 } else { 14.0 };
            let words = small(&item.words, 18.0, clear(look.ink, 1.0 - gone));
            let wide = start + pen.wide(&words) + 18.0;
            let away = (1.0 - come + gone) * (wide + 30.0);
            let at = [if pen.flip { away } else { -away }, 38.0 * n as f32];
            pen.within(at, [pen.size[0], 32.0], pen.flip, |pen| {
                // New ones shine.
                let shine = (1.0 - age / 0.8).clamp(0.0, 1.0);
                pen.back(0.0, 0.0, wide, 32.0);
                let edge = pen.slab(0.0, 0.0, wide, 32.0);
                pen.fill(edge.clone(), clear(look.gold, shine * 0.35));
                pen.line(edge, mix(look.edge, look.gold, shine), 1.0);
                if let Some((_, sign)) = sign {
                    pen.sign(*sign, 21.0 + lean, 16.0, 18.0, look.gold);
                }
                pen.write(words, start + lean, 16.0);
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        self.items.iter().map(|item| item.words.as_str()).collect()
    }

    fn told(&self) -> String {
        let all: Vec<&str> = self.items.iter().map(|item| item.words.as_str()).collect();
        all.join("; ")
    }
}
