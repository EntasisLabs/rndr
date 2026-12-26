//! `MonthView`, `HourGrid` and `CalendarEvent`: a month of events, and a
//! few days hour by hour.

use std::rc::Rc;

use rndr_core::Size;
use rndr_ui::CalendarDate;

use super::{Element, IntoText, Send};
use crate::tree::{Content, FromKey, IntoView, Key, Rows, Slot, View};

/// A day in an `HourGrid` that was clicked, and the half hour under the
/// pointer when it was clicked among the hours. `minute` is `None` for a
/// day's name, or a day chosen by keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarSlot {
    /// The day.
    pub day: CalendarDate,
    /// Minutes after midnight, on the hour or half hour.
    pub minute: Option<u16>,
}

/// A stretch of time from a minute of one day to a minute of another, or
/// the same, day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarSpan {
    /// First day.
    pub first: CalendarDate,
    /// Last day, inclusive.
    pub last: CalendarDate,
    /// Minutes after midnight it starts on its first day.
    pub start: u16,
    /// Minutes after midnight it ends on its last day, up to 1440.
    pub end: u16,
}

/// Where the user dragged an event in an `HourGrid`, or how they changed
/// its length. Nothing moves until `handle` changes the event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventMove<K> {
    /// The event's key.
    pub key: K,
    /// Where it would be now.
    pub to: CalendarSpan,
}

/// What both calendars share: the dates, the events and what hears them.
#[derive(Clone)]
pub(crate) struct Dates<Action> {
    pub(crate) label: String,
    pub(crate) selected: Option<CalendarDate>,
    pub(crate) today: Option<CalendarDate>,
    pub(crate) enabled: bool,
    pub(crate) height: Size,
    pub(crate) on_select: Option<Send<Key, Option<Action>>>,
    pub(crate) on_navigate: Option<Send<CalendarDate, Action>>,
    pub(crate) slots: Vec<Slot<Action>>,
}
impl<Action> Dates<Action> {
    fn new(label: &str) -> Self {
        Self {
            label: label.into(),
            selected: None,
            today: None,
            enabled: true,
            height: Size::Fill,
            on_select: None,
            on_navigate: None,
            slots: Vec::new(),
        }
    }
}

macro_rules! calendar_builders {
    ($name:ident) => {
        impl<Action> Default for $name<Action> {
            fn default() -> Self {
                Self::new()
            }
        }
        impl<Action> $name<Action> {
            /// Its accessible name.
            pub fn label(mut self, label: impl IntoText) -> Self {
                self.dates.label = label.into_text();
                self
            }
            /// The day chosen, if any: it is marked, and a new one brings
            /// its dates into view.
            pub fn selected(mut self, day: Option<CalendarDate>) -> Self {
                self.dates.selected = day;
                self
            }
            /// Today, marked in the accent colour, and where the Today
            /// button goes. Without it, the clock's day in UTC.
            pub fn today(mut self, day: Option<CalendarDate>) -> Self {
                self.dates.today = day;
                self
            }
            /// Whether days and events can be picked. Its dates can still be
            /// looked through.
            pub fn enabled(mut self, enabled: bool) -> Self {
                self.dates.enabled = enabled;
                self
            }
            /// Its height, with its header: the room it is given unless set.
            pub fn height(mut self, size: Size) -> Self {
                self.dates.height = size;
                self
            }
            /// Sent with an event's key when the user picks it, by pointer,
            /// keyboard or assistive tech.
            pub fn on_select<K: FromKey>(mut self, send: impl Fn(K) -> Action + 'static) -> Self {
                self.dates.on_select = Some(Rc::new(move |key: Key| K::from_key(&key).map(&send)));
                self
            }
            /// Sent with the first day shown when its own buttons show other
            /// dates, such as to load their events.
            pub fn on_navigate(mut self, send: impl Fn(CalendarDate) -> Action + 'static) -> Self {
                self.dates.on_navigate = Some(Rc::new(send));
                self
            }
            /// The events: one keyed `for` of `CalendarEvent`s.
            pub fn rows(mut self, name: &'static str, rows: Rows<Action>) -> Self {
                self.dates.slots.push(Slot {
                    name,
                    content: Content::Rows(rows),
                });
                self
            }
            /// Add one event under `name`.
            pub fn child(mut self, name: &'static str, view: impl IntoView<Action>) -> Self {
                let content = Content::One(Box::new(view.into_view()));
                self.dates.slots.push(Slot { name, content });
                self
            }
            /// Add one when it is `Some`.
            pub fn maybe(self, name: &'static str, view: Option<View<Action>>) -> Self {
                match view {
                    Some(view) => self.child(name, view),
                    None => self,
                }
            }
        }
    };
}

/// A month of events under its name, a Today button and buttons to the
/// months either side. Each day shows its events in the order given, after
/// any that span more days, and says how many more there are when they
/// don't fit. Arrows move by day and week, and Page Up and Page Down by
/// month.
///
/// It holds `CalendarEvent`s, keyed: `on_select` hears the key of the
/// event picked, `on_day` the day picked and `on_more` the day whose count
/// of hidden events was picked. The month shown follows a new `month` or
/// `selected`; otherwise it stays where its buttons left it. Give a picked
/// day back as `selected` to mark it and let the keyboard focus follow.
///
/// ```
/// # use rndr_kit::{view, View, CalendarDate};
/// struct Plan { id: u32, title: &'static str, day: CalendarDate }
/// #[derive(Clone)]
/// enum Act { Open(u32), Day(CalendarDate) }
///
/// #[view]
/// fn month(plans: &[Plan], day: CalendarDate) -> View<Act> {
///     MonthView {
///         label: "Plans",
///         selected: Some(day),
///         on_select: Open,
///         on_day: Day,
///         events: for p in plans {
///             CalendarEvent(p.title, key = p.id, day = p.day, start = 540, end = 600)
///         },
///     }
/// }
/// # let day = CalendarDate::new(2026, 12, 25).unwrap();
/// # let _ = month(&[Plan { id: 1, title: "Lunch", day }], day);
/// ```
#[derive(Clone)]
pub struct MonthView<Action> {
    pub(crate) dates: Dates<Action>,
    pub(crate) month: Option<CalendarDate>,
    pub(crate) on_day: Option<Send<CalendarDate, Action>>,
    pub(crate) on_more: Option<Send<CalendarDate, Action>>,
}
impl<Action> MonthView<Action> {
    /// No events, on the month of the day chosen, or today, named
    /// "Calendar".
    pub fn new() -> Self {
        Self {
            dates: Dates::new("Calendar"),
            month: None,
            on_day: None,
            on_more: None,
        }
    }
    /// Any day of the month to show. A new one brings its month into view.
    pub fn month(mut self, day: Option<CalendarDate>) -> Self {
        self.month = day;
        self
    }
    /// Sent with a day the user picks, by pointer or keyboard.
    pub fn on_day(mut self, send: impl Fn(CalendarDate) -> Action + 'static) -> Self {
        self.on_day = Some(Rc::new(send));
        self
    }
    /// Sent with the day whose "3 more" the user picks.
    pub fn on_more(mut self, send: impl Fn(CalendarDate) -> Action + 'static) -> Self {
        self.on_more = Some(Rc::new(send));
        self
    }
}
calendar_builders!(MonthView);
impl<Action> IntoView<Action> for MonthView<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::MonthView(self))
    }
}

/// One to seven days side by side, hour by hour, under their name, a Today
/// button and buttons to the days before and after. Timed events sit at
/// their hours, sharing the width where they overlap; all-day events, and
/// those lasting a day or more, sit above. It opens near the current time,
/// or the first event, and scrolls through the day.
///
/// It holds `CalendarEvent`s, keyed, as a `MonthView` does. `on_slot`
/// hears a day, and the half hour, the user clicks. With `on_move`, events
/// can be dragged to another time or day, or by an edge to change their
/// length; with `on_create`, a drag across empty hours asks for a new one.
/// Nothing moves until `handle` changes the events; Escape cancels a drag.
///
/// ```
/// # use rndr_kit::{view, View, CalendarDate, EventMove};
/// struct Plan { id: u32, title: &'static str, day: CalendarDate }
/// #[derive(Clone)]
/// enum Act { Moved(EventMove<u32>) }
///
/// #[view]
/// fn week(plans: &[Plan], day: CalendarDate) -> View<Act> {
///     HourGrid {
///         label: "Week",
///         first: Some(day.week_start()),
///         on_move: Moved,
///         events: for p in plans {
///             CalendarEvent(p.title, key = p.id, day = p.day, start = 600, end = 660)
///         },
///     }
/// }
/// # let day = CalendarDate::new(2026, 12, 25).unwrap();
/// # let _ = week(&[Plan { id: 1, title: "Review", day }], day);
/// ```
#[derive(Clone)]
pub struct HourGrid<Action> {
    pub(crate) dates: Dates<Action>,
    pub(crate) first: Option<CalendarDate>,
    pub(crate) days: usize,
    pub(crate) now: Option<u16>,
    pub(crate) on_slot: Option<Send<CalendarSlot, Action>>,
    pub(crate) on_move: Option<Send<(Key, CalendarSpan), Option<Action>>>,
    pub(crate) on_create: Option<Send<CalendarSpan, Action>>,
}
impl<Action> HourGrid<Action> {
    /// A week from Sunday, with no events, around the day chosen, or today,
    /// named "Calendar".
    pub fn new() -> Self {
        Self {
            dates: Dates::new("Calendar"),
            first: None,
            days: 7,
            now: None,
            on_slot: None,
            on_move: None,
            on_create: None,
        }
    }
    /// The first day shown. A new one brings it into view.
    pub fn first(mut self, day: Option<CalendarDate>) -> Self {
        self.first = day;
        self
    }
    /// How many days it shows, from 1 to 7; its buttons move by as many.
    pub fn days(mut self, days: f32) -> Self {
        self.days = days.max(0.0) as usize;
        self
    }
    /// The time of day today, in minutes after midnight, drawn as a line
    /// across today. Give it again as time passes.
    pub fn now(mut self, minutes: u16) -> Self {
        self.now = Some(minutes.min(1440));
        self
    }
    /// Sent with the day, and the half hour, the user clicks.
    pub fn on_slot(mut self, send: impl Fn(CalendarSlot) -> Action + 'static) -> Self {
        self.on_slot = Some(Rc::new(send));
        self
    }
    /// Lets the user drag events, and sends where one went, with its key.
    pub fn on_move<K: FromKey>(mut self, send: impl Fn(EventMove<K>) -> Action + 'static) -> Self {
        self.on_move = Some(Rc::new(move |(key, to): (Key, CalendarSpan)| {
            Some(send(EventMove {
                key: K::from_key(&key)?,
                to,
            }))
        }));
        self
    }
    /// Lets the user drag across empty hours, and sends the time asked for.
    pub fn on_create(mut self, send: impl Fn(CalendarSpan) -> Action + 'static) -> Self {
        self.on_create = Some(Rc::new(send));
        self
    }
}
calendar_builders!(HourGrid);
impl<Action> IntoView<Action> for HourGrid<Action> {
    fn into_view(self) -> View<Action> {
        View::new(Element::HourGrid(self))
    }
}

/// One event in a `MonthView` or an `HourGrid`, from `day` to `last`.
/// With `start` and `end` it is timed, in minutes after midnight on its
/// first and last day; without, it lasts all day. Its time reads as its
/// start, such as "09:00", unless `time` says otherwise.
#[derive(Clone)]
pub struct CalendarEvent {
    pub(crate) title: String,
    pub(crate) day: Option<CalendarDate>,
    pub(crate) last: Option<CalendarDate>,
    pub(crate) start: Option<u16>,
    pub(crate) end: Option<u16>,
    pub(crate) time: Option<String>,
    pub(crate) fixed: bool,
}
impl CalendarEvent {
    /// An event with no day yet, which is refused until it has one.
    pub fn new(title: impl IntoText) -> Self {
        Self {
            title: title.into_text(),
            day: None,
            last: None,
            start: None,
            end: None,
            time: None,
            fixed: false,
        }
    }
    /// Its first day.
    pub fn day(mut self, day: CalendarDate) -> Self {
        self.day = Some(day);
        self
    }
    /// Its last day, when it runs past its first.
    pub fn last(mut self, day: CalendarDate) -> Self {
        self.last = Some(day);
        self
    }
    /// When it starts on its first day, in minutes after midnight.
    pub fn start(mut self, minutes: u16) -> Self {
        self.start = Some(minutes.min(1440));
        self
    }
    /// When it ends on its last day, in minutes after midnight, up to 1440.
    /// Without it, a timed event lasts an hour.
    pub fn end(mut self, minutes: u16) -> Self {
        self.end = Some(minutes.min(1440));
        self
    }
    /// Its time as it should read, in place of its start.
    pub fn time(mut self, text: impl IntoText) -> Self {
        self.time = Some(text.into_text());
        self
    }
    /// An `HourGrid` won't let it be dragged.
    pub fn fixed(mut self, fixed: bool) -> Self {
        self.fixed = fixed;
        self
    }
}
impl<Action> IntoView<Action> for CalendarEvent {
    fn into_view(self) -> View<Action> {
        View::new(Element::CalendarEvent(self))
    }
}
