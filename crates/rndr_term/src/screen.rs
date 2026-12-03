//! Copy the visible terminal grid into a [`MonoGrid`].
//!
//! Only cells that differ bump that row's generation, so unchanged lines are
//! not shaped again. The cursor and the selection are overlays and do not
//! reshape a row.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use rndr_core::{
    Color, MonoBand, MonoCell, MonoCursor, MonoCursorShape, MonoGrid, MonoStyle, MonoUnderline,
};

use crate::session::Listener;

const ANSI16: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 0, 0],
    [0, 205, 0],
    [205, 205, 0],
    [0, 0, 238],
    [205, 0, 205],
    [0, 205, 205],
    [229, 229, 229],
    [127, 127, 127],
    [255, 0, 0],
    [0, 255, 0],
    [255, 255, 0],
    [92, 92, 255],
    [255, 0, 255],
    [0, 255, 255],
    [255, 255, 255],
];

/// The colors a terminal shows wherever the program has not set its own:
/// default text, background and cursor, and the sixteen ANSI colors that
/// indexed colors 0–15 and the named colors map to. Insert one as a world
/// resource to theme every terminal; absent, the classic xterm colors on
/// [`rndr_core::tokens::MONO_SURFACE`] are used. Programs that set colors
/// with OSC 4, 10, 11 or 12 still win until they reset them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalPalette {
    /// Default text.
    pub foreground: Color,
    /// Default background. Cells on it are not painted, so the terminal
    /// entity's own fill (which [`crate::open_terminal`] sets to this color)
    /// shows through them.
    pub background: Color,
    /// Cursor.
    pub cursor: Color,
    /// Black, red, green, yellow, blue, magenta, cyan, white, then the
    /// bright eight.
    pub ansi: [Color; 16],
}

impl Default for TerminalPalette {
    fn default() -> Self {
        Self {
            foreground: default_fg(),
            background: default_bg(),
            cursor: default_fg(),
            ansi: ANSI16.map(from_channels),
        }
    }
}

impl TerminalPalette {
    /// The color an OSC query reports for `index` when the program has not
    /// set it: 0–255 indexed, 256 foreground, 257 background, 258 cursor.
    pub(crate) fn report(&self, index: usize) -> Rgb {
        let color = match index {
            0..=15 => self.ansi[index],
            16..=255 => from_channels(indexed(index as u8)),
            256 => self.foreground,
            257 => self.background,
            258 => self.cursor,
            _ => return Rgb { r: 0, g: 0, b: 0 },
        };
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgb {
            r: channel(color.r),
            g: channel(color.g),
            b: channel(color.b),
        }
    }
}

/// Copy `term`'s viewport into `grid`, resolving unset colors from `palette`.
///
/// Row generations change only where the cells changed. Cursor and selection
/// are replaced every call.
pub fn publish(term: &mut Term<Listener>, grid: &mut MonoGrid, palette: &TerminalPalette) {
    if grid.default_bg != palette.background {
        grid.default_bg = palette.background;
    }
    let view = snapshot(term, palette);
    if grid.cols as usize != view.cols || grid.rows as usize != view.rows {
        grid.resize(view.cols as u16, view.rows as u16);
    }
    let cols = view.cols;
    for row in 0..view.rows {
        let start = row * cols;
        let end = start + cols;
        if grid.cells[start..end] != view.cells[start..end] {
            grid.cells[start..end].copy_from_slice(&view.cells[start..end]);
            grid.row_gen[row] = grid.row_gen[row].wrapping_add(1);
        }
    }
    grid.cursor = view.cursor;
    grid.selection = view.selection;
    let _ = term.damage();
    term.reset_damage();
}

struct View {
    cols: usize,
    rows: usize,
    cells: Vec<MonoCell>,
    cursor: Option<MonoCursor>,
    selection: Vec<MonoBand>,
}

fn snapshot(term: &Term<Listener>, palette: &TerminalPalette) -> View {
    let content = term.renderable_content();
    let cols = term.columns();
    let rows = term.screen_lines();
    let cursor = content.cursor;
    let offset = content.display_offset;
    let mut cells = Vec::with_capacity(cols * rows);
    for indexed in content.display_iter {
        cells.push(convert_cell(indexed.cell, content.colors, palette));
    }
    if cells.len() != cols * rows {
        cells.resize(
            cols * rows,
            MonoCell::blank(palette.foreground, palette.background),
        );
    }
    let cursor = cursor_of(term, cursor, offset, &cells, cols, palette);
    let selection = selection_of(term, cols, rows);
    View {
        cols,
        rows,
        cells,
        cursor,
        selection,
    }
}

fn convert_cell(
    cell: &alacritty_terminal::term::cell::Cell,
    colors: &alacritty_terminal::term::color::Colors,
    palette: &TerminalPalette,
) -> MonoCell {
    let mut fg = resolve(cell.fg, colors, true, palette);
    let mut bg = resolve(cell.bg, colors, false, palette);
    if cell.flags.contains(Flags::DIM) {
        fg = scale(fg, 0.67);
    }
    if cell.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    let spacer = cell
        .flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
    let hidden = cell.flags.contains(Flags::HIDDEN) || spacer;
    let underline_color = match cell.underline_color() {
        Some(color) => {
            let mut resolved = resolve(color, colors, true, palette);
            if cell.flags.contains(Flags::DIM) {
                resolved = scale(resolved, 0.67);
            }
            resolved
        }
        None => fg,
    };
    MonoCell {
        ch: if spacer || cell.c == '\t' || cell.c == '\0' {
            ' '
        } else {
            cell.c
        },
        marks: marks_of(cell),
        fg,
        bg,
        underline_color,
        style: MonoStyle {
            bold: cell.flags.contains(Flags::BOLD),
            italic: cell.flags.contains(Flags::ITALIC),
            underline: underline_kind(cell.flags),
            strike: cell.flags.contains(Flags::STRIKEOUT),
            hidden,
            wide: cell.flags.contains(Flags::WIDE_CHAR),
            spacer,
        },
    }
}

fn marks_of(cell: &alacritty_terminal::term::cell::Cell) -> [char; 4] {
    let mut marks = ['\0'; 4];
    if let Some(extra) = cell.zerowidth() {
        for (slot, ch) in marks.iter_mut().zip(extra.iter().copied()) {
            *slot = ch;
        }
    }
    marks
}

fn underline_kind(flags: Flags) -> MonoUnderline {
    if flags.contains(Flags::UNDERCURL) {
        MonoUnderline::Curly
    } else if flags.contains(Flags::DOUBLE_UNDERLINE) {
        MonoUnderline::Double
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        MonoUnderline::Dotted
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        MonoUnderline::Dashed
    } else if flags.contains(Flags::UNDERLINE) {
        MonoUnderline::Single
    } else {
        MonoUnderline::None
    }
}

fn cursor_of(
    term: &Term<Listener>,
    cursor: alacritty_terminal::term::RenderableCursor,
    offset: usize,
    cells: &[MonoCell],
    cols: usize,
    palette: &TerminalPalette,
) -> Option<MonoCursor> {
    if !term.mode().contains(TermMode::SHOW_CURSOR) {
        return None;
    }
    let shape = match cursor.shape {
        CursorShape::Hidden => return None,
        CursorShape::Block | CursorShape::HollowBlock => MonoCursorShape::Block,
        CursorShape::Underline => MonoCursorShape::Underline,
        CursorShape::Beam => MonoCursorShape::Beam,
    };
    let point = alacritty_terminal::term::point_to_viewport(offset, cursor.point)?;
    let row = point.line;
    let col = point.column.0;
    if row >= term.screen_lines() || col >= cols {
        return None;
    }
    let cell = cells.get(row * cols + col);
    let (color, ink) = match shape {
        MonoCursorShape::Block => {
            let fg = cell.map_or(palette.cursor, |cell| cell.fg);
            let bg = cell.map_or(palette.background, |cell| cell.bg);
            (fg, bg)
        }
        _ => (
            cell.map_or(palette.cursor, |cell| cell.fg),
            palette.foreground,
        ),
    };
    Some(MonoCursor {
        col: col as u16,
        row: row as u16,
        shape,
        color,
        ink,
        visible: true,
    })
}

fn selection_of(term: &Term<Listener>, cols: usize, rows: usize) -> Vec<MonoBand> {
    let Some(selection) = term.selection.as_ref() else {
        return Vec::new();
    };
    let Some(range) = selection.to_range(term) else {
        return Vec::new();
    };
    let offset = term.grid().display_offset();
    let Some(start) = viewport_cell(offset, range.start) else {
        return Vec::new();
    };
    let Some(end) = viewport_cell(offset, range.end) else {
        return Vec::new();
    };
    let (start, end) = if (start.0, start.1) <= (end.0, end.1) {
        (start, end)
    } else {
        (end, start)
    };
    let mut bands = Vec::new();
    if range.is_block {
        let left = start.1.min(end.1);
        let right = start.1.max(end.1).saturating_add(1).min(cols);
        for row in start.0..=end.0 {
            if row < rows && left < right {
                bands.push(MonoBand {
                    row: row as u16,
                    start: left as u16,
                    end: right as u16,
                });
            }
        }
        return bands;
    }
    if start.0 == end.0 {
        bands.push(MonoBand {
            row: start.0 as u16,
            start: start.1 as u16,
            end: end.1.saturating_add(1).min(cols) as u16,
        });
        return bands;
    }
    bands.push(MonoBand {
        row: start.0 as u16,
        start: start.1 as u16,
        end: cols as u16,
    });
    for row in start.0.saturating_add(1)..end.0 {
        if row < rows {
            bands.push(MonoBand {
                row: row as u16,
                start: 0,
                end: cols as u16,
            });
        }
    }
    if end.0 < rows {
        bands.push(MonoBand {
            row: end.0 as u16,
            start: 0,
            end: end.1.saturating_add(1).min(cols) as u16,
        });
    }
    bands
}

fn viewport_cell(offset: usize, point: Point) -> Option<(usize, usize)> {
    let view = alacritty_terminal::term::point_to_viewport(offset, point)?;
    Some((view.line, view.column.0))
}

pub fn cell_to_point(term: &Term<Listener>, col: usize, row: usize) -> Point {
    let offset = term.grid().display_offset();
    alacritty_terminal::term::viewport_to_point(offset, Point::new(row, Column(col)))
}

/// Indexed color, when the palette has that slot.
pub fn color_slot(colors: &alacritty_terminal::term::color::Colors, index: usize) -> Option<Rgb> {
    const SLOTS: usize = 269;
    if index >= SLOTS {
        return None;
    }
    colors[index]
}

fn resolve(
    color: AnsiColor,
    colors: &alacritty_terminal::term::color::Colors,
    foreground: bool,
    palette: &TerminalPalette,
) -> Color {
    match color {
        AnsiColor::Spec(rgb) => from_rgb(rgb),
        AnsiColor::Indexed(index) => {
            if let Some(rgb) = color_slot(colors, index as usize) {
                from_rgb(rgb)
            } else if index < 16 {
                palette.ansi[index as usize]
            } else {
                from_channels(indexed(index))
            }
        }
        AnsiColor::Named(named) => {
            if let Some(rgb) = colors[named] {
                return from_rgb(rgb);
            }
            let ansi = |i: usize| palette.ansi[i];
            match named {
                NamedColor::Foreground => palette.foreground,
                NamedColor::Background => palette.background,
                NamedColor::Cursor => palette.cursor,
                NamedColor::Black => ansi(0),
                NamedColor::Red => ansi(1),
                NamedColor::Green => ansi(2),
                NamedColor::Yellow => ansi(3),
                NamedColor::Blue => ansi(4),
                NamedColor::Magenta => ansi(5),
                NamedColor::Cyan => ansi(6),
                NamedColor::White => ansi(7),
                NamedColor::BrightBlack => ansi(8),
                NamedColor::BrightRed => ansi(9),
                NamedColor::BrightGreen => ansi(10),
                NamedColor::BrightYellow => ansi(11),
                NamedColor::BrightBlue => ansi(12),
                NamedColor::BrightMagenta => ansi(13),
                NamedColor::BrightCyan => ansi(14),
                NamedColor::BrightWhite => ansi(15),
                _ => {
                    if foreground {
                        palette.foreground
                    } else {
                        palette.background
                    }
                }
            }
        }
    }
}

fn indexed(index: u8) -> [u8; 3] {
    if index < 16 {
        return ANSI16[index as usize];
    }
    if index < 232 {
        let cube = index - 16;
        let r = cube / 36;
        let g = (cube % 36) / 6;
        let b = cube % 6;
        let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
        return [level(r), level(g), level(b)];
    }
    let gray = 8 + 10 * (index - 232);
    [gray, gray, gray]
}

fn from_rgb(rgb: Rgb) -> Color {
    from_channels([rgb.r, rgb.g, rgb.b])
}

fn from_channels(channels: [u8; 3]) -> Color {
    Color::rgb(
        // design-lint: Project terminal palette channels driven by the PTY.
        channels[0] as f32 / 255.0,
        channels[1] as f32 / 255.0,
        channels[2] as f32 / 255.0,
    )
}

fn scale(color: Color, factor: f32) -> Color {
    Color::rgba(
        // design-lint: Project terminal palette channels driven by the PTY.
        color.r * factor,
        color.g * factor,
        color.b * factor,
        color.a,
    )
}

pub fn default_fg() -> Color {
    rndr_core::tokens::MONO_TEXT
}

pub fn default_bg() -> Color {
    rndr_core::tokens::MONO_SURFACE
}
