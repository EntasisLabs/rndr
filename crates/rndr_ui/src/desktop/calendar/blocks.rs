//! Where a day's timed events sit, side by side when they overlap.
use super::{CalendarDate, CalendarItem};

/// Minutes in a day.
pub(super) const DAY: u16 = 1440;
/// An event shorter than this still takes this much room.
const SHORTEST: u16 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Block {
    /// Event by index.
    pub index: usize,
    /// Minutes after midnight.
    pub top: u16,
    pub bottom: u16,
    /// First of `of` columns, and how many it takes.
    pub column: usize,
    pub span: usize,
    pub of: usize,
    /// Whether it begins and ends on this day.
    pub begins: bool,
    pub ends: bool,
}

/// All-day events, and those lasting a day or more, sit above the hours.
pub(super) fn above(e: &CalendarItem) -> bool {
    e.minutes.is_none_or(|[start, end]| {
        e.last.days_since(e.first) * i32::from(DAY) + i32::from(end) - i32::from(start)
            >= i32::from(DAY)
    })
}

/// Blocks for `day`, earliest first. Events that overlap share the width; one
/// with free columns to its right takes them.
pub(super) fn place(day: CalendarDate, events: &[CalendarItem]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for (index, e) in events.iter().enumerate() {
        let Some([start, end]) = e.minutes.filter(|_| !above(e)) else {
            continue;
        };
        if day < e.first || day > e.last.max(e.first) {
            continue;
        }
        let (begins, ends) = (day == e.first, day >= e.last);
        let top = if begins { start } else { 0 }.min(DAY - SHORTEST);
        let end = if ends { end.min(DAY) } else { DAY };
        // It ended as this day began.
        if !begins && end == 0 {
            continue;
        }
        blocks.push(Block {
            index,
            top,
            bottom: end.max(top + SHORTEST),
            column: 0,
            span: 1,
            of: 1,
            begins,
            ends,
        });
    }
    blocks.sort_by_key(|b| (b.top, DAY - b.bottom, b.index));
    let mut from = 0;
    while from < blocks.len() {
        // Everything that overlaps, directly or through a neighbour.
        let mut bottoms: Vec<u16> = Vec::new();
        let mut to = from;
        while to < blocks.len() && bottoms.iter().max().is_none_or(|b| blocks[to].top < *b) {
            let b = &mut blocks[to];
            match bottoms.iter().position(|bottom| *bottom <= b.top) {
                Some(column) => b.column = column,
                None => {
                    b.column = bottoms.len();
                    bottoms.push(0);
                }
            }
            bottoms[b.column] = b.bottom;
            to += 1;
        }
        let group = blocks[from..to].to_vec();
        for b in &mut blocks[from..to] {
            b.of = bottoms.len();
            let next = group
                .iter()
                .filter(|o| o.column > b.column && o.top < b.bottom && b.top < o.bottom)
                .map(|o| o.column)
                .min();
            b.span = next.unwrap_or(b.of) - b.column;
        }
        from = to;
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(d: u32) -> CalendarDate {
        CalendarDate::new(2026, 12, d).unwrap()
    }
    fn event(first: u32, last: u32, start: u16, end: u16) -> CalendarItem {
        CalendarItem {
            id: 0,
            title: String::new(),
            time: "time".into(),
            first: day(first),
            last: day(last),
            minutes: Some([start, end]),
            fixed: false,
        }
    }
    #[test]
    fn overlapping_events_share_the_width_and_free_room_is_used() {
        let events = [
            event(3, 3, 540, 660),
            event(3, 3, 540, 600),
            event(3, 3, 570, 600),
            // Beside the first only, so it takes both free columns.
            event(3, 3, 600, 660),
            // Alone.
            event(3, 3, 660, 720),
            event(4, 4, 540, 600),
        ];
        let shape: Vec<_> = place(day(3), &events)
            .iter()
            .map(|b| (b.index, b.column, b.span, b.of))
            .collect();
        assert_eq!(
            shape,
            [
                (0, 0, 1, 3),
                (1, 1, 1, 3),
                (2, 2, 1, 3),
                (3, 1, 2, 3),
                (4, 0, 1, 1)
            ]
        );
    }
    #[test]
    fn a_night_event_shows_on_both_days_and_a_long_one_sits_above() {
        let night = event(3, 4, 1380, 120);
        let shape = |d| {
            let b = place(day(d), std::slice::from_ref(&night))[0];
            (b.top, b.bottom, b.begins, b.ends)
        };
        assert_eq!(shape(3), (1380, 1440, true, false));
        assert_eq!(shape(4), (0, 120, false, true));
        let long = event(3, 4, 600, 600);
        assert!(above(&long) && place(day(3), &[long]).is_empty());
        // A moment before midnight still fits inside the day.
        let last = place(day(3), &[event(3, 3, 1435, 1435)])[0];
        assert_eq!((last.top, last.bottom), (1410, 1440));
        // Ending at midnight leaves the next day free.
        assert!(place(day(4), &[event(3, 4, 1380, 0)]).is_empty());
    }
}
