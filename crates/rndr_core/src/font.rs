//! Glyph metrics for one face. Shaping goes through [`crate::text::TextEngine`];
//! this trait is the atlas the builtin engine asks for advances, kerning, and
//! coverage. A later face implements the same trait. Core still has no GPU types.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use crate::caret::{EditField, Field};
use crate::style::{Color, Label, TextOverflow, CELL_H, CELL_W};
use crate::world::{Component, World};

impl Component for TextLayout {}
impl Component for Spans {}

// Keep the allocation identity alive, but not the engine/atlas. A numeric raw
// address alone can be reused after an engine is dropped between updates.
struct LayoutEngine(std::sync::Weak<dyn crate::text::TextEngine>);
impl Component for LayoutEngine {}

/// OpenType feature setting such as `tnum` (tabular figures) or `ss01`.
///
/// `value` 1 turns the feature on and 0 turns it off; alternates such as
/// `salt` take a larger index. The builtin bitmap engine ignores features.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontFeature {
    /// Four-byte OpenType tag.
    pub tag: [u8; 4],
    /// Setting for the feature.
    pub value: u16,
}

impl FontFeature {
    /// Feature `tag` set to `value`.
    pub const fn new(tag: &[u8; 4], value: u16) -> Self {
        Self { tag: *tag, value }
    }

    /// Feature `tag` turned on.
    pub const fn on(tag: &[u8; 4]) -> Self {
        Self::new(tag, 1)
    }

    /// Feature `tag` turned off, such as `liga` to drop ligatures.
    pub const fn off(tag: &[u8; 4]) -> Self {
        Self::new(tag, 0)
    }
}

/// Variable-font axis coordinate such as `wght` 550 or `opsz` 14.
///
/// A face without the axis ignores it; values outside the face's range are
/// clamped by the face. The builtin bitmap engine ignores axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontAxis {
    /// Four-byte axis tag.
    pub tag: [u8; 4],
    /// Axis coordinate in the axis's own units.
    pub value: f32,
}

impl FontAxis {
    /// Axis `tag` at `value`.
    pub const fn new(tag: &[u8; 4], value: f32) -> Self {
        Self { tag: *tag, value }
    }
}

/// One styled byte range on a [`Label`].
///
/// `color` tints the glyphs. `weight` overrides the run's font weight when set
/// (`None` keeps the style weight). `highlight` paints a bar behind the range.
/// `face` is reserved for a second atlas. `family` overrides the shaper's
/// family for the range. `underline` draws a line in `color` under the range
/// and `strike` draws one through it. `features` and `axes` add OpenType
/// features and variable-font coordinates on top of the style's.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    /// First byte of the range, inclusive.
    pub start: usize,
    /// First byte after the range.
    pub end: usize,
    /// Tint for glyphs whose byte index falls in `start..end`.
    pub color: Color,
    /// Face slot copied onto each glyph. `0` is the default. Paint does not
    /// switch atlases from this; [`PlacedGlyph::atlas`] does.
    pub face: u8,
    /// `None` inherits the style weight.
    pub weight: Option<u16>,
    /// Background behind this range. `None` draws no bar.
    pub highlight: Option<Color>,
    /// Italic cut for this range. The desktop shaper slants the run. The
    /// builtin bitmap face has no italic outlines, so those glyphs stay upright.
    pub italic: bool,
    /// Family override. `None` keeps the label's [`crate::TextStyle`] family.
    /// `"monospace"` asks the shaper for a monospace face. The builtin engine
    /// keeps the bitmap face when that family is not registered.
    pub family: Option<String>,
    /// Draw a line under this range, in [`Self::color`].
    pub underline: bool,
    /// Draw a line through this range, in [`Self::color`].
    pub strike: bool,
    /// OpenType features for this range, applied after the style's.
    pub features: Vec<FontFeature>,
    /// Variable-font axis coordinates for this range, applied after the style's.
    pub axes: Vec<FontAxis>,
}

impl TextSpan {
    /// Range `start..end` tinted `color`, face 0, inherited weight, no bar.
    pub fn new(start: usize, end: usize, color: Color) -> Self {
        Self {
            start,
            end,
            color,
            face: 0,
            weight: None,
            highlight: None,
            italic: false,
            family: None,
            underline: false,
            strike: false,
            features: Vec::new(),
            axes: Vec::new(),
        }
    }

    /// Store `weight` as [`Self::weight`] and return the span.
    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Set [`Self::italic`] and return the span.
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Store `color` as [`Self::highlight`] and return the span.
    pub fn highlight(mut self, color: Color) -> Self {
        self.highlight = Some(color);
        self
    }

    /// Store `family` as [`Self::family`] and return the span.
    pub fn family(mut self, family: impl Into<String>) -> Self {
        self.family = Some(family.into());
        self
    }

    /// Set [`Self::underline`] and return the span.
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Set [`Self::strike`] and return the span.
    pub fn strike(mut self) -> Self {
        self.strike = true;
        self
    }

    /// Append `feature` to [`Self::features`] and return the span.
    pub fn feature(mut self, feature: FontFeature) -> Self {
        self.features.push(feature);
        self
    }

    /// Append `axis` to [`Self::axes`] and return the span.
    pub fn axis(mut self, axis: FontAxis) -> Self {
        self.axes.push(axis);
        self
    }
}

/// Styled ranges painted over a label. Absent means one theme-colored run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spans {
    /// Ranges tested in order. The first range that contains a byte wins.
    pub runs: Vec<TextSpan>,
}

/// Horizontal advance and painted box for one scalar, in logical points.
pub trait Font: Send + Sync {
    /// Line box height in points. Layout stacks lines by this and clamps a
    /// negative value to 0.
    fn line_height(&self) -> f32;
    /// Width the pen moves after `ch`. A newline advances 0.
    fn advance(&self, ch: char) -> f32;
    /// Extra pen movement between `left` and `right`, in points. Zero when the
    /// face has no pair for those scalars.
    fn kerning(&self, _left: char, _right: char) -> f32 {
        0.0
    }
    /// Painted quad for `ch`. `None` still consumes [`Font::advance`] (a space).
    fn glyph_box(&self, ch: char) -> Option<GlyphBox>;
    /// This face can draw `ch` (including space and newline).
    fn covers(&self, ch: char) -> bool {
        ch == '\n' || ch == ' ' || self.glyph_box(ch).is_some()
    }
    /// Family name used by [`crate::text::TextEngine`] fallback lists.
    fn family_name(&self) -> &'static str {
        "bitmap"
    }
    /// Design size in points. A style size other than this scales advances.
    fn em_size(&self) -> f32 {
        16.0
    }
    /// Coverage rect in this face's atlas. The bitmap grid is the default.
    fn glyph_uv(&self, ch: char) -> [f32; 4] {
        bitmap_glyph_uv(ch)
    }
    /// White texel used by solid quads. Matches the bitmap atlas unless overridden.
    fn solid_uv(&self) -> [f32; 4] {
        bitmap_solid_uv()
    }
    /// Coverage atlas (one byte per pixel). `None` keeps the 8×8 bitmap atlas.
    fn atlas(&self) -> Option<Arc<FontAtlas>> {
        None
    }
    /// Which atlas [`PlacedGlyph::atlas`] should name for `ch`.
    ///
    /// `0` is the coverage atlas and `1` is the color atlas. `2` is an icon
    /// mask stored in the color-atlas texture and tinted with the text color.
    fn glyph_atlas(&self, _ch: char) -> u8 {
        0
    }
    /// Color atlas (RGBA) for emoji and other color glyphs. The bitmap and Latin
    /// faces have none.
    fn color_atlas(&self) -> Option<Arc<ColorAtlas>> {
        None
    }
}

/// R8 coverage atlas owned by a face.
pub struct FontAtlas {
    /// Pixel width of [`Self::r8`].
    pub width: u32,
    /// Pixel height of [`Self::r8`].
    pub height: u32,
    /// Coverage samples, one byte per pixel, row-major. Glyph UVs in the
    /// 0–1 range address this image. Paint samples it for [`PlacedGlyph`]
    /// values whose [`PlacedGlyph::atlas`] is `0`.
    pub r8: Arc<[u8]>,
}

/// RGBA atlas for emoji and other color glyphs. Empty until a face provides one.
pub struct ColorAtlas {
    /// Pixel width of [`Self::rgba`]. A zero width or height is uploaded as
    /// a 1×1 clear texture.
    pub width: u32,
    /// Pixel height of [`Self::rgba`].
    pub height: u32,
    /// Straight RGBA, four bytes per pixel, row-major. Paint samples it for
    /// [`PlacedGlyph`] values whose [`PlacedGlyph::atlas`] is `1`.
    pub rgba: Arc<[u8]>,
}

fn bitmap_glyph_uv(ch: char) -> [f32; 4] {
    let code = if ch.is_ascii() && (32..128).contains(&(ch as u8)) {
        ch as u32
    } else {
        b'?' as u32
    };
    let idx = code - 32;
    let col = idx % 16;
    let row = idx / 16;
    let u0 = col as f32 * 8.0 / 128.0;
    let v0 = row as f32 * 8.0 / 56.0;
    let u1 = (col + 1) as f32 * 8.0 / 128.0;
    let v1 = (row + 1) as f32 * 8.0 / 56.0;
    [u0, v0, u1, v1]
}

fn bitmap_solid_uv() -> [f32; 4] {
    let v = (56.0 - 0.5) / 56.0;
    [0.5 / 128.0, v, 0.5 / 128.0, v]
}

/// Painted size of one glyph. Offsets are from the pen, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphBox {
    /// Quad width in points. Layout copies this to [`PlacedGlyph::w`].
    pub w: f32,
    /// Quad height in points. Layout copies this to [`PlacedGlyph::h`].
    pub h: f32,
    /// Points added to the pen x. Layout folds this into [`PlacedGlyph::x`].
    pub bearing_x: f32,
    /// Points added to the line top. Layout folds this into [`PlacedGlyph::y`].
    pub bearing_y: f32,
}

/// 8×8 atlas drawn at [`CELL_W`] by [`CELL_H`]. Every scalar except a newline
/// advances one cell. Only printable ASCII other than space paints a quad.
#[derive(Clone, Copy, Debug, Default)]
pub struct BitmapFont;

impl Font for BitmapFont {
    fn line_height(&self) -> f32 {
        CELL_H
    }

    fn family_name(&self) -> &'static str {
        "bitmap"
    }

    fn em_size(&self) -> f32 {
        CELL_H
    }

    fn advance(&self, ch: char) -> f32 {
        if ch == '\n' {
            0.0
        } else {
            CELL_W
        }
    }

    fn glyph_box(&self, ch: char) -> Option<GlyphBox> {
        if !ch.is_ascii() {
            return None;
        }
        let code = ch as u8;
        if (0x21..=0x7e).contains(&code) {
            Some(GlyphBox {
                w: CELL_W,
                h: CELL_H,
                bearing_x: 0.0,
                bearing_y: 0.0,
            })
        } else {
            None
        }
    }
}

/// The face layout and paint measure with. Absent means [`BitmapFont`].
pub struct TextFace(
    /// Shared face. [`text_face`] clones this, or the bitmap when absent.
    pub Arc<dyn Font>,
);

impl TextFace {
    /// Shared [`BitmapFont`], ready to insert as a resource.
    pub fn bitmap() -> Self {
        Self(shared_bitmap())
    }
}

pub(crate) fn shared_bitmap() -> Arc<dyn Font> {
    static BITMAP: OnceLock<Arc<dyn Font>> = OnceLock::new();
    Arc::clone(BITMAP.get_or_init(|| Arc::new(BitmapFont)))
}

/// [`TextFace`] resource, or the shared [`BitmapFont`] when it is absent.
pub fn text_face(world: &World) -> Arc<dyn Font> {
    world
        .resource::<TextFace>()
        .map(|face| Arc::clone(&face.0))
        .unwrap_or_else(shared_bitmap)
}

/// One painted glyph. `x` and `y` are relative to the text origin, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// Byte index of [`Self::ch`] in the shaped string.
    pub start: usize,
    /// Byte just after [`Self::ch`].
    pub end: usize,
    /// Scalar this quad stands for. Paint samples [`Self::uv`], not this.
    pub ch: char,
    /// Left edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_X`] and snaps the quad.
    pub x: f32,
    /// Top edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_Y`] and snaps the quad.
    pub y: f32,
    /// Quad width in points. Paint uses this as the quad width.
    pub w: f32,
    /// Quad height in points. Paint uses this as the quad height.
    pub h: f32,
    /// Atlas rect as `u0, v0, u1, v1`, each in 0–1. Paint samples it.
    pub uv: [f32; 4],
    /// `None` paints with the label color, or the theme text color when the label
    /// has none.
    pub color: Option<Color>,
    /// Face slot copied from the covering [`TextSpan`]. Paint does not read it.
    pub face: u8,
    /// Resolved weight. Paint does not read it. A future engine picks a master
    /// from this.
    pub weight: u16,
    /// `0` samples the coverage atlas. `1` samples the color atlas. Paint
    /// selects the texture with this index.
    pub atlas: u8,
}

/// Background behind a styled range, relative to the text origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextHighlight {
    /// Left edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_X`] and draws this before the glyphs.
    pub x: f32,
    /// Top edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_Y`].
    pub y: f32,
    /// Quad width in points. Paint uses this, not the glyph advance.
    pub w: f32,
    /// Quad height in points. Paint uses this as the bar height.
    pub h: f32,
    /// Solid fill. Paint uses the white texel, not a glyph UV.
    pub color: Color,
}

/// One visual line. `edges` is `(byte index, pen x)` from the line start through
/// the position after the last scalar.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// First byte of this line in the shaped string.
    pub start: usize,
    /// Byte just after the line. Equal to [`Self::start`] when the line is empty.
    pub end: usize,
    /// Top of the line box, in points from the text origin. The caret and
    /// selection use this; paint does not walk lines on its own.
    pub y: f32,
    /// Line box height in points. The caret quad uses this height.
    pub h: f32,
    /// Distance from [`Self::y`] down to the alphabetic baseline, in points.
    pub baseline: f32,
    /// Underline thickness in points, from the face. `1.0` when the face
    /// has no decoration metric.
    pub underline_thickness: f32,
    /// Distance from the baseline down to the top of the underline, in points.
    /// Positive sits below the baseline.
    pub underline_offset: f32,
    /// Pen advance of the line in points, after kerning.
    pub width: f32,
    /// Caret stops as `(byte index, pen x in points)`. Not ordered left to
    /// right, so a right-to-left run still hits the cluster under the pointer.
    pub edges: Vec<(usize, f32)>,
}

/// Glyph run for one string wrapped to `max_width` points.
///
/// `cache_key` records the font, text, wrap width, spans, and IME preview
/// this run was built from. A matching key means the glyphs are still current.
#[derive(Clone, Debug)]
pub struct TextLayout {
    /// Quads in paint order. Paint walks this list.
    pub glyphs: Vec<PlacedGlyph>,
    /// Visual lines, top to bottom. Hit testing and the caret read these.
    pub lines: Vec<TextLine>,
    /// Bars behind styled ranges. Paint draws these before [`Self::glyphs`].
    pub highlights: Vec<TextHighlight>,
    /// Widest line's pen advance, in points. Hug layout reads this; paint
    /// uses the glyph quads instead.
    pub width: f32,
    /// Sum of line heights, in points.
    pub height: f32,
    pub(crate) cache_key: u64,
    /// Engine line-cache ids for the runs in this layout. Empty when the
    /// layout did not come from the installed engine.
    pub(crate) line_ids: Vec<u64>,
    /// Caret inside an IME preedit, as a byte index in the shaped string.
    /// `None` keeps the field caret.
    pub ime_cursor: Option<usize>,
    /// Byte range of the uncommitted preedit in the shaped string.
    pub ime_range: Option<(usize, usize)>,
}

impl TextLayout {
    /// Glyphs and lines for one shaped string. Highlight rects start empty;
    /// the framework records the cache key after shaping.
    pub fn shaped(glyphs: Vec<PlacedGlyph>, lines: Vec<TextLine>, width: f32, height: f32) -> Self {
        Self {
            glyphs,
            lines,
            highlights: Vec::new(),
            width,
            height,
            cache_key: 0,
            line_ids: Vec::new(),
            ime_cursor: None,
            ime_range: None,
        }
    }

    /// Line-cache ids recorded by the engine that built this layout.
    ///
    /// Empty when the layout did not come from that cache.
    /// [`crate::TextEngine::touch_lines`] uses them.
    pub fn line_cache_ids(&self) -> &[u64] {
        &self.line_ids
    }

    /// Replace the line-cache ids. The engine does this before returning a layout.
    pub fn set_line_cache_ids(&mut self, ids: Vec<u64>) {
        self.line_ids = ids;
    }
}

impl PartialEq for TextLayout {
    fn eq(&self, other: &Self) -> bool {
        self.glyphs == other.glyphs
            && self.lines == other.lines
            && self.highlights == other.highlights
            && self.width == other.width
            && self.height == other.height
            && self.ime_cursor == other.ime_cursor
            && self.ime_range == other.ime_range
    }
}

/// Highlight rectangle relative to the text origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionBox {
    /// Left edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_X`].
    pub x: f32,
    /// Top edge in points from the text origin. Paint adds
    /// [`crate::TEXT_ORIGIN_Y`].
    pub y: f32,
    /// Width in points. An empty line inside the range is 2.
    pub w: f32,
    /// Line box height in points.
    pub h: f32,
}

/// Wrap `text` to `max_width` points and place each painted glyph.
/// `f32::INFINITY` keeps hard breaks only.
pub fn layout_text(font: &dyn Font, text: &str, max_width: f32) -> TextLayout {
    layout_text_spans(font, text, max_width, &[])
}

/// Like [`layout_text`], tinting each glyph from the span that covers its byte.
pub fn layout_text_spans(
    font: &dyn Font,
    text: &str,
    max_width: f32,
    spans: &[TextSpan],
) -> TextLayout {
    layout_text_weighted(font, text, max_width, spans, 400, 0.0)
}

/// [`layout_text_spans`] with `default_weight` on bytes no span overrides.
///
/// `letter_spacing` is added before each cluster after the first. Zero
/// leaves advances where they were.
pub(crate) fn layout_text_weighted(
    font: &dyn Font,
    text: &str,
    max_width: f32,
    spans: &[TextSpan],
    default_weight: u16,
    letter_spacing: f32,
) -> TextLayout {
    let ranges = wrap_ranges(font, text, max_width);
    let mut glyphs = Vec::new();
    let mut lines = Vec::new();
    let mut y = 0.0f32;
    let h = font.line_height().max(0.0);
    let mut width = 0.0f32;
    for (start, end) in ranges {
        let mut edges = vec![(start, 0.0)];
        let mut x = 0.0f32;
        let mut prev = None;
        for (i, ch) in text[start..end].char_indices() {
            let abs = start + i;
            if let Some(prev) = prev {
                x += font.kerning(prev, ch);
                if letter_spacing != 0.0 {
                    x += letter_spacing;
                }
            }
            let adv = font.advance(ch);
            if let Some(glyph) = font.glyph_box(ch) {
                glyphs.push(PlacedGlyph {
                    start: abs,
                    end: abs + ch.len_utf8(),
                    ch,
                    x: x + glyph.bearing_x,
                    y: y + glyph.bearing_y,
                    w: glyph.w,
                    h: glyph.h,
                    uv: font.glyph_uv(ch),
                    color: span_color(spans, abs),
                    face: span_face(spans, abs),
                    weight: span_weight(spans, abs).unwrap_or(default_weight),
                    atlas: font.glyph_atlas(ch),
                });
            }
            x += adv;
            edges.push((abs + ch.len_utf8(), x));
            prev = Some(ch);
        }
        width = width.max(x);
        lines.push(TextLine {
            start,
            end,
            y,
            h,
            width: x,
            baseline: h * 0.8,
            underline_thickness: 1.0,
            underline_offset: 1.0,
            edges,
        });
        y += h;
    }
    if lines.is_empty() {
        lines.push(TextLine {
            start: 0,
            end: 0,
            y: 0.0,
            h,
            width: 0.0,
            baseline: h * 0.8,
            underline_thickness: 1.0,
            underline_offset: 1.0,
            edges: vec![(0, 0.0)],
        });
        y = h;
    }
    let mut layout = TextLayout {
        glyphs,
        lines,
        highlights: Vec::new(),
        width,
        height: y,
        cache_key: 0,
        line_ids: Vec::new(),
        ime_cursor: None,
        ime_range: None,
    };
    for span in spans {
        let Some(color) = span.highlight else {
            continue;
        };
        for selection in layout.selection_boxes(span.start, span.end) {
            layout.highlights.push(TextHighlight {
                x: selection.x,
                y: selection.y,
                w: selection.w,
                h: selection.h,
                color,
            });
        }
    }
    layout
}

/// Width and line count for a wrap, without glyph quads or per-line edge buffers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMeasure {
    /// Widest line's pen advance, in points.
    pub width: f32,
    /// [`Self::line_count`] times the face line height, in points.
    pub height: f32,
    /// Wrapped lines. At least 1, including an empty string.
    pub line_count: usize,
}

/// Same wrap as [`layout_text`], keeping only the pen width and the line count.
pub fn measure_text(font: &dyn Font, text: &str, max_width: f32) -> TextMeasure {
    let ranges = wrap_ranges(font, text, max_width);
    let mut width = 0.0f32;
    for (start, end) in &ranges {
        width = width.max(measure(font, &text[*start..*end]));
    }
    let line_count = ranges.len().max(1);
    let h = font.line_height().max(0.0);
    TextMeasure {
        width,
        height: line_count as f32 * h,
        line_count,
    }
}

pub(crate) fn layout_cache_key(
    font: &dyn Font,
    text: &str,
    max_width: f32,
    spans: &[TextSpan],
    preview: &str,
    preview_at: usize,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    let font_id = font as *const dyn Font as *const () as usize;
    font_id.hash(&mut hasher);
    text.hash(&mut hasher);
    max_width.to_bits().hash(&mut hasher);
    spans.len().hash(&mut hasher);
    for span in spans {
        span.start.hash(&mut hasher);
        span.end.hash(&mut hasher);
        span.color.r.to_bits().hash(&mut hasher);
        span.color.g.to_bits().hash(&mut hasher);
        span.color.b.to_bits().hash(&mut hasher);
        span.color.a.to_bits().hash(&mut hasher);
        span.face.hash(&mut hasher);
        span.weight.hash(&mut hasher);
        span.italic.hash(&mut hasher);
        span.underline.hash(&mut hasher);
        span.family.hash(&mut hasher);
        match span.highlight {
            Some(color) => {
                1u8.hash(&mut hasher);
                color.r.to_bits().hash(&mut hasher);
                color.g.to_bits().hash(&mut hasher);
                color.b.to_bits().hash(&mut hasher);
                color.a.to_bits().hash(&mut hasher);
            }
            None => 0u8.hash(&mut hasher),
        }
    }
    if !preview.is_empty() {
        preview.hash(&mut hasher);
        preview_at.hash(&mut hasher);
    }
    hasher.finish()
}

impl TextLayout {
    /// Byte index under a point relative to the text origin.
    pub fn index_at(&self, x: f32, y: f32) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        self.index_on_line(self.line_at_point(x, y), x)
    }

    /// Visual line nearest a point. Parallel table cells may share a y range;
    /// choose by both axes, not the first source-ordered line at that height.
    pub fn line_at_point(&self, x: f32, y: f32) -> usize {
        self.lines
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let distance = |line: &TextLine| {
                    let bottom = line.y + line.h.max(0.001);
                    let dy = if y < line.y {
                        line.y - y
                    } else if y >= bottom {
                        y - bottom + 0.001
                    } else {
                        0.0
                    };
                    let left = line
                        .edges
                        .iter()
                        .map(|e| e.1)
                        .reduce(f32::min)
                        .unwrap_or(0.0);
                    let right = line
                        .edges
                        .iter()
                        .map(|e| e.1)
                        .reduce(f32::max)
                        .unwrap_or(left)
                        .max(left + line.width);
                    let dx = (left - x).max(0.0).max(x - right);
                    (dy, dx)
                };
                let (ay, ax) = distance(a);
                let (by, bx) = distance(b);
                ay.total_cmp(&by).then(ax.total_cmp(&bx))
            })
            .map_or(0, |(i, _)| i)
    }

    /// Byte index on `line` nearest to pen `x`.
    ///
    /// Edges are caret stops, not a left-to-right walk, so a right-to-left run
    /// still hits the cluster under the pointer. A tie in distance goes to the
    /// stop with the greater x, which matches the old midpoint test on a
    /// left-to-right line. Two stops at the same x on the left edge resolve to
    /// the earlier byte. The later byte there is the next line's caret, which
    /// a shaper records at x = 0 when it asks for the position after a hard
    /// break. A tie on the right edge keeps the later byte, the position after
    /// the last cluster.
    pub fn index_on_line(&self, line: usize, x: f32) -> usize {
        let Some(span) = self.lines.get(line.min(self.lines.len().saturating_sub(1))) else {
            return 0;
        };
        let Some(min_x) = span.edges.iter().map(|(_, ex)| *ex).reduce(f32::min) else {
            return span.start;
        };
        let mut best_i = span.start;
        let mut best_x = min_x;
        let mut best_d = f32::MAX;
        let mut have = false;
        for &(i, ex) in &span.edges {
            let d = (ex - x).abs();
            let closer = !have || d < best_d;
            let tied = have && (d - best_d).abs() <= f32::EPSILON;
            let prefer = if (ex - best_x).abs() <= f32::EPSILON {
                let on_left = ex <= min_x + 0.01;
                if on_left {
                    i < best_i
                } else {
                    i > best_i
                }
            } else {
                ex > best_x
            };
            if closer || (tied && prefer) {
                best_d = d;
                best_i = i;
                best_x = ex;
                have = true;
            }
        }
        best_i
    }

    /// Pen position of `index`, relative to the text origin.
    pub fn caret_xy(&self, index: usize) -> (f32, f32) {
        if self.lines.is_empty() {
            return (0.0, 0.0);
        }
        let (line, col) = line_col(&self.line_ranges(), index);
        self.caret_xy_on_line(self.lines[line].start + col, line)
    }

    /// Pen position on an explicit visual row, preserving upstream affinity
    /// at a shared soft-wrap boundary. An out-of-range row uses the last row.
    /// An empty layout returns `(0, 0)`.
    pub fn caret_xy_on_line(&self, index: usize, line: usize) -> (f32, f32) {
        let Some(span) = self.lines.get(line.min(self.lines.len().saturating_sub(1))) else {
            return (0.0, 0.0);
        };
        let byte = index.clamp(span.start, span.end);
        let mut best: Option<(usize, f32)> = None;
        for &(i, ex) in &span.edges {
            if i <= byte && best.is_none_or(|(at, _)| i >= at) {
                best = Some((i, ex));
            }
        }
        (best.map(|(_, x)| x).unwrap_or(span.width), span.y)
    }

    /// Selected runs in paint order. An empty visual line inside the range is 2 points wide.
    pub fn selection_boxes(&self, anchor: usize, index: usize) -> Vec<SelectionBox> {
        let start = anchor.min(index);
        let end = anchor.max(index);
        if start == end {
            return Vec::new();
        }
        let mut boxes = Vec::new();
        for line in &self.lines {
            if line.start == line.end {
                if line.start >= start && line.start < end {
                    boxes.push(SelectionBox {
                        x: line.edges.first().map_or(0.0, |edge| edge.1),
                        y: line.y,
                        w: 2.0,
                        h: line.h,
                    });
                }
                continue;
            }
            if line.end <= start || line.start >= end {
                continue;
            }
            let mut spans = Vec::new();
            let mut edges = line.edges.clone();
            edges.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            for pair in edges.windows(2) {
                let (i0, x0) = pair[0];
                let (i1, x1) = pair[1];
                if i1 <= start || i0 >= end {
                    continue;
                }
                spans.push((x0.min(x1), x0.max(x1)));
            }
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f32, f32)> = Vec::new();
            for (left, right) in spans {
                let touches = merged.last().is_some_and(|last| left <= last.1 + 0.01);
                if touches {
                    let last = merged.last_mut().expect("span just checked");
                    last.1 = last.1.max(right);
                } else {
                    merged.push((left, right));
                }
            }
            for (left, right) in merged {
                boxes.push(SelectionBox {
                    x: left,
                    y: line.y,
                    w: (right - left).max(0.0),
                    h: line.h,
                });
            }
        }
        boxes
    }

    fn line_ranges(&self) -> Vec<(usize, usize)> {
        self.lines
            .iter()
            .map(|line| (line.start, line.end))
            .collect()
    }
}

fn span_color(spans: &[TextSpan], index: usize) -> Option<Color> {
    spans
        .iter()
        .find(|span| index >= span.start && index < span.end)
        .map(|span| span.color)
}

fn span_face(spans: &[TextSpan], index: usize) -> u8 {
    spans
        .iter()
        .find(|span| index >= span.start && index < span.end)
        .map(|span| span.face)
        .unwrap_or(0)
}

fn span_weight(spans: &[TextSpan], index: usize) -> Option<u16> {
    spans
        .iter()
        .find(|span| index >= span.start && index < span.end)
        .and_then(|span| span.weight)
}

/// `(line, byte column)` for `index`. Column is a byte offset on that line.
pub fn line_col(lines: &[(usize, usize)], index: usize) -> (usize, usize) {
    if lines.is_empty() {
        return (0, 0);
    }
    for (i, (start, end)) in lines.iter().copied().enumerate() {
        let last = i + 1 == lines.len();
        if index < start {
            return (i, 0);
        }
        if index < end || (index == end && (last || lines[i + 1].0 != index)) {
            return (i, index - start);
        }
    }
    let last = lines.len() - 1;
    (last, lines[last].1.saturating_sub(lines[last].0))
}

/// Inner text width for a field of `field_width` points. At least one sample advance.
pub fn field_text_width(field_width: f32, unit: f32) -> f32 {
    let unit = if unit.is_finite() && unit > 0.0 {
        unit
    } else {
        1.0
    };
    (field_width - 2.0 * crate::style::TEXT_ORIGIN_X).max(unit)
}

/// Write a [`TextLayout`] onto every visible [`Label`] after rects are final.
///
/// Hidden labels (including descendants of hidden ancestors) defer presentation
/// work. Their old layout is discarded so unhiding also rebuilds any evicted
/// engine/atlas resources. Document synchronization continues independently.
///
/// A label whose text, wrap width, spans, face, and IME preview are unchanged
/// keeps the layout it already has. Idle frames, and scrolls that leave those
/// inputs unchanged, do not shape it again.
pub fn apply_text_layout(world: &mut World) {
    let labels = world.entities_with::<Label>();
    shape_labels(world, labels);
}

/// [`apply_text_layout`] for `labels` only.
pub(crate) fn shape_labels(world: &mut World, labels: Vec<crate::Entity>) {
    if labels.is_empty() {
        return;
    }
    let engine = crate::text::text_engine(world);
    let font = text_face(world);
    let has_hidden = world.has_components::<crate::Hidden>();
    for entity in labels {
        if has_hidden && crate::layout::hidden_in_tree(world, entity) {
            // An engine may evict untouched lines while this tree is hidden.
            // A matching source key on unhide must not reuse those stale IDs.
            if world.has::<TextLayout>(entity) {
                world.remove::<TextLayout>(entity);
            }
            if world.has::<LayoutEngine>(entity) {
                world.remove::<LayoutEngine>(entity);
            }
            continue;
        }
        let style = crate::text::style_for(world, entity);
        let unit = engine.unit_advance(&style);
        let metrics = crate::label_box(world, entity);
        let wrap = world.has::<crate::Editor>(entity)
            || world
                .get::<Field>(entity)
                .is_some_and(|field| field.kind == EditField::Body);
        let Some(label) = world.get::<crate::style::Label>(entity) else {
            continue;
        };
        let overflow = label.overflow;
        let rect_w = world
            .get::<crate::layout::Rect>(entity)
            .map(|rect| rect.w)
            .unwrap_or(0.0);
        let max_width = match overflow {
            TextOverflow::Visible => {
                if wrap {
                    world
                        .get::<crate::layout::Rect>(entity)
                        .map(|rect| metrics.text_width(rect.w, unit))
                        .unwrap_or(f32::INFINITY)
                } else {
                    f32::INFINITY
                }
            }
            TextOverflow::Wrap | TextOverflow::Ellipsis => {
                if rect_w > 0.0 {
                    metrics.text_width(rect_w, unit)
                } else {
                    f32::INFINITY
                }
            }
        };
        let preview = world
            .get::<crate::field::ImePreview>(entity)
            .map(|preview| preview.text.clone())
            .unwrap_or_default();
        let at = world
            .get::<crate::caret::Caret>(entity)
            .map(|caret| caret.index.min(label.text.len()))
            .unwrap_or(label.text.len());
        let mut spans = crate::editor::spans_for_text(world, entity, &label.text);
        let mut source = label.text.clone();
        let mut preview = preview;
        let mut at = at;
        // A placeholder is shown as written; a secure value as bullets.
        let mut secret = world.has::<crate::Secure>(entity);
        if let Some(hint) = crate::prompt::placeholder_text(world, entity) {
            secret = false;
            source = hint;
            preview.clear();
            at = 0;
            spans = vec![TextSpan::new(
                0,
                source.len(),
                crate::prompt::placeholder_color(world, entity),
            )];
        }
        let cursor = world
            .get::<crate::field::ImePreview>(entity)
            .and_then(|preview| preview.cursor);
        let mut key = layout_cache_key(font.as_ref(), &source, max_width, &spans, &preview, at);
        key ^= crate::text::style_key(&style);
        key ^= overflow_bits(overflow);
        if secret {
            key ^= 0x5EC0_5EC0_5EC0_5EC0;
        }
        key ^= crate::structured_chrome::layout_key(world, entity);
        key ^= crate::structured_chrome::paint_offset_key(world, entity);
        if !preview.is_empty() {
            if let Some((start, end)) = cursor {
                key ^= (start as u64)
                    .wrapping_shl(1)
                    .wrapping_add((end as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            }
        }
        let epoch = engine.cache_epoch();
        if epoch != 0 {
            key ^= epoch.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        // Paint, hit testing, and accessibility read the layout stored on the
        // entity. Building another one when this key and engine already match
        // only produces a value that is thrown away. The line cache still has
        // to hear that this run is on screen, or the next frame drops it.
        // Block layout shapes each paragraph on its own and is not one run.
        // An ellipsis run's cached string is the measured truncation, so a
        // touch would measure again. A face, fallback, or atlas change bumps
        // the epoch and misses this key.
        let same_engine = world
            .get::<LayoutEngine>(entity)
            .and_then(|stored| stored.0.upgrade())
            .is_some_and(|stored| Arc::ptr_eq(&stored, &engine));
        if same_engine
            && world
                .get::<TextLayout>(entity)
                .is_some_and(|stored| stored.cache_key == key)
        {
            if overflow != TextOverflow::Ellipsis
                && !crate::structured_chrome::uses_block_layout(world, entity)
            {
                let ids = world
                    .get::<TextLayout>(entity)
                    .map(|stored| stored.line_cache_ids().to_vec())
                    .unwrap_or_default();
                engine.touch_lines(&ids);
            }
            continue;
        }
        let insert_at = floor_preview(at, &source);
        let mut text = source;
        if !preview.is_empty() {
            text.insert_str(insert_at, &preview);
        }
        // Bullets are shaped in place of the value, then mapped back.
        let real = secret.then(|| {
            let bullets = crate::secure::mask(&text);
            std::mem::replace(&mut text, bullets)
        });
        if secret {
            spans.clear();
        }
        let shape_width = if overflow == TextOverflow::Ellipsis && !secret {
            if max_width.is_finite() {
                text = ellipsis_line(engine.as_ref(), &style, &spans, &text, max_width);
            } else if text.contains('\n') {
                text = text.replace('\n', " ");
            }
            f32::INFINITY
        } else {
            max_width
        };
        let mut layout = crate::structured_chrome::text_layout(
            world,
            entity,
            &spans,
            &text,
            shape_width,
            (
                crate::editor::window_base(world, entity),
                insert_at,
                preview.len(),
            ),
        )
        .unwrap_or_else(|| engine.layout(&text, &style, &spans, shape_width));
        if crate::structured_chrome::has_tables(world, entity) {
            let offset = world.get::<crate::Editor>(entity).map_or(0.0, |e| e.offset);
            for glyph in &mut layout.glyphs {
                glyph.y -= offset;
            }
            for line in &mut layout.lines {
                line.y -= offset;
            }
            for highlight in &mut layout.highlights {
                highlight.y -= offset;
            }
        }
        if let Some(real) = real {
            crate::secure::unmask(&real, &mut layout);
            text = real;
        }
        if !preview.is_empty() && insert_at <= text.len() {
            let end = cursor
                .map(|(_, end)| end.min(preview.len()))
                .unwrap_or(preview.len());
            let range_end = (insert_at + preview.len()).min(text.len());
            layout.ime_range = Some((insert_at, range_end));
            layout.ime_cursor = Some((insert_at + end).min(text.len()));
        }
        layout.cache_key = key;
        world.insert(entity, LayoutEngine(Arc::downgrade(&engine)));
        world.insert(entity, layout);
    }
}

fn overflow_bits(overflow: TextOverflow) -> u64 {
    match overflow {
        TextOverflow::Visible => 0,
        TextOverflow::Wrap => 0xA5A5_A5A5_A5A5_A5A5,
        TextOverflow::Ellipsis => 0x5A5A_5A5A_5A5A_5A5A,
    }
}

/// One line that fits `max_width`, ending in `…` when the source does not.
fn ellipsis_line(
    engine: &dyn crate::text::TextEngine,
    style: &crate::text::TextStyle,
    spans: &[TextSpan],
    text: &str,
    max_width: f32,
) -> String {
    let flat = if text.contains('\n') {
        text.replace('\n', " ")
    } else {
        text.to_string()
    };
    if !max_width.is_finite() {
        return flat;
    }
    let width = |sample: &str| engine.measure(sample, style, spans, f32::INFINITY).width;
    // Both sides of a box are put on whole pixels, so it can end up that much
    // narrower than the text it was made for.
    const ROUNDED_OFF: f32 = 1.0;
    if width(&flat) <= max_width + ROUNDED_OFF {
        return flat;
    }
    const ELLIPSIS: char = '\u{2026}';
    let mark = ELLIPSIS.to_string();
    if width(&mark) > max_width {
        return String::new();
    }
    let mut kept = String::new();
    let mut accepted = String::new();
    for ch in flat.chars() {
        kept.push(ch);
        let mut candidate = kept.clone();
        candidate.push(ELLIPSIS);
        if width(&candidate) <= max_width {
            accepted = candidate;
        } else {
            break;
        }
    }
    if accepted.is_empty() {
        mark
    } else {
        accepted
    }
}

fn floor_preview(index: usize, text: &str) -> usize {
    let mut i = index.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub(crate) fn wrap_ranges(font: &dyn Font, text: &str, max_width: f32) -> Vec<(usize, usize)> {
    if text.is_empty() {
        return vec![(0, 0)];
    }
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for (i, part) in text.split('\n').enumerate() {
        if i > 0 {
            offset += 1;
        }
        wrap_part(font, part, offset, max_width, &mut lines);
        offset += part.len();
    }
    if lines.is_empty() {
        lines.push((0, 0));
    }
    lines
}

fn wrap_part(
    font: &dyn Font,
    part: &str,
    origin: usize,
    max_width: f32,
    lines: &mut Vec<(usize, usize)>,
) {
    if part.is_empty() || max_width.is_infinite() {
        lines.push((origin, origin + part.len()));
        return;
    }
    // A nonnegative pen cannot come back below the limit after overflowing.
    // Check both standalone and paired advances: each wrapped row resets its
    // first character's kerning. Keep the historical suffix-measure path for
    // unusual faces whose negative/nonfinite steps can invalidate that rule.
    let mut prev = None;
    let monotone = part.chars().all(|ch| {
        let advance = font.advance(ch);
        let paired = prev.map(|p| font.kerning(p, ch)).unwrap_or(0.0) + advance;
        prev = Some(ch);
        advance.is_finite() && advance >= 0.0 && paired.is_finite() && paired >= 0.0
    });
    let mut at = 0usize;
    while at < part.len() {
        let rest = &part[at..];
        if !monotone && measure(font, rest) <= max_width {
            lines.push((origin + at, origin + part.len()));
            return;
        }
        let mut pen = 0.0f32;
        let mut accepted = 0usize;
        let mut last_space: Option<usize> = None;
        let mut prev = None;
        for (i, ch) in rest.char_indices() {
            let adv = step(font, prev, ch);
            if accepted > 0 && pen + adv > max_width {
                break;
            }
            pen += adv;
            if ch == ' ' && i > 0 {
                last_space = Some(i);
            }
            accepted = i + ch.len_utf8();
            prev = Some(ch);
            if pen > max_width {
                break;
            }
        }
        if accepted == 0 {
            return;
        }
        // The whole remainder fits: retain its internal spaces rather than
        // breaking at the last one. This replaces the old full-suffix prepass
        // without changing floating-point accumulation or UTF-8 byte offsets.
        if monotone && accepted == rest.len() && pen <= max_width {
            lines.push((origin + at, origin + part.len()));
            return;
        }
        if let Some(space) = last_space {
            lines.push((origin + at, origin + at + space));
            at += space + ' '.len_utf8();
        } else {
            lines.push((origin + at, origin + at + accepted));
            at += accepted;
        }
    }
}

fn measure(font: &dyn Font, text: &str) -> f32 {
    let mut width = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        width += step(font, prev, ch);
        prev = Some(ch);
    }
    width
}

fn step(font: &dyn Font, prev: Option<char>, ch: char) -> f32 {
    let kern = prev.map(|prev| font.kerning(prev, ch)).unwrap_or(0.0);
    kern + font.advance(ch)
}

#[cfg(test)]
mod tests {
    use super::{wrap_ranges, Font, GlyphBox, TextLayout, TextLine};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct WrapFont {
        mode: u8,
        advances: AtomicUsize,
    }

    impl WrapFont {
        fn new(mode: u8) -> Self {
            Self {
                mode,
                advances: AtomicUsize::new(0),
            }
        }
    }

    impl Font for WrapFont {
        fn line_height(&self) -> f32 {
            16.0
        }
        fn advance(&self, ch: char) -> f32 {
            self.advances.fetch_add(1, Ordering::Relaxed);
            match (self.mode, ch) {
                (1, 'b') => -3.0,
                (2, 'b') => f32::NAN,
                (3, 'b') => f32::INFINITY,
                (4, 'b') => f32::NEG_INFINITY,
                (5, _) => 0.0,
                (6, _) => 0.1,
                (9, _) => f32::MAX,
                (_, ' ') => 1.0,
                _ => 2.0,
            }
        }
        fn kerning(&self, left: char, right: char) -> f32 {
            match (self.mode, left, right) {
                (7, 'a', 'b') => -5.0,
                (8, 'a', 'b') => -1.0,
                // A negative standalone advance hidden by positive kerning
                // still has to disable the monotone path at row boundaries.
                (1, _, 'b') => 4.0,
                _ => 0.0,
            }
        }
        fn glyph_box(&self, _: char) -> Option<GlyphBox> {
            None
        }
    }

    // Independent copy of the pre-optimization algorithm, including its
    // whole-suffix measurement, whitespace decisions and special-float rules.
    fn historical_wrap(font: &dyn Font, text: &str, width: f32) -> Vec<(usize, usize)> {
        fn advance(font: &dyn Font, previous: Option<char>, ch: char) -> f32 {
            previous.map(|p| font.kerning(p, ch)).unwrap_or(0.0) + font.advance(ch)
        }
        let mut result = Vec::new();
        let mut origin = 0;
        for part in text.split('\n') {
            if part.is_empty() || width.is_infinite() {
                result.push((origin, origin + part.len()));
            } else {
                let mut at = 0;
                while at < part.len() {
                    let rest = &part[at..];
                    let mut measured = 0.0;
                    let mut previous = None;
                    for ch in rest.chars() {
                        measured += advance(font, previous, ch);
                        previous = Some(ch);
                    }
                    if measured <= width {
                        result.push((origin + at, origin + part.len()));
                        break;
                    }
                    let mut pen = 0.0;
                    let mut accepted = 0;
                    let mut space = None;
                    let mut previous = None;
                    for (i, ch) in rest.char_indices() {
                        let step = advance(font, previous, ch);
                        if accepted > 0 && pen + step > width {
                            break;
                        }
                        pen += step;
                        if ch == ' ' && i > 0 {
                            space = Some(i);
                        }
                        accepted = i + ch.len_utf8();
                        previous = Some(ch);
                        if pen > width {
                            break;
                        }
                    }
                    if accepted == 0 {
                        break;
                    }
                    if let Some(space) = space {
                        result.push((origin + at, origin + at + space));
                        at += space + 1;
                    } else {
                        result.push((origin + at, origin + at + accepted));
                        at += accepted;
                    }
                }
            }
            origin += part.len() + 1;
        }
        result
    }

    #[test]
    fn fallback_wrap_matches_historical_ranges() {
        let mut fixtures = vec![
            String::new(),
            "\n\n".into(),
            "one two three four\nlast line\n".into(),
            "  a  b   ".into(),
            "é🙂 e\u{301} 漢字\n a b".into(),
            "a b".into(), // A fitting last line must keep its internal space.
        ];
        let mut generation = vec![String::new()];
        for _ in 0..4 {
            let mut next = Vec::new();
            for prefix in &generation {
                for ch in ['a', 'b', ' ', 'é', '\n'] {
                    let mut text = prefix.clone();
                    text.push(ch);
                    fixtures.push(text.clone());
                    next.push(text);
                }
            }
            generation = next;
        }
        for mode in 0..=9 {
            let font = WrapFont::new(mode);
            for text in &fixtures {
                for width in [
                    f32::NEG_INFINITY,
                    -3.0,
                    -0.0,
                    0.1,
                    0.3,
                    1.0,
                    2.0,
                    3.0,
                    4.0,
                    5.0,
                    8.0,
                    20.0,
                    f32::MAX,
                    f32::INFINITY,
                    f32::NAN,
                ] {
                    assert_eq!(
                        wrap_ranges(&font, text, width),
                        historical_wrap(&font, text, width),
                        "mode={mode} width={width:?} text={text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn fallback_wrap_huge_paragraph_has_linear_advance_cost() {
        for text in ["é".repeat(600_000), "a bbbbbbbbbbbbbbb ".repeat(40_000)] {
            let font = WrapFont::new(0);
            let chars = text.chars().count();
            let ranges = wrap_ranges(&font, &text, 80.0);
            assert!(ranges.len() > 10_000);
            assert_eq!(ranges.last().unwrap().1, text.len());
            let calls = font.advances.load(Ordering::Relaxed);
            eprintln!(
                "{} bytes, {chars} scalars, {} rows, {calls} advance calls",
                text.len(),
                ranges.len()
            );
            assert!(calls <= 4 * chars, "{calls} advances for {chars} scalars");
            for (start, end) in ranges {
                assert!(text.is_char_boundary(start));
                assert!(text.is_char_boundary(end));
            }
        }
    }

    fn rtl_line() -> TextLayout {
        // Byte 0 sits on the right, byte 2 in the middle, byte 4 on the left.
        TextLayout::shaped(
            Vec::new(),
            vec![TextLine {
                start: 0,
                end: 4,
                y: 0.0,
                h: 16.0,
                width: 20.0,
                baseline: 12.0,
                underline_thickness: 1.0,
                underline_offset: 1.0,
                edges: vec![(0, 20.0), (2, 10.0), (4, 0.0)],
            }],
            20.0,
            16.0,
        )
    }

    #[test]
    fn rtl_selection_follows_visual_edges() {
        let layout = rtl_line();
        assert!((layout.caret_xy(0).0 - 20.0).abs() < 0.01);
        assert!((layout.caret_xy(2).0 - 10.0).abs() < 0.01);
        assert!((layout.caret_xy(4).0 - 0.0).abs() < 0.01);

        let first = layout.selection_boxes(0, 2);
        assert_eq!(first.len(), 1);
        assert!((first[0].x - 10.0).abs() < 0.01, "x {}", first[0].x);
        assert!((first[0].w - 10.0).abs() < 0.01, "w {}", first[0].w);

        let second = layout.selection_boxes(2, 4);
        assert_eq!(second.len(), 1);
        assert!(second[0].x.abs() < 0.01);
        assert!((second[0].w - 10.0).abs() < 0.01);

        let all = layout.selection_boxes(0, 4);
        assert_eq!(all.len(), 1);
        assert!(all[0].x.abs() < 0.01);
        assert!((all[0].w - 20.0).abs() < 0.01);

        assert_eq!(layout.index_at(0.0, 1.0), 4);
        assert_eq!(layout.index_at(15.0, 1.0), 0);
        assert_eq!(layout.index_at(5.0, 1.0), 2);
    }

    #[test]
    fn left_edge_alias_of_the_next_line_stays_on_this_line() {
        // Byte 7 is the next line's start. Downstream affinity draws that
        // caret at x=0, and a shaper can store the same stop on this line.
        let layout = TextLayout::shaped(
            Vec::new(),
            vec![
                TextLine {
                    start: 0,
                    end: 7,
                    y: 0.0,
                    h: 16.0,
                    width: 48.0,
                    baseline: 12.0,
                    underline_thickness: 1.0,
                    underline_offset: 1.0,
                    edges: vec![(0, 0.0), (1, 8.0), (6, 48.0), (7, 0.0)],
                },
                TextLine {
                    start: 7,
                    end: 14,
                    y: 16.0,
                    h: 16.0,
                    width: 48.0,
                    baseline: 12.0,
                    underline_thickness: 1.0,
                    underline_offset: 1.0,
                    edges: vec![(7, 0.0), (8, 8.0), (13, 48.0), (14, 48.0)],
                },
            ],
            48.0,
            32.0,
        );
        assert_eq!(layout.index_at(-8.0, 1.0), 0);
        assert_eq!(layout.index_at(0.0, 1.0), 0);
        assert_eq!(layout.index_at(2.0, 1.0), 0);
        assert_eq!(layout.index_at(48.0, 1.0), 6);
        assert_eq!(layout.index_at(-8.0, 17.0), 7);
        assert_eq!(layout.index_at(0.0, 17.0), 7);
        assert_eq!(layout.index_at(48.0, 17.0), 14);
    }
}
