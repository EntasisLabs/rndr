//! Which row of a week each event sits on, and what gives way when they
//! don't all fit.
use super::{CalendarDate, CalendarItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// An event by index, and whether it begins and ends inside this week.
    Event {
        index: usize,
        begins: bool,
        ends: bool,
    },
    /// Events on one day that had no room.
    More(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Item {
    pub column: usize,
    pub span: usize,
    pub slot: Slot,
}

/// Rows of items for `days` days from `week`, seven at most, in no more than
/// `lanes` rows, each in column order. An event keeps one row across all its days. On a day
/// with too many, the last row says how many are hidden.
pub(super) fn plan(
    week: CalendarDate,
    days: usize,
    events: &[CalendarItem],
    lanes: usize,
) -> Vec<Vec<Item>> {
    let end = days as i32 - 1;
    struct Placed {
        index: usize,
        first: usize,
        last: usize,
        lane: usize,
    }
    let mut placed: Vec<Placed> = events
        .iter()
        .enumerate()
        .filter_map(|(index, e)| {
            let first = e.first.days_since(week);
            let last = e.last.max(e.first).days_since(week);
            (first <= end && last >= 0).then(|| Placed {
                index,
                first: first.max(0) as usize,
                last: last.min(end) as usize,
                lane: 0,
            })
        })
        .collect();
    // Longer events first, so their bars sit together at the top.
    placed.sort_by_key(|p| {
        let timed = !events[p.index].all_day();
        (p.first, 7 - (p.last - p.first), timed, p.index)
    });
    let mut taken: Vec<[bool; 7]> = Vec::new();
    for p in &mut placed {
        let days = p.first..=p.last;
        let free = taken
            .iter()
            .position(|row| !row[days.clone()].contains(&true));
        p.lane = free.unwrap_or_else(|| {
            taken.push([false; 7]);
            taken.len() - 1
        });
        taken[p.lane][days].fill(true);
    }
    if lanes == 0 {
        return Vec::new();
    }
    let full: Vec<bool> = (0..7)
        .map(|day| taken.iter().skip(lanes).any(|row| row[day]))
        .collect();
    let mut rows = vec![Vec::new(); taken.len().min(lanes)];
    let mut hidden = [0; 7];
    for p in &placed {
        let blocked = p.lane + 1 == lanes && full[p.first..=p.last].contains(&true);
        if p.lane >= lanes || blocked {
            hidden[p.first..=p.last].iter_mut().for_each(|n| *n += 1);
            continue;
        }
        let e = &events[p.index];
        rows[p.lane].push(Item {
            column: p.first,
            span: p.last - p.first + 1,
            slot: Slot::Event {
                index: p.index,
                begins: e.first >= week,
                ends: e.last.max(e.first) <= week.add_days(end),
            },
        });
    }
    for (column, count) in hidden.into_iter().enumerate().filter(|(_, n)| *n > 0) {
        rows[lanes - 1].push(Item {
            column,
            span: 1,
            slot: Slot::More(count),
        });
    }
    for row in &mut rows {
        row.sort_by_key(|item| item.column);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    fn day(d: u32) -> CalendarDate {
        CalendarDate::new(2026, 12, d).unwrap()
    }
    fn event(id: u64, first: u32, last: u32, time: &str) -> CalendarItem {
        CalendarItem {
            id,
            title: format!("Event {id}"),
            time: time.into(),
            first: day(first),
            last: day(last),
            minutes: (!time.is_empty()).then_some([540, 600]),
            fixed: false,
        }
    }
    fn cells(rows: &[Vec<Item>]) -> Vec<Vec<(usize, usize, Option<usize>)>> {
        let index = |slot| match slot {
            Slot::Event { index, .. } => Some(index),
            Slot::More(_) => None,
        };
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|i| (i.column, i.span, index(i.slot)))
                    .collect()
            })
            .collect()
    }
    #[test]
    fn long_events_keep_one_row_and_short_ones_fill_in() {
        // The week of Sunday, December 6.
        let events = [
            event(1, 8, 8, "09:00"),
            event(2, 4, 8, ""),
            event(3, 9, 14, ""),
        ];
        let rows = plan(day(6), 7, &events, 4);
        assert_eq!(
            cells(&rows),
            [
                vec![(0, 3, Some(1)), (3, 4, Some(2))],
                vec![(2, 1, Some(0))]
            ]
        );
        let ends = |slot| match slot {
            Slot::Event { begins, ends, .. } => (begins, ends),
            Slot::More(_) => unreachable!(),
        };
        assert_eq!(ends(rows[0][0].slot), (false, true));
        assert_eq!(ends(rows[0][1].slot), (true, false));
    }
    #[test]
    fn a_full_day_counts_what_it_hides() {
        let events = [
            event(1, 7, 7, "08:00"),
            event(2, 7, 7, "09:00"),
            event(3, 7, 7, "10:00"),
            event(4, 8, 8, "08:00"),
            event(5, 8, 8, "09:00"),
        ];
        let rows = plan(day(6), 7, &events, 2);
        assert_eq!(rows[1][0].slot, Slot::More(2));
        // Tuesday's two fit exactly.
        assert_eq!(cells(&rows)[1], [(1, 1, None), (2, 1, Some(4))]);
        assert!(plan(day(6), 7, &events, 0).is_empty());
        assert!(plan(day(20), 7, &events, 2).is_empty());
    }
}
