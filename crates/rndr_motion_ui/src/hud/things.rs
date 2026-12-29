//! Parts for what one has, how far one is and who is ahead.

use rndr_core::Color;
use rndr_paint::Path;

use super::live::Moved;
use super::look::HudShape;
use super::parts::{percent, Part};
use super::pen::{clear, large, mix, small, At, Pen, Words};
use super::picture::Picture;
use super::sign::Sign;

/// Something in a [`Bag`].
#[derive(Clone, Debug)]
pub struct BagItem {
    name: String,
    face: Face,
    count: u32,
    color: Option<Color>,
}

#[derive(Clone, Debug)]
enum Face {
    Sign(Sign),
    Picture(Picture),
}

impl BagItem {
    /// One of these, with a sign.
    pub fn new(name: impl Into<String>, sign: impl Into<Sign>) -> Self {
        Self::with(name, Face::Sign(sign.into()))
    }

    /// One of these, with a picture.
    pub fn pictured(name: impl Into<String>, picture: &Picture) -> Self {
        Self::with(name, Face::Picture(picture.clone()))
    }

    fn with(name: impl Into<String>, face: Face) -> Self {
        Self {
            name: name.into(),
            face,
            count: 1,
            color: None,
        }
    }

    /// How many there are.
    pub fn count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }

    /// A colour for its place, such as for how rare it is.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

/// What someone has with them: a row along the bottom, or a whole bag with several rows.
///
/// ```
/// use rndr_motion_ui::{Bag, BagItem, Sign};
///
/// let belt = Bag::new(5)
///     .item(BagItem::new("Potion", Sign::Potion).count(3))
///     .item(BagItem::new("Rusty key", Sign::Key))
///     .chosen(1);
/// # let _ = belt;
/// ```
#[derive(Clone, Debug)]
pub struct Bag {
    places: usize,
    across: usize,
    name: String,
    items: Vec<BagItem>,
    chosen: Option<usize>,
}

const PLACE: f32 = 60.0;
const APART: f32 = 8.0;

impl Bag {
    /// With room for so many things, beside each other.
    pub fn new(places: usize) -> Self {
        Self {
            places,
            across: places.max(1),
            name: String::new(),
            items: Vec::new(),
            chosen: None,
        }
    }

    /// Start a new row after so many.
    pub fn across(mut self, count: usize) -> Self {
        self.across = count.max(1);
        self
    }

    /// What is written above it.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Put something in the next place.
    pub fn item(mut self, item: BagItem) -> Self {
        self.items.push(item);
        self
    }

    /// Which place is chosen, from 0. What is there is named below.
    pub fn chosen(mut self, at: usize) -> Self {
        self.chosen = Some(at);
        self
    }

    fn places(&self) -> usize {
        self.places.max(self.items.len())
    }

    fn above(&self) -> f32 {
        if self.name.is_empty() {
            0.0
        } else {
            40.0
        }
    }

    fn named(&self) -> &str {
        let item = self.chosen.and_then(|at| self.items.get(at));
        item.map_or("", |item| &item.name)
    }
}

impl Part for Bag {
    fn size(&self, _: &Pen) -> [f32; 2] {
        let long = |count: usize| (count as f32 * (PLACE + APART) - APART).max(0.0);
        let below = if self.chosen.is_some() { 32.0 } else { 0.0 };
        [
            long(self.across.min(self.places())) + 14.0,
            self.above() + long(self.places().div_ceil(self.across)) + below,
        ]
    }

    fn values(&self) -> Vec<f32> {
        let count = |at: usize| self.items.get(at).map_or(0, |item| item.count) as f32;
        (0..self.places()).map(count).collect()
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // The first one is at the left everywhere.
        pen.flip = false;
        let look = pen.look;
        if !self.name.is_empty() {
            pen.write(large(&self.name, 23.0, look.gold), 4.0, 14.0);
        }
        let lean = if look.shape == HudShape::Slanted {
            6.6
        } else {
            0.0
        };
        for at in 0..self.places() {
            let x = (at % self.across) as f32 * (PLACE + APART);
            let y = self.above() + (at / self.across) as f32 * (PLACE + APART);
            let is_chosen = self.chosen == Some(at);
            let new = moved.at(at).pop;
            pen.within([x, y], [PLACE + 14.0, PLACE], false, |pen| {
                let middle = [PLACE / 2.0 + lean, PLACE / 2.0];
                let grown = 1.0 + new * 0.18 + if is_chosen { 0.06 } else { 0.0 };
                pen.scaled(middle, grown, |pen| {
                    pen.back(0.0, 0.0, PLACE, PLACE);
                    let place = pen.slab(0.0, 0.0, PLACE, PLACE);
                    if let Some(item) = self.items.get(at) {
                        paint_item(pen, item, middle);
                    }
                    if is_chosen {
                        pen.glow(&place, look.gold, 0.8);
                        pen.line(place.clone(), look.gold, 2.5);
                    }
                    pen.fill(place, clear(look.gold, new * 0.5));
                });
            });
        }
        let named = Words {
            at: At::Middle,
            ..large(self.named(), 20.0, look.ink)
        };
        pen.write(named, (pen.size[0] - 14.0) / 2.0, pen.size[1] - 11.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.name, self.named()]
    }

    fn told(&self) -> String {
        let all = self.items.iter().map(|item| match item.count {
            1 => item.name.clone(),
            count => format!("{count} {}", item.name),
        });
        format!("{} {}", self.name, all.collect::<Vec<_>>().join(", "))
    }

    fn pictures(&self) -> Vec<&Picture> {
        let faces = self.items.iter().filter_map(|item| match &item.face {
            Face::Picture(picture) => Some(picture),
            Face::Sign(_) => None,
        });
        faces.collect()
    }
}

fn paint_item(pen: &mut Pen, item: &BagItem, middle: [f32; 2]) {
    let look = pen.look;
    let place = pen.slab(0.0, 0.0, PLACE, PLACE);
    let has = item.count > 0;
    if let Some(color) = item.color.filter(|_| has) {
        let colors = [clear(color, 0.12), clear(color, 0.55)];
        pen.fade(place.clone(), colors, 0.0, PLACE);
        pen.line(place.clone(), color, 1.5);
    }
    let a = if has { 1.0 } else { 0.25 };
    match &item.face {
        Face::Sign(sign) => pen.sign(*sign, middle[0], middle[1], 34.0, clear(look.ink, a)),
        Face::Picture(picture) => {
            picture.paint(pen, &place, [0.0, 0.0, PLACE + 13.0, PLACE], a);
        }
    }
    if item.count != 1 {
        let told = item.count.to_string();
        let count = Words {
            at: At::End,
            ..large(&told, 20.0, look.gold)
        };
        pen.write(count, PLACE - 4.0, PLACE - 11.0);
    }
}

/// Which level someone is, and how far it is to the next one.
///
/// ```
/// use rndr_motion_ui::Rank;
///
/// let rank = Rank::new(7, 0.6).name("Street legend");
/// # let _ = rank;
/// ```
#[derive(Clone, Debug)]
pub struct Rank {
    level: u32,
    part: f32,
    name: String,
}

impl Rank {
    /// The level, and how much of the next one is done, from 0 to 1.
    pub fn new(level: u32, part: f32) -> Self {
        Self {
            level,
            part: part.clamp(0.0, 1.0),
            name: String::new(),
        }
    }

    /// What it is called.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
}

impl Part for Rank {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [270.0, 66.0]
    }

    fn values(&self) -> Vec<f32> {
        vec![self.level as f32, self.part]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let (level, part) = (moved.at(0), moved.at(1));
        let middle = [33.0, 33.0];
        pen.scaled(middle, 1.0 + level.pop * 0.35, |pen| {
            let coin = Path::ellipse([pen.rect(33.0, 33.0, 0.0, 0.0).x, 33.0], [26.0; 2]);
            let back = look.back.with_alpha(0.92);
            pen.glow(&coin, look.gold, 0.3 + level.pop * 2.0);
            pen.fade(coin, [mix(back, look.gold, 0.3), back], 7.0, 52.0);
            pen.arc(middle, 26.0, 5.0, [0.0, 1.0], clear(look.ink, 0.18));
            let color = mix(look.gold, look.ink, part.pop * 0.6);
            pen.ring(middle, 26.0, 5.0, part.now, color);
            let told = self.level.to_string();
            let words = Words {
                at: At::Middle,
                ..large(&told, 29.0, look.ink)
            };
            pen.write(words, middle[0], middle[1]);
        });
        let name = if self.name.is_empty() {
            "Level"
        } else {
            &self.name
        };
        pen.write(large(name, 21.0, look.ink), 72.0, 23.0);
        let colors = [look.gold, mix(look.gold, look.low[1], 0.35)];
        pen.bar([68.0, 38.0, 186.0, 11.0], part.now, part.now, colors);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.name]
    }

    fn told(&self) -> String {
        format!("{} {}, {}%", self.name, self.level, percent(self.part))
    }
}

/// A round dial with a needle, such as for how fast something goes.
///
/// ```
/// use rndr_motion_ui::Dial;
///
/// let speed = Dial::new(132.0, 220.0).unit("km/h").gear("4");
/// # let _ = speed;
/// ```
#[derive(Clone, Debug)]
pub struct Dial {
    value: f32,
    most: f32,
    unit: String,
    gear: String,
    hot: f32,
}

/// Where the lowest value is, and how far around it goes, in turns from the top.
const STARTS: f32 = -0.36;
const AROUND: f32 = 0.72;

impl Dial {
    /// How much it is, and the most it shows.
    pub fn new(value: f32, most: f32) -> Self {
        Self {
            value,
            most: most.max(f32::MIN_POSITIVE),
            unit: String::new(),
            gear: String::new(),
            hot: 0.8,
        }
    }

    /// What it is counted in.
    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = unit.into();
        self
    }

    /// Something short below, such as the gear.
    pub fn gear(mut self, gear: impl Into<String>) -> Self {
        self.gear = gear.into();
        self
    }

    /// From which part on it is red, from 0 to 1.
    pub fn hot(mut self, from: f32) -> Self {
        self.hot = from.clamp(0.0, 1.0);
        self
    }
}

impl Part for Dial {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [220.0, 206.0]
    }

    fn values(&self) -> Vec<f32> {
        vec![(self.value / self.most).clamp(0.0, 1.0)]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // It goes up to the right everywhere.
        pen.flip = false;
        let look = pen.look;
        let at = [110.0, 108.0];
        let turn = |part: f32| STARTS + AROUND * part;
        let now = moved.at(0).now;
        let is_hot = now >= self.hot;
        let round = Path::ellipse(at, [98.0; 2]);
        let back = look.back;
        pen.fade(
            round.clone(),
            [mix(back, look.power[1], 0.14), back],
            10.0,
            196.0,
        );
        pen.line(round, look.edge, 1.5);
        pen.arc(
            at,
            82.0,
            10.0,
            [turn(0.0), turn(1.0)],
            clear(look.ink, 0.13),
        );
        pen.arc(
            at,
            82.0,
            10.0,
            [turn(self.hot), turn(1.0)],
            clear(look.low[1], 0.4),
        );
        let color = if is_hot { look.low[0] } else { look.power[0] };
        if look.glow > 0.0 {
            let light = clear(color, 0.22 * look.glow);
            pen.arc(at, 82.0, 20.0, [turn(0.0), turn(now)], light);
        }
        pen.arc(at, 82.0, 10.0, [turn(0.0), turn(now)], color);
        let on = |part: f32, r: f32| {
            let (sin, cos) = (turn(part) * std::f32::consts::TAU).sin_cos();
            [at[0] + sin * r, at[1] - cos * r]
        };
        for step in 0..=10 {
            let part = step as f32 / 10.0;
            let color = if part >= self.hot {
                look.low[0]
            } else {
                look.ink
            };
            let long = if step % 5 == 0 { 13.0 } else { 8.0 };
            pen.stroke(
                &[on(part, 72.0 - long), on(part, 70.0)],
                clear(color, 0.7),
                2.0,
            );
        }
        pen.stroke(&[on(now, 48.0), on(now, 88.0)], look.ink, 4.0);
        let told = format!("{:.0}", self.value);
        let centred = |words| Words {
            at: At::Middle,
            ..words
        };
        // It shivers when it is hot.
        let shake = f32::from(is_hot) * (moved.time * 60.0).sin() * 0.8;
        let number = large(&told, 56.0, if is_hot { look.low[0] } else { look.ink });
        pen.write(centred(number), at[0] + shake, at[1] - 9.0);
        pen.write(
            centred(small(&self.unit, 16.0, look.faint)),
            at[0],
            at[1] + 35.0,
        );
        pen.write(
            centred(large(&self.gear, 32.0, look.gold)),
            at[0],
            at[1] + 68.0,
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.unit, &self.gear]
    }

    fn told(&self) -> String {
        format!("{:.0} {} {}", self.value, self.unit, self.gear)
    }
}

/// Who is how far: a race, a round, the best of all times. The first line is the best one.
///
/// ```
/// use rndr_motion_ui::Board;
///
/// let race = Board::new("Lap 2 of 3").line("Nix", "0:58.2").line("Teo", "+1.4").chosen(1);
/// # let _ = race;
/// ```
#[derive(Clone, Debug)]
pub struct Board {
    title: String,
    lines: Vec<(String, String)>,
    chosen: Option<usize>,
}

const LINE: f32 = 36.0;

impl Board {
    /// With this above it.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            lines: Vec::new(),
            chosen: None,
        }
    }

    /// Someone, and what they have.
    pub fn line(mut self, name: impl Into<String>, value: impl ToString) -> Self {
        self.lines.push((name.into(), value.to_string()));
        self
    }

    /// Which line is the player's own, from 0.
    pub fn chosen(mut self, line: usize) -> Self {
        self.chosen = Some(line);
        self
    }
}

impl Part for Board {
    fn size(&self, _: &Pen) -> [f32; 2] {
        [310.0, 40.0 + LINE * self.lines.len() as f32]
    }

    fn values(&self) -> Vec<f32> {
        vec![self.chosen.map_or(0.0, |line| -(line as f32))]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // It is read from left to right on both sides.
        pen.flip = false;
        let look = pen.look;
        let wide = 296.0;
        pen.write(large(&self.title, 24.0, look.gold), 12.0, 14.0);
        let lean = if look.shape == HudShape::Slanted {
            7.0
        } else {
            0.0
        };
        for (n, (name, value)) in self.lines.iter().enumerate() {
            let is_mine = self.chosen == Some(n);
            let at = [0.0, 34.0 + LINE * n as f32];
            pen.within(at, [wide + 14.0, LINE - 4.0], false, |pen| {
                let high = LINE - 4.0;
                let place = pen.slab(0.0, 0.0, wide, high);
                pen.back(0.0, 0.0, wide, high);
                if is_mine {
                    // Someone who gets ahead sees it.
                    let new = moved.at(0).pop;
                    pen.fill(place.clone(), clear(look.gold, 0.2 + new * 0.6));
                    pen.line(place, look.gold, 1.5);
                }
                let y = high / 2.0;
                let ink = if is_mine { look.gold } else { look.ink };
                let told = (n + 1).to_string();
                let place = Words {
                    at: At::Middle,
                    ..large(&told, 22.0, if n == 0 { look.gold } else { look.faint })
                };
                pen.write(place, 20.0 + lean, y);
                pen.write(large(name, 20.0, ink), 42.0 + lean, y);
                let value = Words {
                    at: At::End,
                    ..small(value, 18.0, ink)
                };
                pen.write(value, wide - 14.0, y);
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        let lines = self.lines.iter();
        let lines = lines.flat_map(|(name, value)| [name.as_str(), value.as_str()]);
        std::iter::once(self.title.as_str()).chain(lines).collect()
    }

    fn told(&self) -> String {
        let lines = self.lines.iter().enumerate();
        let lines = lines.map(|(n, (name, value))| format!("{}. {name} {value}", n + 1));
        format!("{}: {}", self.title, lines.collect::<Vec<_>>().join(", "))
    }
}
