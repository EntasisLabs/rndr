//! Parts that are only words or a picture, to put where nothing else fits.

use rndr_core::Color;
use rndr_paint::Path;

use super::live::Moved;
use super::look::HudShape;
use super::parts::Part;
use super::pen::{At, Font, Pen, Words};
use super::picture::Picture;

/// Words by themselves: the name of a place, a number, what a character thinks.
///
/// ```
/// use rndr_motion_ui::HudText;
///
/// let place = HudText::new("Old Harrow").size(34.0).plate();
/// # let _ = place;
/// ```
#[derive(Clone, Debug)]
pub struct HudText {
    words: String,
    size: f32,
    color: Option<Color>,
    is_small: bool,
    plate: bool,
}

/// The room around words on a plate, by how large they are.
const ROOM: [f32; 2] = [0.7, 0.45];

impl HudText {
    /// These words, in one line.
    pub fn new(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            size: 24.0,
            color: None,
            is_small: false,
            plate: false,
        }
    }

    /// How large the letters are, in points.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size.clamp(8.0, 200.0);
        self
    }

    /// A colour of its own.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// In the font for longer texts, and not in that for names and numbers.
    pub fn small_font(mut self) -> Self {
        self.is_small = true;
        self
    }

    /// On something dark, as counts are.
    pub fn plate(mut self) -> Self {
        self.plate = true;
        self
    }

    fn written(&self, pen: &Pen) -> Words<'_> {
        Words {
            text: &self.words,
            size: self.size,
            color: self.color.unwrap_or(pen.look.ink),
            font: if self.is_small {
                Font::Small
            } else {
                Font::Large
            },
            at: At::Start,
        }
    }

    fn high(&self) -> f32 {
        let room = if self.plate { ROOM[1] } else { 0.15 };
        (self.size * (1.0 + 2.0 * room)).round()
    }
}

impl Part for HudText {
    fn size(&self, pen: &Pen) -> [f32; 2] {
        if self.words.is_empty() {
            return [0.0; 2];
        }
        let room = if self.plate { ROOM[0] } else { 0.1 };
        let wide = pen.wide(&self.written(pen)) + 2.0 * room * self.size;
        [wide.ceil(), self.high()]
    }

    fn paint(&self, pen: &mut Pen, _: &Moved) {
        let [wide, high] = pen.size;
        let mut x = self.size * 0.1;
        // It is read from left to right on both sides.
        let flip = std::mem::replace(&mut pen.flip, false);
        if self.plate {
            let lean = match pen.look.shape {
                HudShape::Slanted => high * 0.22,
                HudShape::Round | HudShape::Cut => 0.0,
            };
            pen.back(0.0, 0.0, wide - lean, high);
            x = self.size * ROOM[0];
        }
        pen.write(self.written(pen), x, high / 2.0);
        pen.flip = flip;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn words(&self) -> Vec<&str> {
        vec![&self.words]
    }

    fn told(&self) -> String {
        self.words.clone()
    }
}

/// A picture of your own: a logo, a frame around something else, a face.
///
/// ```no_run
/// use rndr_motion_ui::{HudPart, HudPicture, Picture};
///
/// let frame = Picture::new(std::fs::read("frame.png").unwrap());
/// // Around the map that is put at the same place.
/// let frame = HudPart::from(HudPicture::new(&frame, [240.0, 240.0])).behind();
/// # let _ = frame;
/// ```
#[derive(Clone, Debug)]
pub struct HudPicture {
    picture: Picture,
    size: [f32; 2],
}

impl HudPicture {
    /// All of this picture in a box of this size.
    pub fn new(picture: &Picture, size: [f32; 2]) -> Self {
        Self {
            picture: picture.clone(),
            size: size.map(|side| side.clamp(1.0, 4000.0)),
        }
    }
}

impl Part for HudPicture {
    fn size(&self, _: &Pen) -> [f32; 2] {
        self.size
    }

    fn paint(&self, pen: &mut Pen, _: &Moved) {
        let [wide, high] = pen.size;
        let all = Path::round_rect(pen.rect(0.0, 0.0, wide, high), 0.0);
        self.picture.stretch(pen, &all, [0.0, 0.0, wide, high], 1.0);
    }

    fn pictures(&self) -> Vec<&Picture> {
        vec![&self.picture]
    }
}
