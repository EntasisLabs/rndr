//! Fixed-pitch cell grid.
//!
//! A grid is a viewport of cells, not a document. Each cell has a character,
//! a foreground, a background, and a small style. Layout builds glyph runs
//! only for rows whose generation or shaping context changed; blank rows do not call the
//! text engine. Paint reads that cache.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::font::{PlacedGlyph, TextSpan};
use crate::style::Color;
use crate::text::{
    text_engine, FontStyle, TextEngine, TextStyle, FONT_WEIGHT_BOLD, FONT_WEIGHT_REGULAR,
};
use crate::world::{Component, World};

impl Component for MonoGrid {}
impl Component for MonoCache {}
impl Component for MonoContext {}

// Engine-owned line ids must never be promoted in another engine, even when
// its epoch happens to match. Keep this bookkeeping private, and the public
// MonoCache/MonoRow construction contract unchanged.
struct MonoContext {
    engine: std::sync::Weak<dyn TextEngine>,
    epoch: u64,
    cols: usize,
    cell_w: f32,
    cell_h: f32,
    default_bg: Color,
    font: TextStyle,
    cells: Vec<MonoCell>,
    rows: Vec<RetainedRow>,
}

#[derive(Default)]
struct RetainedRow {
    line_ids: Vec<u64>,
    // Canonical row-local positions prevent rounding drift after repeated scrolls.
    local_y: Vec<f32>,
}

impl MonoRow {
    fn positions(&mut self) -> impl Iterator<Item = &mut f32> {
        self.glyphs.iter_mut().map(|glyph| &mut glyph.y).chain(
            self.backgrounds
                .iter_mut()
                .chain(&mut self.strokes)
                .map(|run| &mut run.y),
        )
    }

    fn place(&mut self, retained: &RetainedRow, top: f32) {
        for (y, local) in self.positions().zip(&retained.local_y) {
            *y = top + local;
        }
    }
}

/// How the bottom of a cell is stroked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MonoUnderline {
    /// No underline.
    #[default]
    None,
    /// One stroke along the bottom of the cell.
    Single,
    /// Two strokes along the bottom of the cell.
    Double,
    /// A wave along the bottom of the cell.
    Curly,
    /// Short strokes with gaps.
    Dotted,
    /// Longer strokes with gaps.
    Dashed,
}

/// Style bits that change how a cell is drawn.
///
/// Bold and italic select the face. Underline and strike are extra strokes.
/// A spacer is the second column of a double-width character and is not drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MonoStyle {
    /// Shape this cell at weight 700.
    pub bold: bool,
    /// Shape this cell as italic.
    pub italic: bool,
    /// Stroke along the bottom of the cell. [`MonoUnderline::None`] draws nothing.
    pub underline: MonoUnderline,
    /// Stroke through the middle of the cell.
    pub strike: bool,
    /// Do not draw the character.
    pub hidden: bool,
    /// First column of a double-width character.
    pub wide: bool,
    /// Second column of a double-width character. No glyph is placed here.
    pub spacer: bool,
}

/// One cell of a [`MonoGrid`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonoCell {
    /// Character in this column. A spacer keeps the wide character's pair.
    /// A tab is stored as a space so the font is not asked for a missing glyph.
    pub ch: char,
    /// Combining marks that follow [`Self::ch`], in order. Unused slots are `'\0'`.
    ///
    /// At most four marks are kept. A cluster longer than that drops the rest.
    pub marks: [char; 4],
    /// Glyph color. Already resolved, including inverse and dim.
    pub fg: Color,
    /// Cell background. Already resolved.
    pub bg: Color,
    /// Color of [`MonoStyle::underline`]. Equals [`Self::fg`] when the program
    /// did not set one.
    pub underline_color: Color,
    /// Face and decoration.
    pub style: MonoStyle,
}

impl MonoCell {
    /// A visible character with no decorations.
    pub fn new(ch: char, fg: Color, bg: Color) -> Self {
        Self {
            ch,
            marks: ['\0'; 4],
            fg,
            bg,
            underline_color: fg,
            style: MonoStyle::default(),
        }
    }

    /// A space in `fg` on `bg`.
    pub fn blank(fg: Color, bg: Color) -> Self {
        Self::new(' ', fg, bg)
    }
}

/// Block, beam, or underline cursor drawn on top of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonoCursorShape {
    /// Filled cell. The glyph is redrawn in [`MonoCursor::ink`].
    Block,
    /// Narrow bar on the left edge of the cell.
    Beam,
    /// Stroke along the bottom of the cell.
    Underline,
}

/// Cursor over one cell. `visible` is false while a blink hides it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonoCursor {
    /// Column inside the viewport, starting at 0.
    pub col: u16,
    /// Row inside the viewport, starting at 0 at the top.
    pub row: u16,
    /// Which cursor geometry to draw.
    pub shape: MonoCursorShape,
    /// Cursor fill.
    pub color: Color,
    /// Glyph color used when [`MonoCursorShape::Block`] covers the cell.
    pub ink: Color,
    /// When false, paint skips the cursor. Blink toggles this.
    pub visible: bool,
}

/// One horizontal run of cells on a single row, in grid-local points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonoBand {
    /// Viewport row, starting at 0 at the top.
    pub row: u16,
    /// First column, inclusive.
    pub start: u16,
    /// Column past the last selected cell.
    pub end: u16,
}

/// Fixed-pitch viewport. Coordinates inside the cache are relative to the
/// entity rect's top-left, in logical points.
///
/// `row_gen[row]` changes when that row's cells change. Unchanged generations
/// keep their shaped runs.
#[derive(Clone, Debug)]
pub struct MonoGrid {
    /// Columns in the viewport.
    pub cols: u16,
    /// Rows in the viewport.
    pub rows: u16,
    /// Cell width in logical points.
    pub cell_w: f32,
    /// Cell height in logical points.
    pub cell_h: f32,
    /// Row-major cells, length `cols * rows`.
    pub cells: Vec<MonoCell>,
    /// Per-row generation. Length `rows`. A change marks that row for shaping.
    pub row_gen: Vec<u64>,
    /// Cursor, if one should be drawn.
    pub cursor: Option<MonoCursor>,
    /// Selection bands in viewport coordinates.
    pub selection: Vec<MonoBand>,
    /// Background that paint leaves to the entity's own fill.
    pub default_bg: Color,
    /// Face used when a row is shaped. Weight and slant come from each cell.
    pub font: TextStyle,
}

impl MonoGrid {
    /// `cols` by `rows` blank cells. Generations start at 1.
    ///
    /// `cell_w` and `cell_h` are the pitch in logical points. Non-positive
    /// pitches are raised to 1 so a later divide cannot see zero.
    pub fn blank(cols: u16, rows: u16, cell_w: f32, cell_h: f32) -> Self {
        let cell_w = positive(cell_w);
        let cell_h = positive(cell_h);
        let fg = crate::tokens::MONO_TEXT;
        let bg = crate::tokens::MONO_SURFACE;
        let len = cols as usize * rows as usize;
        Self {
            cols,
            rows,
            cell_w,
            cell_h,
            cells: vec![MonoCell::blank(fg, bg); len],
            row_gen: vec![1; rows as usize],
            cursor: None,
            selection: Vec::new(),
            default_bg: bg,
            font: TextStyle {
                family: "bitmap".into(),
                size: 16.0,
                weight: FONT_WEIGHT_REGULAR,
                style: FontStyle::Normal,
                ..TextStyle::default()
            },
        }
    }

    /// Replace the viewport size, keeping the font and the default background.
    ///
    /// Every row generation bumps so the next layout rebuilds the cache.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        let fg = self
            .cells
            .first()
            .map(|cell| cell.fg)
            .unwrap_or(crate::tokens::MONO_TEXT);
        let bg = self.default_bg;
        self.cols = cols;
        self.rows = rows;
        self.cells = vec![MonoCell::blank(fg, bg); cols as usize * rows as usize];
        self.row_gen = vec![self.row_gen.iter().copied().max().unwrap_or(0) + 1; rows as usize];
        self.cursor = None;
        self.selection.clear();
    }
}

/// Shaped rows for one [`MonoGrid`]. Paint reads this and does not reshape.
#[derive(Clone, Debug, Default)]
pub struct MonoCache {
    /// One entry per viewport row.
    pub rows: Vec<MonoRow>,
    /// Rows built since the cache was created, including blanks. Moving an existing row is free of builds.
    pub built: u64,
    /// Calls into the text engine. Blank rows do not add to this.
    pub shaped: u64,
}

/// Glyphs and solid runs for one viewport row.
#[derive(Clone, Debug, Default)]
pub struct MonoRow {
    /// [`MonoGrid::row_gen`] value these quads were built from.
    pub gen: u64,
    /// Glyphs in grid-local points.
    pub glyphs: Vec<PlacedGlyph>,
    /// Backgrounds that differ from [`MonoGrid::default_bg`].
    pub backgrounds: Vec<MonoRun>,
    /// Underlines and strikes.
    pub strokes: Vec<MonoRun>,
}

/// Axis-aligned solid in grid-local points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonoRun {
    /// Left edge, relative to the grid.
    pub x: f32,
    /// Top edge, relative to the grid.
    pub y: f32,
    /// Width in points.
    pub w: f32,
    /// Height in points.
    pub h: f32,
    /// Fill color.
    pub color: Color,
}

fn positive(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

/// Rebuild rows whose generation or engine/shaping context changed.
///
/// Called at the end of [`crate::App::update`], after rects are final. A row
/// with an unchanged context and generation keeps its quads and promotes its
/// engine line ids, retaining the glyph atlas slots. A row of ordinary spaces
/// does not ask the text engine for glyphs. Atlas growth during this pass is
/// detected by the shared text stabilization pass in [`crate::App::update`].
pub fn apply_mono_grid(world: &mut World) {
    let engine = text_engine(world);
    // A grid can be detached while its entity stays alive (e.g. a closed PTY).
    for entity in world.entities_with::<MonoContext>() {
        if !world.has::<MonoGrid>(entity) {
            world.remove::<MonoContext>(entity);
        }
    }
    let entities = world.entities_with::<MonoGrid>();
    for entity in entities {
        let epoch = engine.cache_epoch();
        let Some(plan) = plan_rows(world, entity, &engine, epoch) else {
            continue;
        };
        if plan.stale.is_empty() {
            if let Some(context) = world.get::<MonoContext>(entity) {
                for retained in &context.rows {
                    engine.touch_lines(&retained.line_ids);
                }
            }
            continue;
        }
        let mut cache = world.remove::<MonoCache>(entity).unwrap_or_default();
        let context = world.remove::<MonoContext>(entity);
        let sources = plan.reusable_rows(context.as_ref());
        let mut retained = context.map(|ctx| ctx.rows).unwrap_or_default();
        // Promote all surviving atlas entries before new shapes can recycle them.
        for source in sources.iter().flatten() {
            engine.touch_lines(&retained[*source].line_ids);
        }
        let mut old_rows = std::mem::take(&mut cache.rows);
        let mut next = Vec::with_capacity(plan.rows);
        for (row, source) in sources.into_iter().enumerate() {
            let (mut geometry, retained) = if let Some(old) = source {
                (
                    std::mem::take(&mut old_rows[old]),
                    std::mem::take(&mut retained[old]),
                )
            } else {
                let (mut geometry, shapes, line_ids) = shape_row(&*engine, &plan, row);
                let local_y = geometry.positions().map(|y| *y).collect();
                cache.built = cache.built.saturating_add(1);
                cache.shaped = cache.shaped.saturating_add(shapes);
                (geometry, RetainedRow { line_ids, local_y })
            };
            if source != Some(row) {
                geometry.place(&retained, row as f32 * plan.cell_h);
            }
            geometry.gen = plan.gens[row];
            cache.rows.push(geometry);
            next.push(retained);
        }
        world.insert(entity, cache);
        world.insert(
            entity,
            MonoContext {
                engine: std::sync::Arc::downgrade(&engine),
                // Record the start, not the end: a later run may have invalidated
                // quads already built earlier in this very grid.
                epoch,
                cols: plan.cols,
                cell_w: plan.cell_w,
                cell_h: plan.cell_h,
                default_bg: plan.default_bg,
                font: plan.font,
                cells: plan.cells,
                rows: next,
            },
        );
    }
}

struct RowPlan {
    rows: usize,
    cols: usize,
    cell_w: f32,
    cell_h: f32,
    default_bg: Color,
    font: TextStyle,
    cells: Vec<MonoCell>,
    gens: Vec<u64>,
    stale: Vec<usize>,
    compatible: bool,
}

impl RowPlan {
    fn reusable_rows(&self, context: Option<&MonoContext>) -> Vec<Option<usize>> {
        let Some(context) = context.filter(|_| self.compatible) else {
            return vec![None; self.rows];
        };
        let mut sources: Vec<_> = (0..self.rows).map(Some).collect();
        // Unchanged slots keep their own entry. Only displaced entries can
        // be claimed by another slot, and each can be claimed exactly once.
        if let [row] = self.stale[..] {
            sources[row] = None;
            return sources;
        }
        let mut candidates = HashMap::<u64, Vec<usize>>::new();
        for &old in &self.stale {
            sources[old] = None;
            let cells = &context.cells[old * self.cols..(old + 1) * self.cols];
            candidates.entry(row_key(cells)).or_default().push(old);
        }
        for &row in &self.stale {
            let cells = &self.cells[row * self.cols..(row + 1) * self.cols];
            if let Some(options) = candidates.get_mut(&row_key(cells)) {
                if let Some(index) = options.iter().rposition(|&old| {
                    old != row && &context.cells[old * self.cols..(old + 1) * self.cols] == cells
                }) {
                    sources[row] = Some(options.swap_remove(index));
                }
            }
        }
        sources
    }
}

// Hash runs of equal attributes once. Color-only terminal artwork can have
// hundreds of rows of spaces; indexing just their text makes lookups quadratic.
fn row_key(cells: &[MonoCell]) -> u64 {
    let mut hash = DefaultHasher::new();
    let mut last = None;
    for (col, cell) in cells.iter().enumerate() {
        hash.write_u32(cell.ch as u32);
        if cell.marks != ['\0'; 4] {
            cell.marks.hash(&mut hash);
        }
        let attributes = (cell.style, cell.fg, cell.bg, cell.underline_color);
        if last != Some(attributes) {
            col.hash(&mut hash);
            cell.style.hash(&mut hash);
            for color in [cell.fg, cell.bg, cell.underline_color] {
                [color.r, color.g, color.b, color.a]
                    .map(f32::to_bits)
                    .hash(&mut hash);
            }
            last = Some(attributes);
        }
    }
    hash.finish()
}

fn plan_rows(
    world: &World,
    entity: crate::entity::Entity,
    engine: &std::sync::Arc<dyn TextEngine>,
    epoch: u64,
) -> Option<RowPlan> {
    let grid = world.get::<MonoGrid>(entity)?;
    let cols = grid.cols as usize;
    let rows = grid.rows as usize;
    if cols == 0 || rows == 0 || grid.cells.len() != cols * rows || grid.row_gen.len() != rows {
        return None;
    }
    let cell_w = positive(grid.cell_w);
    let cell_h = positive(grid.cell_h);
    let same_context = world.get::<MonoContext>(entity).is_some_and(|context| {
        context.epoch == epoch
            && context
                .engine
                .upgrade()
                .is_some_and(|stored| std::sync::Arc::ptr_eq(&stored, engine))
            && context.cols == cols
            && context.cell_w == cell_w
            && context.cell_h == cell_h
            && context.default_bg == grid.default_bg
            && context.font == grid.font
            && context.rows.len() == rows
    });
    let cache = world
        .get::<MonoCache>(entity)
        .filter(|cache| same_context && cache.rows.len() == rows);
    let stale: Vec<usize> = match cache {
        Some(cache) => (0..rows)
            .filter(|row| cache.rows[*row].gen != grid.row_gen[*row])
            .collect(),
        _ => (0..rows).collect(),
    };
    let cells = if stale.is_empty() {
        Vec::new()
    } else {
        grid.cells.clone()
    };
    Some(RowPlan {
        rows,
        cols,
        cell_w,
        cell_h,
        default_bg: grid.default_bg,
        font: grid.font.clone(),
        cells,
        gens: grid.row_gen.clone(),
        stale,
        compatible: cache.is_some(),
    })
}

fn shape_row(engine: &dyn TextEngine, plan: &RowPlan, row: usize) -> (MonoRow, u64, Vec<u64>) {
    let start = row * plan.cols;
    let cells = &plan.cells[start..start + plan.cols];
    let mut backgrounds = Vec::new();
    let mut strokes = Vec::new();
    let mut glyphs = Vec::new();
    let mut shaped = 0u64;
    let mut line_ids = Vec::new();

    coalesce(cells, plan, &mut backgrounds, &mut strokes);

    let mut col = 0usize;
    while col < cells.len() {
        if cells[col].style.spacer || block_box(cells[col].ch).is_some() {
            col += 1;
            continue;
        }
        let style = cells[col].style;
        let run_start = col;
        let mut text = String::new();
        let mut spans = Vec::new();
        let mut columns = Vec::new();
        while col < cells.len() {
            let cell = &cells[col];
            if cell.style.spacer || block_box(cell.ch).is_some() {
                break;
            }
            if cell.style.bold != style.bold || cell.style.italic != style.italic {
                break;
            }
            let byte = text.len();
            push_cluster(&mut text, cell);
            let end = text.len();
            if cell.fg
                != spans
                    .last()
                    .map(|span: &TextSpan| span.color)
                    .unwrap_or(cell.fg)
                || spans.is_empty()
            {
                spans.push(TextSpan::new(byte, end, cell.fg).weight(if style.bold {
                    FONT_WEIGHT_BOLD
                } else {
                    FONT_WEIGHT_REGULAR
                }));
            } else if let Some(span) = spans.last_mut() {
                span.end = end;
            }
            columns.push((byte, col));
            col += 1;
            if cell.style.wide && col < cells.len() && cells[col].style.spacer {
                col += 1;
            }
        }
        if !run_needs_glyphs(&cells[run_start..col]) {
            continue;
        }
        let mut font = plan.font.clone();
        font.weight = if style.bold {
            FONT_WEIGHT_BOLD
        } else {
            FONT_WEIGHT_REGULAR
        };
        font.style = if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let mut layout = engine.layout(&text, &font, &spans, f32::INFINITY);
        shaped += 1;
        line_ids.extend_from_slice(layout.line_cache_ids());
        let placed = std::mem::take(&mut layout.glyphs);
        for mut glyph in placed {
            let column = column_of(&columns, glyph.start);
            let pen = pen_at(&layout, glyph.start);
            let origin = glyph.x;
            glyph.x = column as f32 * plan.cell_w + (origin - pen);
            glyphs.push(glyph);
        }
    }

    (
        MonoRow {
            gen: plan.gens[row],
            glyphs,
            backgrounds,
            strokes,
        },
        shaped,
        line_ids,
    )
}

fn push_cluster(text: &mut String, cell: &MonoCell) {
    if cell.style.hidden || cell.ch == '\0' || cell.ch == '\t' || cell.ch == ' ' {
        text.push(' ');
        return;
    }
    text.push(cell.ch);
    for mark in cell.marks {
        if mark != '\0' {
            text.push(mark);
        }
    }
}

fn run_needs_glyphs(cells: &[MonoCell]) -> bool {
    cells.iter().any(|cell| {
        !cell.style.spacer
            && !cell.style.hidden
            && block_box(cell.ch).is_none()
            && cell.ch != ' '
            && cell.ch != '\0'
            && cell.ch != '\t'
    })
}

/// Axis-aligned coverage of a block glyph, as fractions of the cell.
///
/// These characters are painted as fills. A font glyph for U+2588 is inset
/// by the side bearings, which leaves a seam between neighboring cells.
fn block_box(ch: char) -> Option<(f32, f32, f32, f32)> {
    match ch {
        '\u{2588}' => Some((0.0, 0.0, 1.0, 1.0)),
        '\u{2580}' => Some((0.0, 0.0, 1.0, 0.5)),
        '\u{2584}' => Some((0.0, 0.5, 1.0, 0.5)),
        '\u{258C}' => Some((0.0, 0.0, 0.5, 1.0)),
        '\u{2590}' => Some((0.5, 0.0, 0.5, 1.0)),
        _ => None,
    }
}

fn column_of(columns: &[(usize, usize)], byte: usize) -> usize {
    let mut column = 0;
    for (start, col) in columns {
        if *start > byte {
            break;
        }
        column = *col;
    }
    column
}

fn pen_at(layout: &crate::font::TextLayout, byte: usize) -> f32 {
    let Some(line) = layout.lines.first() else {
        return 0.0;
    };
    let mut pen = 0.0;
    for (start, x) in &line.edges {
        if *start > byte {
            break;
        }
        pen = *x;
    }
    pen
}

struct Band<'a> {
    plan: &'a RowPlan,
    y_off: f32,
    h: f32,
}

fn coalesce(
    cells: &[MonoCell],
    plan: &RowPlan,
    backgrounds: &mut Vec<MonoRun>,
    strokes: &mut Vec<MonoRun>,
) {
    let mut bg: Option<(usize, Color)> = None;
    let mut under: Option<(usize, Color)> = None;
    let mut strike: Option<(usize, Color)> = None;
    let mut blocks = Vec::new();
    for (col, cell) in cells.iter().enumerate() {
        if cell.style.spacer {
            continue;
        }
        let solid = block_box(cell.ch).filter(|_| !cell.style.hidden);
        bg = step_run(
            bg,
            col,
            solid.is_none() && cell.bg != plan.default_bg,
            cell.bg,
            backgrounds,
            Band {
                plan,
                y_off: 0.0,
                h: plan.cell_h,
            },
        );
        if let Some((fx, fy, fw, fh)) = solid {
            blocks.push(MonoRun {
                x: (col as f32 + fx) * plan.cell_w,
                y: fy * plan.cell_h,
                w: fw * plan.cell_w,
                h: fh * plan.cell_h,
                color: cell.fg,
            });
        }
        let under_h = plan.cell_h.min(2.0);
        let single = cell.style.underline == MonoUnderline::Single;
        under = step_run(
            under,
            col,
            single,
            cell.underline_color,
            strokes,
            Band {
                plan,
                y_off: plan.cell_h - under_h,
                h: under_h,
            },
        );
        if cell.style.underline != MonoUnderline::None && !single {
            emit_decor(
                strokes,
                plan,
                col,
                cell.style.underline,
                cell.underline_color,
            );
        }
        strike = step_run(
            strike,
            col,
            cell.style.strike,
            cell.fg,
            strokes,
            Band {
                plan,
                y_off: plan.cell_h * 0.5,
                h: 1.5,
            },
        );
    }
    let under_h = plan.cell_h.min(2.0);
    flush_run(
        bg,
        cells.len(),
        backgrounds,
        Band {
            plan,
            y_off: 0.0,
            h: plan.cell_h,
        },
    );
    flush_run(
        under,
        cells.len(),
        strokes,
        Band {
            plan,
            y_off: plan.cell_h - under_h,
            h: under_h,
        },
    );
    flush_run(
        strike,
        cells.len(),
        strokes,
        Band {
            plan,
            y_off: plan.cell_h * 0.5,
            h: 1.5,
        },
    );
    backgrounds.extend(blocks);
}

fn emit_decor(
    out: &mut Vec<MonoRun>,
    plan: &RowPlan,
    col: usize,
    kind: MonoUnderline,
    color: Color,
) {
    let x = col as f32 * plan.cell_w;
    let bottom = plan.cell_h;
    match kind {
        MonoUnderline::None | MonoUnderline::Single => {}
        MonoUnderline::Double => {
            out.push(bar(x, bottom - 3.6, plan.cell_w, 1.2, color));
            out.push(bar(x, bottom - 1.5, plan.cell_w, 1.2, color));
        }
        MonoUnderline::Dotted => {
            let mut t = 0.0;
            while t < plan.cell_w {
                let w = 1.6_f32.min(plan.cell_w - t);
                out.push(bar(x + t, bottom - 1.8, w, 1.4, color));
                t += 3.4;
            }
        }
        MonoUnderline::Dashed => {
            let mut t = 0.0;
            while t < plan.cell_w {
                let w = 4.0_f32.min(plan.cell_w - t);
                out.push(bar(x + t, bottom - 1.8, w, 1.4, color));
                t += 6.5;
            }
        }
        MonoUnderline::Curly => {
            let amp = 1.15;
            let steps = ((plan.cell_w / 2.0).round() as usize).max(3);
            for i in 0..steps {
                let frac = i as f32 / steps as f32;
                let y = bottom - 2.4 - amp + (frac * 2.0 * std::f32::consts::TAU).sin() * amp;
                let w = plan.cell_w / steps as f32 + 0.8;
                out.push(bar(x + frac * plan.cell_w, y, w, 1.4, color));
            }
        }
    }
}

fn bar(x: f32, y: f32, w: f32, h: f32, color: Color) -> MonoRun {
    MonoRun { x, y, w, h, color }
}

fn step_run(
    current: Option<(usize, Color)>,
    col: usize,
    on: bool,
    color: Color,
    out: &mut Vec<MonoRun>,
    band: Band<'_>,
) -> Option<(usize, Color)> {
    match (current, on) {
        (Some((start, prev)), true) if prev == color => Some((start, prev)),
        (Some((start, prev)), true) => {
            push_run(out, band, start, col, prev);
            Some((col, color))
        }
        (Some((start, prev)), false) => {
            push_run(out, band, start, col, prev);
            None
        }
        (None, true) => Some((col, color)),
        (None, false) => None,
    }
}

fn flush_run(current: Option<(usize, Color)>, end: usize, out: &mut Vec<MonoRun>, band: Band<'_>) {
    if let Some((start, color)) = current {
        push_run(out, band, start, end, color);
    }
}

fn push_run(out: &mut Vec<MonoRun>, band: Band<'_>, start: usize, end: usize, color: Color) {
    if end <= start || band.h <= 0.0 {
        return;
    }
    out.push(MonoRun {
        x: start as f32 * band.plan.cell_w,
        y: band.y_off,
        w: (end - start) as f32 * band.plan.cell_w,
        h: band.h,
        color,
    });
}
