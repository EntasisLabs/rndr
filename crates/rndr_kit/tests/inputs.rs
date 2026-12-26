//! `Range` and `MonthPicker`: what the user asks for, and what the app keeps.

use rndr_core::{request_focus, Label, Semantics};
use rndr_kit::{view, CalendarDate, Cx, Harness, UiConsumer, View};

fn date(year: i32, month: u32) -> CalendarDate {
    CalendarDate::new(year, month, 1).unwrap()
}

struct Filters {
    price: (f64, f64),
    month: Option<CalendarDate>,
    /// Whether the app takes what the user asks for.
    keep: bool,
    enabled: bool,
    asked: Vec<(f64, f64)>,
    months: Vec<CalendarDate>,
}

#[derive(Clone)]
enum Act {
    Price((f64, f64)),
    Month(CalendarDate),
    Later,
    Off,
}

impl UiConsumer for Filters {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            price: Range(
                "Price",
                low = self.price.0,
                high = self.price.1,
                max = 500,
                step = 10,
                enabled = self.enabled,
                on_change = Price,
            ),
            later: Button("Later", on_press = Later),
            off: Button("Off", on_press = Off),
            report: MonthPicker(
                "Report month",
                value = self.month,
                enabled = self.enabled,
                on_change = Month,
            ),
            still: Range("Still", low = 20, high = 40),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Price(span) => {
                self.asked.push(span);
                if self.keep {
                    self.price = span;
                }
            }
            Act::Month(month) => {
                self.months.push(month);
                if self.keep {
                    self.month = Some(month);
                }
            }
            Act::Off => self.enabled = false,
            Act::Later => {
                if let Some(month) = self.month {
                    self.month = Some(CalendarDate::new(month.ymd().0 + 4, 7, 15).unwrap());
                }
            }
        }
    }
}

fn filters(keep: bool) -> Harness<Filters> {
    let screen = Filters {
        price: (100.0, 300.0),
        month: Some(date(2026, 12)),
        keep,
        enabled: true,
        asked: Vec::new(),
        months: Vec::new(),
    };
    let mut ui = Harness::build(screen, (480.0, 640.0), |_| {});
    ui.frame();
    ui
}

fn focus(ui: &mut Harness<Filters>, path: &str) {
    let world = ui.app().world_mut();
    let entity = rndr_kit::entity::<Filters>(world, path).expect(path);
    assert!(request_focus(world, entity), "{path} takes focus");
}

fn name(ui: &mut Harness<Filters>, path: &str) -> String {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Filters>(world, path).expect(path);
    let semantics = world.get::<Semantics>(entity).expect("named");
    semantics.name.clone().unwrap_or_default()
}

fn description(ui: &mut Harness<Filters>, path: &str) -> String {
    let world = ui.app().world();
    let entity = rndr_kit::entity::<Filters>(world, path).expect(path);
    world
        .get::<Semantics>(entity)
        .map(|s| s.description.clone())
        .unwrap_or_default()
}

/// What the range's handles show, from the accessibility tree.
fn handles(ui: &mut Harness<Filters>, path: &str) -> (f64, f64) {
    let world = ui.app().world();
    let value = |end: &str| {
        let entity = rndr_kit::entity::<Filters>(world, &format!("{path}/{end}")).unwrap();
        world.get::<rndr_core::NumericAccess>(entity).unwrap().value
    };
    (value("low"), value("high"))
}

#[test]
fn a_range_hears_both_ends_and_shows_what_the_app_keeps() {
    let mut ui = filters(true);
    assert_eq!(handles(&mut ui, "price"), (100.0, 300.0));
    ui.run("set price/low 133").unwrap();
    assert_eq!(
        ui.screen().asked,
        vec![(130.0, 300.0)],
        "snapped to the step"
    );
    ui.frame();
    assert_eq!(handles(&mut ui, "price"), (130.0, 300.0));
    ui.run("expect price low=130 high=300").unwrap();
    ui.run("set price/high 1000").unwrap();
    assert_eq!(ui.screen().price, (130.0, 500.0), "clamped to the range");
    // A handle can meet the other but not pass it.
    ui.run("set price/low 600").unwrap();
    assert_eq!(ui.screen().price, (500.0, 500.0));
    assert_eq!(name(&mut ui, "price/low"), "Price start");
    assert_eq!(name(&mut ui, "price/high"), "Price end");
}

#[test]
fn arrow_keys_move_the_focused_handle_a_step() {
    let mut ui = filters(true);
    focus(&mut ui, "price/high");
    ui.run("key left\nkey left").unwrap();
    assert_eq!(ui.screen().price, (100.0, 280.0));
    focus(&mut ui, "price/low");
    ui.run("key right").unwrap();
    assert_eq!(ui.screen().price, (110.0, 280.0));
    ui.run("key pageup").unwrap();
    assert_eq!(ui.screen().price, (210.0, 280.0), "a page is ten steps");
    ui.run("key end").unwrap();
    assert_eq!(
        ui.screen().price,
        (280.0, 280.0),
        "only as far as the other"
    );
    ui.run("expect focus price/low").unwrap();
}

#[test]
fn a_range_the_app_ignores_stays_where_the_app_had_it() {
    let mut ui = filters(false);
    ui.run("set price/low 200").unwrap();
    ui.frame();
    assert_eq!(ui.screen().asked, vec![(200.0, 300.0)]);
    assert_eq!(handles(&mut ui, "price"), (100.0, 300.0));
}

#[test]
fn a_range_without_on_change_or_disabled_cannot_change() {
    let mut ui = filters(true);
    let error = ui.run("set still/low 30").unwrap_err();
    assert!(error.to_string().contains("can't be set"), "{error}");
    ui.run("expect still low=20 high=40").unwrap();
    let mut ui = filters(true);
    ui.run("press off").unwrap();
    assert!(ui.run("set price/low 200").is_err());
    assert!(ui.screen().asked.is_empty());
    ui.run("expect price [disabled]").unwrap();
}

#[test]
fn a_month_picker_picks_a_month_of_the_year_shown() {
    let mut ui = filters(true);
    assert_eq!(name(&mut ui, "report/12"), "December 2026");
    assert_eq!(description(&mut ui, "report/12"), "Report month picked");
    assert_eq!(description(&mut ui, "report/3"), "");
    ui.run("press report/3").unwrap();
    assert_eq!(ui.screen().months, vec![date(2026, 3)]);
    ui.run("expect report value=2026-03").unwrap();
    assert_eq!(description(&mut ui, "report/3"), "Report month picked");
    assert_eq!(description(&mut ui, "report/12"), "");
    // The year's buttons pick nothing.
    ui.run("press report/prev\npress report/prev").unwrap();
    assert_eq!(ui.screen().months.len(), 1);
    assert_eq!(name(&mut ui, "report/3"), "March 2024");
    assert_eq!(description(&mut ui, "report/3"), "", "not this year's");
    ui.run("press report/11").unwrap();
    assert_eq!(ui.screen().months, vec![date(2026, 3), date(2024, 11)]);
}

#[test]
fn the_picked_month_again_sends_nothing() {
    let mut ui = filters(true);
    ui.run("press report/12").unwrap();
    assert!(ui.screen().months.is_empty());
}

#[test]
fn a_new_month_from_the_app_shows_its_year_and_the_same_one_keeps_the_users() {
    let mut ui = filters(true);
    ui.run("press report/next").unwrap();
    assert_eq!(name(&mut ui, "report/1"), "January 2027");
    // Another action re-renders with the same month: the year stays put.
    ui.run("set price/low 200").unwrap();
    assert_eq!(name(&mut ui, "report/1"), "January 2027");
    ui.run("press later").unwrap();
    ui.run("expect report value=2030-07").unwrap();
    assert_eq!(name(&mut ui, "report/7"), "July 2030");
    assert_eq!(description(&mut ui, "report/7"), "Report month picked");
    let title = {
        let world = ui.app().world();
        let host = rndr_kit::entity::<Filters>(world, "report").unwrap();
        let header = rndr_core::children_of(world, host)[0];
        let title = rndr_core::children_of(world, header)[0];
        world.get::<Label>(title).unwrap().text.clone()
    };
    assert_eq!(title, "2030");
}

#[test]
fn arrow_keys_move_between_months() {
    let mut ui = filters(true);
    focus(&mut ui, "report/1");
    ui.run("key right\nexpect focus report/2").unwrap();
    ui.run("key down\nexpect focus report/6").unwrap();
    ui.run("key up\nkey left\nexpect focus report/1").unwrap();
    // At an edge focus stays.
    ui.run("key up\nexpect focus report/1").unwrap();
    ui.run("key enter").unwrap();
    assert_eq!(ui.screen().months, vec![date(2026, 1)]);
}

#[test]
fn a_disabled_month_picker_cannot_be_picked_from() {
    let mut ui = filters(true);
    ui.run("press off").unwrap();
    assert!(ui.run("press report/3").is_err());
    assert!(ui.screen().months.is_empty());
    ui.run("expect report [disabled]").unwrap();
}
