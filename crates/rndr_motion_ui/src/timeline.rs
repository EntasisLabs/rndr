//! The timeline: a ruler, a playhead and a row of keys for each
//! thing that can be animated.

use rndr_core::{Color, Rect, TextStyle, World};
use rndr_motion::{CameraPart, Key, Property};
use rndr_paint::{Canvas, FillRule, Path, Stroke, TextSource};
use rndr_ui::{Token, UiTheme};

use crate::editor::Channel;

/// Space for the row names.
const NAMES: f32 = 92.0;
const RIGHT: f32 = 34.0;
const RULER: f32 = 26.0;
const ROW: f32 = 26.0;
/// Half a key's width.
const KEY: f32 = 5.5;
/// How near the pointer has to be to a key.
const REACH: f32 = 9.0;

/// The height it needs for an object, which has the most rows.
pub const HEIGHT: f32 = RULER + ROW * Property::ALL.len() as f32 + 8.0;

/// Frames to points and back, at one size.
#[derive(Clone, Copy)]
pub struct Timeline {
    last: u32,
    size: [f32; 2],
}

/// What the timeline shows.
pub struct Shown {
    pub last: u32,
    pub frame: f32,
    pub rows: Vec<Row>,
    pub key: Option<(Channel, u32)>,
}

pub struct Row {
    pub channel: Channel,
    pub keys: Vec<Key>,
}

impl Timeline {
    pub fn new(last: u32, size: [f32; 2]) -> Self {
        Self { last, size }
    }

    fn width(&self) -> f32 {
        (self.size[0] - NAMES - RIGHT).max(1.0)
    }

    pub fn x(&self, frame: f32) -> f32 {
        NAMES + frame / self.last as f32 * self.width()
    }

    /// The nearest frame to `x`, from the first to the last.
    pub fn frame_at(&self, x: f32) -> u32 {
        let along = ((x - NAMES) / self.width()).clamp(0.0, 1.0);
        (along * self.last as f32).round() as u32
    }

    /// The key under `at`.
    pub fn key_at(&self, rows: &[Row], at: [f32; 2]) -> Option<(Channel, u32)> {
        let row = (at[1] - RULER) / ROW;
        let row = rows.get((row >= 0.0).then_some(row as usize)?)?;
        let off = |frame: u32| (self.x(frame as f32) - at[0]).abs();
        let keys = row.keys.iter().map(|k| k.frame);
        // Keys after the end aren't shown.
        let keys = keys.filter(|frame| *frame <= self.last);
        let near = keys.min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
        (off(near) <= REACH).then_some((row.channel, near))
    }

    fn row(row: usize) -> f32 {
        RULER + ROW * (row as f32 + 0.5)
    }
}

pub fn name(channel: Channel) -> &'static str {
    match channel {
        Channel::Object(Property::Position) | Channel::Camera(CameraPart::Position) => "Position",
        Channel::Object(Property::Rotation) => "Rotation",
        Channel::Object(Property::Scale) => "Scale",
        Channel::Camera(CameraPart::Target) => "Target",
    }
}

pub fn draw(world: &World, canvas: &mut Canvas, size: [f32; 2], shown: &Shown) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = |token| theme.color(token);
    let line = Timeline::new(shown.last, size);
    let [width, height] = size;

    let text = |canvas: &mut Canvas, words: String, x: f32, y: f32, ink: Color| {
        let source = TextSource {
            text: words,
            style: TextStyle {
                family: theme.ui_family.clone(),
                size: 12.0,
                ..TextStyle::default()
            },
            spans: Vec::new(),
            max_width: f32::INFINITY,
            origin: [x, y],
            color: ink,
        };
        canvas.text(world, source);
    };

    let playhead = line.x(shown.frame);
    // The ruler counts in steps that leave room for the numbers.
    let step = [1, 2, 5, 10, 15, 30, 60, 150, 300, 600, 1500, 3000]
        .into_iter()
        .find(|step| line.width() * *step as f32 / shown.last as f32 >= 44.0)
        .unwrap_or(shown.last);
    for frame in (0..=shown.last).step_by(step as usize) {
        let x = line.x(frame as f32);
        // The playhead's tag would cover part of a number near it.
        if !(-30.0..22.0).contains(&(x - playhead)) {
            text(
                canvas,
                frame.to_string(),
                x + 4.0,
                6.0,
                color(Token::Tertiary),
            );
        }
        rule(
            canvas,
            [x, 6.0],
            [x, height],
            color(Token::SubtleStroke),
            1.0,
        );
    }
    rule(
        canvas,
        [0.0, RULER],
        [width, RULER],
        color(Token::SubtleStroke),
        1.0,
    );

    for (row, Row { channel, keys }) in shown.rows.iter().enumerate() {
        let y = Timeline::row(row);
        let ink = if keys.is_empty() {
            Token::Quiet
        } else {
            Token::Text
        };
        text(canvas, name(*channel).into(), 14.0, y - 7.0, color(ink));
        if let [first, .., last] = &keys[..] {
            // It runs off the end when there are keys there.
            let x = |frame: u32| line.x(frame.min(shown.last) as f32);
            let (from, to) = (x(first.frame), x(last.frame));
            rule(canvas, [from, y], [to, y], color(Token::StrongStroke), 2.0);
        }
        for key in keys.iter().filter(|key| key.frame <= shown.last) {
            let x = line.x(key.frame as f32);
            let selected = shown.key == Some((*channel, key.frame));
            let (half, fill) = if selected {
                (KEY + 1.5, Token::Accent)
            } else {
                (KEY, Token::Secondary)
            };
            let diamond = [[x, y - half], [x + half, y], [x, y + half], [x - half, y]];
            canvas.fill(Path::polygon(&diamond), color(fill), FillRule::NonZero);
        }
    }

    let x = playhead;
    rule(
        canvas,
        [x, RULER - 6.0],
        [x, height],
        color(Token::Accent),
        1.5,
    );
    let label = format!("{:.0}", shown.frame);
    let half = 6.0 + label.len() as f32 * 3.6;
    let tag = Rect {
        x: x - half,
        y: 4.0,
        w: half * 2.0,
        h: 17.0,
    };
    canvas.fill(
        Path::round_rect(tag, 4.0),
        color(Token::Accent),
        FillRule::NonZero,
    );
    let inset = label.len() as f32 * 3.4;
    text(canvas, label, x - inset, 6.0, color(Token::OnAccent));
}

fn rule(canvas: &mut Canvas, from: [f32; 2], to: [f32; 2], color: Color, width: f32) {
    canvas.stroke(Path::line(from, to), color, Stroke::solid(width));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_points_agree() {
        let line = Timeline::new(120, [900.0, HEIGHT]);
        for frame in 0..=120 {
            assert_eq!(line.frame_at(line.x(frame as f32)), frame);
        }
        assert_eq!(line.frame_at(-50.0), 0);
        assert_eq!(line.frame_at(5000.0), 120);
    }
}
