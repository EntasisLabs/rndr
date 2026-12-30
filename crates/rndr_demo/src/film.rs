//! What a film is, and the frame it draws in.

use rndr_core::{text_engine, Color, FontStyle, TextAlign, TextStyle, World};
use rndr_motion::Scene3d;
use rndr_paint::{Canvas, FillRule, Path, TextSource};

use crate::score::Score;

/// A film. What it shows depends on nothing but the time, so it can be stopped, wound
/// back and drawn frame by frame.
pub trait Film {
    /// Set up the scene `at` seconds into it. The scene is the one from last time.
    fn shoot(&mut self, at: f32, world: &World, scene: &mut Scene3d);

    /// Draw over the scene.
    fn draw(&self, _at: f32, _frame: &mut Frame<'_>) {}
}

/// A film in the programme.
pub struct Title {
    /// What it is called on the command line and in file names.
    pub id: &'static str,
    /// What it is called.
    pub name: &'static str,
    /// What it is about, in a line.
    pub line: &'static str,
    /// What made it, in a line.
    pub made_with: &'static str,
    /// A small picture of it, as a JPEG.
    pub poster: &'static [u8],
    /// How long it is.
    pub seconds: f32,
    /// The time of its best picture.
    pub best: f32,
    /// Builds everything in it.
    pub make: fn() -> Box<dyn Film>,
    /// Writes its music.
    pub music: fn(&mut Score),
}

/// What a film draws on, over its scene. The middle of the picture is always
/// `[0, 0]`, and it is 1080 high or 1920 wide, whichever leaves more to see.
pub struct Frame<'a> {
    /// For the letters.
    pub world: &'a World,
    /// To draw on.
    pub canvas: &'a mut Canvas,
    /// From the middle to the right and to the bottom.
    pub half: [f32; 2],
}

/// How words are set.
#[derive(Clone, Copy)]
pub struct Letters {
    /// How high they are.
    pub size: f32,
    /// From 100 to 900.
    pub weight: u16,
    /// Room between them, as a share of the size.
    pub apart: f32,
}

impl Letters {
    pub const fn new(size: f32, weight: u16) -> Self {
        Self {
            size,
            weight,
            apart: 0.0,
        }
    }

    pub const fn apart(self, apart: f32) -> Self {
        Self { apart, ..self }
    }

    fn style(self, align: TextAlign) -> TextStyle {
        TextStyle {
            family: "Inter".into(),
            size: self.size,
            weight: self.weight,
            style: FontStyle::Normal,
            letter_spacing: self.size * self.apart,
            align,
            ..TextStyle::default()
        }
    }
}

/// Which side of a place words are on.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Right,
    Middle,
    Left,
}

/// Write `words` in one line. `at` is where their first or last letter starts or ends,
/// or their middle, halfway up.
pub fn write(
    world: &World,
    canvas: &mut Canvas,
    words: &str,
    at: [f32; 2],
    side: Side,
    letters: Letters,
    color: Color,
) {
    if color.a <= 0.0 {
        return;
    }
    let style = letters.style(TextAlign::Start);
    let size = text_engine(world).measure(words, &style, &[], f32::INFINITY);
    // The room after the last letter isn't part of them.
    let wide = size.width - style.letter_spacing;
    let left = match side {
        Side::Right => 0.0,
        Side::Middle => wide * 0.5,
        Side::Left => wide,
    };
    canvas.text(
        world,
        TextSource {
            text: words.into(),
            style,
            spans: Vec::new(),
            max_width: f32::INFINITY,
            origin: [at[0] - left, at[1] - size.height * 0.5],
            color,
        },
    );
}

impl Frame<'_> {
    /// Write `words` in one line. See [`write`].
    pub(crate) fn write(
        &mut self,
        words: &str,
        at: [f32; 2],
        side: Side,
        letters: Letters,
        color: Color,
    ) {
        write(self.world, self.canvas, words, at, side, letters, color);
    }

    /// The whole picture in one colour.
    pub(crate) fn wash(&mut self, color: Color) {
        if color.a <= 0.0 {
            return;
        }
        let [x, y] = self.half;
        let all = Path::polygon(&[[-x, -y], [x, -y], [x, y], [-x, y]]);
        self.canvas.fill(all, color, FillRule::NonZero);
    }
}
