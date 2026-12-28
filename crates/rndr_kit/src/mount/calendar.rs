//! A month of events and an hour grid, under a header the kit keeps, over
//! `rndr_ui`'s calendars.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use rndr_core::{set_parent, take_action_intents_matching, Align, Component, Entity, Icon};
use rndr_core::{Items, Justify, Label, Layout, Size, World};
use rndr_ui::controls::{Button as UiButton, ButtonProps, ButtonVariant, HostIntent, IconButton};
use rndr_ui::{CalendarDate, CalendarItem, HourGrid as UiHours, HourHandle, HourProps};
use rndr_ui::{CalendarDragged, CalendarPick, UiTheme};
use rndr_ui::{MonthHandle, MonthProps, MonthView as UiMonth, Space, Typography, UiError, UiId};

use super::{Problem, Route, Tree};
use crate::element::calendar::Dates;
use crate::element::{CalendarSlot, CalendarSpan, Element, HourGrid, MonthView, Send};
use crate::tree::{Content, Key, Slot};

/// What a calendar's picks and drags send.
#[derive(Clone)]
pub(crate) struct CalendarRoute<A> {
    /// Each event's key, by its id in `rndr_ui`.
    keys: HashMap<u64, Key>,
    select: Option<Send<Key, Option<A>>>,
    day: Option<Send<CalendarDate, A>>,
    more: Option<Send<CalendarDate, A>>,
    /// An hour grid's, with the grid to find the time under the pointer.
    slot: Option<(HourHandle, Send<CalendarSlot, A>)>,
    moved: Option<Send<(Key, CalendarSpan), Option<A>>>,
    create: Option<Send<CalendarSpan, A>>,
}

/// Which calendar, and the `rndr_ui` props it was last mounted with.
#[derive(Clone)]
enum Shown {
    Month(MonthProps),
    Hours(HourProps),
}

/// What a calendar shows, kept so its own buttons can change the dates
/// between views.
#[derive(Clone)]
struct CalendarState {
    title: Entity,
    /// Previous, Today and Next.
    buttons: [Entity; 3],
    /// The `rndr_ui` calendar under the header.
    calendar: Entity,
    /// The first day shown: the 1st of the month, or the grid's first day.
    shown: CalendarDate,
    /// The month or first day, and the day chosen, the view last asked for.
    asked: (Option<CalendarDate>, Option<CalendarDate>),
    today: CalendarDate,
    props: Shown,
    events: Vec<CalendarItem>,
    path: String,
}
impl Component for CalendarState {}

/// The events of a mounted calendar, to find their bars by path.
#[derive(Clone, Copy)]
pub(crate) enum CalendarHandle {
    Month(MonthHandle),
    Hours(HourHandle),
}
impl CalendarHandle {
    /// The bar showing event `id`, once it is laid out.
    pub(crate) fn event(self, world: &World, id: u64) -> Option<Entity> {
        match self {
            Self::Month(h) => h.event(world, id).ok().flatten(),
            Self::Hours(h) => h.event(world, id).ok().flatten(),
        }
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "December 2026", or "November – December 2026" across two months.
fn title(first: CalendarDate, last: CalendarDate) -> String {
    let (y1, m1, _) = first.ymd();
    let (y2, m2, _) = last.ymd();
    let month = |m: u32| MONTHS[m as usize - 1];
    match (y1 == y2, m1 == m2) {
        (true, true) => format!("{} {y1}", month(m1)),
        (true, false) => format!("{} – {} {y1}", month(m1), month(m2)),
        _ => format!("{} {y1} – {} {y2}", month(m1), month(m2)),
    }
}

/// Today by the system clock, in UTC.
fn clock_today() -> CalendarDate {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400);
    let epoch = CalendarDate::new(1970, 1, 1).expect("1970-01-01 exists");
    epoch.add_days(days.min(i32::MAX as u64) as i32)
}

/// The first day of the page of `days` days, counted from `from`, that
/// holds `day`.
fn page(from: CalendarDate, days: usize, day: CalendarDate) -> CalendarDate {
    let days = days.max(1) as i32;
    from.add_days(day.days_since(from).div_euclid(days) * days)
}

/// "09:00".
fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// An event's id in its calendar: its slot and key, hashed.
fn event_id(slot: &str, key: &Key) -> u64 {
    let mut hash = DefaultHasher::new();
    (slot, key).hash(&mut hash);
    hash.finish()
}

/// What the calendars share once lowered: events by id, and their paths.
struct Lowered {
    items: Vec<CalendarItem>,
    keys: HashMap<u64, Key>,
    paths: Vec<(String, u64)>,
}

impl<A: Clone + 'static> Tree<A> {
    /// The events in `slots`, as `rndr_ui` takes them. A row that is not a
    /// dated `CalendarEvent` is a problem, and left out.
    fn lower_events(&mut self, slots: Vec<Slot<A>>, path: &str, fixed: bool) -> Lowered {
        let mut out = Lowered {
            items: Vec::new(),
            keys: HashMap::new(),
            paths: Vec::new(),
        };
        let at = |name: &str| match path {
            "" => name.to_string(),
            path => format!("{path}/{name}"),
        };
        let mut rows = Vec::new();
        for slot in slots {
            match slot.content {
                Content::One(view) => {
                    let key = Key::Text(slot.name.into());
                    rows.push((slot.name, at(slot.name), key, view.element));
                }
                Content::Rows(list) => {
                    for (key, view) in list.list {
                        let path = format!("{}/{key}", at(slot.name));
                        rows.push((slot.name, path, key, view.element));
                    }
                }
            }
        }
        for (slot, path, key, element) in rows {
            let event = match element {
                Element::CalendarEvent(e) => e,
                _ => {
                    self.problems.push(Problem {
                        path,
                        error: UiError::InvalidProps,
                    });
                    continue;
                }
            };
            let Some(first) = event.day else {
                self.problems.push(Problem {
                    path,
                    error: UiError::InvalidProps,
                });
                continue;
            };
            let id = event_id(slot, &key);
            if out.keys.contains_key(&id) {
                self.problems.push(Problem {
                    path,
                    error: UiError::IdentityConflict,
                });
                continue;
            }
            let last = event.last.unwrap_or(first).max(first);
            let minutes = (event.start.is_some() || event.end.is_some()).then(|| {
                let start = event.start.unwrap_or(0);
                let end = event.end.unwrap_or(if last == first {
                    (start + 60).min(1440)
                } else {
                    start
                });
                [start, end]
            });
            let time = match (&event.time, minutes) {
                (Some(time), _) => time.clone(),
                (None, Some([start, _])) => clock(start),
                (None, None) => String::new(),
            };
            out.items.push(CalendarItem {
                id,
                title: event.title,
                time,
                first,
                last,
                minutes,
                fixed: event.fixed || fixed,
            });
            out.keys.insert(id, key);
            out.paths.push((path, id));
        }
        out
    }

    /// The column holding a calendar's header and the calendar, kept from
    /// sync to sync while it stays a calendar of the same kind.
    fn calendar_host(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        height: Size,
    ) -> Result<(Entity, Option<CalendarState>), UiError> {
        let state = old.and_then(|host| world.get::<CalendarState>(host).cloned());
        let host = match old.filter(|_| state.is_some()) {
            Some(host) => host,
            None => {
                if !world.is_alive(parent) || !world.has::<Layout>(parent) {
                    return Err(UiError::Stale);
                }
                let theme = world.resource::<UiTheme>().cloned().unwrap_or_default();
                let host = world.spawn((Layout {
                    gap: theme.space(Space::X8),
                    ..Layout::column()
                },));
                set_parent(world, host, parent);
                host
            }
        };
        if let Some(layout) = world.get_mut::<Layout>(host) {
            layout.width = Size::Fill;
            layout.height = height;
        }
        Ok((host, state))
    }

    /// The header's title and buttons, made on the first mount.
    fn calendar_header(
        &mut self,
        world: &mut World,
        host: Entity,
        state: Option<&CalendarState>,
        (back, ahead): (&str, &str),
    ) -> Result<(Entity, [Entity; 3]), UiError> {
        if let Some(state) = state {
            return Ok((state.title, state.buttons));
        }
        let gap = world.get::<Layout>(host).map_or(0.0, |l| l.gap);
        let header = world.spawn((
            Layout {
                width: Size::Fill,
                gap,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ));
        set_parent(world, header, host);
        let title = rndr_ui::text(world, header, "", Typography::Heading)?;
        super::hug(world, title);
        let gap = world.spawn((Layout {
            width: Size::Fill,
            ..Layout::row()
        },));
        set_parent(world, gap, header);
        let mut props = ButtonProps::new("Today", HostIntent::Command(3));
        props.variant = ButtonVariant::Secondary;
        let today = UiButton::mount(world, header, UiId(3), props)?.root;
        super::hug(world, today);
        let button = |world: &mut World, n: u64, icon: Icon, name: &str| {
            let mut props = ButtonProps::new("", HostIntent::Command(n));
            props.variant = ButtonVariant::Quiet;
            let root = IconButton::icon(world, header, UiId(n), icon, name, props)?.root;
            // As the Today button: its own size, not a share of the row.
            super::hug(world, root);
            Ok::<_, UiError>(root)
        };
        let prev = button(world, 1, Icon::ChevronLeft, back)?;
        let next = button(world, 2, Icon::ChevronRight, ahead)?;
        Ok((title, [prev, today, next]))
    }

    /// Routes and paths for the header and the calendar's events.
    fn calendar_routes(
        &mut self,
        host: Entity,
        [prev, today, next]: [Entity; 3],
        path: &str,
        send: Option<Send<CalendarDate, A>>,
    ) {
        for (button, step, name) in [(prev, -1, "prev"), (today, 0, "today"), (next, 1, "next")] {
            let send = send.clone();
            self.routes
                .insert(button, Route::CalendarNav { host, step, send });
            self.paths.insert(format!("{path}/{name}"), button);
        }
    }

    pub(super) fn month_view(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        month: MonthView<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let MonthView {
            dates,
            month: asked,
            on_day,
            on_more,
        } = month;
        let Dates {
            label,
            selected,
            today,
            enabled,
            height,
            on_select,
            on_navigate,
            slots,
        } = dates;
        if label.trim().is_empty() {
            return Err(UiError::InvalidProps);
        }
        let (host, state) = self.calendar_host(world, parent, old, height)?;
        // The month follows a new month or day asked for; otherwise it
        // stays where the buttons left it.
        let shown = match &state {
            Some(s) if s.asked.0 != asked => asked.map_or(s.shown, CalendarDate::month_start),
            Some(s) if s.asked.1 != selected => selected.map_or(s.shown, CalendarDate::month_start),
            Some(s) => s.shown,
            None => asked
                .or(selected)
                .or(today)
                .unwrap_or_else(clock_today)
                .month_start(),
        };
        let names = ("Previous month", "Next month");
        let (title, buttons) = self.calendar_header(world, host, state.as_ref(), names)?;
        let lowered = self.lower_events(slots, path, false);
        let mut props = MonthProps::new(label, shown);
        props.selected = selected;
        props.today = today;
        props.enabled = enabled;
        let mut state = CalendarState {
            title,
            buttons,
            calendar: host,
            shown,
            asked: (asked, selected),
            today: today.unwrap_or_else(clock_today),
            props: Shown::Month(props),
            events: lowered.items,
            path: path.to_string(),
        };
        let handle = self.show_calendar(world, host, &mut state)?;
        self.calendar_routes(host, buttons, path, on_navigate);
        self.routes.insert(
            state.calendar,
            Route::Calendar(CalendarRoute {
                keys: lowered.keys,
                select: on_select,
                day: on_day,
                more: on_more,
                slot: None,
                moved: None,
                create: None,
            }),
        );
        for (at, id) in lowered.paths {
            self.calendar_events.insert(at, (handle, id));
        }
        world.insert(host, state);
        Ok(host)
    }

    pub(super) fn hour_grid(
        &mut self,
        world: &mut World,
        parent: Entity,
        old: Option<Entity>,
        grid: HourGrid<A>,
        path: &str,
    ) -> Result<Entity, UiError> {
        let HourGrid {
            dates,
            first: asked,
            days,
            now,
            on_slot,
            on_move,
            on_create,
        } = grid;
        let Dates {
            label,
            selected,
            today,
            enabled,
            height,
            on_select,
            on_navigate,
            slots,
        } = dates;
        if label.trim().is_empty() || !(1..=7).contains(&days) {
            return Err(UiError::InvalidProps);
        }
        let (host, state) = self.calendar_host(world, parent, old, height)?;
        let today_is = today.unwrap_or_else(clock_today);
        let around = |day: CalendarDate| match days {
            7 => day.week_start(),
            _ => day,
        };
        // As a month view's: the first day follows a new one asked for, or
        // a day chosen off the page shown, by whole pages.
        let shown = match &state {
            Some(s) if s.asked.0 != asked => asked.unwrap_or(s.shown),
            Some(s) if s.asked.1 != selected => {
                selected.map_or(s.shown, |d| page(s.shown, days, d))
            }
            Some(s) => s.shown,
            None => asked.unwrap_or_else(|| around(selected.unwrap_or(today_is))),
        };
        let names = ("Previous days", "Next days");
        let (title, buttons) = self.calendar_header(world, host, state.as_ref(), names)?;
        let lowered = self.lower_events(slots, path, on_move.is_none());
        let mut props = HourProps::new(label, shown, days);
        props.selected = selected;
        props.now = today.zip(now);
        props.enabled = enabled;
        props.editable = on_move.is_some() || on_create.is_some();
        let mut state = CalendarState {
            title,
            buttons,
            calendar: host,
            shown,
            asked: (asked, selected),
            today: today_is,
            props: Shown::Hours(props),
            events: lowered.items,
            path: path.to_string(),
        };
        let handle = self.show_calendar(world, host, &mut state)?;
        self.calendar_routes(host, buttons, path, on_navigate);
        let CalendarHandle::Hours(hours) = handle else {
            return Err(UiError::Stale);
        };
        self.routes.insert(
            state.calendar,
            Route::Calendar(CalendarRoute {
                keys: lowered.keys,
                select: on_select,
                day: None,
                more: None,
                slot: on_slot.map(|send| (hours, send)),
                moved: on_move,
                create: on_create,
            }),
        );
        for (at, id) in lowered.paths {
            self.calendar_events.insert(at, (handle, id));
        }
        world.insert(host, state);
        Ok(host)
    }

    /// Mount the dates `state` says, title them, and give their days paths.
    fn show_calendar(
        &mut self,
        world: &mut World,
        host: Entity,
        state: &mut CalendarState,
    ) -> Result<CalendarHandle, UiError> {
        let prefix = format!("{}/day/", state.path);
        self.paths.retain(|path, _| !path.starts_with(&prefix));
        let (handle, last) = match &mut state.props {
            Shown::Month(props) => {
                props.month = state.shown;
                let handle = UiMonth::mount(world, host, UiId(4), props.clone(), &state.events)?;
                let mut day = state.shown;
                while day.month_start() == state.shown {
                    if let Ok(Some(cell)) = handle.day(world, day) {
                        self.paths.insert(format!("{prefix}{}", day.ymd().2), cell);
                    }
                    day = day.add_days(1);
                }
                state.calendar = handle.root;
                (CalendarHandle::Month(handle), state.shown)
            }
            Shown::Hours(props) => {
                props.first = state.shown;
                let handle = UiHours::mount(world, host, UiId(5), props.clone(), &state.events)?;
                for i in 0..props.days {
                    let day = state.shown.add_days(i as i32);
                    if let Ok(Some(body)) = handle.day(world, day) {
                        self.paths.insert(format!("{prefix}{}", day.ymd().2), body);
                    }
                }
                state.calendar = handle.root;
                let last = state.shown.add_days(props.days as i32 - 1);
                (CalendarHandle::Hours(handle), last)
            }
        };
        if let Some(label) = world.get_mut::<Label>(state.title) {
            let name = title(state.shown, last);
            if label.text != name {
                label.text = name;
            }
        }
        Ok(handle)
    }

    /// Other dates, or today's, from a calendar's own buttons. Nothing is
    /// chosen; the app hears the first day shown if it asked to.
    pub(crate) fn calendar_nav(&mut self, world: &mut World) -> Vec<A> {
        let routes = &self.routes;
        let pressed = take_action_intents_matching(world, |_, intent| {
            matches!(routes.get(&intent.entity), Some(Route::CalendarNav { .. }))
        });
        let mut actions = Vec::new();
        for intent in pressed {
            let Some(Route::CalendarNav { host, step, send }) = self.routes.get(&intent.entity)
            else {
                continue;
            };
            let (host, step, send) = (*host, *step, send.clone());
            let Some(mut state) = world.get::<CalendarState>(host).cloned() else {
                continue;
            };
            state.shown = match (&state.props, step) {
                (Shown::Month(_), 0) => state.today.month_start(),
                (Shown::Month(_), step) => state.shown.add_months(step),
                (Shown::Hours(p), 0) => page(state.shown, p.days, state.today),
                (Shown::Hours(p), step) => state.shown.add_days(step * p.days as i32),
            };
            // The same calendar, mounted again, so event paths still hold.
            if self.show_calendar(world, host, &mut state).is_err() {
                continue;
            }
            actions.extend(send.map(|send| send(state.shown)));
            world.insert(host, state);
        }
        actions
    }
}

/// What a pick on a calendar sends: an event's key, a day, or a slot with
/// the time under the pointer when it was clicked there.
pub(crate) fn picked<A>(world: &World, route: &CalendarRoute<A>, pick: CalendarPick) -> Option<A> {
    match pick {
        CalendarPick::Event(id) => {
            let key = route.keys.get(&id)?;
            route.select.as_ref()?(key.clone())
        }
        CalendarPick::More(day) => route.more.as_ref().map(|send| send(day)),
        CalendarPick::Day(day) => {
            if let Some((grid, send)) = &route.slot {
                let input = world.resource::<rndr_core::Input>();
                let clicked = input
                    .filter(|i| i.pointer.released)
                    .and_then(|i| grid.time_at(world, i.pointer.position))
                    .filter(|(on, _)| *on == day);
                let minute = clicked.map(|(_, minute)| minute);
                return Some(send(CalendarSlot { day, minute }));
            }
            route.day.as_ref().map(|send| send(day))
        }
    }
}

/// What a drag on an hour grid sends: where an event went, or the time a
/// new one would take.
pub(crate) fn dragged<A>(route: &CalendarRoute<A>, drag: &CalendarDragged) -> Option<A> {
    let to = CalendarSpan {
        first: drag.first,
        last: drag.last,
        start: drag.minutes[0],
        end: drag.minutes[1],
    };
    match drag.event {
        Some(id) => route.moved.as_ref()?((route.keys.get(&id)?.clone(), to)),
        None => route.create.as_ref().map(|send| send(to)),
    }
}
