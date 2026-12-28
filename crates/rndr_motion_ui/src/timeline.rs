//! The timeline: a ruler in seconds, a playhead, a row for each thing that does
//! something, with its moments and its animations, and one for the sound.

use rndr_core::{Color, Rect, TextStyle, World};
use rndr_motion::{Block, BlockId, CameraPart, Cue, Property, SoundTrack};
use rndr_paint::{Canvas, Cap, FillRule, Path, Stroke, TextSource};
use rndr_ui::{Token, UiTheme};

use crate::editor::Channel;

/// Space for the row names.
pub const NAMES: f32 = 124.0;
const RIGHT: f32 = 34.0;
const RULER: f32 = 26.0;
const ROW: f32 = 26.0;
/// Half a key's width.
const KEY: f32 = 5.5;
/// How near the pointer has to be to a key.
const REACH: f32 = 9.0;

/// How near the pointer has to be to an end of an animation.
const END: f32 = 7.0;
/// How many rows there is room for.
pub const LANES: usize = 5;
/// The height it needs for those.
pub const HEIGHT: f32 = RULER + ROW * LANES as f32 + 8.0;
/// Where a new moment is made, in short, for a row that has none.
const FIRST: &str = "Go to a later time, then move it";

/// How many points of the waveform have one height.
const WAVE: f32 = 2.0;
/// The most room the name of a sound gets.
const NAME: f32 = 160.0;

/// The fewest frames it zooms in to.
const CLOSEST: f32 = 10.0;

/// The part of the animation that the timeline shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub from: f32,
    pub frames: f32,
}

impl Span {
    pub fn all(last: u32) -> Self {
        Self {
            from: 0.0,
            frames: last as f32,
        }
    }

    pub fn to(self) -> f32 {
        self.from + self.frames
    }

    /// Show `times` as many frames, with `at` staying where it is.
    pub fn zoom(self, times: f32, at: f32, last: u32) -> Self {
        let frames = self.frames * times;
        let frames = frames.max(CLOSEST).min(last as f32);
        Self {
            from: at - (at - self.from) * frames / self.frames,
            frames,
        }
        .inside(last)
    }

    /// The nearest that has nothing before the start or after the end.
    pub fn inside(self, last: u32) -> Self {
        let frames = self.frames.min(last as f32);
        Self {
            from: self.from.clamp(0.0, last as f32 - frames),
            frames,
        }
    }

    pub fn is_closest(self) -> bool {
        self.frames <= CLOSEST
    }
}

/// Frames to points and back, at one size.
#[derive(Clone, Copy)]
pub struct Timeline {
    last: u32,
    span: Span,
    size: [f32; 2],
}

/// What the timeline shows.
pub struct Shown {
    pub last: u32,
    pub span: Span,
    pub frame: f32,
    /// Those that there is room for, and whether there are more above and below.
    pub lanes: Vec<Lane>,
    pub more: [bool; 2],
    pub key: Option<(Channel, u32)>,
    pub block: Option<BlockId>,
    pub fps: u32,
    pub sound: Option<SoundTrack>,
    pub on_sound: bool,
}

/// An animation on the timeline.
pub struct Strip {
    pub block: Block,
    pub name: String,
    /// How many frames it takes before it starts over.
    pub long: u32,
}

/// What a drag on an animation does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Start,
    Middle,
    End,
}

impl Hold {
    /// `block` after a drag of `by` frames. It doesn't go past `last`, unless it
    /// was there already.
    pub fn drag(self, block: Block, by: f32, last: u32) -> Block {
        let by = by.round() as i64;
        let [frame, frames, skip] = [block.frame, block.frames, block.skip].map(i64::from);
        let whole = |n: i64| u32::try_from(n).unwrap_or(0);
        match self {
            Self::Start => {
                let by = by.max(-frame.min(skip)).min(frames - 1);
                Block {
                    frame: whole(frame + by),
                    frames: whole(frames - by),
                    skip: whole(skip + by),
                    ..block
                }
            }
            Self::Middle => {
                let last = (i64::from(last) - 1).max(frame);
                Block {
                    frame: whole((frame + by).clamp(0, last)),
                    ..block
                }
            }
            Self::End => {
                let last = i64::from(last).max(frame + frames);
                Block {
                    frames: whole((frames + by).clamp(1, last - frame)),
                    ..block
                }
            }
        }
    }
}

impl Hold {
    /// `cue` after a drag of `by` frames. What moves lands on a frame, or at an end
    /// of the sound, which is `whole` seconds long. One that is cut at the end of
    /// the video is trimmed from there.
    pub fn drag_sound(self, cue: Cue, by: f32, last: u32, fps: u32, whole: f32) -> Cue {
        if by == 0.0 {
            return cue;
        }
        let fps = fps as f32;
        let to = |from: f32| (from * fps + by).round() / fps;
        let last = last as f32 / fps;
        // A frame is the least, or what there is when that is less.
        let least = (1.0 / fps).min(cue.length);
        match self {
            Self::Start => {
                let first = (cue.start - cue.skip).max(0.0);
                let start = to(cue.start).clamp(first, (cue.end() - least).max(first));
                let cut = start - cue.start;
                Cue {
                    start,
                    skip: (cue.skip + cut).max(0.0),
                    length: cue.length - cut,
                    ..cue
                }
            }
            Self::Middle => {
                let latest = (last - 1.0 / fps).max(cue.start);
                Cue {
                    start: to(cue.start).clamp(0.0, latest),
                    ..cue
                }
            }
            Self::End => {
                let shown = cue.end().min(last.max(cue.start + least));
                let longest = (whole - cue.skip).max(cue.length);
                Cue {
                    length: (to(shown) - cue.start).clamp(least, longest),
                    ..cue
                }
            }
        }
    }
}

/// A row of the timeline.
pub struct Lane {
    /// What its keys are of. The sound has none.
    pub channel: Option<Channel>,
    pub name: String,
    /// The frames that have a key.
    pub keys: Vec<u32>,
    pub strips: Vec<Strip>,
    pub selected: bool,
    /// It is a part of the one above.
    pub is_detail: bool,
}

impl Timeline {
    pub fn new(last: u32, span: Span, size: [f32; 2]) -> Self {
        Self { last, span, size }
    }

    fn width(&self) -> f32 {
        (self.size[0] - NAMES - RIGHT).max(1.0)
    }

    pub fn x(&self, frame: f32) -> f32 {
        NAMES + (frame - self.span.from) * self.width() / self.span.frames
    }

    /// The nearest frame to `x`, from the first to the last. It isn't always
    /// in the span: a drag can go past either side.
    pub fn frame_at(&self, x: f32) -> u32 {
        let frame = self.span.from + self.frames(x - NAMES);
        frame.round().clamp(0.0, self.last as f32) as u32
    }

    /// How many frames are as wide as `points`.
    pub fn frames(&self, points: f32) -> f32 {
        points * self.span.frames / self.width()
    }

    /// Whether a frame is beside the names and not under them, or out of view.
    /// Keys after the end aren't shown either.
    fn shows(&self, frame: f32) -> bool {
        let x = self.x(frame);
        // A frame that sits right on the edge can round to either side.
        frame <= self.last as f32 && x >= NAMES - 0.01 && x <= self.size[0]
    }

    /// The row under `at`, counted from the first that shows.
    pub fn lane_at(&self, at: [f32; 2]) -> Option<usize> {
        let row = (at[1] - RULER) / ROW;
        (row >= 0.0 && row < LANES as f32).then_some(row as usize)
    }

    /// The key under `at`.
    pub fn key_at(&self, lanes: &[Lane], at: [f32; 2]) -> Option<(Channel, u32)> {
        let lane = lanes.get(self.lane_at(at)?)?;
        let off = |frame: u32| (self.x(frame as f32) - at[0]).abs();
        let keys = lane.keys.iter().copied();
        let keys = keys.filter(|frame| self.shows(*frame as f32));
        let near = keys.min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
        let channel = lane.channel?;
        (off(near) <= REACH).then_some((channel, near))
    }

    /// The animation under `at`, and what a drag there does. An end comes before
    /// what it is on, and a later one is on top.
    pub fn block_at(&self, lanes: &[Lane], at: [f32; 2]) -> Option<(Block, Hold)> {
        let lane = lanes.get(self.lane_at(at)?)?;
        if at[0] < NAMES {
            return None;
        }
        let spans = lane.strips.iter().rev().map(|Strip { block, .. }| {
            let [from, to] = [block.frame, block.end()].map(|f| self.x(f as f32));
            (block, from, to)
        });
        let mut nearest: Option<(Block, Hold, f32)> = None;
        for (block, from, to) in spans.clone() {
            // A short one can still be moved.
            let reach = END.min((to - from) / 4.0);
            for (hold, x) in [(Hold::Start, from), (Hold::End, to)] {
                let off = (at[0] - x).abs();
                if off <= reach && nearest.is_none_or(|(_, _, best)| off < best) {
                    nearest = Some((*block, hold, off));
                }
            }
        }
        let mut under = spans.filter(|(_, from, to)| (*from..=*to).contains(&at[0]));
        let end = nearest.map(|(block, hold, _)| (block, hold));
        end.or_else(|| under.next().map(|(block, ..)| (*block, Hold::Middle)))
    }

    /// What a drag of the sound at `at` in its row does, if it is there. As for an animation,
    /// but the end of one that is cut at the end of the video is there.
    pub fn sound_at(&self, cue: Cue, fps: u32, at: [f32; 2]) -> Option<Hold> {
        if at[0] < NAMES {
            return None;
        }
        let [from, to] = self.ends(cue, fps);
        let reach = END.min((to - from) / 4.0);
        let near = |x: f32| (at[0] - x).abs() <= reach;
        if near(from) {
            Some(Hold::Start)
        } else if near(to) {
            Some(Hold::End)
        } else {
            (from..=to).contains(&at[0]).then_some(Hold::Middle)
        }
    }

    /// Where the sound starts, and where it ends or the video does.
    fn ends(&self, cue: Cue, fps: u32) -> [f32; 2] {
        let x = |seconds: f32| self.x((seconds * fps as f32).min(self.last as f32));
        [x(cue.start), x(cue.end())]
    }

    fn row(row: usize) -> f32 {
        RULER + ROW * (row as f32 + 0.5)
    }
}

pub fn name(channel: Channel) -> &'static str {
    match channel {
        Channel::Object(Property::Position) | Channel::Camera(CameraPart::Position) => "Position",
        Channel::Whole(_) => "All of it",
        Channel::Film => "Camera",
        Channel::Object(Property::Rotation) => "Turn",
        Channel::Object(Property::Scale) => "Size",
        Channel::Camera(CameraPart::Target) => "Looks at",
        Channel::Morph(_) => "Face",
    }
}

pub fn draw(world: &World, canvas: &mut Canvas, size: [f32; 2], shown: &Shown) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    let color = |token| theme.color(token);
    let line = Timeline::new(shown.last, shown.span, size);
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

    let playhead = line.shows(shown.frame).then(|| line.x(shown.frame));
    for (lane, row) in shown.lanes.iter().zip(0..) {
        if lane.selected {
            let y = Timeline::row(row) - ROW * 0.5;
            let all = Rect {
                x: 0.0,
                y,
                w: width,
                h: ROW,
            };
            canvas.fill(
                Path::round_rect(all, 0.0),
                color(Token::Raised),
                FillRule::NonZero,
            );
        }
    }
    // The ruler counts in seconds, or parts of one, that leave room for the numbers.
    let fps = shown.fps as f32;
    let step = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 60.0, 120.0]
        .into_iter()
        .find(|step| line.width() * step * fps / shown.span.frames >= 64.0)
        .unwrap_or(300.0);
    let first = (shown.span.from / fps / step).ceil() as u32;
    let marks = (first..).map(|mark| mark as f32 * step);
    for seconds in marks.take_while(|seconds| line.shows(seconds * fps - 1e-3)) {
        let x = line.x(seconds * fps);
        // The playhead's tag would cover part of a number near it, and one past
        // the span would be cut off.
        let fits = x <= width - RIGHT + 0.01;
        if fits && !playhead.is_some_and(|p| (-30.0..22.0).contains(&(x - p))) {
            text(
                canvas,
                format!("{} s", short(seconds)),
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

    for (row, lane) in shown.lanes.iter().enumerate() {
        let y = Timeline::row(row);
        let (indent, ink) = match lane.is_detail {
            true => (28.0, Token::Secondary),
            false => (14.0, Token::Text),
        };
        let name = fitted(&lane.name, NAMES - indent - 8.0);
        text(canvas, name, indent, y - 7.0, color(ink));
        let Some(channel) = lane.channel else {
            if let Some(track) = &shown.sound {
                waveform(canvas, &line, shown, (track, y), &color, &text);
            }
            continue;
        };
        if let [first, .., last] = lane.keys[..] {
            let (from, to) = (line.x(first as f32), line.x(last as f32));
            let [from, to] = [from, to].map(|x| x.clamp(NAMES, width));
            if from < to {
                rule(canvas, [from, y], [to, y], color(Token::StrongStroke), 2.0);
            }
        }
        if lane.keys.is_empty() && lane.strips.is_empty() && lane.selected {
            let from = playhead.filter(|x| *x < NAMES + 200.0);
            let from = from.map_or(NAMES, |x| x.max(NAMES)) + 14.0;
            text(canvas, FIRST.into(), from, y - 7.0, color(Token::Quiet));
        }
        strips(canvas, &line, shown, (&lane.strips, y), &color, &text);
        for frame in lane.keys.iter().filter(|frame| line.shows(**frame as f32)) {
            let x = line.x(*frame as f32);
            let selected = shown.key == Some((channel, *frame));
            let (half, fill) = match (selected, lane.is_detail) {
                (true, _) => (KEY + 1.5, Token::Accent),
                (false, true) => (KEY - 1.0, Token::Tertiary),
                (false, false) => (KEY, Token::Secondary),
            };
            let diamond = [[x, y - half], [x + half, y], [x, y + half], [x - half, y]];
            canvas.fill(Path::polygon(&diamond), color(fill), FillRule::NonZero);
        }
    }
    let ends = [RULER + 2.0, height - 10.0];
    for (more, (y, way)) in shown
        .more
        .into_iter()
        .zip(ends.into_iter().zip([1.0, -1.0]))
    {
        if more {
            let x = NAMES - 12.0;
            let tip = [[x, y], [x + 4.0, y + 5.0 * way], [x - 4.0, y + 5.0 * way]];
            canvas.fill(
                Path::polygon(&tip),
                color(Token::Tertiary),
                FillRule::NonZero,
            );
        }
    }

    if shown.span != Span::all(shown.last) {
        // Which part of the whole this is.
        let along = |frame: f32| NAMES + frame / shown.last as f32 * line.width();
        let y = height - 3.0;
        let mut bar = |from, to, ink| {
            canvas.stroke(
                Path::line([along(from), y], [along(to), y]),
                color(ink),
                Stroke::solid(3.0).with_cap(Cap::Round),
            );
        };
        bar(0.0, shown.last as f32, Token::SubtleStroke);
        bar(shown.span.from, shown.span.to(), Token::Secondary);
    }

    let Some(x) = playhead else {
        return;
    };
    rule(
        canvas,
        [x, RULER - 6.0],
        [x, height],
        color(Token::Accent),
        1.5,
    );
    let label = format!("{:.1}", shown.frame / fps);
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

/// The animations of a character. Where one turns into the next, a line goes up.
fn strips(
    canvas: &mut Canvas,
    line: &Timeline,
    shown: &Shown,
    (strips, y): (&[Strip], f32),
    color: &impl Fn(Token) -> Color,
    text: &impl Fn(&mut Canvas, String, f32, f32, Color),
) {
    let (top, bottom) = (y - ROW * 0.5 + 2.0, y + ROW * 0.5 - 2.0);
    let edge = line.size[0];
    let x = |frame: u32| line.x(frame as f32).clamp(NAMES, edge);
    let mut before = 0;
    for Strip { block, name, long } in strips {
        let (from, to) = (x(block.frame), x(block.end()));
        // One that only moves the face can be over a part of another.
        let inside = before > block.end();
        let mixed = x(if inside { 0 } else { before }.max(block.frame));
        before = before.max(block.end());
        if to - from < 0.5 {
            continue;
        }
        let selected = shown.block == Some(block.id);
        let (fill, ink) = if selected {
            (Token::Accent, Token::OnAccent)
        } else {
            (Token::ControlPressed, Token::Text)
        };
        let shape = Path::polygon(&[[from, bottom], [mixed, top], [to, top], [to, bottom]]);
        canvas.fill(shape.clone(), color(fill), FillRule::NonZero);
        canvas.stroke(shape, color(Token::StrongStroke), Stroke::solid(1.0));
        // Where it starts over.
        let first = (block.skip / long + 1) * long - block.skip;
        for start in (first..block.frames).step_by(*long as usize) {
            let at = line.x((block.frame + start) as f32);
            if at > from && at < to {
                rule(canvas, [at, bottom - 6.0], [at, bottom], color(ink), 1.0);
            }
        }
        let name = fitted(name, to - mixed - 12.0);
        text(canvas, name, mixed + 6.0, y - 7.0, color(ink));
    }
}

/// `name`, or as much of it as `width` has room for.
fn fitted(name: &str, width: f32) -> String {
    let fits = (width / 7.0).max(0.0) as usize;
    if name.chars().count() <= fits {
        return name.to_owned();
    }
    let short: String = name.chars().take(fits.saturating_sub(1)).collect();
    if short.is_empty() {
        short
    } else {
        short + "…"
    }
}

/// The sound, as loud as it is heard. Its name is at its start.
fn waveform(
    canvas: &mut Canvas,
    line: &Timeline,
    shown: &Shown,
    (track, y): (&SoundTrack, f32),
    color: &impl Fn(Token) -> Color,
    text: &impl Fn(&mut Canvas, String, f32, f32, Color),
) {
    let half = ROW * 0.5 - 2.0;
    let cue = track.cue();
    let [start, end] = line.ends(cue, shown.fps);
    let [from, to] = [start, end].map(|x| x.clamp(NAMES, line.size[0]));
    if to - from < 0.5 {
        return;
    }
    let (fill, wave, ink) = if shown.on_sound {
        (Token::Accent, Token::OnAccent, Token::OnAccent)
    } else {
        (Token::ControlPressed, Token::Secondary, Token::Text)
    };
    let strip = Rect {
        x: from,
        y: y - half,
        w: to - from,
        h: half * 2.0,
    };
    let shape = Path::round_rect(strip, 3.0);
    canvas.fill(shape.clone(), color(fill), FillRule::NonZero);
    // One shape for all of it: along the top, and back along the bottom.
    let seconds = |x: f32| cue.skip + line.frames(x - start) / shown.fps as f32;
    let steps = ((to - from) / WAVE).ceil() as usize;
    let top: Vec<[f32; 2]> = (0..=steps)
        .map(|step| {
            let x = (from + step as f32 * WAVE).min(to);
            let loud = track.sound().loudest(seconds(x), seconds(x + WAVE)) * cue.volume;
            // The root, or a voice would hardly show beside a drum.
            [x, loud.min(1.0).sqrt() * (half - 2.0) + 0.5]
        })
        .collect();
    let under = top.iter().rev().map(|[x, loud]| [*x, y + loud]);
    let points: Vec<_> = top.iter().map(|[x, loud]| [*x, y - loud]).collect();
    let points: Vec<_> = points.into_iter().chain(under).collect();
    canvas.fill(Path::polygon(&points), color(wave), FillRule::NonZero);

    let name = fitted(track.name(), (to - from - 12.0).min(NAME));
    if !name.is_empty() {
        // The wave would make it hard to read.
        let under = Rect {
            w: name.chars().count() as f32 * 7.0 + 10.0,
            ..strip
        };
        canvas.fill(Path::round_rect(under, 3.0), color(fill), FillRule::NonZero);
        text(canvas, name, from + 6.0, y - 7.0, color(ink));
    }
    canvas.stroke(shape, color(Token::StrongStroke), Stroke::solid(1.0));
}

/// Without decimals that say nothing.
fn short(seconds: f32) -> String {
    let text = format!("{seconds:.1}");
    text.trim_end_matches(".0").to_owned()
}

fn rule(canvas: &mut Canvas, from: [f32; 2], to: [f32; 2], color: Color, width: f32) {
    canvas.stroke(Path::line(from, to), color, Stroke::solid(width));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_points_agree() {
        let zoomed = Span {
            from: 33.3,
            frames: 20.0,
        };
        for span in [Span::all(120), zoomed] {
            let line = Timeline::new(120, span, [900.0, HEIGHT]);
            for frame in 0..=120 {
                assert_eq!(line.frame_at(line.x(frame as f32)), frame);
            }
        }
        let line = Timeline::new(120, Span::all(120), [900.0, HEIGHT]);
        assert_eq!(line.frame_at(-50.0), 0);
        assert_eq!(line.frame_at(5000.0), 120);
    }

    #[test]
    fn the_ends_of_a_sound_trim_it_and_the_middle_moves_it() {
        let cue = Cue {
            start: 1.0,
            skip: 0.5,
            length: 10.0,
            volume: 1.0,
        };
        // Four seconds at 30 frames a second, and a sound of eleven and a bit.
        let drag = |hold: Hold, cue, by| hold.drag_sound(cue, by, 120, 30, 11.01);
        let said = |cue: Cue| [cue.start, cue.skip, cue.length].map(|s| (s * 1e3).round() / 1e3);
        let after = |hold, by| said(drag(hold, cue, by));
        assert_eq!(after(Hold::Middle, 15.2), [1.5, 0.5, 10.0]);
        assert_eq!(after(Hold::Middle, -99.0), [0.0, 0.5, 10.0]);
        assert_eq!(after(Hold::Middle, 999.0), [3.967, 0.5, 10.0]);
        assert_eq!(after(Hold::Start, 15.0), [1.5, 1.0, 9.5]);
        assert_eq!(after(Hold::Start, -99.0), [0.5, 0.0, 10.5], "all of it");
        // Its end is where the video ends, and a click changes nothing.
        assert_eq!(after(Hold::End, -30.0), [1.0, 0.5, 2.0]);
        assert_eq!(after(Hold::End, -999.0), [1.0, 0.5, 0.033]);
        assert_eq!(drag(Hold::End, cue, 0.0), cue);
        let short = Cue { length: 2.0, ..cue };
        assert_eq!(said(drag(Hold::End, short, 9999.0)), [1.0, 0.5, 10.51]);
        // Between two frames, at a rate it wasn't placed at, it lands on one.
        let between = Cue { start: 1.01, ..cue };
        assert_eq!(said(drag(Hold::Middle, between, 1.0))[0], 1.033);
        // Taking the length off its end again gives a little less than its start.
        let rounded = Cue {
            start: 1.993_813_4,
            length: 0.025_336_977,
            skip: 0.0,
            volume: 1.0,
        };
        assert!(rounded.end() - rounded.length < rounded.start);
        assert_eq!(drag(Hold::Start, rounded, 3.0), rounded);
        // It is shorter than a frame.
        let blip = Cue {
            length: 0.01,
            ..cue
        };
        for hold in [Hold::Start, Hold::Middle, Hold::End] {
            let after = drag(hold, blip, -3.0);
            assert!(after.length > 0.0 && after.start >= 0.0, "{after:?}");
        }
    }

    #[test]
    fn zooming_keeps_the_frame_under_the_pointer_and_stays_inside() {
        let size = [900.0, HEIGHT];
        let all = Span::all(1800);
        let near = all.zoom(0.1, 600.0, 1800);
        assert_eq!(near.frames, 180.0);
        let x = |span| Timeline::new(1800, span, size).x(600.0);
        assert!((x(all) - x(near)).abs() < 0.01);
        assert!(near.zoom(1e-6, 600.0, 1800).is_closest());
        assert_eq!(near.zoom(1e6, 600.0, 1800), all);
        let end = near.zoom(1.0, 600.0, 1800);
        let end = Span { from: 1e6, ..end }.inside(1800);
        assert_eq!(end.to(), 1800.0);
        // Shorter than the closest it goes.
        assert_eq!(Span::all(4).zoom(0.5, 2.0, 4), Span::all(4));
    }
}
