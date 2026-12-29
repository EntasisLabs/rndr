//! Interactive X-sheet & multi-track vector timeline rendered directly onto
//! [`rndr_paint::Canvas`].
//!
//! Displays four synchronized authoring lanes beneath an SMPTE-style `24fps`
//! time ruler:
//!
//! 1. **Shots & Cadence** — color-coded shot blocks with duration badges and
//!    [`ShotTransition`] tags (`Fade`, `WhipPan`, `SlashCut`, `Flash`, `Iris`).
//! 2. **Hit-Stop & Sakuga FX** — amber hit-stop freeze bars, crimson/white
//!    impact-frame ticks, cyan slash/smear/speedline spans, and violet GPU
//!    post-FX / VFX spans.
//! 3. **Subtitles & Dialogue** — teal caption bars showing active speakers and
//!    truncated dialogue lines.
//! 4. **Audio & Event Cues** — channel-coded diamond markers (`Bgm`, `Sfx`,
//!    `Voice`, `Ambience`, `Event`).
//!
//! Pointer hit-testing ([`TimelineState::frame_at_x`],
//! [`TimelineState::shot_at_point`], [`TimelineState::hit_test`]) is 100%
//! deterministic and headless-testable.

use std::sync::{Arc, Mutex, MutexGuard};

use rndr_animation::{AudioChannel, Cutscene, Shot, ShotTransition};
use rndr_core::{
    style_of, Color, Entity, FontStyle, Rect, SurfaceSlot, TextAlign, TextStyle, Viewport, World,
    FONT_WEIGHT_BOLD, FONT_WEIGHT_REGULAR,
};
use rndr_paint::{
    Canvas, CanvasPainter, Cap, FillRule, Join, Path, SceneLayer, Stroke, TextSource,
};

use crate::studio::StudioState;
use crate::style::timeline as palette;

/// Default width of the left track-label gutter in logical points.
pub const DEFAULT_HEADER_WIDTH: f32 = 114.0;

/// Default height of the top SMPTE time ruler in logical points.
pub const DEFAULT_RULER_HEIGHT: f32 = 26.0;

/// Horizontal padding inside the timeline track canvas in logical points.
const TRACK_PAD_RIGHT: f32 = 14.0;

/// Minimum visual width (in logical points) for short timeline spans so
/// single-frame hits remain clearly visible.
const MIN_SPAN_WIDTH: f32 = 4.0;

/// Interactive hit-test result for a pointer location inside the timeline rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimelineHit {
    /// Pointer is outside the interactive track area (for example in the
    /// left track-header gutter or outside the slot bounds).
    None,
    /// Pointer landed in the top SMPTE time ruler at continuous `frame`.
    Ruler {
        /// Timeline frame under the pointer.
        frame: f64,
    },
    /// Pointer landed on Track 1 (Shots & Cadence) over `shot_index`.
    Shot {
        /// Zero-based index into [`Cutscene::shots`].
        shot_index: usize,
        /// Timeline frame under the pointer.
        frame: f64,
    },
    /// Pointer landed on Track 2 (Hit-Stop & Sakuga FX).
    FxTrack {
        /// Timeline frame under the pointer.
        frame: f64,
    },
    /// Pointer landed on Track 3 (Subtitles & Dialogue).
    SubtitleTrack {
        /// Timeline frame under the pointer.
        frame: f64,
        /// Matching subtitle cue index under the pointer, if any.
        cue_index: Option<usize>,
    },
    /// Pointer landed on Track 4 (Audio & Event Cues).
    CueTrack {
        /// Timeline frame under the pointer.
        frame: f64,
    },
}

impl TimelineHit {
    /// Extract the timeline frame associated with this hit, if interactive.
    #[inline]
    pub const fn frame(self) -> Option<f64> {
        match self {
            Self::None => None,
            Self::Ruler { frame }
            | Self::Shot { frame, .. }
            | Self::FxTrack { frame }
            | Self::SubtitleTrack { frame, .. }
            | Self::CueTrack { frame } => Some(frame),
        }
    }
}

/// Pure, deterministic state snapshot powering [`TimelinePainter`] and pointer
/// hit-testing.
#[derive(Clone, Debug)]
pub struct TimelineState {
    /// Authored cutscene inspected on the timeline.
    pub cutscene: Arc<Cutscene>,
    /// Current continuous global playhead frame.
    pub current_frame: f64,
    /// Currently selected shot index in [`Cutscene::shots`].
    pub selected_shot: usize,
    /// Optional hovered timeline frame rendered as a faint scrub guide.
    pub hover_frame: Option<f64>,
    /// Width of the left track-label gutter in logical points.
    pub header_width: f32,
    /// Height of the top time ruler in logical points.
    pub ruler_height: f32,
}

impl TimelineState {
    /// Construct a timeline view state for `cutscene` at frame `0.0`.
    pub fn new(cutscene: Arc<Cutscene>) -> Self {
        Self {
            cutscene,
            current_frame: 0.0,
            selected_shot: 0,
            hover_frame: None,
            header_width: DEFAULT_HEADER_WIDTH,
            ruler_height: DEFAULT_RULER_HEIGHT,
        }
    }

    /// Builder setting [`Self::current_frame`].
    #[inline]
    pub fn with_current_frame(mut self, frame: f64) -> Self {
        self.current_frame = frame;
        self
    }

    /// Builder setting [`Self::selected_shot`].
    #[inline]
    pub fn with_selected_shot(mut self, shot_index: usize) -> Self {
        self.selected_shot = shot_index;
        self
    }

    /// Builder setting [`Self::hover_frame`].
    #[inline]
    pub fn with_hover_frame(mut self, hover_frame: Option<f64>) -> Self {
        self.hover_frame = hover_frame;
        self
    }

    /// Maximum valid frame coordinate (`total_frames - 1`, or `0.0` when empty).
    #[inline]
    pub fn max_frame(&self) -> f64 {
        self.cutscene.total_frames().saturating_sub(1) as f64
    }

    /// Compute the horizontal track content area to the right of the track-label
    /// gutter inside `rect`.
    pub fn content_rect(&self, rect: Rect) -> Rect {
        let header_w = self.resolved_header_width(rect);
        let x = rect.x + header_w;
        let w = (rect.w - header_w - TRACK_PAD_RIGHT).max(1.0);
        Rect {
            x,
            y: rect.y,
            w,
            h: rect.h.max(0.0),
        }
    }

    /// Map a continuous global `frame` to its X coordinate in logical points
    /// inside `rect`.
    pub fn frame_to_x(&self, rect: Rect, frame: f64) -> f32 {
        let content = self.content_rect(rect);
        let total = self.cutscene.total_frames().max(1) as f64;
        let clamped = if frame.is_finite() {
            frame.clamp(0.0, total)
        } else {
            0.0
        };
        content.x + ((clamped / total) as f32) * content.w
    }

    /// Deterministically convert a horizontal pointer position `pointer_x`
    /// inside `rect` into a clamped timeline frame in `0.0..=max_frame`.
    pub fn frame_at_x(&self, rect: Rect, pointer_x: f32) -> f64 {
        let total = self.cutscene.total_frames();
        if total <= 1 || !pointer_x.is_finite() || !rect.w.is_finite() || rect.w <= 0.0 {
            return 0.0;
        }
        let content = self.content_rect(rect);
        if content.w <= 0.0 {
            return 0.0;
        }
        let u = ((pointer_x - content.x) / content.w).clamp(0.0, 1.0);
        let raw = f64::from(u) * (total as f64);
        raw.clamp(0.0, self.max_frame())
    }

    /// Return the shot index under `pointer` when `pointer` lies inside the
    /// timeline content area (or specifically over the shot strip).
    pub fn shot_at_point(&self, rect: Rect, pointer: [f32; 2]) -> Option<usize> {
        if !rect.contains(pointer[0], pointer[1]) {
            return None;
        }
        let header_w = self.resolved_header_width(rect);
        if pointer[0] < rect.x + header_w {
            return None;
        }
        let frame = self.frame_at_x(rect, pointer[0]);
        self.cutscene.locate_shot(frame).map(|loc| loc.shot_index)
    }

    /// Perform full lane-aware hit-testing for `pointer` inside `rect`.
    pub fn hit_test(&self, rect: Rect, pointer: [f32; 2]) -> TimelineHit {
        if !rect.contains(pointer[0], pointer[1]) {
            return TimelineHit::None;
        }
        let header_w = self.resolved_header_width(rect);
        if pointer[0] < rect.x + header_w {
            return TimelineHit::None;
        }

        let frame = self.frame_at_x(rect, pointer[0]);
        let lanes = compute_lane_rects(rect, self.resolved_ruler_height(rect));
        let y = pointer[1];

        if y < lanes.ruler.y + lanes.ruler.h {
            return TimelineHit::Ruler { frame };
        }
        if y < lanes.shots.y + lanes.shots.h {
            if let Some(loc) = self.cutscene.locate_shot(frame) {
                return TimelineHit::Shot {
                    shot_index: loc.shot_index,
                    frame,
                };
            }
            return TimelineHit::Ruler { frame };
        }
        if y < lanes.fx.y + lanes.fx.h {
            return TimelineHit::FxTrack { frame };
        }
        if y < lanes.subtitles.y + lanes.subtitles.h {
            let frame_idx = frame.floor().max(0.0) as u64;
            let cue_index = self
                .cutscene
                .subtitles
                .cues()
                .iter()
                .rposition(|cue| cue.is_active(frame_idx));
            return TimelineHit::SubtitleTrack { frame, cue_index };
        }
        TimelineHit::CueTrack { frame }
    }

    fn resolved_header_width(&self, rect: Rect) -> f32 {
        let base = if self.header_width.is_finite() && self.header_width >= 0.0 {
            self.header_width
        } else {
            DEFAULT_HEADER_WIDTH
        };
        base.min((rect.w * 0.35).max(0.0))
    }

    fn resolved_ruler_height(&self, rect: Rect) -> f32 {
        let base = if self.ruler_height.is_finite() && self.ruler_height > 0.0 {
            self.ruler_height
        } else {
            DEFAULT_RULER_HEIGHT
        };
        base.min((rect.h * 0.35).max(0.0))
    }
}

/// Format a continuous frame position and frame rate as SMPTE timecode `MM:SS:FF`.
pub fn format_smpte(frame: f64, fps: f64) -> String {
    let safe_fps = if fps.is_finite() && fps >= 1.0 {
        fps.round() as u64
    } else {
        24
    };
    let total_frames = if frame.is_finite() && frame > 0.0 {
        frame.floor() as u64
    } else {
        0
    };
    let ff = total_frames % safe_fps;
    let total_secs = total_frames / safe_fps;
    let ss = total_secs % 60;
    let mm = total_secs / 60;
    format!("{mm:02}:{ss:02}:{ff:02}")
}

/// [`CanvasPainter`] that renders the interactive multi-track timeline into a
/// laid-out [`SurfaceSlot`].
///
/// Use [`TimelinePainter::new`] for standalone/headless painting of a fixed or
/// manually updated [`TimelineState`], or [`TimelinePainter::linked`] to read
/// live state directly from [`StudioState`] in the world.
pub struct TimelinePainter {
    entity: Option<Entity>,
    slot: u64,
    link_to_studio: bool,
    shared: Arc<Mutex<TimelineState>>,
}

impl TimelinePainter {
    /// Create a standalone [`TimelinePainter`] backed by `state`.
    pub fn new(slot: u64, state: TimelineState) -> Self {
        Self {
            entity: None,
            slot,
            link_to_studio: false,
            shared: Arc::new(Mutex::new(state)),
        }
    }

    /// Create a [`TimelinePainter`] linked to [`StudioState`] in the world,
    /// falling back to `initial` if [`StudioState`] is absent.
    pub fn linked(slot: u64, entity: Option<Entity>, initial: TimelineState) -> Self {
        Self {
            entity,
            slot,
            link_to_studio: true,
            shared: Arc::new(Mutex::new(initial)),
        }
    }

    /// Replace the fallback/standalone [`TimelineState`] snapshot.
    pub fn set_state(&self, state: TimelineState) {
        *lock_state(&self.shared) = state;
    }

    /// Read a clone of the currently stored fallback/standalone [`TimelineState`].
    pub fn state(&self) -> TimelineState {
        lock_state(&self.shared).clone()
    }

    /// Paint `state` directly onto `canvas` inside `rect` with balanced layer
    /// and transform ops.
    pub fn paint_timeline(world: &World, canvas: &mut Canvas, rect: Rect, state: &TimelineState) {
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.w.is_finite()
            || !rect.h.is_finite()
            || rect.w <= 2.0
            || rect.h <= 2.0
        {
            return;
        }

        let header_w = state.resolved_header_width(rect);
        let ruler_h = state.resolved_ruler_height(rect);
        let lanes = compute_lane_rects(rect, ruler_h);
        let content = state.content_rect(rect);

        canvas.push_layer(SceneLayer::scissor(rect));

        // 1. Base background + alternating lane stripes + header gutter.
        canvas.fill(rect_path(rect), palette::BG, FillRule::NonZero);
        canvas.fill(rect_path(lanes.ruler), palette::RULER_BG, FillRule::NonZero);
        canvas.fill(
            rect_path(lanes.shots),
            palette::LANE_EVEN,
            FillRule::NonZero,
        );
        canvas.fill(rect_path(lanes.fx), palette::LANE_ODD, FillRule::NonZero);
        canvas.fill(
            rect_path(lanes.subtitles),
            palette::LANE_EVEN,
            FillRule::NonZero,
        );
        canvas.fill(rect_path(lanes.cues), palette::LANE_ODD, FillRule::NonZero);

        let gutter_rect = Rect {
            x: rect.x,
            y: rect.y,
            w: header_w,
            h: rect.h,
        };
        canvas.fill(
            rect_path(gutter_rect),
            palette::HEADER_BG,
            FillRule::NonZero,
        );

        // 2. Vertical frame grid + top SMPTE time ruler ticks & labels.
        paint_ruler_and_grid(world, canvas, rect, lanes.ruler, content, state);

        // 3. Track 1: Shots & Cadence.
        paint_shots_lane(world, canvas, lanes.shots, content, state);

        // 4. Track 2: Hit-Stop & Sakuga FX (hit-stops, impacts, slashes/smears/speedlines, GPU FX).
        paint_fx_lane(canvas, lanes.fx, content, state);

        // 5. Track 3: Subtitles & Dialogue.
        paint_subtitles_lane(world, canvas, lanes.subtitles, content, state);

        // 6. Track 4: Audio & Event Cues.
        paint_cues_lane(world, canvas, lanes.cues, content, state);

        // 7. Horizontal lane separators + gutter separator + left track labels.
        paint_chrome_and_headers(world, canvas, rect, gutter_rect, &lanes);

        // 8. Optional hover scrub guide line.
        if let Some(hover_frame) = state.hover_frame {
            let hx = state.frame_to_x(rect, hover_frame);
            if hx >= content.x && hx <= content.x + content.w {
                canvas.stroke(
                    Path::line([hx, rect.y], [hx, rect.y + rect.h]),
                    palette::HOVER_LINE,
                    Stroke::solid(1.0),
                );
            }
        }

        // 9. Playhead needle + top diamond scrub head.
        paint_playhead(world, canvas, rect, lanes.ruler, state);

        canvas.pop_layer();
    }

    fn resolve_rect(&self, world: &World) -> Option<Rect> {
        if let Some(entity) = self.entity {
            if let Some(rect) = world.get::<Rect>(entity).copied() {
                if rect.w > 0.0 && rect.h > 0.0 {
                    return Some(rect);
                }
            }
        }

        for entity in world.entities_with::<SurfaceSlot>() {
            if world
                .get::<SurfaceSlot>(entity)
                .is_some_and(|s| s.id == self.slot)
            {
                if let Some(rect) = world.get::<Rect>(entity).copied() {
                    if rect.w > 0.0 && rect.h > 0.0 {
                        return Some(rect);
                    }
                }
            }
        }

        world.resource::<Viewport>().and_then(|vp| {
            (vp.width > 0.0 && vp.height > 0.0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                w: vp.width,
                h: vp.height,
            })
        })
    }
}

impl CanvasPainter for TimelinePainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(rect) = self.resolve_rect(world) else {
            return;
        };
        let state = if self.link_to_studio {
            if let Some(studio) = world.resource::<StudioState>() {
                studio.timeline_state()
            } else {
                lock_state(&self.shared).clone()
            }
        } else {
            lock_state(&self.shared).clone()
        };
        Self::paint_timeline(world, canvas, rect, &state);
    }
}

fn lock_state(shared: &Arc<Mutex<TimelineState>>) -> MutexGuard<'_, TimelineState> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct LaneRects {
    ruler: Rect,
    shots: Rect,
    fx: Rect,
    subtitles: Rect,
    cues: Rect,
}

fn compute_lane_rects(rect: Rect, ruler_h: f32) -> LaneRects {
    let body_h = (rect.h - ruler_h).max(0.0);
    // Proportional split: Shots 28%, FX 24%, Subtitles 24%, Cues 24%.
    let shots_h = (body_h * 0.28).round();
    let fx_h = (body_h * 0.24).round();
    let sub_h = (body_h * 0.24).round();
    let cues_h = (body_h - shots_h - fx_h - sub_h).max(0.0);

    let y0 = rect.y;
    let y1 = y0 + ruler_h;
    let y2 = y1 + shots_h;
    let y3 = y2 + fx_h;
    let y4 = y3 + sub_h;

    LaneRects {
        ruler: Rect {
            x: rect.x,
            y: y0,
            w: rect.w,
            h: ruler_h,
        },
        shots: Rect {
            x: rect.x,
            y: y1,
            w: rect.w,
            h: shots_h,
        },
        fx: Rect {
            x: rect.x,
            y: y2,
            w: rect.w,
            h: fx_h,
        },
        subtitles: Rect {
            x: rect.x,
            y: y3,
            w: rect.w,
            h: sub_h,
        },
        cues: Rect {
            x: rect.x,
            y: y4,
            w: rect.w,
            h: cues_h,
        },
    }
}

fn paint_ruler_and_grid(
    world: &World,
    canvas: &mut Canvas,
    rect: Rect,
    ruler: Rect,
    content: Rect,
    state: &TimelineState,
) {
    let total = state.cutscene.total_frames().max(1);
    let fps = state.cutscene.frame_rate.fps();
    let px_per_frame = content.w / (total as f32);

    // Choose readable major & minor frame intervals based on zoom density.
    let (major_step, minor_step): (u64, u64) = if px_per_frame >= 14.0 {
        (6, 1)
    } else if px_per_frame >= 7.0 {
        (12, 2)
    } else if px_per_frame >= 3.5 {
        (24, 6)
    } else {
        (48, 12)
    };

    let tick_style = make_text_style(world, 10.0, FONT_WEIGHT_REGULAR);
    let ruler_bottom = ruler.y + ruler.h;
    let body_bottom = rect.y + rect.h;

    let mut frame = 0u64;
    while frame <= total {
        let x = state.frame_to_x(rect, frame as f64);
        let is_major = frame.is_multiple_of(major_step) || frame == total;
        let is_second = {
            let rounded_fps = fps.round().max(1.0) as u64;
            frame.is_multiple_of(rounded_fps)
        };

        if is_major {
            // Vertical major grid line through tracks.
            canvas.stroke(
                Path::line([x, ruler_bottom], [x, body_bottom]),
                palette::GRID_MAJOR,
                Stroke::solid(1.0),
            );
            // Major ruler tick.
            canvas.stroke(
                Path::line([x, ruler.y + 4.0], [x, ruler_bottom]),
                palette::TEXT_MUTED,
                Stroke::solid(1.0),
            );
            // Label: show SMPTE at whole seconds, frame number on half-second marks.
            let label = if is_second {
                format!("{frame}  {}", format_smpte(frame as f64, fps))
            } else {
                format!("{frame}")
            };
            if x + 4.0 < content.x + content.w - 18.0 {
                draw_label(
                    world,
                    canvas,
                    &label,
                    tick_style.clone(),
                    88.0,
                    [x + 4.0, ruler.y + 6.0],
                    if is_second {
                        palette::TEXT_PRIMARY
                    } else {
                        palette::TEXT_MUTED
                    },
                );
            }
        } else {
            // Minor vertical grid line + short tick.
            canvas.stroke(
                Path::line([x, ruler_bottom], [x, body_bottom]),
                palette::GRID_MINOR,
                Stroke::solid(1.0),
            );
            canvas.stroke(
                Path::line([x, ruler_bottom - 6.0], [x, ruler_bottom]),
                palette::GRID_MAJOR,
                Stroke::solid(1.0),
            );
        }

        if frame == total {
            break;
        }
        frame = frame.saturating_add(minor_step).min(total);
    }
}

fn paint_shots_lane(
    world: &World,
    canvas: &mut Canvas,
    lane: Rect,
    content: Rect,
    state: &TimelineState,
) {
    if lane.h < 4.0 || state.cutscene.shots.is_empty() {
        return;
    }

    let name_style = make_text_style(world, 11.0, FONT_WEIGHT_BOLD);
    let meta_style = make_text_style(world, 9.5, FONT_WEIGHT_REGULAR);
    let badge_style = make_text_style(world, 9.0, FONT_WEIGHT_BOLD);

    let full_rect = lane;
    let mut cursor = 0u64;

    for (idx, shot) in state.cutscene.shots.iter().enumerate() {
        let dur = shot.duration_frames.max(1);
        let x0 = state.frame_to_x(full_rect, cursor as f64);
        let x1 = state.frame_to_x(full_rect, cursor.saturating_add(dur) as f64);
        let block_w = (x1 - x0 - 2.0).max(MIN_SPAN_WIDTH);
        let block_rect = Rect {
            x: x0 + 1.0,
            y: lane.y + 5.0,
            w: block_w,
            h: (lane.h - 10.0).max(4.0),
        };

        let base_color = palette::SHOT_COLORS[idx % palette::SHOT_COLORS.len()];
        let is_selected = idx == state.selected_shot;
        let fill_color = if is_selected {
            brighten(base_color, 0.14)
        } else {
            base_color.with_alpha(0.78)
        };
        let border_color = if is_selected {
            palette::SAKUGA_CYAN
        } else {
            brighten(base_color, 0.25)
        };

        canvas.fill_stroke(
            Path::round_rect(block_rect, 4.0),
            fill_color,
            FillRule::NonZero,
            border_color,
            Stroke::solid(if is_selected { 1.75 } else { 1.0 }),
        );

        // Top accent bar inside shot block.
        let top_bar = Rect {
            x: block_rect.x + 1.0,
            y: block_rect.y + 1.0,
            w: (block_rect.w - 2.0).max(1.0),
            h: 3.0,
        };
        canvas.fill(
            Path::round_rect(top_bar, 1.5),
            if is_selected {
                palette::SAKUGA_CYAN
            } else {
                brighten(base_color, 0.35)
            },
            FillRule::NonZero,
        );

        // Shot title and duration / rig count metadata.
        if block_rect.w > 46.0 {
            let max_chars = ((block_rect.w - 16.0) / 6.8).floor().max(4.0) as usize;
            let title = truncate_text(&format!("S{} · {}", idx + 1, shot.name), max_chars);
            draw_label(
                world,
                canvas,
                &title,
                name_style.clone(),
                (block_rect.w - 12.0).max(10.0),
                [block_rect.x + 7.0, block_rect.y + 6.0],
                palette::TEXT_PRIMARY,
            );
            if block_rect.h >= 28.0 && block_rect.w > 86.0 {
                let meta = format!("{dur}f · {}L/{}R", shot.layers.len(), shot.rig_layers.len());
                draw_label(
                    world,
                    canvas,
                    &meta,
                    meta_style.clone(),
                    (block_rect.w - 12.0).max(10.0),
                    [block_rect.x + 7.0, block_rect.y + 20.0],
                    palette::SHOT_META_TEXT,
                );
            }
        }

        // Transition-out badge pinned cleanly inside the bottom-right of the shot block.
        if let Some((tag, badge_color)) = transition_badge(shot.transition_out) {
            let badge_w = (tag.len() as f32 * 6.4 + 12.0).min(68.0);
            if block_rect.w >= badge_w + 8.0 {
                let badge_x = (block_rect.x + block_rect.w - badge_w - 4.0)
                    .clamp(content.x, content.x + content.w - badge_w);
                let badge_rect = Rect {
                    x: badge_x,
                    y: block_rect.y + block_rect.h - 16.0,
                    w: badge_w,
                    h: 14.0,
                };
                canvas.fill_stroke(
                    Path::round_rect(badge_rect, 3.0),
                    palette::BADGE_BG,
                    FillRule::NonZero,
                    badge_color,
                    Stroke::solid(1.0),
                );
                draw_label(
                    world,
                    canvas,
                    tag,
                    badge_style.clone(),
                    badge_w - 4.0,
                    [badge_rect.x + 5.0, badge_rect.y + 2.0],
                    badge_color,
                );
            }
        }

        cursor = cursor.saturating_add(dur);
    }
}

fn paint_fx_lane(canvas: &mut Canvas, lane: Rect, _content: Rect, state: &TimelineState) {
    if lane.h < 6.0 {
        return;
    }

    let full_rect = Rect {
        x: lane.x,
        y: lane.y,
        w: lane.w,
        h: lane.h,
    };

    // Sub-bands inside the FX track:
    // Upper band: GPU Post-FX & VFX spans (violet).
    // Middle band: Slash / Smear / Speedline sakuga spans (cyan) + Hit-Stop freeze bars (amber).
    // Full height ticks: Impact Frame flashes (crimson + white core).
    let upper_y = lane.y + 4.0;
    let upper_h = ((lane.h - 10.0) * 0.38).max(4.0);
    let lower_y = upper_y + upper_h + 3.0;
    let lower_h = (lane.y + lane.h - 4.0 - lower_y).max(5.0);

    let mut cursor = 0u64;
    for shot in &state.cutscene.shots {
        let dur = shot.duration_frames.max(1);
        let shot_start = cursor as f64;
        let shot_end = cursor.saturating_add(dur) as f64;

        // 1. Purple GPU Post-FX & VFX activity span.
        if shot_has_gpu_fx(shot) {
            let x0 = state.frame_to_x(full_rect, shot_start);
            let x1 = state.frame_to_x(full_rect, shot_end);
            let span_rect = Rect {
                x: x0 + 1.0,
                y: upper_y,
                w: (x1 - x0 - 2.0).max(MIN_SPAN_WIDTH),
                h: upper_h,
            };
            canvas.fill_stroke(
                Path::round_rect(span_rect, 2.5),
                palette::GPU_VIOLET.with_alpha(0.32),
                FillRule::NonZero,
                palette::GPU_VIOLET.with_alpha(0.85),
                Stroke::solid(1.0),
            );

            // Keyframe diamonds on GPU tracks.
            for key in shot.post_fx.keys() {
                let kx = state.frame_to_x(full_rect, shot_start + key.frame.max(0.0));
                draw_diamond(
                    canvas,
                    [kx, upper_y + upper_h * 0.5],
                    3.2,
                    palette::GPU_VIOLET,
                    palette::TEXT_PRIMARY,
                );
            }
            for key in shot.vfx.keys() {
                let kx = state.frame_to_x(full_rect, shot_start + key.frame.max(0.0));
                draw_diamond(
                    canvas,
                    [kx, upper_y + upper_h * 0.5],
                    2.6,
                    palette::SAKUGA_CYAN,
                    palette::GPU_VIOLET,
                );
            }
        }

        // 2. Cyan Slash, Smear & Speedline sakuga spans.
        for clip in &shot.speed_lines {
            paint_fx_span(
                canvas,
                full_rect,
                state,
                shot_start + clip.start_frame,
                shot_start + clip.end_frame,
                lower_y,
                lower_h,
                palette::SAKUGA_CYAN.with_alpha(0.28),
                palette::SAKUGA_CYAN.with_alpha(0.70),
            );
        }
        for clip in &shot.smears {
            paint_fx_span(
                canvas,
                full_rect,
                state,
                shot_start + clip.start_frame,
                shot_start + clip.end_frame,
                lower_y + 1.0,
                (lower_h - 2.0).max(3.0),
                palette::SAKUGA_CYAN.with_alpha(0.42),
                palette::SAKUGA_CYAN,
            );
        }
        for clip in &shot.slashes {
            paint_fx_span(
                canvas,
                full_rect,
                state,
                shot_start + clip.start_frame,
                shot_start + clip.end_frame,
                lower_y + 1.0,
                (lower_h - 2.0).max(3.0),
                palette::SAKUGA_CYAN.with_alpha(0.62),
                palette::TEXT_PRIMARY,
            );
        }

        // 3. Gold/Amber Hit-Stop freeze bars.
        for stop in &shot.hit_stops {
            if stop.duration_frames == 0 {
                continue;
            }
            let s0 = shot_start + stop.start_frame as f64;
            let s1 = s0 + f64::from(stop.duration_frames);
            paint_fx_span(
                canvas,
                full_rect,
                state,
                s0,
                s1,
                lower_y - 1.0,
                lower_h + 2.0,
                palette::HIT_STOP.with_alpha(0.88),
                palette::HIT_STOP_BORDER,
            );
        }

        // 4. Red/White Impact Frame vertical ticks.
        for impact in &shot.impacts {
            for offset in 0..u64::from(impact.duration_frames) {
                let frame = shot_start + (impact.start_frame + offset) as f64;
                let ix = state.frame_to_x(full_rect, frame);
                canvas.stroke(
                    Path::line([ix, lane.y + 3.0], [ix, lane.y + lane.h - 3.0]),
                    palette::IMPACT_RED,
                    Stroke::solid(3.0).with_cap(Cap::Round),
                );
                canvas.stroke(
                    Path::line([ix, lane.y + 5.0], [ix, lane.y + lane.h - 5.0]),
                    palette::IMPACT_CORE,
                    Stroke::solid(1.2).with_cap(Cap::Round),
                );
            }
        }

        cursor = cursor.saturating_add(dur);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_fx_span(
    canvas: &mut Canvas,
    full_rect: Rect,
    state: &TimelineState,
    start_frame: f64,
    end_frame: f64,
    y: f32,
    h: f32,
    fill: Color,
    border: Color,
) {
    let x0 = state.frame_to_x(full_rect, start_frame);
    let x1 = state.frame_to_x(full_rect, end_frame);
    let span_rect = Rect {
        x: x0,
        y,
        w: (x1 - x0).max(MIN_SPAN_WIDTH),
        h: h.max(3.0),
    };
    canvas.fill_stroke(
        Path::round_rect(span_rect, 2.5),
        fill,
        FillRule::NonZero,
        border,
        Stroke::solid(1.0),
    );
}

fn paint_subtitles_lane(
    world: &World,
    canvas: &mut Canvas,
    lane: Rect,
    _content: Rect,
    state: &TimelineState,
) {
    if lane.h < 6.0 {
        return;
    }

    let full_rect = Rect {
        x: lane.x,
        y: lane.y,
        w: lane.w,
        h: lane.h,
    };
    let text_style = make_text_style(world, 10.5, FONT_WEIGHT_REGULAR);
    let active_idx = state.current_frame.floor().max(0.0) as u64;

    for cue in state.cutscene.subtitles.cues() {
        if cue.end_frame <= cue.start_frame {
            continue;
        }
        let x0 = state.frame_to_x(full_rect, cue.start_frame as f64);
        let x1 = state.frame_to_x(full_rect, cue.end_frame as f64);
        let bar_rect = Rect {
            x: x0 + 1.0,
            y: lane.y + 5.0,
            w: (x1 - x0 - 2.0).max(MIN_SPAN_WIDTH),
            h: (lane.h - 10.0).max(6.0),
        };
        let is_active = cue.is_active(active_idx);

        canvas.fill_stroke(
            Path::round_rect(bar_rect, 4.0),
            if is_active {
                palette::SUBTITLE_TEAL.with_alpha(0.55)
            } else {
                palette::SUBTITLE_TEAL.with_alpha(0.28)
            },
            FillRule::NonZero,
            if is_active {
                palette::SUBTITLE_BORDER
            } else {
                palette::SUBTITLE_TEAL.with_alpha(0.80)
            },
            Stroke::solid(if is_active { 1.5 } else { 1.0 }),
        );

        if bar_rect.w > 34.0 {
            let full_caption = match cue.speaker.as_deref() {
                Some(speaker) if !speaker.trim().is_empty() => {
                    format!("{speaker}: {}", cue.text)
                }
                _ => cue.text.clone(),
            };
            let max_chars = ((bar_rect.w - 14.0) / 6.2).floor().max(4.0) as usize;
            let clipped = truncate_text(&full_caption, max_chars);
            let text_y = bar_rect.y + ((bar_rect.h - 13.0) * 0.5).max(1.0);
            draw_label(
                world,
                canvas,
                &clipped,
                text_style.clone(),
                (bar_rect.w - 10.0).max(10.0),
                [bar_rect.x + 6.0, text_y],
                palette::TEXT_PRIMARY,
            );
        }
    }
}

fn paint_cues_lane(
    world: &World,
    canvas: &mut Canvas,
    lane: Rect,
    content: Rect,
    state: &TimelineState,
) {
    if lane.h < 6.0 {
        return;
    }

    let full_rect = Rect {
        x: lane.x,
        y: lane.y,
        w: lane.w,
        h: lane.h,
    };
    let audio_y = lane.y + lane.h * 0.38;
    let event_y = lane.y + lane.h * 0.72;
    let tag_style = make_text_style(world, 9.0, FONT_WEIGHT_REGULAR);

    // Subtle centerline guide for cue markers.
    canvas.stroke(
        Path::line([content.x, audio_y], [content.x + content.w, audio_y]),
        palette::GRID_MINOR,
        Stroke::solid(1.0),
    );
    canvas.stroke(
        Path::line([content.x, event_y], [content.x + content.w, event_y]),
        palette::GRID_MINOR,
        Stroke::solid(1.0),
    );

    let mut last_audio_label_end = f32::NEG_INFINITY;
    for cue in state.cutscene.audio.cues() {
        let cx = state.frame_to_x(full_rect, cue.trigger_frame as f64);
        let color = audio_channel_color(cue.channel);
        draw_diamond(canvas, [cx, audio_y], 4.8, color, palette::TEXT_PRIMARY);
        if cx > last_audio_label_end + 4.0 && cx + 52.0 < content.x + content.w {
            let short = truncate_text(&cue.id, 14);
            draw_label(
                world,
                canvas,
                &short,
                tag_style.clone(),
                84.0,
                [cx + 7.0, audio_y - 6.0],
                color,
            );
            last_audio_label_end = cx + 7.0 + short.len() as f32 * 5.6;
        }
    }

    let mut last_event_label_end = f32::NEG_INFINITY;
    for cue in state.cutscene.events.cues() {
        let cx = state.frame_to_x(full_rect, cue.trigger_frame as f64);
        draw_diamond(
            canvas,
            [cx, event_y],
            4.6,
            palette::CUE_EVENT,
            palette::TEXT_PRIMARY,
        );
        if cx > last_event_label_end + 4.0 && cx + 52.0 < content.x + content.w {
            let short = truncate_text(&cue.name, 14);
            draw_label(
                world,
                canvas,
                &short,
                tag_style.clone(),
                84.0,
                [cx + 7.0, event_y - 6.0],
                palette::CUE_EVENT,
            );
            last_event_label_end = cx + 7.0 + short.len() as f32 * 5.6;
        }
    }
}

fn paint_chrome_and_headers(
    world: &World,
    canvas: &mut Canvas,
    rect: Rect,
    gutter: Rect,
    lanes: &LaneRects,
) {
    let header_style = make_text_style(world, 10.0, FONT_WEIGHT_BOLD);
    let sub_style = make_text_style(world, 9.0, FONT_WEIGHT_REGULAR);

    // Horizontal dividers separating ruler and each track.
    for y in [lanes.shots.y, lanes.fx.y, lanes.subtitles.y, lanes.cues.y] {
        canvas.stroke(
            Path::line([rect.x, y], [rect.x + rect.w, y]),
            palette::DIVIDER,
            Stroke::solid(1.0),
        );
    }

    // Vertical separator between track-header gutter and timeline grid.
    let gx = gutter.x + gutter.w;
    canvas.stroke(
        Path::line([gx, rect.y], [gx, rect.y + rect.h]),
        palette::DIVIDER,
        Stroke::solid(1.0),
    );

    // Ruler corner caption.
    if gutter.w > 40.0 {
        draw_label(
            world,
            canvas,
            "X-SHEET · 24FPS",
            sub_style,
            gutter.w - 14.0,
            [gutter.x + 10.0, lanes.ruler.y + 7.0],
            palette::TEXT_MUTED,
        );
    }

    let entries: [(&str, Rect, Color); 4] = [
        ("SHOTS", lanes.shots, palette::SHOT_COLORS[0]),
        ("FX / STOP", lanes.fx, palette::HIT_STOP),
        ("SUBTITLES", lanes.subtitles, palette::SUBTITLE_TEAL),
        ("AUDIO / EVT", lanes.cues, palette::CUE_SFX),
    ];

    for (label, lane, accent) in entries {
        if lane.h < 10.0 {
            continue;
        }
        let bar = Rect {
            x: gutter.x + 4.0,
            y: lane.y + 6.0,
            w: 3.0,
            h: (lane.h - 12.0).max(4.0),
        };
        canvas.fill(Path::round_rect(bar, 1.5), accent, FillRule::NonZero);

        if gutter.w > 34.0 {
            let text_y = lane.y + ((lane.h - 12.0) * 0.5).max(2.0);
            draw_label(
                world,
                canvas,
                label,
                header_style.clone(),
                gutter.w - 18.0,
                [gutter.x + 12.0, text_y],
                palette::TEXT_PRIMARY,
            );
        }
    }
}

fn paint_playhead(
    world: &World,
    canvas: &mut Canvas,
    rect: Rect,
    ruler: Rect,
    state: &TimelineState,
) {
    let px = state.frame_to_x(rect, state.current_frame);

    // Subtle vertical glow halo behind playhead needle.
    canvas.stroke(
        Path::line([px, ruler.y + ruler.h], [px, rect.y + rect.h]),
        palette::PLAYHEAD_GLOW,
        Stroke::solid(5.0),
    );

    // Crisp crimson playhead needle.
    canvas.stroke(
        Path::line([px, ruler.y + 8.0], [px, rect.y + rect.h]),
        palette::PLAYHEAD,
        Stroke::solid(1.75).with_cap(Cap::Round),
    );

    // Top diamond/pentagon scrub handle in ruler.
    let head = Path::polygon(&[
        [px - 6.0, ruler.y + 3.0],
        [px + 6.0, ruler.y + 3.0],
        [px + 6.0, ruler.y + 13.0],
        [px, ruler.y + 20.0],
        [px - 6.0, ruler.y + 13.0],
    ]);
    canvas.fill_stroke(
        head,
        palette::PLAYHEAD,
        FillRule::NonZero,
        palette::TEXT_PRIMARY,
        Stroke::solid(1.0).with_join(Join::Round),
    );

    // Compact current-frame tag sitting right next to the playhead handle.
    let frame_num = state.current_frame.round().max(0.0) as u64;
    let tag = format!("F{frame_num:02}");
    let tag_w = 32.0;
    let tag_x = if px + 10.0 + tag_w < rect.x + rect.w - 4.0 {
        px + 9.0
    } else {
        (px - 9.0 - tag_w).max(rect.x + state.resolved_header_width(rect) + 2.0)
    };
    let tag_rect = Rect {
        x: tag_x,
        y: ruler.y + 4.0,
        w: tag_w,
        h: 16.0,
    };
    canvas.fill(
        Path::round_rect(tag_rect, 3.0),
        palette::PLAYHEAD,
        FillRule::NonZero,
    );
    draw_label(
        world,
        canvas,
        &tag,
        make_text_style(world, 9.5, FONT_WEIGHT_BOLD),
        tag_w - 4.0,
        [tag_rect.x + 4.0, tag_rect.y + 2.5],
        palette::TEXT_PRIMARY,
    );
}

fn draw_diamond(canvas: &mut Canvas, center: [f32; 2], radius: f32, fill: Color, stroke: Color) {
    let [cx, cy] = center;
    let diamond = Path::polygon(&[
        [cx, cy - radius],
        [cx + radius, cy],
        [cx, cy + radius],
        [cx - radius, cy],
    ]);
    canvas.fill_stroke(
        diamond,
        fill,
        FillRule::NonZero,
        stroke,
        Stroke::solid(1.0).with_join(Join::Round),
    );
}

fn shot_has_gpu_fx(shot: &Shot) -> bool {
    !shot.post_fx.is_empty() || !shot.vfx.is_empty()
}

fn transition_badge(transition: ShotTransition) -> Option<(&'static str, Color)> {
    match transition {
        ShotTransition::Cut => None,
        ShotTransition::Fade { .. } => Some(("FADE", palette::TRANSITION_FADE)),
        ShotTransition::Flash { .. } => Some(("FLASH", palette::TRANSITION_FLASH)),
        ShotTransition::Iris { .. } => Some(("IRIS", palette::TRANSITION_IRIS)),
        ShotTransition::WhipPan { .. } => Some(("WHIP", palette::SAKUGA_CYAN)),
        ShotTransition::SlashCut { .. } => Some(("SLASH", palette::PLAYHEAD)),
    }
}

fn audio_channel_color(channel: AudioChannel) -> Color {
    match channel {
        AudioChannel::Bgm => palette::CUE_BGM,
        AudioChannel::Sfx => palette::CUE_SFX,
        AudioChannel::Voice => palette::CUE_VOICE,
        AudioChannel::Ambience => palette::CUE_AMBIENCE,
    }
}

fn make_text_style(world: &World, size: f32, weight: u16) -> TextStyle {
    let mut style = style_of(world);
    style.family = "Inter".into();
    style.size = size;
    style.weight = weight;
    style.style = FontStyle::Normal;
    style.align = TextAlign::Start;
    style
}

fn draw_label(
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
            style,
            spans: Vec::new(),
            max_width,
            origin,
            color,
        },
    );
}

fn truncate_text(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars <= 2 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn brighten(color: Color, amount: f32) -> Color {
    Color::rgba(
        // design-lint: Component-wise color brightening math.
        (color.r + amount).clamp(0.0, 1.0),
        (color.g + amount).clamp(0.0, 1.0),
        (color.b + amount).clamp(0.0, 1.0),
        color.a,
    )
}

fn rect_path(rect: Rect) -> Path {
    Path::polygon(&[
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x + rect.w, rect.y + rect.h],
        [rect.x, rect.y + rect.h],
    ])
}
