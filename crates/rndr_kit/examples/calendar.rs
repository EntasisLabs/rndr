//! A calendar: a month of events, or a week hour by hour, switched with a
//! segmented control. Pick an event to see it; in the week, drag an event to
//! move it, drag its edge to change its length, drag across empty hours or
//! click a half hour to add one. Run with `--help` to drive it without a
//! window.
use rndr_kit::{view, CalendarDate, CalendarSlot, CalendarSpan, Cx, EventMove, Shell, Size};
use rndr_kit::{UiConsumer, View};

struct Event {
    id: u32,
    title: String,
    first: CalendarDate,
    last: CalendarDate,
    /// Minutes after midnight on its first and last day; `None` all day.
    time: Option<(u16, u16)>,
}

struct Calendar {
    today: CalendarDate,
    /// 0 for the month, 1 for the week.
    mode: u8,
    selected: CalendarDate,
    events: Vec<Event>,
    open: Option<u32>,
    next: u32,
}

#[derive(Clone)]
enum Act {
    Mode(u8),
    Open(u32),
    Day(CalendarDate),
    Slot(CalendarSlot),
    Moved(EventMove<u32>),
    Create(CalendarSpan),
    Remove(u32),
}

fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

impl Calendar {
    fn add(&mut self, first: CalendarDate, last: CalendarDate, time: (u16, u16)) {
        self.events.push(Event {
            id: self.next,
            title: "New event".into(),
            first,
            last,
            time: Some(time),
        });
        self.open = Some(self.next);
        self.next += 1;
    }

    /// What the open event is, and when.
    fn detail(&self) -> Option<(String, String)> {
        let e = self.events.iter().find(|e| Some(e.id) == self.open)?;
        let when = match e.time {
            None if e.last > e.first => {
                format!("All day, {} to {}", e.first.long_name(), e.last.long_name())
            }
            None => format!("All day, {}", e.first.long_name()),
            Some((start, end)) => {
                format!("{}, {} – {}", e.first.long_name(), clock(start), clock(end))
            }
        };
        Some((e.title.clone(), when))
    }
}

impl UiConsumer for Calendar {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let detail = self.detail();
        Column {
            gap: 16,
            padding: 24,
            height: Fill,
            bar: Row {
                gap: 12,
                align: Center,
                mode: Segmented(
                    "View",
                    options = [(0, "Month"), (1, "Week")],
                    selected = self.mode,
                    on_change = Mode,
                ),
                push: Spacer,
                title: if let Some((title, _)) = &detail {
                    Text(title, role = Emphasis)
                } else {
                    Text("Pick an event", role = Secondary)
                },
                when: if let Some((_, when)) = &detail {
                    Text(when, role = Secondary)
                },
                remove: if let Some(id) = self.open {
                    Button("Remove", variant = Quiet, on_press = Remove(id))
                },
            },
            calendar: if self.mode == 0 {
                MonthView {
                    label: "Month",
                    selected: Some(self.selected),
                    today: Some(self.today),
                    height: Size::Fill,
                    on_select: Open,
                    on_day: Day,
                    on_more: Day,
                    events: for e in &self.events {
                        if let Some((start, end)) = e.time {
                            CalendarEvent(
                                &e.title,
                                key = e.id,
                                day = e.first,
                                last = e.last,
                                start = start,
                                end = end,
                            )
                        } else {
                            CalendarEvent(&e.title, key = e.id, day = e.first, last = e.last)
                        }
                    },
                }
            } else {
                HourGrid {
                    label: "Week",
                    selected: Some(self.selected),
                    today: Some(self.today),
                    now: 10 * 60 + 20,
                    height: Size::Fill,
                    on_select: Open,
                    on_slot: Slot,
                    on_move: Moved,
                    on_create: Create,
                    events: for e in &self.events {
                        if let Some((start, end)) = e.time {
                            CalendarEvent(
                                &e.title,
                                key = e.id,
                                day = e.first,
                                last = e.last,
                                start = start,
                                end = end,
                            )
                        } else {
                            CalendarEvent(&e.title, key = e.id, day = e.first, last = e.last)
                        }
                    },
                }
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Mode(mode) => self.mode = mode,
            Act::Open(id) => self.open = Some(id),
            Act::Day(day) => {
                self.selected = day;
                self.open = None;
            }
            Act::Slot(CalendarSlot { day, minute }) => {
                self.selected = day;
                match minute {
                    Some(start) => self.add(day, day, (start, (start + 60).min(1440))),
                    None => self.open = None,
                }
            }
            Act::Moved(EventMove { key, to }) => {
                if let Some(e) = self.events.iter_mut().find(|e| e.id == key) {
                    (e.first, e.last, e.time) = (to.first, to.last, Some((to.start, to.end)));
                    self.open = Some(key);
                }
            }
            Act::Create(to) => self.add(to.first, to.last, (to.start, to.end)),
            Act::Remove(id) => {
                self.events.retain(|e| e.id != id);
                self.open = None;
            }
        }
    }
}

fn main() {
    // A fixed day, so scripted snapshots come out the same.
    let today = CalendarDate::new(2026, 12, 23).expect("a real day");
    let at = |days: i32| today.add_days(days);
    let timed = |id, title: &str, day: i32, start: u16, end: u16| Event {
        id,
        title: title.into(),
        first: at(day),
        last: at(day),
        time: Some((start, end)),
    };
    let events = vec![
        timed(0, "Standup", -2, 9 * 60, 9 * 60 + 30),
        timed(1, "Design review", -2, 10 * 60, 11 * 60 + 30),
        timed(2, "Lunch with Ana", -1, 12 * 60 + 30, 13 * 60 + 30),
        timed(3, "Standup", 0, 9 * 60, 9 * 60 + 30),
        timed(4, "Ship the calendar", 0, 13 * 60, 16 * 60),
        timed(5, "Pairing", 0, 14 * 60, 15 * 60),
        Event {
            id: 6,
            title: "Holidays".into(),
            first: at(1),
            last: at(5),
            time: None,
        },
        timed(7, "Dentist", -9, 8 * 60 + 15, 9 * 60),
        timed(8, "Book club", 7, 19 * 60, 21 * 60),
        timed(9, "Retro", -14, 16 * 60, 17 * 60),
    ];
    let calendar = Calendar {
        today,
        mode: 1,
        selected: today,
        events,
        open: Some(4),
        next: 10,
    };
    Shell::new(calendar)
        .title("Calendar")
        .size(1040.0, 760.0)
        .run();
}
