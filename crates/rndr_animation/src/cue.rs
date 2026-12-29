//! Cutscene subtitle beats, audio/SFX cues, event markers, and shot transitions.
//!
//! All authored cue and transition types are headless, deterministic, and
//! serializable via `serde`. Color fields are stored as `[f32; 4]` RGBA arrays
//! and converted to [`rndr_core::Color`] at paint time with [`color_from_rgba`].

use crate::math::{clamp01, hash_signed, hash_unit, lerp, lerp_color, scale_alpha, Vec2};
use rndr_core::{
    style_of, text_engine, Color, FontStyle, GradientStop, Rect, TextAlign, TextStyle, World,
    FONT_WEIGHT_BOLD, FONT_WEIGHT_REGULAR,
};
use rndr_paint::{Canvas, Cap, FillRule, Path, PathGradient, SceneLayer, Stroke, TextSource};
use serde::{Deserialize, Serialize};

/// Convert a serializable `[r, g, b, a]` array into a clamped [`Color`].
///
/// Non-finite channels clamp to `0.0`; finite channels clamp to `0.0..=1.0`.
#[inline]
pub fn color_from_rgba(rgba: [f32; 4]) -> Color {
    Color::rgba(
        // design-lint: Decodes serialized cue RGBA array.
        clamp01(rgba[0]),
        clamp01(rgba[1]),
        clamp01(rgba[2]),
        clamp01(rgba[3]),
    )
}

/// Convert a [`Color`] into a serializable `[r, g, b, a]` array.
#[inline]
pub const fn rgba_from_color(color: Color) -> [f32; 4] {
    [color.r, color.g, color.b, color.a]
}

/// Visual emphasis preset for a [`SubtitleCue`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubtitleEmphasis {
    /// Standard anime dialogue caption positioned above the bottom letterbox bar.
    #[default]
    Normal,
    /// Heightened bold dialogue with high-contrast crimson accents.
    Dramatic,
    /// Quiet or parenthetical line rendered smaller, italicized, and softer.
    Whisper,
    /// Centered eyecatch / chapter title card with horizontal cinema rules.
    TitleCard,
}

/// A single timed cutscene subtitle or title-card cue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubtitleCue {
    /// Optional speaker name rendered on a nameplate pill above the caption.
    pub speaker: Option<String>,
    /// Full subtitle text (UTF-8, including CJK / emoji / multi-line strings).
    pub text: String,
    /// First timeline frame on which this cue is active (inclusive).
    pub start_frame: u64,
    /// Timeline frame on which this cue ends (exclusive).
    pub end_frame: u64,
    /// Typographic and plate emphasis style.
    pub emphasis: SubtitleEmphasis,
    /// Optional typewriter reveal duration in frames (`0` reveals instantly).
    pub reveal_frames: u32,
}

impl SubtitleCue {
    /// Construct a [`SubtitleEmphasis::Normal`] cue with instant reveal and no speaker.
    pub fn new(text: impl Into<String>, start_frame: u64, end_frame: u64) -> Self {
        Self {
            speaker: None,
            text: text.into(),
            start_frame,
            end_frame,
            emphasis: SubtitleEmphasis::Normal,
            reveal_frames: 0,
        }
    }

    /// Attach a speaker name to this subtitle cue.
    pub fn with_speaker(mut self, speaker: impl Into<String>) -> Self {
        self.speaker = Some(speaker.into());
        self
    }

    /// Set the visual [`SubtitleEmphasis`] for this cue.
    pub const fn with_emphasis(mut self, emphasis: SubtitleEmphasis) -> Self {
        self.emphasis = emphasis;
        self
    }

    /// Set the typewriter reveal duration in frames (`0` = instant).
    pub const fn with_reveal_frames(mut self, reveal_frames: u32) -> Self {
        self.reveal_frames = reveal_frames;
        self
    }

    /// Returns `true` when `frame` lies in the half-open interval
    /// `[start_frame, end_frame)`.
    #[inline]
    pub const fn is_active(&self, frame: u64) -> bool {
        frame >= self.start_frame && frame < self.end_frame
    }

    /// Return the visible UTF-8 prefix of [`Self::text`] at fractional `frame`.
    ///
    /// Slices strictly on Unicode scalar boundaries via `char_indices()`, so
    /// multi-byte scripts (Japanese, CJK, emoji, accented Latin) never panic.
    /// Returns `""` before `start_frame` or for `NaN` inputs, and the full
    /// string when `reveal_frames == 0` or once reveal completes.
    pub fn visible_text(&self, frame: f64) -> &str {
        let start = self.start_frame as f64;
        if frame.is_nan() || frame < start {
            return "";
        }
        if !frame.is_finite() || self.reveal_frames == 0 || self.text.is_empty() {
            return &self.text;
        }
        let elapsed = frame - start;
        let reveal = self.reveal_frames as f64;
        if elapsed >= reveal {
            return &self.text;
        }
        let progress = (elapsed / reveal).clamp(0.0, 1.0);
        let total_chars = self.text.chars().count();
        let visible_chars = (progress * total_chars as f64).floor() as usize;
        if visible_chars == 0 {
            return "";
        }
        if visible_chars >= total_chars {
            return &self.text;
        }
        match self.text.char_indices().nth(visible_chars) {
            Some((byte_idx, _)) => &self.text[..byte_idx],
            None => &self.text,
        }
    }
}

/// Ordered collection of [`SubtitleCue`] entries for a cutscene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubtitleTrack {
    /// Authored subtitle cues.
    pub cues: Vec<SubtitleCue>,
}

impl SubtitleTrack {
    /// Create an empty subtitle track.
    pub const fn new() -> Self {
        Self { cues: Vec::new() }
    }

    /// Append a [`SubtitleCue`] to the track.
    pub fn push(&mut self, cue: SubtitleCue) {
        self.cues.push(cue);
    }

    /// Borrow all authored subtitle cues.
    #[inline]
    pub fn cues(&self) -> &[SubtitleCue] {
        &self.cues
    }

    /// Number of cues in the track.
    #[inline]
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    /// Returns `true` when the track contains no cues.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Return the active [`SubtitleCue`] at `frame`, if any.
    ///
    /// If multiple cues overlap at `frame`, the cue with the latest
    /// `start_frame` (breaking ties by later insertion order) wins.
    pub fn active(&self, frame: u64) -> Option<&SubtitleCue> {
        self.cues
            .iter()
            .filter(|cue| cue.is_active(frame))
            .max_by_key(|cue| cue.start_frame)
    }

    /// Return all non-empty cues whose `start_frame` was entered between
    /// `prev_frame_exclusive` and `current_frame_inclusive`, ordered
    /// chronologically by `start_frame`.
    pub fn started_between(
        &self,
        prev_frame_exclusive: Option<u64>,
        current_frame_inclusive: u64,
    ) -> Vec<&SubtitleCue> {
        let mut fired: Vec<&SubtitleCue> = self
            .cues
            .iter()
            .filter(|cue| {
                cue.start_frame < cue.end_frame
                    && frame_in_window(
                        cue.start_frame,
                        prev_frame_exclusive,
                        current_frame_inclusive,
                    )
            })
            .collect();
        fired.sort_by_key(|cue| cue.start_frame);
        fired
    }

    /// Paint a single [`SubtitleCue`] onto `canvas` inside `viewport`, safely
    /// positioned above `letterbox_bar_height`.
    ///
    /// Delegates to the free function [`paint_subtitle`].
    pub fn paint_subtitle(
        world: &World,
        canvas: &mut Canvas,
        viewport: Rect,
        cue: &SubtitleCue,
        frame: f64,
        letterbox_bar_height: f32,
    ) {
        paint_subtitle(world, canvas, viewport, cue, frame, letterbox_bar_height);
    }

    /// Paint whichever cue is active at `frame.floor()` (if any).
    pub fn paint_active(
        &self,
        world: &World,
        canvas: &mut Canvas,
        viewport: Rect,
        frame: f64,
        letterbox_bar_height: f32,
    ) {
        if !frame.is_finite() || frame < 0.0 {
            return;
        }
        let frame_idx = frame.floor() as u64;
        if let Some(cue) = self.active(frame_idx) {
            paint_subtitle(world, canvas, viewport, cue, frame, letterbox_bar_height);
        }
    }
}

/// Paint a crisp anime subtitle plate and caption safely positioned above the
/// bottom letterbox bar.
///
/// Dialogue emphases (`Normal`, `Dramatic`, `Whisper`) render a rounded cinema
/// caption plate anchored above `viewport.y + viewport.h - letterbox_bar_height`,
/// with an optional speaker nameplate pill and drop-shadowed text.
/// [`SubtitleEmphasis::TitleCard`] renders a vertically centered eyecatch card
/// framed by hairline rules inside the safe letterbox area.
pub fn paint_subtitle(
    world: &World,
    canvas: &mut Canvas,
    viewport: Rect,
    cue: &SubtitleCue,
    frame: f64,
    letterbox_bar_height: f32,
) {
    if !viewport.w.is_finite() || !viewport.h.is_finite() || viewport.w <= 0.0 || viewport.h <= 0.0
    {
        return;
    }
    let visible = cue.visible_text(frame);
    if visible.is_empty() {
        return;
    }

    let bar_h = if letterbox_bar_height.is_finite() {
        letterbox_bar_height.clamp(0.0, viewport.h * 0.45)
    } else {
        0.0
    };
    let safe_top = viewport.y + bar_h;
    let safe_bottom = viewport.y + viewport.h - bar_h;
    let safe_h = (safe_bottom - safe_top).max(1.0);

    let (body_style, palette) = subtitle_style_and_palette(world, viewport.h, cue.emphasis);

    let margin_x = (viewport.w * 0.08).clamp(16.0, 96.0);
    let max_plate_w = (viewport.w - 2.0 * margin_x).max(40.0);
    let pad_x = (body_style.size * 1.1).clamp(14.0, 34.0);
    let pad_y = (body_style.size * 0.52).clamp(8.0, 20.0);
    let max_text_w = (max_plate_w - 2.0 * pad_x).max(24.0);

    let engine = text_engine(world);
    // Measure full text so the subtitle plate stays stable across typewriter frames.
    let full_layout = engine.layout(&cue.text, &body_style, &[], max_text_w);
    let min_text_w = (body_style.size * 2.0).min(max_text_w);
    let text_w = (full_layout.width + 16.0).clamp(min_text_w, max_text_w);
    let text_h = full_layout.height.max(body_style.size * 1.2);

    let plate_w = (text_w + 2.0 * pad_x).min(max_plate_w);
    let plate_h = text_h + 2.0 * pad_y;
    let plate_x = viewport.x + (viewport.w - plate_w) * 0.5;

    let speaker_text = cue
        .speaker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    canvas.push_layer(SceneLayer::scissor(viewport));

    match cue.emphasis {
        SubtitleEmphasis::TitleCard => {
            let plate_y = safe_top + ((safe_h - plate_h) * 0.5).max(0.0);
            let card_rect = Rect {
                x: plate_x,
                y: plate_y,
                w: plate_w,
                h: plate_h,
            };
            canvas.fill(
                Path::round_rect(card_rect, 4.0),
                palette.plate_bg,
                FillRule::NonZero,
            );

            // Top and bottom cinema hairline rules framing the title card.
            let rule_inset = (plate_w * 0.08).min(28.0);
            let rule_stroke = Stroke::solid(1.5).with_cap(Cap::Round);
            canvas.stroke(
                Path::line(
                    [plate_x + rule_inset, plate_y + 2.0],
                    [plate_x + plate_w - rule_inset, plate_y + 2.0],
                ),
                palette.accent,
                rule_stroke.clone(),
            );
            canvas.stroke(
                Path::line(
                    [plate_x + rule_inset, plate_y + plate_h - 2.0],
                    [plate_x + plate_w - rule_inset, plate_y + plate_h - 2.0],
                ),
                palette.accent,
                rule_stroke,
            );

            // Optional kicker / episode label centered above the title card.
            if let Some(kicker) = speaker_text {
                let mut kicker_style = body_style.clone();
                kicker_style.size = (body_style.size * 0.45).clamp(11.0, 20.0);
                kicker_style.letter_spacing = 2.4;
                let kicker_layout = engine.layout(kicker, &kicker_style, &[], max_text_w);
                let kicker_w = kicker_layout.width.clamp(1.0, max_text_w);
                let kicker_h = kicker_layout.height.max(kicker_style.size * 1.2);
                let kicker_x = viewport.x + (viewport.w - kicker_w) * 0.5;
                let kicker_y = (plate_y - kicker_h - 12.0).max(safe_top + 4.0);
                paint_shadowed_text(
                    world,
                    canvas,
                    kicker,
                    kicker_style,
                    (kicker_w + 16.0).min(max_text_w),
                    [kicker_x, kicker_y],
                    palette.accent,
                );
            }

            let text_x = plate_x + (plate_w - text_w) * 0.5;
            let text_y = plate_y + pad_y;
            paint_shadowed_text(
                world,
                canvas,
                visible,
                body_style,
                text_w,
                [text_x, text_y],
                palette.text,
            );
        }
        SubtitleEmphasis::Normal | SubtitleEmphasis::Dramatic | SubtitleEmphasis::Whisper => {
            let bottom_gap = (safe_h * 0.045).clamp(10.0, 36.0);
            let plate_y = (safe_bottom - bottom_gap - plate_h).max(safe_top + 8.0);
            let plate_rect = Rect {
                x: plate_x,
                y: plate_y,
                w: plate_w,
                h: plate_h,
            };
            let corner_r = if cue.emphasis == SubtitleEmphasis::Dramatic {
                4.0
            } else {
                8.0
            };

            canvas.fill_stroke(
                Path::round_rect(plate_rect, corner_r),
                palette.plate_bg,
                FillRule::NonZero,
                palette.plate_border,
                Stroke::solid(if cue.emphasis == SubtitleEmphasis::Dramatic {
                    1.75
                } else {
                    1.0
                }),
            );

            if cue.emphasis == SubtitleEmphasis::Dramatic {
                let bar_w = 4.0;
                let bar_inset = 5.0;
                let bar_h_inner = (plate_h - 2.0 * bar_inset).max(4.0);
                let left_bar = Rect {
                    x: plate_x + 3.0,
                    y: plate_y + bar_inset,
                    w: bar_w,
                    h: bar_h_inner,
                };
                let right_bar = Rect {
                    x: plate_x + plate_w - 3.0 - bar_w,
                    y: plate_y + bar_inset,
                    w: bar_w,
                    h: bar_h_inner,
                };
                canvas.fill(
                    Path::round_rect(left_bar, 2.0),
                    palette.accent,
                    FillRule::NonZero,
                );
                canvas.fill(
                    Path::round_rect(right_bar, 2.0),
                    palette.accent,
                    FillRule::NonZero,
                );
            }

            if let Some(speaker) = speaker_text {
                let mut speaker_style = style_of(world);
                speaker_style.size = (body_style.size * 0.72).clamp(11.0, 18.0);
                speaker_style.weight = FONT_WEIGHT_BOLD;
                speaker_style.style = FontStyle::Normal;
                speaker_style.align = TextAlign::Start;
                speaker_style.letter_spacing = 0.5;
                let speaker_layout = engine.layout(speaker, &speaker_style, &[], max_text_w);
                let pill_pad_x = 10.0;
                let pill_pad_y = 4.0;
                let accent_w = 3.0;
                let pill_w =
                    (speaker_layout.width + 2.0 * pill_pad_x + accent_w + 4.0).min(plate_w);
                let pill_h =
                    speaker_layout.height.max(speaker_style.size * 1.15) + 2.0 * pill_pad_y;
                let pill_x = plate_x + 12.0;
                let pill_y = (plate_y - pill_h + 2.0).max(safe_top + 4.0);
                let pill_rect = Rect {
                    x: pill_x,
                    y: pill_y,
                    w: pill_w,
                    h: pill_h,
                };
                canvas.fill_stroke(
                    Path::round_rect(pill_rect, 4.0),
                    crate::style::SUBTITLE_SPEAKER_BG,
                    FillRule::NonZero,
                    palette.plate_border,
                    Stroke::solid(1.0),
                );
                canvas.fill(
                    Path::round_rect(
                        Rect {
                            x: pill_x + 3.0,
                            y: pill_y + 3.0,
                            w: accent_w,
                            h: (pill_h - 6.0).max(2.0),
                        },
                        1.5,
                    ),
                    palette.accent,
                    FillRule::NonZero,
                );
                let speaker_text_w = (pill_w - 2.0 * pill_pad_x - accent_w).max(16.0);
                paint_shadowed_text(
                    world,
                    canvas,
                    speaker,
                    speaker_style,
                    speaker_text_w,
                    [pill_x + pill_pad_x + accent_w, pill_y + pill_pad_y],
                    palette.accent,
                );
            }

            let text_x = plate_x + (plate_w - text_w) * 0.5;
            let text_y = plate_y + pad_y;
            paint_shadowed_text(
                world,
                canvas,
                visible,
                body_style,
                text_w,
                [text_x, text_y],
                palette.text,
            );
        }
    }

    canvas.pop_layer();
}

struct SubtitlePalette {
    plate_bg: Color,
    plate_border: Color,
    text: Color,
    accent: Color,
}

fn subtitle_style_and_palette(
    world: &World,
    viewport_h: f32,
    emphasis: SubtitleEmphasis,
) -> (TextStyle, SubtitlePalette) {
    let mut style = style_of(world);
    style.align = TextAlign::Center;
    style.line_height = Some(1.3);

    let palette = match emphasis {
        SubtitleEmphasis::Normal => {
            style.size = (viewport_h * 0.032).clamp(14.0, 26.0);
            style.weight = FONT_WEIGHT_REGULAR;
            style.style = FontStyle::Normal;
            SubtitlePalette {
                plate_bg: crate::style::SUBTITLE_NORMAL_BG,
                plate_border: crate::style::SUBTITLE_NORMAL_BORDER,
                text: crate::style::SUBTITLE_NORMAL_TEXT,
                accent: crate::style::SUBTITLE_NORMAL_ACCENT,
            }
        }
        SubtitleEmphasis::Dramatic => {
            style.size = (viewport_h * 0.042).clamp(18.0, 34.0);
            style.weight = FONT_WEIGHT_BOLD;
            style.style = FontStyle::Normal;
            style.letter_spacing = 0.6;
            style.line_height = Some(1.25);
            SubtitlePalette {
                plate_bg: crate::style::SUBTITLE_DRAMATIC_BG,
                plate_border: crate::style::SUBTITLE_DRAMATIC_BORDER,
                text: crate::style::SUBTITLE_DRAMATIC_TEXT,
                accent: crate::style::SUBTITLE_DRAMATIC_ACCENT,
            }
        }
        SubtitleEmphasis::Whisper => {
            style.size = (viewport_h * 0.026).clamp(12.0, 21.0);
            style.weight = FONT_WEIGHT_REGULAR;
            style.style = FontStyle::Italic;
            SubtitlePalette {
                plate_bg: crate::style::SUBTITLE_WHISPER_BG,
                plate_border: crate::style::SUBTITLE_WHISPER_BORDER,
                text: crate::style::SUBTITLE_WHISPER_TEXT,
                accent: crate::style::SUBTITLE_WHISPER_ACCENT,
            }
        }
        SubtitleEmphasis::TitleCard => {
            style.size = (viewport_h * 0.056).clamp(22.0, 48.0);
            style.weight = FONT_WEIGHT_BOLD;
            style.style = FontStyle::Normal;
            style.letter_spacing = 1.8;
            style.line_height = Some(1.2);
            SubtitlePalette {
                plate_bg: crate::style::SUBTITLE_TITLE_BG,
                plate_border: crate::style::SUBTITLE_TITLE_BORDER,
                text: crate::style::SUBTITLE_TITLE_TEXT,
                accent: crate::style::SUBTITLE_TITLE_ACCENT,
            }
        }
    };
    (style, palette)
}

fn paint_shadowed_text(
    world: &World,
    canvas: &mut Canvas,
    text: &str,
    style: TextStyle,
    max_width: f32,
    origin: [f32; 2],
    color: Color,
) {
    canvas.text(
        world,
        TextSource {
            text: text.to_string(),
            style: style.clone(),
            spans: Vec::new(),
            max_width,
            origin: [origin[0] + 1.5, origin[1] + 1.5],
            color: crate::style::SUBTITLE_TEXT_SHADOW,
        },
    );
    canvas.text(
        world,
        TextSource {
            text: text.to_string(),
            style,
            spans: Vec::new(),
            max_width,
            origin,
            color,
        },
    );
}

/// Logical mixer bus for an [`AudioCue`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioChannel {
    /// Background music score.
    Bgm,
    /// Sound effects (impacts, slashes, footsteps, UI hits).
    #[default]
    Sfx,
    /// Character voice lines.
    Voice,
    /// Environmental bed and room tone.
    Ambience,
}

/// A frame-accurate audio or SFX trigger emitted during cutscene playback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioCue {
    /// Application-defined sound asset or bank identifier.
    pub id: String,
    /// Target mixer channel.
    pub channel: AudioChannel,
    /// Timeline frame at which this cue fires.
    pub trigger_frame: u64,
    /// Linear gain multiplier (`1.0` = unity).
    pub volume: f32,
    /// Playback speed / pitch multiplier (`1.0` = nominal).
    pub pitch: f32,
    /// Stereo pan in `-1.0..=1.0` (`-1.0` full left, `0.0` center, `1.0` full right).
    pub pan: f32,
}

impl AudioCue {
    /// Construct an audio cue with unity volume (`1.0`), nominal pitch (`1.0`),
    /// and centered pan (`0.0`).
    pub fn new(id: impl Into<String>, channel: AudioChannel, trigger_frame: u64) -> Self {
        Self {
            id: id.into(),
            channel,
            trigger_frame,
            volume: 1.0,
            pitch: 1.0,
            pan: 0.0,
        }
    }

    /// Set linear playback [`Self::volume`].
    pub const fn with_volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    /// Set playback [`Self::pitch`] multiplier.
    pub const fn with_pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    /// Set stereo [`Self::pan`], clamping finite values to `-1.0..=1.0`.
    pub fn with_pan(mut self, pan: f32) -> Self {
        self.pan = if pan.is_finite() {
            pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self
    }
}

/// Collection of [`AudioCue`] markers evaluated on timeline advance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    /// Authored audio cues.
    pub cues: Vec<AudioCue>,
}

impl AudioTrack {
    /// Create an empty audio cue track.
    pub const fn new() -> Self {
        Self { cues: Vec::new() }
    }

    /// Append an [`AudioCue`] to the track.
    pub fn push(&mut self, cue: AudioCue) {
        self.cues.push(cue);
    }

    /// Borrow all authored audio cues.
    #[inline]
    pub fn cues(&self) -> &[AudioCue] {
        &self.cues
    }

    /// Number of cues in the track.
    #[inline]
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    /// Returns `true` when the track contains no cues.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Return all audio cues triggered when advancing from `prev_frame_exclusive`
    /// to `current_frame_inclusive`, ordered chronologically by `trigger_frame`.
    ///
    /// - When `prev_frame_exclusive` is `None`, all cues in `0..=current_frame_inclusive`
    ///   fire (including frame `0`).
    /// - When `prev_frame_exclusive` is `Some(prev)` and `current_frame_inclusive <= prev`,
    ///   nothing fires (repeat frames never double-fire).
    /// - Multi-frame jumps return every cue in `(prev, current_frame_inclusive]`.
    pub fn triggered_between(
        &self,
        prev_frame_exclusive: Option<u64>,
        current_frame_inclusive: u64,
    ) -> Vec<&AudioCue> {
        let mut fired: Vec<&AudioCue> = self
            .cues
            .iter()
            .filter(|cue| {
                frame_in_window(
                    cue.trigger_frame,
                    prev_frame_exclusive,
                    current_frame_inclusive,
                )
            })
            .collect();
        fired.sort_by_key(|cue| cue.trigger_frame);
        fired
    }
}

/// A frame-accurate application event marker emitted during cutscene playback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventCue {
    /// Semantic event name (e.g. `"spawn_boss"`, `"unlock_input"`).
    pub name: String,
    /// Optional structured or text payload associated with the event.
    pub payload: Option<String>,
    /// Timeline frame at which this event fires.
    pub trigger_frame: u64,
}

impl EventCue {
    /// Construct an event cue without a payload.
    pub fn new(name: impl Into<String>, trigger_frame: u64) -> Self {
        Self {
            name: name.into(),
            payload: None,
            trigger_frame,
        }
    }

    /// Attach an optional [`Self::payload`] string to this event cue.
    pub fn with_payload(mut self, payload: impl Into<String>) -> Self {
        self.payload = Some(payload.into());
        self
    }
}

/// Collection of [`EventCue`] markers evaluated on timeline advance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventTrack {
    /// Authored event cues.
    pub cues: Vec<EventCue>,
}

impl EventTrack {
    /// Create an empty event track.
    pub const fn new() -> Self {
        Self { cues: Vec::new() }
    }

    /// Append an [`EventCue`] to the track.
    pub fn push(&mut self, cue: EventCue) {
        self.cues.push(cue);
    }

    /// Borrow all authored event cues.
    #[inline]
    pub fn cues(&self) -> &[EventCue] {
        &self.cues
    }

    /// Number of cues in the track.
    #[inline]
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    /// Returns `true` when the track contains no cues.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Return all event cues triggered when advancing from `prev_frame_exclusive`
    /// to `current_frame_inclusive`, ordered chronologically by `trigger_frame`.
    ///
    /// Follows the same interval rules as [`AudioTrack::triggered_between`].
    pub fn triggered_between(
        &self,
        prev_frame_exclusive: Option<u64>,
        current_frame_inclusive: u64,
    ) -> Vec<&EventCue> {
        let mut fired: Vec<&EventCue> = self
            .cues
            .iter()
            .filter(|cue| {
                frame_in_window(
                    cue.trigger_frame,
                    prev_frame_exclusive,
                    current_frame_inclusive,
                )
            })
            .collect();
        fired.sort_by_key(|cue| cue.trigger_frame);
        fired
    }
}

/// Unified cue output emitted by a cutscene player on `step()`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FiredCue {
    /// An [`AudioCue`] triggered on this step.
    Audio(AudioCue),
    /// An [`EventCue`] triggered on this step.
    Event(EventCue),
    /// A [`SubtitleCue`] became active on this step.
    SubtitleStarted(SubtitleCue),
    /// Playback transitioned to a different shot.
    ShotChanged {
        /// Zero-based index of the newly active shot.
        shot_index: usize,
        /// Authored name of the newly active shot.
        shot_name: String,
    },
}

/// High-impact anime shot transition overlay painted across a shot boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ShotTransition {
    /// Instantaneous hard cut with zero transition duration.
    #[default]
    Cut,
    /// Smooth fade-out to `rgba` (peaking at `progress = 0.5`) and fade-in.
    Fade {
        /// RGBA overlay color (`0.0..=1.0` per channel).
        rgba: [f32; 4],
        /// Total duration of the fade in timeline frames.
        duration_frames: u32,
    },
    /// High-energy anime flash: sharp spike to bright `rgba`, slower ease-out.
    Flash {
        /// RGBA flash color (`0.0..=1.0` per channel).
        rgba: [f32; 4],
        /// Total duration of the flash in timeline frames.
        duration_frames: u32,
        /// Normalized progress (`0.05..=0.95`) at which peak brightness hits.
        peak_ratio: f32,
    },
    /// Classic anime circular iris closing to `center_norm` at midpoint and reopening.
    Iris {
        /// Normalized iris focus point `[x, y]` in `0.0..=1.0` viewport space.
        center_norm: [f32; 2],
        /// Total duration of the iris close/open in timeline frames.
        duration_frames: u32,
        /// RGBA matte color outside the circular aperture.
        rgba: [f32; 4],
    },
    /// High-speed directional camera whip-pan with motion-blur streaks.
    WhipPan {
        /// Direction of whip-pan motion in radians (`0.0` = +x, `pi/2` = +y).
        angle_rad: f32,
        /// Total duration of the whip-pan in timeline frames.
        duration_frames: u32,
        /// Base RGBA color of the motion-blur veil and streaks.
        streak_rgba: [f32; 4],
    },
    /// Anime katana screen-cleave flash line with luminous glow and split-screen flash.
    SlashCut {
        /// Cut line angle in radians (`0.0` = horizontal, `-pi/4` = diagonal slash).
        angle_rad: f32,
        /// Total duration of the slash cut in timeline frames.
        duration_frames: u32,
        /// Outer glow RGBA color around the hot white blade core.
        glow_rgba: [f32; 4],
        /// Nominal width of the slash core in logical points.
        slash_width: f32,
    },
}

impl ShotTransition {
    /// Convenience constructor for a black fade transition.
    pub const fn fade_black(duration_frames: u32) -> Self {
        Self::Fade {
            rgba: [0.0, 0.0, 0.0, 1.0],
            duration_frames,
        }
    }

    /// Convenience constructor for a crisp anime white flash (`peak_ratio = 0.25`).
    pub const fn flash_white(duration_frames: u32) -> Self {
        Self::Flash {
            rgba: [1.0, 1.0, 1.0, 1.0],
            duration_frames,
            peak_ratio: 0.25,
        }
    }

    /// Convenience constructor for a centered black iris transition.
    pub const fn iris_black(duration_frames: u32) -> Self {
        Self::Iris {
            center_norm: [0.5, 0.5],
            duration_frames,
            rgba: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Total duration of this transition in timeline frames (`0` for [`Self::Cut`]).
    #[inline]
    pub const fn duration_frames(&self) -> u32 {
        match *self {
            Self::Cut => 0,
            Self::Fade {
                duration_frames, ..
            }
            | Self::Flash {
                duration_frames, ..
            }
            | Self::Iris {
                duration_frames, ..
            }
            | Self::WhipPan {
                duration_frames, ..
            }
            | Self::SlashCut {
                duration_frames, ..
            } => duration_frames,
        }
    }

    /// Paint this transition overlay onto `canvas` clipped to `viewport`.
    ///
    /// `progress` is in `0.0..=1.0`, where `0.0` is transition start, `0.5` is
    /// the cut midpoint, and `1.0` is transition completion. At exact `0.0` or
    /// `1.0` (or for [`Self::Cut`]), nothing is painted.
    ///
    /// When `reduced_motion` is `true`, high-energy flashes, whip-pans, and
    /// slash-cuts soften into calm, low-strobe fades.
    pub fn paint_overlay(
        &self,
        canvas: &mut Canvas,
        viewport: Rect,
        progress: f32,
        reduced_motion: bool,
    ) {
        if !viewport.w.is_finite()
            || !viewport.h.is_finite()
            || viewport.w <= 0.0
            || viewport.h <= 0.0
            || !progress.is_finite()
        {
            return;
        }
        let t = clamp01(progress);
        if t <= 1.0e-5 || t >= 1.0 - 1.0e-5 {
            return;
        }

        match *self {
            Self::Cut => {}
            Self::Fade { rgba, .. } => {
                let alpha = smooth_bell(t);
                paint_clipped_fade(canvas, viewport, color_from_rgba(rgba), alpha);
            }
            Self::Flash {
                rgba, peak_ratio, ..
            } => {
                let base = color_from_rgba(rgba);
                if reduced_motion {
                    // Calm low-peak fade without sudden strobing spikes.
                    let alpha = smooth_bell(t) * 0.45;
                    paint_clipped_fade(canvas, viewport, base, alpha);
                    return;
                }
                let peak = if peak_ratio.is_finite() {
                    peak_ratio.clamp(0.05, 0.95)
                } else {
                    0.25
                };
                let intensity = if t <= peak {
                    let u = t / peak;
                    let inv = 1.0 - u;
                    1.0 - inv * inv * inv
                } else {
                    let u = (t - peak) / (1.0 - peak);
                    let inv = 1.0 - u;
                    inv * inv
                };
                canvas.push_layer(SceneLayer::scissor(viewport));
                canvas.fill(
                    rect_path(viewport),
                    scale_alpha(base, intensity),
                    FillRule::NonZero,
                );

                // Luminous center hotspot bloom during the bright crest.
                if intensity > 0.15 {
                    let cx = viewport.x + viewport.w * 0.5;
                    let cy = viewport.y + viewport.h * 0.5;
                    let radius = viewport.w.hypot(viewport.h) * 0.55;
                    let bloom = PathGradient::radial(
                        [cx, cy],
                        radius,
                        vec![
                            GradientStop::new(0.0, scale_alpha(Color::WHITE, intensity * 0.75)),
                            GradientStop::new(0.55, scale_alpha(base, intensity * 0.35)),
                            GradientStop::new(1.0, Color::TRANSPARENT),
                        ],
                    );
                    canvas.fill_gradient(rect_path(viewport), bloom, FillRule::NonZero);
                }
                canvas.pop_layer();
            }
            Self::Iris {
                center_norm, rgba, ..
            } => {
                let base = color_from_rgba(rgba);
                let cx = viewport.x + viewport.w * clamp01(center_norm[0]);
                let cy = viewport.y + viewport.h * clamp01(center_norm[1]);
                let dx = (cx - viewport.x).max((viewport.x + viewport.w) - cx);
                let dy = (cy - viewport.y).max((viewport.y + viewport.h) - cy);
                let max_r = dx.hypot(dy) + 2.0;

                let dist_mid = (2.0 * t - 1.0).abs();
                let open = dist_mid * dist_mid * (3.0 - 2.0 * dist_mid);
                let radius = max_r * open;

                canvas.push_layer(SceneLayer::scissor(viewport));
                if radius <= 0.5 {
                    canvas.fill(rect_path(viewport), base, FillRule::NonZero);
                } else {
                    let mask = iris_mask_path(viewport, [cx, cy], radius);
                    canvas.fill(mask, base, FillRule::EvenOdd);
                    // Subtle soft edge rim around the circular aperture.
                    canvas.stroke(
                        Path::ellipse([cx, cy], [radius, radius]),
                        scale_alpha(base, 0.45),
                        Stroke::solid(3.0),
                    );
                }
                canvas.pop_layer();
            }
            Self::WhipPan {
                angle_rad,
                streak_rgba,
                ..
            } => {
                let base = color_from_rgba(streak_rgba);
                let intensity = smooth_bell(t);
                if reduced_motion {
                    // Calm fade in place of rapid directional streaks.
                    paint_clipped_fade(canvas, viewport, base, intensity * 0.65);
                    return;
                }
                let angle = if angle_rad.is_finite() {
                    angle_rad
                } else {
                    0.0
                };
                let dir = Vec2::from_angle(angle);
                let perp = dir.perp();
                let center =
                    Vec2::new(viewport.x + viewport.w * 0.5, viewport.y + viewport.h * 0.5);
                let diag = viewport.w.hypot(viewport.h);

                canvas.push_layer(SceneLayer::scissor(viewport));
                // Motion-smear bridge veil peaking at the cut midpoint.
                canvas.fill(
                    rect_path(viewport),
                    scale_alpha(base, intensity * 0.72),
                    FillRule::NonZero,
                );

                // Deterministic high-speed motion-blur streaks sweeping across the frame.
                const STREAK_COUNT: u64 = 24;
                const SEED: u64 = 0x5748_4950_5041_4E21;
                for i in 0..STREAK_COUNT {
                    let frac = (i as f32 + 0.5) / (STREAK_COUNT as f32) - 0.5;
                    let jitter = hash_signed(SEED, i * 4) * (0.45 / STREAK_COUNT as f32);
                    let lateral = (frac + jitter) * diag * 1.1;

                    let speed_var = 0.8 + 0.9 * hash_unit(SEED, i * 4 + 1);
                    let initial_phase = hash_signed(SEED, i * 4 + 2) * diag * 0.35;
                    let along = (t - 0.5) * diag * 1.6 * speed_var + initial_phase;

                    let len_var = 0.22 + 0.48 * hash_unit(SEED, i * 4 + 3);
                    let half_len = diag * len_var * (0.35 + 0.65 * intensity);

                    let streak_mid = center + perp * lateral + dir * along;
                    let p0 = (streak_mid - dir * half_len).to_array();
                    let p1 = (streak_mid + dir * half_len).to_array();

                    let width_var = hash_unit(SEED ^ 0xA5A5, i);
                    let width = (2.0 + 11.0 * width_var) * (0.45 + 0.55 * intensity);
                    let tint = lerp_color(base, Color::WHITE, width_var * 0.55);
                    let alpha = intensity * (0.28 + 0.58 * (1.0 - width_var * 0.4));

                    canvas.stroke(
                        Path::line(p0, p1),
                        scale_alpha(tint, alpha),
                        Stroke::solid(width).with_cap(Cap::Round),
                    );
                }
                canvas.pop_layer();
            }
            Self::SlashCut {
                angle_rad,
                glow_rgba,
                slash_width,
                ..
            } => {
                let glow = color_from_rgba(glow_rgba);
                if reduced_motion {
                    // Calm fade in place of a sharp katana flash and split shear.
                    let alpha = smooth_bell(t) * 0.55;
                    paint_clipped_fade(canvas, viewport, glow, alpha);
                    return;
                }
                let angle = if angle_rad.is_finite() {
                    angle_rad
                } else {
                    -0.45
                };
                let base_w = if slash_width.is_finite() && slash_width > 0.0 {
                    slash_width
                } else {
                    10.0
                };
                let dir = Vec2::from_angle(angle);
                let norm = dir.perp();
                let center =
                    Vec2::new(viewport.x + viewport.w * 0.5, viewport.y + viewport.h * 0.5);
                let diag = viewport.w.hypot(viewport.h);
                let half_diag = diag * 0.65;

                // Rapid blade sweep across the screen, reaching full span before midpoint.
                let sweep = clamp01(t / 0.38);
                let a = center - dir * half_diag;
                let b = center + dir * lerp(-half_diag, half_diag, sweep);

                let bell = 1.0 - (2.0 * t - 1.0).abs();
                let split_raw = clamp01(1.0 - (t - 0.5).abs() / 0.30);
                let split_flash = split_raw * split_raw;

                canvas.push_layer(SceneLayer::scissor(viewport));

                // Split-screen cleave flashes on both sides of the cut line near midpoint.
                if split_flash > 1.0e-3 {
                    let ext = diag * 1.25;
                    let gap = bell * base_w * 0.55;
                    let upper_half = Path::polygon(&[
                        (center - dir * ext + norm * gap).to_array(),
                        (center + dir * ext + norm * gap).to_array(),
                        (center + dir * ext + norm * (gap + ext)).to_array(),
                        (center - dir * ext + norm * (gap + ext)).to_array(),
                    ]);
                    let lower_half = Path::polygon(&[
                        (center - dir * ext - norm * gap).to_array(),
                        (center + dir * ext - norm * gap).to_array(),
                        (center + dir * ext - norm * (gap + ext)).to_array(),
                        (center - dir * ext - norm * (gap + ext)).to_array(),
                    ]);
                    canvas.fill(
                        upper_half,
                        scale_alpha(lerp_color(glow, Color::WHITE, 0.7), split_flash * 0.62),
                        FillRule::NonZero,
                    );
                    canvas.fill(
                        lower_half,
                        scale_alpha(lerp_color(glow, Color::WHITE, 0.35), split_flash * 0.48),
                        FillRule::NonZero,
                    );
                }

                // Luminous outer aura and mid glow along the katana cut line.
                let glow_alpha = clamp01(bell.powf(0.7));
                let line_w = base_w * (0.35 + 1.15 * bell);
                let cut_line = Path::line(a.to_array(), b.to_array());
                canvas.stroke(
                    cut_line.clone(),
                    scale_alpha(glow, glow_alpha * 0.36),
                    Stroke::solid(line_w * 3.0).with_cap(Cap::Round),
                );
                canvas.stroke(
                    cut_line,
                    scale_alpha(lerp_color(glow, Color::WHITE, 0.45), glow_alpha * 0.78),
                    Stroke::solid(line_w * 1.45).with_cap(Cap::Round),
                );

                // Tapered razor-pointed hot-white blade core.
                let mid = a.lerp(b, 0.5);
                let core_half = line_w * 0.42;
                let blade = Path::polygon(&[
                    a.to_array(),
                    (mid + norm * core_half).to_array(),
                    b.to_array(),
                    (mid - norm * core_half).to_array(),
                ]);
                canvas.fill(
                    blade,
                    scale_alpha(Color::WHITE, glow_alpha),
                    FillRule::NonZero,
                );

                // Anime 4-point impact spark flare at cut center during midpoint cleave.
                if split_flash > 0.08 {
                    let flare_long = base_w * 5.0 * split_flash;
                    let flare_short = base_w * 2.2 * split_flash;
                    let flare_w = base_w * 0.35 * split_flash;
                    let star_along = Path::polygon(&[
                        (center - dir * flare_long).to_array(),
                        (center + norm * flare_w).to_array(),
                        (center + dir * flare_long).to_array(),
                        (center - norm * flare_w).to_array(),
                    ]);
                    let star_cross = Path::polygon(&[
                        (center - norm * flare_short).to_array(),
                        (center + dir * flare_w).to_array(),
                        (center + norm * flare_short).to_array(),
                        (center - dir * flare_w).to_array(),
                    ]);
                    let flare_color = scale_alpha(Color::WHITE, split_flash * 0.92);
                    canvas.fill(star_along, flare_color, FillRule::NonZero);
                    canvas.fill(star_cross, flare_color, FillRule::NonZero);
                }

                canvas.pop_layer();
            }
        }
    }
}

#[inline]
fn frame_in_window(
    frame: u64,
    prev_frame_exclusive: Option<u64>,
    current_frame_inclusive: u64,
) -> bool {
    match prev_frame_exclusive {
        None => frame <= current_frame_inclusive,
        Some(prev) => {
            current_frame_inclusive > prev && frame > prev && frame <= current_frame_inclusive
        }
    }
}

#[inline]
fn smooth_bell(t: f32) -> f32 {
    let raw = 1.0 - (2.0 * t - 1.0).abs();
    raw * raw * (3.0 - 2.0 * raw)
}

fn rect_path(rect: Rect) -> Path {
    Path::polygon(&[
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x + rect.w, rect.y + rect.h],
        [rect.x, rect.y + rect.h],
    ])
}

fn paint_clipped_fade(canvas: &mut Canvas, viewport: Rect, color: Color, alpha: f32) {
    canvas.push_layer(SceneLayer::scissor(viewport));
    canvas.fill(
        rect_path(viewport),
        scale_alpha(color, alpha),
        FillRule::NonZero,
    );
    canvas.pop_layer();
}

fn iris_mask_path(viewport: Rect, center: [f32; 2], radius: f32) -> Path {
    const KAPPA: f32 = 0.552_284_8;
    let l = viewport.x - 1.0;
    let t = viewport.y - 1.0;
    let r = viewport.x + viewport.w + 1.0;
    let b = viewport.y + viewport.h + 1.0;

    let cx = center[0];
    let cy = center[1];
    let k = radius * KAPPA;

    let mut builder = Path::builder();
    builder
        .move_to([l, t])
        .line_to([r, t])
        .line_to([r, b])
        .line_to([l, b])
        .close();
    builder
        .move_to([cx + radius, cy])
        .cubic_to(
            [cx + radius, cy + k],
            [cx + k, cy + radius],
            [cx, cy + radius],
        )
        .cubic_to(
            [cx - k, cy + radius],
            [cx - radius, cy + k],
            [cx - radius, cy],
        )
        .cubic_to(
            [cx - radius, cy - k],
            [cx - k, cy - radius],
            [cx, cy - radius],
        )
        .cubic_to(
            [cx + k, cy - radius],
            [cx + radius, cy - k],
            [cx + radius, cy],
        )
        .close();
    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rndr_paint::Op;
    use std::f32::consts::FRAC_PI_4;

    #[test]
    fn subtitle_visible_text_handles_multibyte_utf8() {
        let samples = [
            "斬鉄剣！今こそ覚醒の時。",
            "⚔️🔥✨ 究極奥義 — Café naïve!",
            "日本語とEnglishと🚀絵文字",
        ];

        for text in samples {
            let cue = SubtitleCue::new(text, 10, 80).with_reveal_frames(20);
            assert_eq!(cue.visible_text(9.9), "");
            assert_eq!(cue.visible_text(f64::NAN), "");
            assert_eq!(cue.visible_text(f64::NEG_INFINITY), "");
            assert_eq!(cue.visible_text(f64::INFINITY), text);

            let mut prev_len = 0usize;
            for step in 0..=250 {
                let frame = 10.0 + step as f64 * 0.1;
                let shown = cue.visible_text(frame);
                assert!(
                    text.starts_with(shown),
                    "visible slice {shown:?} must be a valid UTF-8 prefix of {text:?}"
                );
                assert!(shown.len() >= prev_len);
                prev_len = shown.len();
            }
            assert_eq!(cue.visible_text(30.0), text);
            assert_eq!(cue.visible_text(50.0), text);
        }

        // Instant reveal (`reveal_frames == 0`).
        let instant = SubtitleCue::new("瞬間表示！", 5, 25);
        assert_eq!(instant.visible_text(4.99), "");
        assert_eq!(instant.visible_text(5.0), "瞬間表示！");
        assert_eq!(instant.visible_text(20.0), "瞬間表示！");
    }

    #[test]
    fn subtitle_track_active_and_started_between() {
        let mut track = SubtitleTrack::new();
        track.push(SubtitleCue::new("Line 1", 0, 24).with_speaker("Akira"));
        track.push(SubtitleCue::new("Line 2", 24, 48).with_emphasis(SubtitleEmphasis::Dramatic));

        assert_eq!(track.len(), 2);
        assert!(!track.is_empty());
        assert_eq!(track.active(0).map(|c| c.text.as_str()), Some("Line 1"));
        assert_eq!(track.active(23).map(|c| c.text.as_str()), Some("Line 1"));
        assert_eq!(track.active(24).map(|c| c.text.as_str()), Some("Line 2"));
        assert_eq!(track.active(47).map(|c| c.text.as_str()), Some("Line 2"));
        assert!(track.active(48).is_none());

        assert_eq!(track.started_between(None, 0).len(), 1);
        assert!(track.started_between(Some(0), 0).is_empty());
        assert_eq!(track.started_between(Some(0), 30).len(), 1);
        assert_eq!(track.started_between(None, 30).len(), 2);
    }

    #[test]
    fn paint_subtitle_positions_above_letterbox_bar() {
        let world = World::new();
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let bar_h = 90.0;
        let safe_bottom = viewport.y + viewport.h - bar_h;

        for emphasis in [
            SubtitleEmphasis::Normal,
            SubtitleEmphasis::Dramatic,
            SubtitleEmphasis::Whisper,
            SubtitleEmphasis::TitleCard,
        ] {
            let cue = SubtitleCue::new("その刃は光を超える。", 10, 60)
                .with_speaker("Ren")
                .with_emphasis(emphasis)
                .with_reveal_frames(10);

            let mut canvas = Canvas::new();
            SubtitleTrack::paint_subtitle(&world, &mut canvas, viewport, &cue, 15.0, bar_h);
            let scene = canvas.into_scene();
            assert!(!scene.commands.is_empty());

            let pushes = scene
                .commands
                .iter()
                .filter(|op| matches!(op, Op::PushLayer(_)))
                .count();
            let pops = scene
                .commands
                .iter()
                .filter(|op| matches!(op, Op::PopLayer))
                .count();
            assert_eq!(pushes, pops);

            let mut saw_glyphs = false;
            for op in &scene.commands {
                match op {
                    Op::Path(path_op) => {
                        if let Some(bounds) = path_op.path.bounds() {
                            assert!(
                                bounds.y + bounds.h <= safe_bottom + 1.0,
                                "subtitle path {:?} intruded into bottom letterbox bar (safe_bottom={safe_bottom})",
                                bounds
                            );
                            assert!(bounds.y >= bar_h);
                        }
                    }
                    Op::Glyphs(_) => saw_glyphs = true,
                    _ => {}
                }
            }
            assert!(
                saw_glyphs,
                "expected subtitle glyph commands for {emphasis:?}"
            );
        }

        // Before cue starts, visible_text is empty so nothing should be painted.
        let cue = SubtitleCue::new("Not yet", 10, 30);
        let mut canvas = Canvas::new();
        paint_subtitle(&world, &mut canvas, viewport, &cue, 5.0, bar_h);
        assert!(canvas.into_scene().commands.is_empty());
    }

    #[test]
    fn audio_track_triggered_between_covers_edge_cases() {
        let mut track = AudioTrack::new();
        // Push out of chronological order to verify deterministic sorting.
        track.push(AudioCue::new("slash_hit", AudioChannel::Sfx, 15).with_pan(0.4));
        track.push(AudioCue::new("bgm_intro", AudioChannel::Bgm, 0).with_volume(0.8));
        track.push(AudioCue::new("voice_shout", AudioChannel::Voice, 8).with_pitch(1.05));
        track.push(AudioCue::new("wind_bed", AudioChannel::Ambience, 12));

        // Fires frame 0 when prev is None.
        let at_zero = track.triggered_between(None, 0);
        assert_eq!(at_zero.len(), 1);
        assert_eq!(at_zero[0].id, "bgm_intro");

        // Never double-fires on repeat frame.
        assert!(track.triggered_between(Some(0), 0).is_empty());
        assert!(track.triggered_between(Some(8), 8).is_empty());

        // Fires every cue crossed during a multi-frame jump in chronological order.
        let jumped = track.triggered_between(Some(0), 20);
        let ids: Vec<&str> = jumped.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["voice_shout", "wind_bed", "slash_hit"]);

        // Backward scrub fires nothing; u64::MAX never overflows.
        assert!(track.triggered_between(Some(20), 5).is_empty());
        assert!(track.triggered_between(Some(u64::MAX), u64::MAX).is_empty());
    }

    #[test]
    fn event_track_triggered_between_covers_edge_cases() {
        let mut track = EventTrack::new();
        track.push(EventCue::new("impact_freeze", 18).with_payload("6f"));
        track.push(EventCue::new("scene_ready", 0));
        track.push(EventCue::new("camera_shake", 10).with_payload("heavy"));

        let at_zero = track.triggered_between(None, 0);
        assert_eq!(at_zero.len(), 1);
        assert_eq!(at_zero[0].name, "scene_ready");

        // Never double-fires on repeat frame.
        assert!(track.triggered_between(Some(0), 0).is_empty());
        assert!(track.triggered_between(Some(10), 10).is_empty());

        // Multi-frame jump crosses both frame 10 and frame 18 in chronological order.
        let jumped = track.triggered_between(Some(5), 25);
        let names: Vec<&str> = jumped.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["camera_shake", "impact_freeze"]);
        assert_eq!(jumped[0].payload.as_deref(), Some("heavy"));
        assert_eq!(jumped[1].payload.as_deref(), Some("6f"));

        // Backward scrub fires nothing.
        assert!(track.triggered_between(Some(25), 10).is_empty());
    }

    #[test]
    fn shot_transitions_paint_across_progress_and_obey_reduced_motion() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        let transitions = [
            ShotTransition::Cut,
            ShotTransition::fade_black(12),
            ShotTransition::flash_white(10),
            ShotTransition::iris_black(16),
            ShotTransition::WhipPan {
                angle_rad: 0.15,
                duration_frames: 8,
                streak_rgba: [0.95, 0.96, 1.0, 1.0],
            },
            ShotTransition::SlashCut {
                angle_rad: -FRAC_PI_4,
                duration_frames: 14,
                glow_rgba: [0.25, 0.85, 1.0, 1.0],
                slash_width: 12.0,
            },
        ];

        assert_eq!(ShotTransition::Cut.duration_frames(), 0);
        assert_eq!(ShotTransition::fade_black(12).duration_frames(), 12);

        for transition in transitions {
            for reduced_motion in [false, true] {
                for progress in [0.0, 0.25, 0.5, 0.75, 1.0, f32::NAN] {
                    let mut canvas = Canvas::new();
                    transition.paint_overlay(&mut canvas, viewport, progress, reduced_motion);
                    let scene = canvas.into_scene();

                    let pushes = scene
                        .commands
                        .iter()
                        .filter(|op| matches!(op, Op::PushLayer(_)))
                        .count();
                    let pops = scene
                        .commands
                        .iter()
                        .filter(|op| matches!(op, Op::PopLayer))
                        .count();
                    assert_eq!(pushes, pops);

                    if matches!(transition, ShotTransition::Cut)
                        || !progress.is_finite()
                        || progress <= 0.0
                        || progress >= 1.0
                    {
                        assert!(
                            scene.commands.is_empty(),
                            "expected empty commands for {transition:?} at progress={progress}"
                        );
                    } else {
                        assert!(
                            !scene.commands.is_empty(),
                            "expected overlay commands for {transition:?} at progress={progress}"
                        );
                    }
                }
            }
        }

        // Verify Flash, WhipPan, and SlashCut soften into a calm single-path fade under reduced_motion.
        let high_energy = [
            ShotTransition::flash_white(10),
            ShotTransition::WhipPan {
                angle_rad: 0.0,
                duration_frames: 8,
                streak_rgba: [1.0, 1.0, 1.0, 1.0],
            },
            ShotTransition::SlashCut {
                angle_rad: -FRAC_PI_4,
                duration_frames: 12,
                glow_rgba: [1.0, 0.2, 0.3, 1.0],
                slash_width: 10.0,
            },
        ];
        for transition in high_energy {
            let mut normal = Canvas::new();
            transition.paint_overlay(&mut normal, viewport, 0.5, false);
            let normal_paths = normal
                .into_scene()
                .commands
                .iter()
                .filter(|op| matches!(op, Op::Path(_)))
                .count();

            let mut calm = Canvas::new();
            transition.paint_overlay(&mut calm, viewport, 0.5, true);
            let calm_scene = calm.into_scene();
            let calm_paths: Vec<_> = calm_scene
                .commands
                .iter()
                .filter_map(|op| match op {
                    Op::Path(p) => Some(p),
                    _ => None,
                })
                .collect();

            assert_eq!(
                calm_paths.len(),
                1,
                "reduced_motion should soften {transition:?} into a single calm fade path"
            );
            assert!(
                normal_paths > calm_paths.len(),
                "full-motion {transition:?} should render richer FX than reduced_motion"
            );
            if let Some(fill) = &calm_paths[0].fill {
                assert!(
                    fill.color.a <= 0.70,
                    "reduced_motion fade alpha should remain calm"
                );
            }
        }
    }

    #[test]
    fn serde_roundtrip_preserves_cues_and_transitions() {
        let mut subs = SubtitleTrack::new();
        subs.push(
            SubtitleCue::new("始まりの鐘", 0, 48)
                .with_speaker("Narrator")
                .with_emphasis(SubtitleEmphasis::TitleCard)
                .with_reveal_frames(12),
        );
        let sub_json = serde_json::to_string(&subs).expect("serialize subtitles");
        let sub_back: SubtitleTrack =
            serde_json::from_str(&sub_json).expect("deserialize subtitles");
        assert_eq!(subs, sub_back);

        let fired = FiredCue::ShotChanged {
            shot_index: 2,
            shot_name: "rooftop_clash".to_string(),
        };
        let fired_json = serde_json::to_string(&fired).expect("serialize fired cue");
        let fired_back: FiredCue =
            serde_json::from_str(&fired_json).expect("deserialize fired cue");
        assert_eq!(fired, fired_back);

        let transition = ShotTransition::SlashCut {
            angle_rad: -0.5,
            duration_frames: 14,
            glow_rgba: [0.3, 0.8, 1.0, 1.0],
            slash_width: 14.0,
        };
        let tr_json = serde_json::to_string(&transition).expect("serialize transition");
        let tr_back: ShotTransition =
            serde_json::from_str(&tr_json).expect("deserialize transition");
        assert_eq!(transition, tr_back);
    }
}
