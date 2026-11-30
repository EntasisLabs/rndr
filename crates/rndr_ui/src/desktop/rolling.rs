//! A number whose digits roll to their new value: counters, prices,
//! percentages. Each digit is a clipped column of `0`–`9` that slides to the
//! new figure, rightmost digit first; other characters (`,` `.` `%` `$`) stay
//! put. Digits use tabular figures so the width does not jitter.
//!
//! Nothing rolls on first mount, and reduced motion snaps to the value. The
//! text is also the accessible name; the digit columns are not read.
use super::*;

/// A number whose digits roll when it changes.
pub struct RollingNumber;

/// Retained rolling number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollingNumberHandle {
    /// Stable layout root.
    pub root: Entity,
}

/// Seconds between neighbouring digits, rightmost first.
const STEP: f32 = 0.035;
/// The roll. Snappy enough that a ticking counter keeps up.
const ROLL: motion::Spring = motion::Spring::SNAPPY;

#[derive(Clone, Debug)]
enum Cell {
    Digit {
        cell: Entity,
        column: Entity,
        digits: [Entity; 10],
        value: u8,
        /// Figure shown before this cell was rebuilt, to roll from.
        from: Option<u8>,
        /// Figure the port was last sent to, once its content is laid out.
        placed: Option<u8>,
    },
    Char {
        label: Entity,
        ch: char,
    },
}
impl Cell {
    fn digit(&self) -> Option<u8> {
        match self {
            Cell::Digit { value, .. } => Some(*value),
            Cell::Char { .. } => None,
        }
    }
    fn labels(&self) -> Vec<Entity> {
        match self {
            Cell::Digit { digits, .. } => digits.to_vec(),
            Cell::Char { label, .. } => vec![*label],
        }
    }
}

#[derive(Clone, Debug)]
struct State {
    role: Typography,
    style: Option<TextStyle>,
    cells: Vec<Cell>,
    /// Line height the columns were last placed with.
    line: f32,
}
impl Component for State {}

fn shape(text: &str) -> Vec<Option<char>> {
    text.chars()
        .map(|c| (!c.is_ascii_digit()).then_some(c))
        .collect()
}

fn label(world: &mut World, root: Entity, parent: Entity, text: &str) -> Entity {
    let e = world.spawn((
        Layout {
            width: Size::Hug,
            ..Layout::column()
        },
        Label::new(text).overflow(TextOverflow::Visible),
        LabelBox::CONTENT,
        UiRecipe(UiStyle {
            foreground: Some(Token::Text.into()),
            ..UiStyle::default()
        }),
    ));
    own(world, root, e, parent);
    e
}

fn build(world: &mut World, root: Entity, text: &str, old: &[Cell]) -> Vec<Cell> {
    // Right-aligned figures of the old value, so 999 → 1,000 rolls each
    // place from what it showed.
    let mut before: Vec<Option<u8>> = old.iter().rev().map(Cell::digit).collect();
    before.resize(text.chars().count(), None);
    let count = text.chars().count();
    text.chars()
        .enumerate()
        .map(|(i, ch)| match ch.to_digit(10) {
            Some(d) => {
                // A one-line scroll port: figures move by layout offset, so no
                // transformed layer has to carry them. It never takes the wheel.
                let cell = world.spawn((
                    Layout {
                        width: Size::Hug,
                        height: Size::Px(0.0),
                        ..Layout::column()
                    },
                    Scroll::default(),
                    IgnorePointer,
                    Opacity(0.0),
                ));
                world.insert(cell, crate::collections::NoScrollIndicator);
                own(world, root, cell, root);
                let column = world.spawn((Layout {
                    width: Size::Hug,
                    ..Layout::column()
                },));
                own(world, root, column, cell);
                let digits = std::array::from_fn(|n| {
                    label(world, root, column, &char::from(b'0' + n as u8).to_string())
                });
                Cell::Digit {
                    cell,
                    column,
                    digits,
                    value: d as u8,
                    from: before[count - 1 - i],
                    placed: None,
                }
            }
            None => Cell::Char {
                label: label(world, root, root, &ch.to_string()),
                ch,
            },
        })
        .collect()
}

impl RollingNumber {
    /// Mount or reconcile by key. `text` is the formatted value, such as
    /// `"1,284"`, `"$12.40"` or `"98%"`; its ASCII digits roll and every other
    /// character is drawn as is. `role` sets the type; [`RollingNumberHandle::set_style`]
    /// takes over with an explicit style.
    pub fn mount(
        world: &mut World,
        parent: Entity,
        id: UiId,
        text: &str,
        role: Typography,
    ) -> Result<RollingNumberHandle, UiError> {
        if text.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let root = match existing(world, parent, id, Family::Rolling)? {
            Some(root) => root,
            None => {
                let root = root(
                    world,
                    parent,
                    id,
                    Family::Rolling,
                    Layout {
                        width: Size::Hug,
                        ..Layout::row()
                    },
                );
                world.insert(root, Align::center());
                world.insert(
                    root,
                    State {
                        role,
                        style: None,
                        cells: Vec::new(),
                        line: 0.0,
                    },
                );
                root
            }
        };
        let handle = RollingNumberHandle { root };
        let mut state = handle.state(world)?;
        state.role = role;
        let old_shape: Vec<Option<char>> = state
            .cells
            .iter()
            .map(|c| match c {
                Cell::Char { ch, .. } => Some(*ch),
                Cell::Digit { .. } => None,
            })
            .collect();
        if !state.cells.is_empty() && old_shape == shape(text) {
            for (cell, ch) in state.cells.iter_mut().zip(text.chars()) {
                if let (Cell::Digit { value, .. }, Some(d)) = (cell, ch.to_digit(10)) {
                    *value = d as u8;
                }
            }
        } else {
            let old = std::mem::take(&mut state.cells);
            for cell in &old {
                let top = match cell {
                    Cell::Digit { cell, .. } => *cell,
                    Cell::Char { label, .. } => *label,
                };
                let mut gone = vec![top];
                gone.extend(cell.labels());
                if let Cell::Digit { column, .. } = cell {
                    gone.push(*column);
                }
                forget_interaction_targets(world, &gone);
                despawn(world, top);
            }
            state.cells = build(world, root, text, &old);
            state.line = 0.0;
        }
        world.insert(root, state);
        name(world, root, text);
        world.insert(root, AccessMark(AccessRole::Label));
        Ok(handle)
    }
}

impl RollingNumberHandle {
    fn state(self, world: &World) -> Result<State, UiError> {
        world.get::<State>(self.root).cloned().ok_or(UiError::Stale)
    }

    /// Replace the role's type with an explicit style, or return to the role
    /// with `None`. Tabular figures and a line height are always applied.
    pub fn set_style(self, world: &mut World, style: Option<TextStyle>) -> Result<(), UiError> {
        let mut state = self.state(world)?;
        state.style = style;
        world.insert(self.root, state);
        Ok(())
    }

    /// The figures each digit column is rolling to, left to right.
    pub fn digits(self, world: &World) -> Result<Vec<u8>, UiError> {
        Ok(self
            .state(world)?
            .cells
            .iter()
            .filter_map(Cell::digit)
            .collect())
    }

    /// Destroy every owned entity.
    pub fn destroy(self, world: &mut World) -> Result<(), UiError> {
        self.state(world)?;
        super::destroy(world, self.root);
        Ok(())
    }
}

/// Resolve type, size the clipped cells to one line, and roll each column to
/// its figure.
pub(crate) fn sync(world: &mut World) {
    let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
    for root in world.entities_with::<State>() {
        let mut state = world.get::<State>(root).cloned().unwrap();
        let mut style = state
            .style
            .clone()
            .unwrap_or_else(|| theme.typography(state.role));
        let factor = style
            .line_height
            .filter(|f| f.is_finite() && *f > 0.0)
            .unwrap_or(1.25);
        style.line_height = Some(factor);
        if !style.features.iter().any(|f| &f.tag == b"tnum") {
            style.features.push(FontFeature::on(b"tnum"));
        }
        let line = (style.size * factor).max(1.0);
        let relayout = state.line != line;
        for cell in &state.cells {
            for e in cell.labels() {
                if world.get::<TextStyle>(e) != Some(&style) {
                    world.insert(e, style.clone());
                }
                // Every figure is exactly one line box, so a column's stride
                // is `line` whatever the face's own metrics measure.
                if relayout {
                    if let Some(layout) = world.get_mut::<Layout>(e) {
                        layout.height = Size::Px(line);
                    }
                }
            }
        }
        let count = state.cells.iter().filter(|c| c.digit().is_some()).count();
        let stagger = motion::Stagger::new(STEP).from(motion::StaggerFrom::End);
        let mut index = 0;
        for cell in &mut state.cells {
            let Cell::Digit {
                cell,
                column,
                value,
                from,
                placed,
                ..
            } = cell
            else {
                continue;
            };
            if relayout {
                // New metrics: re-place on the current figure without a roll.
                if placed.is_some() {
                    *from = Some(*value);
                    *placed = None;
                }
                if let Some(layout) = world.get_mut::<Layout>(*cell) {
                    layout.height = Size::Px(line);
                }
                // The column is all ten figures tall; the port shows one line.
                if let Some(layout) = world.get_mut::<Layout>(*column) {
                    layout.height = Size::Px(line * 10.0);
                }
            }
            let offset = |d: u8| [0.0, -(f32::from(d)) * line];
            // The port clamps its offset to laid-out content, so place it
            // only once all ten figures are measured; stay clear until then.
            let ready = !relayout
                && world
                    .get::<Scroll>(*cell)
                    .is_some_and(|s| s.content[1] >= line * 10.0 - 0.5);
            if !ready {
                index += 1;
                continue;
            }
            // First placement: no roll. A rebuilt cell starts on the figure it
            // replaced and rolls from there.
            if placed.is_none() {
                let start = from.take().unwrap_or(*value);
                if let Some(scroll) = world.get_mut::<Scroll>(*cell) {
                    scroll.offset = offset(start);
                }
                world.remove::<Opacity>(*cell);
                *placed = Some(start);
            }
            if *placed != Some(*value) {
                let delay = if motion::reduced_motion(world) {
                    0.0
                } else {
                    stagger.delay(index, count)
                };
                motion::scroll_to(
                    world,
                    *cell,
                    offset(*value),
                    motion::Anim::from(ROLL).delay(delay),
                );
                *placed = Some(*value);
            }
            index += 1;
        }
        state.line = line;
        world.insert(root, state);
    }
}
