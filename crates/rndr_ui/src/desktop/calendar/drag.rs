//! Dragging across an hour grid: a new range, a moved event, a moved edge.
use super::blocks::DAY;
use super::hours::{Edges, HourState, HOUR};
use super::*;

/// A range of hours a person dragged out in an [`HourGrid`]. Nothing changes
/// until the host mounts the grid with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarDragged {
    /// Grid root.
    pub control: Entity,
    /// The event that moved or changed length, by [`CalendarItem::id`]. `None`
    /// for a new one.
    pub event: Option<u64>,
    /// First day.
    pub first: CalendarDate,
    /// Last day, inclusive.
    pub last: CalendarDate,
    /// Start on the first day and end on the last, as in
    /// [`CalendarItem::minutes`].
    pub minutes: [u16; 2],
}
impl Event for CalendarDragged {}

/// Minutes a drag moves by, and the shortest range it makes.
const STEP: i32 = 15;
const LONG: i32 = DAY as i32;
/// Height of an event's edge that changes its length.
const EDGE: f32 = 6.0;
/// Frames the drop stays drawn while the host answers.
const SETTLE: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hold {
    New,
    Move,
    Start,
    End,
}
#[derive(Clone, Debug)]
pub(super) struct Drag {
    hold: Hold,
    pub event: Option<u64>,
    press: [f32; 2],
    /// Minutes after the first day's midnight: at the press, the event's own
    /// range, and the range now.
    from: i32,
    range: [i32; 2],
    pub to: [i32; 2],
    /// It moved far enough to be a drag.
    pub live: bool,
    /// Frames left once dropped.
    pub settle: Option<u8>,
}

/// Where a drag from `from` to `at` puts `range`.
fn dragged(hold: Hold, range: [i32; 2], from: i32, at: i32) -> [i32; 2] {
    let down = |m: i32| m.div_euclid(STEP) * STEP;
    let up = |m: i32| down(m + STEP - 1);
    let near = |m: i32| down(m + STEP / 2);
    let [start, end] = range;
    match hold {
        Hold::New => {
            let day = from.div_euclid(LONG) * LONG;
            let (from, at) = (down(from), at.clamp(day, day + LONG));
            let (start, end) = if at >= from {
                (from, up(at).max(from + STEP))
            } else {
                (down(at), from + STEP)
            };
            [start.min(day + LONG - STEP), end.min(day + LONG)]
        }
        Hold::Move => {
            // The time may not leave its day when the pointer stays in it.
            let days = at.div_euclid(LONG) - from.div_euclid(LONG);
            let day = (start.div_euclid(LONG) + days) * LONG;
            let to = near(start + at - from).clamp(day, day + LONG - STEP);
            [to, to + end - start]
        }
        // Under a day, so it stays among the hours.
        Hold::Start => [near(at).clamp(end - LONG + STEP, end - STEP), end],
        Hold::End => [start, near(at).clamp(start + STEP, start + LONG - STEP)],
    }
}

/// Days from the grid's first, and minutes, as an item has them.
pub(super) fn dates(first: CalendarDate, [start, end]: [i32; 2]) -> ([CalendarDate; 2], [u16; 2]) {
    let (from, last) = (start.div_euclid(LONG), (end - 1).div_euclid(LONG));
    (
        [first.add_days(from), first.add_days(last)],
        [(start - from * LONG) as u16, (end - last * LONG) as u16],
    )
}

/// Minutes after the first day's midnight under a point.
pub(super) fn minute_at(world: &World, s: &HourState, [x, y]: [f32; 2]) -> Option<i32> {
    let r = world.get::<Rect>(s.columns[0].body).filter(|r| r.w > 0.0)?;
    let day = ((x - r.x) / r.w).floor() as i32;
    let minute = ((y - r.y) / HOUR * 60.0) as i32;
    let day = day.clamp(0, s.props.days as i32 - 1);
    Some(day * LONG + minute.clamp(0, LONG - 1))
}

/// The day or event holding `hit`, in a grid that can be edited.
fn part_at(world: &World, hit: Entity) -> Option<(Entity, PickOf)> {
    let mut e = hit;
    let part = loop {
        match world.get::<PickOf>(e) {
            Some(part) => break *part,
            None => e = world.get::<Parent>(e)?.entity,
        }
    };
    let s = world.get::<HourState>(part.control)?;
    (s.props.editable && !world.has::<ControlDisabled>(part.control)).then_some((e, part))
}

/// What a press at `at` on `hit` would drag.
fn hold(world: &World, hit: Entity, at: [f32; 2]) -> Option<(Entity, Hold, Option<u64>)> {
    let (e, part) = part_at(world, hit)?;
    let s = world.get::<HourState>(part.control)?;
    match part.pick {
        CalendarPick::Day(_) => {
            s.columns
                .iter()
                .any(|c| c.body == e)
                .then_some((part.control, Hold::New, None))
        }
        CalendarPick::Event(id) => {
            let edges = world.get::<Edges>(e)?;
            let item = s.events.iter().find(|item| item.id == id)?;
            if item.fixed {
                return None;
            }
            let r = world.get::<Rect>(e)?;
            let grip = EDGE.min(r.h * 0.25);
            let hold = if edges.ends && at[1] >= r.y + r.h - grip {
                Hold::End
            } else if edges.begins && at[1] < r.y + grip {
                Hold::Start
            } else {
                Hold::Move
            };
            Some((part.control, hold, Some(id)))
        }
        CalendarPick::More(_) => None,
    }
}

/// Keep the hours from scrolling under a drag.
pub(crate) fn claims(world: &World, hit: Entity) -> bool {
    let mouse = |input: &Input| input.pointer.id == MOUSE_ID;
    world.resource::<Input>().is_some_and(mouse) && part_at(world, hit).is_some()
}

#[derive(Default)]
struct Cursor(bool);
fn cursor(world: &mut World, style: Option<CursorStyle>) {
    let ours = world.resource::<Cursor>().is_some_and(|c| c.0);
    if let Some(style) = style {
        world.insert_resource(style);
    } else if ours {
        world.insert_resource(CursorStyle::Arrow);
    }
    if ours != style.is_some() {
        world.insert_resource(Cursor(style.is_some()));
    }
}

pub(crate) fn drive(world: &mut World) {
    let grids = hours::roots(world);
    if grids.is_empty() {
        return;
    }
    let Some(pointer) = world.resource::<Input>().map(|i| i.pointer) else {
        return;
    };
    let held = grids.into_iter().find(|root| {
        world
            .get::<HourState>(*root)
            .is_some_and(|s| s.drag.as_ref().is_some_and(|d| d.settle.is_none()))
    });
    let Some(root) = held else {
        let at = pointer.press_at.unwrap_or(pointer.position);
        let found = hit_test(world, at[0], at[1]).and_then(|hit| hold(world, hit, at));
        let edge = matches!(found, Some((_, Hold::Start | Hold::End, _)));
        cursor(world, edge.then_some(CursorStyle::ResizeNorthSouth));
        let pressed = pointer.pressed && pointer.down && pointer.button == PointerButton::Left;
        if let Some((root, hold, event)) = found.filter(|_| pressed && pointer.id == MOUSE_ID) {
            begin(world, root, hold, event, at);
        }
        return;
    };
    let mut s = world.get::<HourState>(root).unwrap().clone();
    let mut drag = s.drag.take().unwrap();
    let escape = |k: &KeyEvent| !k.released && k.logical == LogicalKey::Named(NamedKey::Escape);
    let keys = &mut world.resource_mut::<Input>().unwrap().keys;
    let escaped = drag.live && keys.iter().any(escape);
    if escaped {
        keys.retain(|k| !escape(k));
    }
    if escaped || world.has::<ControlDisabled>(root) {
        cancel_activation(world);
        cursor(world, None);
        world.insert(root, s);
        return;
    }
    let at = pointer.position;
    let far = (at[0] - drag.press[0]).hypot(at[1] - drag.press[1]) >= SCROLL_DRAG_SLOP;
    if !drag.live && far {
        drag.live = true;
        // Letting go is a drop, not a click.
        cancel_activation(world);
    }
    if let Some(minute) = minute_at(world, &s, at).filter(|_| drag.live) {
        drag.to = dragged(drag.hold, drag.range, drag.from, minute);
    }
    if drag.live {
        cursor(
            world,
            Some(match drag.hold {
                Hold::Move => CursorStyle::Grabbing,
                _ => CursorStyle::ResizeNorthSouth,
            }),
        );
    }
    if !pointer.down {
        cursor(world, None);
        if drag.live && drag.to != drag.range {
            let ([first, last], minutes) = dates(s.props.first, drag.to);
            send(
                world,
                CalendarDragged {
                    control: root,
                    event: drag.event,
                    first,
                    last,
                    minutes,
                },
            );
            drag.settle = Some(SETTLE);
        } else {
            world.insert(root, s);
            return;
        }
    }
    s.drag = Some(drag);
    world.insert(root, s);
}

fn begin(world: &mut World, root: Entity, hold: Hold, event: Option<u64>, at: [f32; 2]) {
    let Some(s) = world.get::<HourState>(root) else {
        return;
    };
    let Some(from) = minute_at(world, s, at) else {
        return;
    };
    let range = s
        .events
        .iter()
        .find(|e| Some(e.id) == event)
        .and_then(|e| {
            let [start, end] = e.minutes?;
            let at =
                |day: CalendarDate, m: u16| day.days_since(s.props.first) * LONG + i32::from(m);
            let start = at(e.first, start);
            Some([start, at(e.last, end).max(start + STEP)])
        })
        .unwrap_or_default();
    let s = world.get_mut::<HourState>(root).unwrap();
    s.drag = Some(Drag {
        hold,
        event,
        press: at,
        from,
        range,
        to: range,
        live: false,
        settle: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: i32 = 60;
    #[test]
    fn ranges_snap_and_stay_in_their_day() {
        let new = |from, at| dragged(Hold::New, [0, 0], from, at);
        assert_eq!(new(9 * H + 5, 10 * H + 20), [9 * H, 10 * H + 30]);
        // Upwards, the quarter hour pressed on stays in.
        assert_eq!(new(9 * H + 5, 8 * H + 10), [8 * H, 9 * H + 15]);
        assert_eq!(new(23 * H, LONG + 60), [23 * H, LONG]);

        let moved = |range, from, at| dragged(Hold::Move, range, from, at);
        let nine = [9 * H, 10 * H];
        assert_eq!(moved(nine, 570, 570 + LONG + 50), [LONG + 585, LONG + 645]);
        // Dragged past midnight, it stops there.
        assert_eq!(moved(nine, 570, 0), [0, H]);
        assert_eq!(moved(nine, 570, 1439), [1410, 1470]);

        assert_eq!(dragged(Hold::End, nine, 600, 500), [540, 555]);
        assert_eq!(dragged(Hold::End, nine, 600, 655), [540, 660]);
        assert_eq!(dragged(Hold::Start, nine, 540, 700), [585, 600]);
    }
    #[test]
    fn a_range_ending_at_midnight_stays_on_its_day() {
        let day = |d| CalendarDate::new(2026, 12, d).unwrap();
        assert_eq!(
            dates(day(6), [LONG + 1380, 2 * LONG]),
            ([day(7), day(7)], [1380, 1440])
        );
        assert_eq!(dates(day(6), [-60, 60]), ([day(5), day(6)], [1380, 60]));
    }
}
