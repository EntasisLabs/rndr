//! Month picker and month view.
use rndr_core::*;
use rndr_ui::*;

fn date(m: u32, d: u32) -> CalendarDate {
    CalendarDate::new(2026, m, d).unwrap()
}
fn event(id: u64, first: CalendarDate, last: CalendarDate, time: &str) -> CalendarItem {
    CalendarItem {
        id,
        title: format!("Event {id}"),
        time: time.into(),
        first,
        last,
        minutes: (!time.is_empty()).then_some([540, 600]),
        fixed: false,
    }
}
fn setup() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(840., 700.));
    let host = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (sim, host)
}
fn props() -> MonthProps {
    MonthProps {
        selected: Some(date(12, 3)),
        today: Some(date(12, 3)),
        ..MonthProps::new("Month", date(12, 1))
    }
}
fn rect(sim: &Sim, e: Entity) -> Rect {
    *sim.app.world().get::<Rect>(e).unwrap()
}
fn at(sim: &Sim, x: f32, y: f32) -> Entity {
    hit_test(sim.app.world(), x, y).unwrap()
}
fn click(sim: &mut Sim, x: f32, y: f32) -> Vec<CalendarPick> {
    let pointer = |sim: &mut Sim, down: bool| {
        let p = &mut sim.world().resource_mut::<Input>().unwrap().pointer;
        p.position = [x, y];
        p.button = PointerButton::Left;
        (p.down, p.pressed, p.released) = (down, down, !down);
        if down {
            p.press_at = Some([x, y]);
        }
    };
    pointer(sim, true);
    sim.update();
    pointer(sim, false);
    sim.update();
    sim.world()
        .resource_mut::<Input>()
        .unwrap()
        .pointer
        .released = false;
    picks(sim)
}
fn picks(sim: &mut Sim) -> Vec<CalendarPick> {
    let mut all: Vec<_> = events::<CalendarPicked>(sim.app.world())
        .iter()
        .map(|p| p.pick)
        .collect();
    sim.update();
    all.extend(
        events::<CalendarPicked>(sim.app.world())
            .iter()
            .map(|p| p.pick),
    );
    all
}
fn press(sim: &mut Sim, key: NamedKey) -> Vec<CalendarPick> {
    sim.world().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(key, Modifiers::default())];
    sim.update();
    sim.world().resource_mut::<Input>().unwrap().keys.clear();
    picks(sim)
}

#[test]
fn a_month_view_fills_its_parent_and_lays_events_over_their_days() {
    let (mut sim, host) = setup();
    let list = [
        event(1, date(12, 7), date(12, 7), "03:00"),
        event(2, date(12, 8), date(12, 15), ""),
    ];
    let month = MonthView::mount(sim.world(), host, UiId(1), props(), &list).unwrap();
    for _ in 0..3 {
        sim.update();
    }
    assert_eq!(rect(&sim, month.root).h, 700.);
    let cell = |d| month.day(sim.app.world(), date(12, d)).unwrap().unwrap();
    let (monday, tuesday, saturday) = (
        rect(&sim, cell(7)),
        rect(&sim, cell(8)),
        rect(&sim, cell(12)),
    );
    assert_eq!((monday.x, monday.w), (120., 120.));
    // The long event holds the first row from Tuesday to Saturday.
    let row = monday.y + 34. + 11.;
    let pick = |x, y| month.pick_at(sim.app.world(), at(&sim, x, y));
    assert_eq!(pick(monday.x + 60., row), Some(CalendarPick::Event(1)));
    assert_eq!(pick(tuesday.x + 10., row), Some(CalendarPick::Event(2)));
    assert_eq!(pick(saturday.x + 110., row), Some(CalendarPick::Event(2)));
    // Beside and below a bar is still the day.
    assert_eq!(
        pick(tuesday.x + 60., row + 24.),
        Some(CalendarPick::Day(date(12, 8)))
    );
    assert_eq!(month.day(sim.app.world(), date(6, 1)).unwrap(), None);

    assert_eq!(
        click(&mut sim, monday.x + 60., row),
        [CalendarPick::Event(1)]
    );
    assert_eq!(
        click(&mut sim, monday.x + 60., monday.y + 10.),
        [CalendarPick::Day(date(12, 7))]
    );
}

#[test]
fn a_crowded_day_offers_the_rest() {
    let (mut sim, host) = setup();
    let list: Vec<_> = (1..9)
        .map(|id| event(id, date(12, 7), date(12, 7), "09:00"))
        .collect();
    let month = MonthView::mount(sim.world(), host, UiId(1), props(), &list).unwrap();
    for _ in 0..3 {
        sim.update();
    }
    let cell = month.day(sim.app.world(), date(12, 7)).unwrap().unwrap();
    let r = rect(&sim, cell);
    let rows = ((r.h - 34.) / 22.) as usize;
    let last = r.y + 34. + 22. * (rows as f32 - 0.5);
    let more = at(&sim, r.x + 40., last);
    assert_eq!(
        month.pick_at(sim.app.world(), more),
        Some(CalendarPick::More(date(12, 7)))
    );
    // Every row stays inside its day.
    assert!(last + 11. <= r.y + r.h);
    // The same events keep their bars; duplicate identities are refused.
    MonthView::mount(sim.world(), host, UiId(1), props(), &list).unwrap();
    sim.update();
    assert!(sim.app.world().is_alive(more));
    let twice = [list[0].clone(), list[0].clone()];
    assert_eq!(
        MonthView::mount(sim.world(), host, UiId(1), props(), &twice).err(),
        Some(UiError::InvalidProps)
    );
}

#[test]
fn keys_ask_for_days_and_focus_follows_into_the_next_month() {
    let (mut sim, host) = setup();
    let mut props = props();
    let picker =
        MonthPicker::mount(sim.world(), host, UiId(1), props.clone(), &[date(12, 7)]).unwrap();
    sim.update();
    let third = picker.day(sim.app.world(), date(12, 3)).unwrap().unwrap();
    assert!(request_focus(sim.world(), third));
    assert_eq!(
        press(&mut sim, NamedKey::ArrowRight),
        [CalendarPick::Day(date(12, 4))]
    );
    assert_eq!(
        press(&mut sim, NamedKey::PageUp),
        [CalendarPick::Day(date(11, 3))]
    );
    // Nothing moves until the host accepts.
    let focus = |sim: &Sim| sim.app.world().resource::<Focus>().unwrap().entity;
    assert_eq!(focus(&sim), Some(third));
    (props.month, props.selected) = (date(11, 3), Some(date(11, 3)));
    let again = MonthPicker::mount(sim.world(), host, UiId(1), props.clone(), &[]).unwrap();
    assert_eq!(again, picker);
    let moved = picker.day(sim.app.world(), date(11, 3)).unwrap().unwrap();
    assert_eq!(focus(&sim), Some(moved));
    let name = |sim: &Sim, e| sim.app.world().get::<Semantics>(e).unwrap().name.clone();
    assert_eq!(
        name(&sim, moved).as_deref(),
        Some("Tuesday, November 3, 2026")
    );

    props.enabled = false;
    MonthPicker::mount(sim.world(), host, UiId(1), props, &[]).unwrap();
    sim.update();
    let r = rect(&sim, moved);
    assert!(click(&mut sim, r.x + 10., r.y + 10.).is_empty());
    assert_eq!(
        MonthView::mount(
            sim.world(),
            host,
            UiId(1),
            MonthProps::new("m", date(1, 1)),
            &[]
        )
        .err(),
        Some(UiError::IdentityConflict)
    );
    picker.destroy(sim.world()).unwrap();
    assert!(!sim.app.world().is_alive(picker.root));
}

#[test]
fn day_numbers_sit_in_the_middle_of_their_badges() {
    let (mut sim, host) = setup();
    let picker = MonthPicker::mount(sim.world(), host, UiId(1), props(), &[]).unwrap();
    for _ in 0..2 {
        sim.update();
    }
    let cell = picker.day(sim.app.world(), date(12, 3)).unwrap().unwrap();
    let badge = children_of(sim.app.world(), cell)[0];
    let label = children_of(sim.app.world(), badge)[0];
    let middle = |r: Rect| (r.x + r.w / 2., r.y + r.h / 2.);
    let (b, l) = (middle(rect(&sim, badge)), middle(rect(&sim, label)));
    assert!(
        (b.0 - l.0).abs() < 0.6 && (b.1 - l.1).abs() < 0.6,
        "{b:?} {l:?}"
    );
    let c = middle(rect(&sim, cell));
    assert!((b.0 - c.0).abs() < 0.6);
}

fn hours(first: CalendarDate, days: usize) -> HourProps {
    HourProps {
        selected: Some(date(12, 3)),
        now: Some((date(12, 3), 13 * 60)),
        ..HourProps::new("Week", first, days)
    }
}

#[test]
fn an_hour_grid_puts_events_at_their_hours_and_shares_the_width() {
    let (mut sim, host) = setup();
    let timed = |id, d, start: u16, end: u16| CalendarItem {
        minutes: Some([start * 60, end * 60]),
        ..event(id, date(12, d), date(12, d), "time")
    };
    let list = [
        timed(1, 2, 12, 14),
        timed(2, 2, 13, 15),
        event(3, date(12, 1), date(12, 9), ""),
    ];
    let week = hours(date(11, 29), 7);
    let grid = HourGrid::mount(sim.world(), host, UiId(1), week.clone(), &list).unwrap();
    for _ in 0..4 {
        sim.update();
    }
    let r = rect(
        &sim,
        grid.day(sim.app.world(), date(12, 2)).unwrap().unwrap(),
    );
    let hour = r.h / 24.;
    let pick = |sim: &Sim, x, y| grid.pick_at(sim.app.world(), at(sim, x, y));
    // It opened with the current hour in view.
    let port = rect(&sim, grid.port);
    let now = r.y + 13. * hour;
    assert!(now > port.y && now < port.y + port.h, "{r:?} {port:?}");
    assert_eq!(pick(&sim, r.x + 6., now + 6.), Some(CalendarPick::Event(1)));
    assert_eq!(
        pick(&sim, r.x + r.w - 6., now + 6.),
        Some(CalendarPick::Event(2))
    );
    assert_eq!(
        pick(&sim, r.x + 6., now + 1.5 * hour),
        Some(CalendarPick::Day(date(12, 2)))
    );
    // The long event runs above the hours, from Tuesday to the week's end.
    let above = port.y - 12.;
    assert_eq!(pick(&sim, r.x + 6., above), Some(CalendarPick::Event(3)));
    assert_eq!(pick(&sim, r.x - 1.5 * r.w, above), None);
    assert_eq!(
        click(&mut sim, r.x + 6., now + 6.),
        [CalendarPick::Event(1)]
    );

    // Another day keeps the grid and where it was scrolled to.
    let offset = sim.app.world().get::<Scroll>(grid.port).unwrap().offset;
    let again = HourGrid::mount(sim.world(), host, UiId(1), hours(date(12, 2), 1), &list).unwrap();
    assert_eq!(again, grid);
    for _ in 0..3 {
        sim.update();
    }
    let wide = rect(
        &sim,
        grid.day(sim.app.world(), date(12, 2)).unwrap().unwrap(),
    );
    assert!((wide.w - r.w * 7.).abs() < 1., "{wide:?} {r:?}");
    assert_eq!(
        sim.app.world().get::<Scroll>(grid.port).unwrap().offset,
        offset
    );
    assert_eq!(grid.day(sim.app.world(), date(12, 3)).unwrap(), None);
    for days in [0, 8] {
        let wrong = HourProps::new("Week", date(12, 1), days);
        assert_eq!(
            HourGrid::mount(sim.world(), host, UiId(2), wrong, &[]).err(),
            Some(UiError::InvalidProps)
        );
    }
}

#[test]
fn keys_move_an_hour_grid_by_day_and_by_page() {
    let (mut sim, host) = setup();
    let grid = HourGrid::mount(sim.world(), host, UiId(1), hours(date(11, 29), 7), &[]).unwrap();
    for _ in 0..3 {
        sim.update();
    }
    sim.world().resource_mut::<Input>().unwrap().keys =
        vec![KeyEvent::named(NamedKey::Tab, Modifiers::default())];
    sim.update();
    sim.world().resource_mut::<Input>().unwrap().keys.clear();
    let focus = |sim: &Sim| sim.app.world().resource::<Focus>().unwrap().entity.unwrap();
    let day = |sim: &Sim| grid.pick_at(sim.app.world(), focus(sim));
    assert_eq!(day(&sim), Some(CalendarPick::Day(date(12, 3))));
    assert_eq!(
        press(&mut sim, NamedKey::PageDown),
        [CalendarPick::Day(date(12, 10))]
    );
    let next = HourProps {
        selected: Some(date(12, 10)),
        ..hours(date(12, 6), 7)
    };
    HourGrid::mount(sim.world(), host, UiId(1), next, &[]).unwrap();
    assert_eq!(day(&sim), Some(CalendarPick::Day(date(12, 10))));
    assert_eq!(
        press(&mut sim, NamedKey::Home),
        [CalendarPick::Day(date(12, 6))]
    );
    grid.destroy(sim.world()).unwrap();
    assert!(!sim.app.world().is_alive(grid.root));
}

#[test]
fn dragging_makes_moves_and_resizes_events() {
    let (mut sim, host) = setup();
    let nine = event(7, date(12, 2), date(12, 2), "09:00");
    let held = CalendarItem {
        fixed: true,
        ..event(8, date(12, 4), date(12, 4), "09:00")
    };
    let list = [nine.clone(), held];
    let props = HourProps {
        editable: true,
        now: Some((date(12, 3), 10 * 60)),
        ..hours(date(11, 29), 7)
    };
    let grid = HourGrid::mount(sim.world(), host, UiId(1), props.clone(), &list).unwrap();
    for _ in 0..4 {
        sim.update();
    }
    let day = |sim: &Sim, d| {
        let e = grid.day(sim.app.world(), date(12, d)).unwrap().unwrap();
        rect(sim, e)
    };
    let (wednesday, friday) = (day(&sim, 2), day(&sim, 4));
    let y = |minutes: f32| wednesday.y + wednesday.h * minutes / 1440.;
    let x = wednesday.x + 30.;
    assert_eq!(
        grid.time_at(sim.app.world(), [x, y(645.)]),
        Some((date(12, 2), 630))
    );
    let drag = |sim: &mut Sim, from: [f32; 2], to: [f32; 2], escape: bool| {
        let pointer = |sim: &mut Sim, at: [f32; 2], pressed: bool, down: bool| {
            let p = &mut sim.world().resource_mut::<Input>().unwrap().pointer;
            (p.position, p.pressed, p.down, p.released) = (at, pressed, down, !down);
            p.button = PointerButton::Left;
            p.press_at = pressed.then_some(from);
            sim.update();
        };
        pointer(sim, from, true, true);
        pointer(sim, to, false, true);
        if escape {
            press(sim, NamedKey::Escape);
        }
        pointer(sim, to, false, false);
        let mut found: Vec<CalendarDragged> = Vec::new();
        for _ in 0..2 {
            assert!(events::<CalendarPicked>(sim.app.world()).is_empty());
            found.extend(events::<CalendarDragged>(sim.app.world()).to_vec());
            sim.world()
                .resource_mut::<Input>()
                .unwrap()
                .pointer
                .released = false;
            sim.update();
        }
        found
            .iter()
            .map(|d| (d.event, d.first, d.last, d.minutes))
            .collect::<Vec<_>>()
    };
    let offset = sim.app.world().get::<Scroll>(grid.port).unwrap().offset;
    // Empty hours make a new event.
    let made = drag(&mut sim, [x, y(661.)], [x, y(715.)], false);
    let second = date(12, 2);
    assert_eq!(made, [(None, second, second, [660, 720])]);
    // The middle moves it, to another day too; its lower edge makes it longer.
    let moved = drag(&mut sim, [x, y(570.)], [x + wednesday.w, y(632.)], false);
    let third = date(12, 3);
    assert_eq!(moved, [(Some(7), third, third, [600, 660])]);
    let longer = drag(&mut sim, [x, y(597.)], [x, y(690.)], false);
    assert_eq!(longer, [(Some(7), second, second, [540, 690])]);
    // Escape, a fixed event and a grid that can't be edited leave things be.
    assert!(drag(&mut sim, [x, y(570.)], [x, y(690.)], true).is_empty());
    let fixed = friday.x + 30.;
    assert!(drag(&mut sim, [fixed, y(570.)], [fixed, y(900.)], false).is_empty());
    assert_eq!(
        sim.app.world().get::<Scroll>(grid.port).unwrap().offset,
        offset
    );
    let props = HourProps {
        editable: false,
        ..props
    };
    HourGrid::mount(sim.world(), host, UiId(1), props, &list).unwrap();
    assert!(drag(&mut sim, [x, y(661.)], [x, y(715.)], false).is_empty());
}

#[test]
fn events_keep_their_bars_when_others_come_and_go() {
    let (mut sim, host) = setup();
    // The button that picks event `id`, found by walking the calendar.
    fn pick_of(sim: &Sim, root: Entity, id: u64) -> Option<Entity> {
        let world = sim.app.world();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if world.has::<Button>(e) && world.has::<Focusable>(e) {
                let named = world.get::<Semantics>(e).and_then(|s| s.name.clone());
                if named.is_some_and(|n| n.starts_with(&format!("Event {id},"))) {
                    return Some(e);
                }
            }
            stack.extend(children_of(world, e));
        }
        None
    }
    let one = event(1, date(12, 9), date(12, 9), "09:00");
    let list = [one.clone()];
    let month = MonthView::mount(sim.world(), host, UiId(1), props(), &list).unwrap();
    for _ in 0..3 {
        sim.update();
    }
    let bar = pick_of(&sim, month.root, 1).unwrap();
    assert_eq!(month.event(sim.app.world(), 1).unwrap(), Some(bar));
    assert!(request_focus(sim.world(), bar));
    sim.update();
    // Another event takes its row, and it moves a day.
    let moved = CalendarItem {
        first: date(12, 10),
        last: date(12, 10),
        ..one.clone()
    };
    let list = [event(2, date(12, 7), date(12, 12), ""), moved];
    MonthView::mount(sim.world(), host, UiId(1), props(), &list).unwrap();
    sim.update();
    assert_eq!(pick_of(&sim, month.root, 1), Some(bar));
    let focus = sim.app.world().resource::<Focus>().and_then(|f| f.entity);
    assert_eq!(focus, Some(bar), "focus stays on the moved event");
    assert!(pick_of(&sim, month.root, 2).is_some());
    MonthView::mount(sim.world(), host, UiId(1), props(), &list[..1]).unwrap();
    sim.update();
    assert!(!sim.app.world().is_alive(bar));
    month.destroy(sim.world()).unwrap();

    let grid = HourGrid::mount(
        sim.world(),
        host,
        UiId(2),
        hours(date(12, 6), 7),
        std::slice::from_ref(&one),
    );
    let grid = grid.unwrap();
    sim.update();
    let block = pick_of(&sim, grid.root, 1).unwrap();
    let later = CalendarItem {
        minutes: Some([600, 690]),
        ..one.clone()
    };
    let list = [event(3, date(12, 9), date(12, 9), "09:00"), later];
    HourGrid::mount(sim.world(), host, UiId(2), hours(date(12, 6), 7), &list).unwrap();
    sim.update();
    assert_eq!(pick_of(&sim, grid.root, 1), Some(block));
    assert_eq!(grid.event(sim.app.world(), 1).unwrap(), Some(block));
    assert_eq!(grid.event(sim.app.world(), 9).unwrap(), None);
}
