//! Paints the shapes that all parts of a HUD are made of, the way its look says.

use rndr_core::{
    text_engine, Color, FontFeature, GradientStop, Icon, Rect, TextAlign, TextLayout, TextStyle,
    World,
};
use rndr_paint::{Affine, Canvas, Cap, FillRule, Join, Path, PathGradient, Stroke, TextSource};

use super::look::{HudLook, HudShape};
use super::sign::Sign;
use crate::style::hud::SHADE;

/// How far a slanted thing leans over for each point it is high.
const LEAN: f32 = 0.22;
/// Where the middle of capital letters is above the baseline, in heights of the font.
const CAPITALS: f32 = 0.35;

/// Which end of a text is at its place.
#[derive(Clone, Copy, PartialEq)]
pub enum At {
    Start,
    Middle,
    End,
}

/// Which font to write with.
#[derive(Clone, Copy, PartialEq)]
pub enum Font {
    /// The one for names and numbers.
    Large,
    /// The one for what is long or small.
    Small,
}

/// Words, and how to write them.
#[derive(Clone, Copy)]
pub struct Words<'a> {
    pub text: &'a str,
    pub size: f32,
    pub color: Color,
    pub font: Font,
    pub at: At,
}

pub struct Pen<'a> {
    pub world: &'a World,
    pub canvas: &'a mut Canvas,
    pub look: &'a HudLook,
    /// How wide and high is what is painted. Slanted sides line up over all of it.
    pub size: [f32; 2],
    /// Left is right, for what is on the right side of the screen.
    pub flip: bool,
}

/// With room between the lines.
fn long(style: TextStyle) -> TextStyle {
    TextStyle {
        line_height: Some(1.35),
        ..style
    }
}

pub fn clear(color: Color, a: f32) -> Color {
    color.with_alpha(color.a * a.clamp(0.0, 1.0))
}

/// From one colour to another.
pub fn mix(from: Color, to: Color, along: f32) -> Color {
    let along = along.clamp(0.0, 1.0);
    let part = |from: f32, to: f32| from + (to - from) * along;
    Color::rgba(
        // design-lint: The colours of a look, blended.
        part(from.r, to.r),
        part(from.g, to.g),
        part(from.b, to.b),
        part(from.a, to.a),
    )
}

pub fn large(text: &str, size: f32, color: Color) -> Words<'_> {
    Words {
        text,
        size,
        color,
        font: Font::Large,
        at: At::Start,
    }
}

pub fn small(text: &str, size: f32, color: Color) -> Words<'_> {
    Words {
        font: Font::Small,
        ..large(text, size, color)
    }
}

impl<'a> Pen<'a> {
    /// Go on with something of another `size` whose top left corner is at `at`.
    pub fn within(
        &mut self,
        at: [f32; 2],
        size: [f32; 2],
        flip: bool,
        paint: impl FnOnce(&mut Pen),
    ) {
        self.canvas.push_transform(Affine::translate(at[0], at[1]));
        paint(&mut Pen {
            world: self.world,
            canvas: self.canvas,
            look: self.look,
            size,
            flip,
        });
        self.canvas.pop_transform();
    }

    /// Paint larger or smaller, about a point.
    pub fn scaled(&mut self, about: [f32; 2], scale: f32, paint: impl FnOnce(&mut Pen)) {
        let about = [self.x(about[0]), about[1]];
        let grow = Affine::translate(-about[0], -about[1])
            .then(Affine::scale(scale))
            .then(Affine::translate(about[0], about[1]));
        self.canvas.push_transform(grow);
        paint(self);
        self.canvas.pop_transform();
    }

    fn x(&self, x: f32) -> f32 {
        if self.flip {
            self.size[0] - x
        } else {
            x
        }
    }

    /// How far things lean over at this height.
    fn lean(&self, y: f32) -> f32 {
        if self.look.shape == HudShape::Slanted {
            (self.size[1] - y) * LEAN
        } else {
            0.0
        }
    }

    /// The outline of a box. Slanted ones go up to the right, or to the left when all is
    /// flipped.
    pub fn slab(&self, x: f32, y: f32, w: f32, h: f32) -> Path {
        match self.look.shape {
            HudShape::Slanted => {
                let (top, bottom) = (self.lean(y), self.lean(y + h));
                let points = [
                    (x + top, y),
                    (x + w + top, y),
                    (x + w + bottom, y + h),
                    (x + bottom, y + h),
                ];
                Path::polygon(&points.map(|(x, y)| [self.x(x), y]))
            }
            HudShape::Round => Path::round_rect(self.rect(x, y, w, h), (h / 2.0).min(14.0)),
            HudShape::Cut => {
                let c = (h * 0.28).clamp(2.0, 10.0).min(w / 2.0);
                let points = [
                    (x + c, y),
                    (x + w - c, y),
                    (x + w, y + c),
                    (x + w, y + h - c),
                    (x + w - c, y + h),
                    (x + c, y + h),
                    (x, y + h - c),
                    (x, y + c),
                ];
                Path::polygon(&points.map(|(x, y)| [self.x(x), y]))
            }
        }
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let x = if self.flip { self.size[0] - x - w } else { x };
        Rect { x, y, w, h }
    }

    pub fn fill(&mut self, path: Path, color: Color) {
        self.canvas.fill(path, color, FillRule::NonZero);
    }

    /// From one colour at the height `y` to another `h` below.
    pub fn fade(&mut self, path: Path, [from, to]: [Color; 2], y: f32, h: f32) {
        let stops = vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)];
        let gradient = PathGradient::linear([0.0, y], [0.0, y + h], stops);
        self.canvas.fill_gradient(path, gradient, FillRule::NonZero);
    }

    pub fn line(&mut self, path: Path, color: Color, width: f32) {
        let stroke = Stroke::solid(width).with_join(Join::Miter);
        self.canvas.stroke(path, color, stroke);
    }

    /// Light around an outline, as far as the look has any.
    pub fn glow(&mut self, path: &Path, color: Color, much: f32) {
        let much = much * self.look.glow;
        if much < 0.02 {
            return;
        }
        for (width, a) in [(14.0, 0.07), (9.0, 0.11), (5.0, 0.20)] {
            let stroke = Stroke::solid(width).with_join(Join::Round);
            let color = clear(color, a * much);
            self.canvas.stroke(path.clone(), color, stroke);
        }
    }

    /// What things are on: dark, with a thin line around it.
    pub fn back(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let path = self.slab(x, y, w, h);
        let back = self.look.back;
        let light = mix(back, self.look.edge.with_alpha(back.a), 0.10);
        self.fade(path.clone(), [light, back], y, h);
        self.line(path, self.look.edge, 1.0);
    }

    /// Something that is `now` full, from 0 to 1, and was `before` until a moment ago.
    pub fn bar(&mut self, at: [f32; 4], now: f32, before: f32, colors: [Color; 2]) {
        let [x, y, w, h] = at;
        let back = self.slab(x, y, w, h);
        self.fill(back.clone(), clear(SHADE, 0.62));
        // A little smaller than what it is in.
        let gap = if h > 12.0 { 2.0 } else { 1.0 };
        let [x, y, w, h] = [x + gap, y + gap, w - 2.0 * gap, h - 2.0 * gap];
        // One with round ends can't be shorter than it is high.
        let least = if self.look.shape == HudShape::Slanted {
            0.0
        } else {
            h
        };
        let wide = |part: f32| (w * part.min(1.0)).max(least);
        if before > now + 0.002 {
            let path = self.slab(x, y, wide(before), h);
            self.fill(path, self.look.lost);
        }
        if now > 0.001 {
            let path = self.slab(x, y, wide(now), h);
            self.glow(&path, colors[1], 0.8);
            self.fade(path, colors, y, h);
            if h > 5.0 {
                // Light from above.
                let inset = if self.look.shape == HudShape::Slanted {
                    0.0
                } else {
                    h * 0.4
                };
                let long = wide(now) - 2.0 * inset;
                if long > 2.0 {
                    let shine = self.slab(x + inset, y + 1.0, long, (h * 0.28).max(1.5));
                    self.fill(shine, Color::WHITE.with_alpha(0.32));
                }
            }
        }
        self.line(back, self.look.edge, 1.0);
    }

    fn style(&self, words: &Words) -> TextStyle {
        let (family, weight) = match words.font {
            Font::Large => (&self.look.font, 800),
            Font::Small => (&self.look.small_font, 700),
        };
        TextStyle {
            family: family.clone(),
            size: words.size,
            weight,
            features: vec![FontFeature::on(b"tnum")],
            ..TextStyle::default()
        }
    }

    fn told(&self, words: &Words) -> String {
        if self.look.capitals && words.font == Font::Large {
            words.text.to_uppercase()
        } else {
            words.text.to_owned()
        }
    }

    /// How wide and high these words get, on as many lines as it takes.
    pub fn paragraph(&self, words: &Words, wide: f32) -> [f32; 2] {
        let (told, style) = (self.told(words), long(self.style(words)));
        let layout = text_engine(self.world).layout(&told, &style, &[], wide);
        [layout.width, layout.height]
    }

    /// Write on as many lines as it takes, from the top left corner. Returns how high it is.
    pub fn write_long(&mut self, words: Words, at: [f32; 2], wide: f32) -> f32 {
        let [_, tall] = self.paragraph(&words, wide);
        let source = TextSource {
            text: self.told(&words),
            style: long(self.style(&words)),
            spans: Vec::new(),
            max_width: wide,
            origin: at,
            color: words.color,
        };
        self.canvas.text(self.world, source);
        tall
    }

    fn layout(&self, words: &Words) -> TextLayout {
        let style = self.style(words);
        text_engine(self.world).layout(&self.told(words), &style, &[], f32::INFINITY)
    }

    /// How wide these words get.
    pub fn wide(&self, words: &Words) -> f32 {
        self.layout(words).width
    }

    /// Write on one line, with the middle of its capitals at the height `y`. Returns how
    /// wide it is.
    pub fn write(&mut self, words: Words, x: f32, y: f32) -> f32 {
        let layout = self.layout(&words);
        let wide = layout.width;
        let base = layout
            .lines
            .first()
            .map_or(words.size, |line| line.baseline);
        let x = self.x(x);
        let at = match (words.at, self.flip) {
            (At::Middle, _) => At::Middle,
            (at, false) => at,
            (At::Start, true) => At::End,
            (At::End, true) => At::Start,
        };
        let left = match at {
            At::Start => x,
            At::Middle => x - wide / 2.0,
            At::End => x - wide,
        };
        let origin = [left, y + words.size * CAPITALS - base];
        let source = TextSource {
            text: self.told(&words),
            style: TextStyle {
                align: TextAlign::Start,
                ..self.style(&words)
            },
            spans: Vec::new(),
            max_width: f32::INFINITY,
            origin,
            color: words.color,
        };
        // So that it can be read over anything.
        let far = (words.size * 0.045).clamp(1.0, 4.0);
        let shade = TextSource {
            origin: [origin[0] + far * 0.6, origin[1] + far],
            color: clear(SHADE, 0.75 * words.color.a),
            ..source.clone()
        };
        // Dark words are on something light.
        if words.color.r + words.color.g + words.color.b > 1.0 {
            let around = TextSource {
                origin: [origin[0] - far * 0.5, origin[1] + far * 0.2],
                color: clear(SHADE, 0.35 * words.color.a),
                ..source.clone()
            };
            self.canvas.text(self.world, around);
            self.canvas.text(self.world, shade);
        }
        self.canvas.text(self.world, source);
        wide
    }

    /// Paint a sign in a square of `size` whose middle is at `x` and `y`.
    pub fn sign(&mut self, sign: Sign, x: f32, y: f32, size: f32, color: Color) {
        let x = self.x(x);
        if let Sign::Icon(icon) = sign {
            self.icon(icon, [x, y], size, color);
        } else {
            sign.paint(self.canvas, [x, y], size, color);
        }
    }

    fn icon(&mut self, icon: Icon, [x, y]: [f32; 2], size: f32, color: Color) {
        let style = TextStyle {
            family: self.look.small_font.clone(),
            size,
            ..TextStyle::default()
        };
        let text = icon.scalar().to_string();
        let layout = text_engine(self.world).layout(&text, &style, &[], f32::INFINITY);
        let source = TextSource {
            text,
            style,
            spans: Vec::new(),
            max_width: f32::INFINITY,
            origin: [x - layout.width / 2.0, y - layout.height / 2.0],
            color,
        };
        self.canvas.text(self.world, source);
    }

    /// The top of a key of a keyboard, with what is on it. Returns how wide it is.
    pub fn key(&mut self, key: &str, x: f32, y: f32, at: At, size: f32) -> f32 {
        let words = Words {
            text: key,
            size: size * 0.66,
            color: self.look.ink,
            font: Font::Small,
            at: At::Middle,
        };
        let wide = (self.wide(&words) + size * 0.5).max(size);
        let left = match at {
            At::Start => x,
            At::Middle => x - wide / 2.0,
            At::End => x - wide,
        };
        let top = y - size / 2.0;
        let round = size * 0.24;
        let under = self.rect(left, top + size * 0.12, wide, size);
        self.fill(Path::round_rect(under, round), clear(SHADE, 0.8));
        let face = Path::round_rect(self.rect(left, top, wide, size), round);
        let back = mix(self.look.back, self.look.ink, 0.16).with_alpha(0.96);
        self.fill(face.clone(), back);
        self.line(face, clear(self.look.ink, 0.45), 1.0);
        self.write(words, left + wide / 2.0, y);
        wide
    }

    /// A line with round ends through these points.
    pub fn stroke(&mut self, points: &[[f32; 2]], color: Color, width: f32) {
        let mut path = Path::builder();
        for (n, [x, y]) in points.iter().enumerate() {
            let at = [self.x(*x), *y];
            if n == 0 {
                path.move_to(at);
            } else {
                path.line_to(at);
            }
        }
        let stroke = Stroke::solid(width)
            .with_cap(Cap::Round)
            .with_join(Join::Round);
        self.canvas.stroke(path.build(), color, stroke);
    }

    /// A part of a ring around `at`, from the top.
    pub fn ring(&mut self, at: [f32; 2], r: f32, wide: f32, part: f32, color: Color) {
        self.arc(at, r, wide, [0.0, part], color);
    }

    /// The same from somewhere else, in turns from the top.
    pub fn arc(&mut self, at: [f32; 2], r: f32, wide: f32, [from, to]: [f32; 2], color: Color) {
        let part = to - from;
        if part <= 0.0 {
            return;
        }
        // As round as it is large.
        let steps = (part * (32.0 + r * 0.4)).ceil() as usize;
        let points: Vec<[f32; 2]> = (0..=steps)
            .map(|step| {
                let turn = from + part * step as f32 / steps as f32;
                let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
                [at[0] + sin * r, at[1] - cos * r]
            })
            .collect();
        self.stroke(&points, color, wide);
    }
}
