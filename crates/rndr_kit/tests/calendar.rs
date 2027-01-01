//! `MonthView` and `HourGrid`.

use rndr_core::{Input, PointerButton, Rect};
use rndr_kit::{view, CalendarDate, CalendarSlot, CalendarSpan, Cx, EventMove, Harness, Size};
use rndr_kit::{UiConsumer, View};

/// The height of an hour in an hour grid.
const HOUR: f32 = 52.0;

fn day(m: u32, d: u32) -> CalendarDate {
    CalendarDate::new(2026, m, d).unwrap()
}

#[derive(Clone, Debug, PartialEq)]
struct Plan {
    id: u32,
    title: &'static str,
    first: CalendarDate,
    last: CalendarDate,
    /// Minutes after midnight; `None` all day.
    time: Option<(u16, u16)>,
}

struct Planner {
    plans: Vec<Plan>,
    month: Option<CalendarDate>,
    first: Option<CalendarDate>,
    selected: Option<CalendarDate>,
    heard: Vec<Act>,
    /// Whether events can be dragged.
    editable: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Open(u32),
    Day(CalendarDate),
    More(CalendarDate),
    Slot(CalendarSlot),
    Moved(EventMove<u32>),
    Create(CalendarSpan),
    Shown(CalendarDate),
}

impl UiConsumer for Planner {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            month: MonthView {
                label: "Month",
                month: self.month,
                selected: self.selected,
                today: Some(day(12, 25)),
                height: Size::Px(600.0),
                on_select: Open,
                on_day: Day,
                on_more: More,
                on_navigate: Shown,
                events: for p in &self.plans {
                    if let Some((start, end)) = p.time {
                        CalendarEvent(
                            p.title,
                            key = p.id,
                            day = p.first,
                            last = p.last,
                            start = start,
                            end = end,
                        )
                    } else {
                        CalendarEvent(p.title, key = p.id, day = p.first, last = p.last)
                    }
                },
            },
            week: if self.editable {
                HourGrid {
                    label: "Week",
                    first: self.first,
                    selected: self.selected,
                    today: Some(day(12, 25)),
                    now: 13 * 60,
                    height: Size::Px(640.0),
                    on_select: Open,
                    on_slot: Slot,
                    on_move: Moved,
                    on_create: Create,
                    on_navigate: Shown,
                    events: for p in &self.plans {
                        if let Some((start, end)) = p.time {
                            CalendarEvent(
                                p.title,
                                key = p.id,
                                day = p.first,
                                last = p.last,
                                start = start,
                                end = end,
                            )
                        } else {
                            CalendarEvent(p.title, key = p.id, day = p.first, last = p.last)
                        }
                    },
                }
            } else {
                HourGrid {
                    label: "Week",
                    first: self.first,
                    today: Some(day(12, 25)),
                    height: Size::Px(640.0),
                    on_select: Open,
                    on_create: Create,
                    events: for p in &self.plans {
                        CalendarEvent(p.title, key = p.id, day = p.first, start = 600, end = 660)
                    },
                }
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match &action {
            Act::Day(d) => self.selected = Some(*d),
            Act::Moved(m) => {
                let plan = self.plans.iter_mut().find(|p| p.id == m.key).unwrap();
                plan.first = m.to.first;
                plan.last = m.to.last;
                plan.time = Some((m.to.start, m.to.end));
            }
            _ => {}
        }
        self.heard.push(action);
    }
}

fn plans() -> Vec<Plan> {
    let timed = |id, title, d, start, end| Plan {
        id,
        title,
        first: day(12, d),
        last: day(12, d),
        time: Some((start, end)),
    };
    vec![
        timed(1, "Standup", 21, 540, 570),
        timed(2, "Review", 23, 600, 660),
        Plan {
            id: 4,
            title: "Holiday",
            first: day(12, 24),
            last: day(12, 25),
            time: None,
        },
    ]
}

fn ui() -> Harness<Planner> {
    let screen = Planner {
        plans: plans(),
        month: None,
        first: None,
        selected: None,
        heard: Vec::new(),
        editable: true,
    };
    let mut ui = Harness::build(screen, (900.0, 1300.0), |_| {});
    ui.frame();
    ui
}

fn entity(ui: &mut Harness<Planner>, path: &str) -> rndr_core::Entity {
    rndr_kit::entity::<Planner>(ui.app().world(), path).unwrap_or_else(|| panic!("no {path}"))
}

/// The title over the calendar at `path`.
fn title(ui: &mut Harness<Planner>, path: &str) -> String {
    let host = entity(ui, path);
    let world = ui.app().world();
    let header = rndr_core::children_of(world, host)[0];
    let title = rndr_core::children_of(world, header)[0];
    world.get::<rndr_core::Label>(title).unwrap().text.clone()
}

fn rect(ui: &mut Harness<Planner>, path: &str) -> Rect {
    let e = entity(ui, path);
    *ui.app().world().get::<Rect>(e).unwrap()
}

/// Move the pointer to `at`, pressing or letting go, for a frame.
fn pointer(ui: &mut Harness<Planner>, at: [f32; 2], down: bool, change: bool) {
    let input = ui.app().world_mut().resource_mut::<Input>().unwrap();
    let p = &mut input.pointer;
    p.position = at;
    p.button = PointerButton::Left;
    p.pressed = change && down;
    p.released = change && !down;
    p.down = down;
    if change && down {
        p.press_at = Some(at);
    }
    ui.frame();
}
fn click(ui: &mut Harness<Planner>, at: [f32; 2]) {
    pointer(ui, at, true, true);
    pointer(ui, at, false, true);
    pointer(ui, at, false, false);
}
fn drag(ui: &mut Harness<Planner>, from: [f32; 2], to: [f32; 2]) {
    pointer(ui, from, true, true);
    for step in 1..=4 {
        let t = step as f32 / 4.0;
        let at = [
            from[0] + (to[0] - from[0]) * t,
            from[1] + (to[1] - from[1]) * t,
        ];
        pointer(ui, at, true, false);
    }
    pointer(ui, to, false, true);
    pointer(ui, to, false, false);
}

#[test]
fn a_month_shows_events_by_key_and_sends_what_is_picked() {
    let mut ui = ui();
    assert_eq!(title(&mut ui, "month"), "December 2026", "opens on today");
    ui.press("month/events/2").unwrap();
    ui.press("month/day/9").unwrap();
    assert_eq!(ui.screen().heard, [Act::Open(2), Act::Day(day(12, 9))]);
    let chosen = |ui: &mut Harness<Planner>, path| {
        let cell = entity(ui, path);
        ui.app()
            .world()
            .get::<rndr_core::SelectedState>(cell)
            .map(|s| s.0)
    };
    assert_eq!(chosen(&mut ui, "month/day/9"), Some(true), "given back");
    assert_eq!(chosen(&mut ui, "month/day/10"), Some(false));
    let tree = ui.tree();
    assert!(
        tree.contains("MonthView \"Month\" height=Px(600.0) selected=2026-12-09 today=2026-12-25 [on_select] [on_navigate] [on_day] [on_more]"),
        "{tree}"
    );
    assert!(
        tree.contains("CalendarEvent \"Review\" day=2026-12-23 last=2026-12-23 start=600 end=660"),
        "{tree}"
    );
}

#[test]
fn a_crowded_day_sends_its_more() {
    let mut ui = ui();
    let more = (10..20).map(|id| Plan {
        id,
        title: "Busy",
        first: day(12, 9),
        last: day(12, 9),
        time: Some((480, 500)),
    });
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.plans.extend(more));
    ui.wait(100);
    let cell = rect(&mut ui, "month/day/9");
    // Rows of 22 points under the day number; the last says how many more.
    let rows = ((cell.h - 34.0) / 22.0).floor();
    click(
        &mut ui,
        [cell.x + cell.w / 2.0, cell.y + 34.0 + 22.0 * (rows - 0.5)],
    );
    assert_eq!(ui.screen().heard, [Act::More(day(12, 9))]);
}

#[test]
fn the_buttons_look_through_dates_and_a_new_prop_is_followed() {
    let mut ui = ui();
    ui.press("month/next").unwrap();
    assert_eq!(title(&mut ui, "month"), "January 2027");
    ui.press("week/prev").unwrap();
    assert_eq!(title(&mut ui, "week"), "December 2026");
    assert!(ui.press("week/day/13").is_ok(), "the week of the 13th");
    ui.press("week/today").unwrap();
    let jan = CalendarDate::new(2027, 1, 1).unwrap();
    assert_eq!(
        ui.screen().heard,
        [
            Act::Shown(jan),
            Act::Shown(day(12, 13)),
            Act::Slot(CalendarSlot {
                day: day(12, 13),
                minute: None
            }),
            Act::Shown(day(12, 20)),
        ]
    );
    // An app's re-render leaves the month where the buttons put it.
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.heard.clear());
    assert_eq!(title(&mut ui, "month"), "January 2027");
    // A new month asked for is shown, and so is a newly chosen day's.
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.month = Some(day(3, 14)));
    assert_eq!(title(&mut ui, "month"), "March 2026");
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.selected = Some(day(11, 30)));
    assert_eq!(title(&mut ui, "month"), "November 2026");
    assert_eq!(title(&mut ui, "week"), "November – December 2026");
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.first = Some(day(7, 1)));
    assert_eq!(title(&mut ui, "week"), "July 2026");
    assert!(ui.screen().heard.is_empty(), "{:?}", ui.screen().heard);
}

#[test]
fn a_click_among_the_hours_sends_its_day_and_half_hour() {
    let mut ui = ui();
    ui.press("week/events/1").unwrap();
    let tuesday = rect(&mut ui, "week/day/22");
    // Midnight is at the top of the day's hours.
    let at = [tuesday.x + tuesday.w / 2.0, tuesday.y + HOUR * 14.6];
    click(&mut ui, at);
    assert_eq!(
        ui.screen().heard,
        [
            Act::Open(1),
            Act::Slot(CalendarSlot {
                day: day(12, 22),
                minute: Some(14 * 60 + 30)
            })
        ]
    );
}

#[test]
fn dragging_moves_an_event_and_marks_out_a_new_one() {
    let mut ui = ui();
    let review = rect(&mut ui, "week/events/2");
    let hour = HOUR;
    let from = [review.x + review.w / 2.0, review.y + review.h / 2.0];
    // A day later and two hours on.
    let to = [
        from[0] + rect(&mut ui, "week/day/22").w,
        from[1] + hour * 2.0,
    ];
    drag(&mut ui, from, to);
    let moved = Act::Moved(EventMove {
        key: 2,
        to: CalendarSpan {
            first: day(12, 24),
            last: day(12, 24),
            start: 720,
            end: 780,
        },
    });
    assert_eq!(ui.screen().heard, [moved]);
    ui.wait(100);
    let review = rect(&mut ui, "week/events/2");
    // Its slot keeps a point above it.
    let noon = rect(&mut ui, "week/day/24").y + hour * 12.0 + 1.0;
    assert_eq!(review.y, noon, "moved by the app");

    let monday = rect(&mut ui, "week/day/21");
    let x = monday.x + monday.w / 2.0;
    drag(
        &mut ui,
        [x, monday.y + hour * 15.1],
        [x, monday.y + hour * 16.9],
    );
    let create = Act::Create(CalendarSpan {
        first: day(12, 21),
        last: day(12, 21),
        start: 15 * 60,
        end: 17 * 60,
    });
    assert_eq!(ui.screen().heard.last(), Some(&create));
}

#[test]
fn without_on_move_events_stay_put() {
    let mut ui = ui();
    // Only new events can be dragged out.
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.editable = false);
    ui.wait(100);
    let review = rect(&mut ui, "week/events/2");
    let from = [review.x + review.w / 2.0, review.y + review.h / 2.0];
    let to = [from[0], from[1] + HOUR * 2.0];
    pointer(&mut ui, from, true, true);
    for step in 1..=4 {
        let at = [from[0], from[1] + (to[1] - from[1]) * step as f32 / 4.0];
        pointer(&mut ui, at, true, false);
    }
    let cursor = ui
        .app()
        .world()
        .resource::<rndr_core::CursorStyle>()
        .copied();
    assert_ne!(
        cursor,
        Some(rndr_core::CursorStyle::Grabbing),
        "nothing lifted"
    );
    pointer(&mut ui, to, false, true);
    assert!(ui.screen().heard.is_empty(), "{:?}", ui.screen().heard);
}

#[test]
fn an_event_keeps_its_entity_when_others_come_and_move() {
    let mut ui = ui();
    let standup = (
        entity(&mut ui, "month/events/1"),
        entity(&mut ui, "week/events/1"),
    );
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| {
        // A new event ahead of it, beside it among the hours and above it
        // in the month, and another moved to another day.
        s.plans.insert(
            0,
            Plan {
                id: 7,
                title: "Breakfast",
                first: day(12, 21),
                last: day(12, 21),
                time: Some((525, 585)),
            },
        );
        let review = s.plans.iter_mut().find(|p| p.id == 2).unwrap();
        review.first = day(12, 22);
        review.last = day(12, 22);
    });
    ui.wait(100);
    let again = (
        entity(&mut ui, "month/events/1"),
        entity(&mut ui, "week/events/1"),
    );
    assert_eq!(again, standup);
    assert_ne!(entity(&mut ui, "month/events/7"), standup.0);
    // It moved over for the new one, in both.
    let (bar, above) = (
        rect(&mut ui, "month/events/1"),
        rect(&mut ui, "month/events/7"),
    );
    assert!(bar.y > above.y, "{bar:?} under {above:?}");
    let (block, beside) = (
        rect(&mut ui, "week/events/1"),
        rect(&mut ui, "week/events/7"),
    );
    assert!(block.x > beside.x, "{block:?} beside {beside:?}");
}

#[test]
fn rows_that_are_not_dated_events_are_problems() {
    #[derive(Default)]
    struct Odd;
    impl UiConsumer for Odd {
        type Action = ();
        #[view]
        fn view(&self) -> View<()> {
            MonthView {
                today: Some(day(12, 25)),
                events: for n in [1, 2, 3] {
                    match n {
                        1 => CalendarEvent("Dated", key = n, day = day(12, 1)),
                        2 => CalendarEvent("Undated", key = n),
                        _ => Text("Not an event", key = n),
                    }
                },
            }
        }
        fn handle(&mut self, _: (), _: &mut Cx<Self>) {}
    }
    let mut ui = Harness::new(Odd);
    ui.frame();
    let problems: Vec<String> = rndr_kit::problems::<Odd>(ui.app().world())
        .into_iter()
        .map(|p| p.path)
        .collect();
    assert_eq!(problems, ["events/2", "events/3"]);
    assert!(rndr_kit::entity::<Odd>(ui.app().world(), "events/1").is_some());
}

#[test]
fn the_buttons_move_the_dates_when_the_app_hears_nothing() {
    let mut ui = ui();
    // This grid has no `on_navigate`, so nothing renders the view again.
    rndr_kit::update::<Planner, _>(ui.app().world_mut(), |s| s.editable = false);
    ui.wait(100);
    ui.press("week/next").unwrap();
    assert_eq!(title(&mut ui, "week"), "December 2026 – January 2027");
    assert!(ui.press("week/day/2").is_ok(), "the week of January 2nd");
    assert!(ui.press("week/day/26").is_err(), "the last week is gone");
    assert!(ui.screen().heard.is_empty(), "{:?}", ui.screen().heard);
}
