//! Month picker and month view.
use rndr_core::*;
use rndr_ui::*;

fn date(m: u32, d: u32) -> CalendarDate {
    CalendarDate::new(2026, m, d).unwrap()
}
fn event(id: u64, first: CalendarDate, last: CalendarDate, time: &str) -> MonthEvent {
    MonthEvent {
        id,
        title: format!("Event {id}"),
        time: time.into(),
        first,
        last,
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
fn click(sim: &mut Sim, x: f32, y: f32) -> Vec<MonthPick> {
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
fn picks(sim: &mut Sim) -> Vec<MonthPick> {
    let mut all: Vec<_> = events::<MonthPicked>(sim.app.world())
        .iter()
        .map(|p| p.pick)
        .collect();
    sim.update();
    all.extend(
        events::<MonthPicked>(sim.app.world())
            .iter()
            .map(|p| p.pick),
    );
    all
}
fn press(sim: &mut Sim, key: NamedKey) -> Vec<MonthPick> {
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
    assert_eq!(pick(monday.x + 60., row), Some(MonthPick::Event(1)));
    assert_eq!(pick(tuesday.x + 10., row), Some(MonthPick::Event(2)));
    assert_eq!(pick(saturday.x + 110., row), Some(MonthPick::Event(2)));
    // Beside and below a bar is still the day.
    assert_eq!(
        pick(tuesday.x + 60., row + 24.),
        Some(MonthPick::Day(date(12, 8)))
    );
    assert_eq!(month.day(sim.app.world(), date(6, 1)).unwrap(), None);

    assert_eq!(click(&mut sim, monday.x + 60., row), [MonthPick::Event(1)]);
    assert_eq!(
        click(&mut sim, monday.x + 60., monday.y + 10.),
        [MonthPick::Day(date(12, 7))]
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
        Some(MonthPick::More(date(12, 7)))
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
        [MonthPick::Day(date(12, 4))]
    );
    assert_eq!(
        press(&mut sim, NamedKey::PageUp),
        [MonthPick::Day(date(11, 3))]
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
