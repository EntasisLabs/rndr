//! Parts for games that tell a story.

use rndr_paint::{Affine, Path, SceneLayer};

use super::live::Moved;
use super::parts::Part;
use super::pen::{clear, large, mix, small, At, Pen, Words};
use super::picture::Picture;
use super::scene::ease;
use crate::style::hud::{paper, SHADE};

/// Large words over a dark screen, as where a chapter starts, for
/// [`Hud::title`](super::Hud::title).
///
/// ```
/// use rndr_motion_ui::Title;
///
/// let title = Title::new("The docks").above("Chapter one").below("11:42 pm. Rain.");
/// # let _ = title;
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    words: String,
    above: String,
    below: String,
    dark: f32,
}

impl Title {
    /// With these words, on black.
    pub fn new(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            above: String::new(),
            below: String::new(),
            dark: 1.0,
        }
    }

    /// Something short above, such as which chapter it is.
    pub fn above(mut self, words: impl Into<String>) -> Self {
        self.above = words.into();
        self
    }

    /// Something below, such as where it is.
    pub fn below(mut self, words: impl Into<String>) -> Self {
        self.below = words.into();
        self
    }

    /// How dark the picture gets behind it, from 0 to 1.
    pub fn dark(mut self, much: f32) -> Self {
        self.dark = much.clamp(0.0, 1.0);
        self
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn all_words(&self) -> [&str; 3] {
        [&self.above, &self.words, &self.below]
    }

    pub(super) fn told(&self) -> String {
        format!("{} {} {}", self.above, self.words, self.below)
            .trim()
            .to_owned()
    }

    /// `age` is how long it has been there, and `shown` how much of it is, from 0 to 1.
    pub(super) fn paint(&self, pen: &mut Pen, age: f32, shown: f32) {
        let look = pen.look;
        let [wide, high] = pen.size;
        let all = Path::round_rect(pen.rect(0.0, 0.0, wide, high), 0.0);
        pen.fill(all, clear(SHADE, self.dark * shown));
        let middle = [wide / 2.0, high * 0.46];
        // One after the other, and all of it comes nearer.
        let come = |after: f32| ease((age - after) / 0.7) * shown;
        let centred = |words| Words {
            at: At::Middle,
            ..words
        };
        pen.scaled(middle, 1.0 + age.min(12.0) * 0.008, |pen| {
            let above = large(&self.above, 25.0, clear(look.gold, come(0.25)));
            pen.write(centred(above), middle[0], middle[1] - 84.0);
            let words = |size| centred(large(&self.words, size, clear(look.ink, come(0.55))));
            let long = pen.wide(&words(96.0)).max(1.0);
            let size = 96.0 * (wide * 0.84 / long).min(1.0);
            pen.write(words(size), middle[0], middle[1]);
            let half = 150.0 * come(0.8);
            let y = middle[1] + 70.0;
            let line = [[middle[0] - half, y], [middle[0] + half, y]];
            pen.stroke(&line, clear(look.gold, 0.8 * come(0.8)), 2.0);
            let below = small(&self.below, 21.0, clear(look.faint, come(1.1)));
            pen.write(centred(below), middle[0], y + 32.0);
        });
    }
}

/// The dark bars above and below a film. `much` is how far they are in, from 0 to 1.
pub(super) fn paint_cinema(pen: &mut Pen, much: f32) {
    let [wide, high] = pen.size;
    let tall = high * 0.11 * ease(much);
    for y in [0.0, high - tall] {
        let bar = Path::round_rect(pen.rect(0.0, y, wide, tall), 0.0);
        pen.fill(bar, SHADE);
    }
}

/// Messages on a phone, with the newest at the bottom.
///
/// ```
/// use rndr_motion_ui::Chat;
///
/// let chat = Chat::new("Nix")
///     .theirs("where are you??")
///     .mine("Two minutes. Don't touch anything")
///     .theirs("i touched something")
///     .types();
/// # let _ = chat;
/// ```
#[derive(Clone, Debug)]
pub struct Chat {
    name: String,
    picture: Option<Picture>,
    all: Vec<(bool, String)>,
    types: bool,
}

const PHONE: [f32; 2] = [316.0, 470.0];
const HEAD: f32 = 66.0;
const SAID: f32 = 17.0;

impl Chat {
    /// With someone who is called this.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            picture: None,
            all: Vec::new(),
            types: false,
        }
    }

    /// Their face.
    pub fn picture(mut self, picture: &Picture) -> Self {
        self.picture = Some(picture.clone());
        self
    }

    /// Something they wrote.
    pub fn theirs(mut self, words: impl Into<String>) -> Self {
        self.all.push((false, words.into()));
        self
    }

    /// Something the player wrote.
    pub fn mine(mut self, words: impl Into<String>) -> Self {
        self.all.push((true, words.into()));
        self
    }

    /// They are writing something right now.
    pub fn types(mut self) -> Self {
        self.types = true;
        self
    }

    fn paint_all(&self, pen: &mut Pen, moved: &Moved) {
        let look = pen.look;
        let [wide, high] = PHONE;
        let most = wide * 0.62;
        let mut y = high - 26.0;
        if self.types {
            let bubble = Path::round_rect(pen.rect(16.0, y - 32.0, 62.0, 32.0), 16.0);
            pen.fill(bubble, mix(look.back, look.ink, 0.22).with_alpha(1.0));
            for n in 0..3 {
                let hop = (moved.time * 6.0 - n as f32 * 0.9).sin().max(0.0) * 4.0;
                let at = [33.0 + 14.0 * n as f32, y - 16.0 - hop];
                pen.fill(Path::ellipse(at, [3.5; 2]), look.faint);
            }
            y -= 42.0;
        }
        let new = moved.at(0).pop;
        for (n, (is_mine, told)) in self.all.iter().rev().enumerate() {
            let words = small(told, SAID, look.ink);
            let [long, tall] = pen.paragraph(&words, most);
            let [w, h] = [long + 28.0, tall + 18.0];
            let x = if *is_mine { wide - 16.0 - w } else { 16.0 };
            let color = if *is_mine {
                mix(look.power[1], SHADE, 0.12)
            } else {
                mix(look.back, look.ink, 0.22).with_alpha(1.0)
            };
            // The newest one jumps out of its corner.
            let grown = if n == 0 { 1.0 - new * 0.5 } else { 1.0 };
            let corner = [if *is_mine { x + w } else { x }, y];
            pen.scaled(corner, grown, |pen| {
                let bubble = Path::round_rect(pen.rect(x, y - h, w, h), 16.0);
                pen.fill(bubble, color);
                pen.write_long(words, [x + 14.0, y - h + 9.0], most);
            });
            y -= h + 9.0;
            if y < HEAD {
                break;
            }
        }
    }
}

impl Part for Chat {
    fn size(&self, _: &Pen) -> [f32; 2] {
        PHONE
    }

    fn values(&self) -> Vec<f32> {
        vec![self.all.len() as f32]
    }

    fn paint(&self, pen: &mut Pen, moved: &Moved) {
        // Theirs are on the left everywhere.
        pen.flip = false;
        let look = pen.look;
        let [wide, high] = PHONE;
        // It rings.
        let shake = (moved.time * 80.0).sin() * moved.at(0).pop * 3.0;
        pen.within([shake, 0.0], PHONE, false, |pen| {
            let body = Path::round_rect(pen.rect(0.0, 0.0, wide, high), 38.0);
            let back = look.back.with_alpha(0.97);
            pen.fade(
                body.clone(),
                [mix(back, look.power[1], 0.16), back],
                0.0,
                high,
            );
            pen.canvas.push_layer(SceneLayer::clip_path(body.clone()));
            self.paint_all(pen, moved);
            let head = Path::round_rect(pen.rect(0.0, 0.0, wide, HEAD), 0.0);
            pen.fill(head, mix(back, look.ink, 0.10).with_alpha(1.0));
            pen.canvas.pop_layer();
            pen.line(body.clone(), SHADE, 7.0);
            pen.line(body, mix(look.edge, look.ink, 0.3), 2.0);
            let face = Path::ellipse([42.0, 36.0], [20.0; 2]);
            pen.fill(face.clone(), look.players[1]);
            if let Some(picture) = &self.picture {
                picture.paint(pen, &face, [22.0, 16.0, 40.0, 40.0], 1.0);
            } else {
                let first: String = self.name.chars().take(1).collect();
                let words = Words {
                    at: At::Middle,
                    ..large(&first, 25.0, look.ink)
                };
                pen.write(words, 42.0, 36.0);
            }
            pen.write(large(&self.name, 22.0, look.ink), 74.0, 30.0);
            let told = if self.types { "writing…" } else { "online" };
            pen.write(small(told, 13.0, look.health[0]), 74.0, 50.0);
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        let all = self.all.iter().map(|(_, words)| words.as_str());
        std::iter::once(self.name.as_str()).chain(all).collect()
    }

    fn told(&self) -> String {
        let last = self.all.last().map_or("", |(_, words)| words);
        format!("{}: {last}", self.name)
    }

    fn pictures(&self) -> Vec<&Picture> {
        self.picture.iter().collect()
    }
}

/// A sheet of paper to read: a letter, a note on a door, a page of a diary.
///
/// ```
/// use rndr_motion_ui::Letter;
///
/// let letter = Letter::new("Teo,", "If you read this, I found the door.\n\nDon't follow me.")
///     .from("Nix");
/// # let _ = letter;
/// ```
#[derive(Clone, Debug)]
pub struct Letter {
    title: String,
    words: String,
    from: String,
}

const SHEET: f32 = 500.0;
const MARGIN: f32 = 44.0;

impl Letter {
    /// With this at the top, and these words. A new line in them is one there too.
    pub fn new(title: impl Into<String>, words: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            words: words.into(),
            from: String::new(),
        }
    }

    /// Who wrote it.
    pub fn from(mut self, name: impl Into<String>) -> Self {
        self.from = name.into();
        self
    }

    fn text(&self) -> Words<'_> {
        small(&self.words, 20.0, paper::INK)
    }
}

impl Part for Letter {
    fn size(&self, pen: &Pen) -> [f32; 2] {
        let [_, tall] = pen.paragraph(&self.text(), SHEET - 2.0 * MARGIN);
        let title = if self.title.is_empty() { 0.0 } else { 48.0 };
        let from = if self.from.is_empty() { 0.0 } else { 52.0 };
        [SHEET, tall + title + from + 2.0 * MARGIN]
    }

    fn paint(&self, pen: &mut Pen, _: &Moved) {
        pen.flip = false;
        let [wide, high] = pen.size;
        // Nobody puts paper down straight.
        let lies = Affine::translate(-wide / 2.0, -high / 2.0)
            .then(Affine::rotate(-0.018))
            .then(Affine::translate(wide / 2.0, high / 2.0));
        pen.canvas.push_transform(lies);
        for (far, a) in [(18.0, 0.10), (11.0, 0.14), (5.0, 0.20)] {
            let shade = pen.rect(-far, 8.0 - far, wide + 2.0 * far, high + 2.0 * far);
            pen.fill(Path::round_rect(shade, far + 3.0), clear(SHADE, a));
        }
        let sheet = Path::round_rect(pen.rect(0.0, 0.0, wide, high), 3.0);
        pen.fade(sheet.clone(), paper::SHEET, 0.0, high);
        pen.line(sheet, paper::EDGE, 1.0);
        let mut y = MARGIN;
        if !self.title.is_empty() {
            pen.write(large(&self.title, 30.0, paper::INK), MARGIN, y + 12.0);
            y += 48.0;
        }
        let tall = pen.write_long(self.text(), [MARGIN, y], wide - 2.0 * MARGIN);
        if !self.from.is_empty() {
            let from = Words {
                at: At::End,
                ..large(&self.from, 27.0, paper::INK)
            };
            pen.write(from, wide - MARGIN, y + tall + 36.0);
        }
        pen.canvas.pop_transform();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.title, &self.words, &self.from]
    }

    fn told(&self) -> String {
        format!("{} {} {}", self.title, self.words, self.from)
    }
}
