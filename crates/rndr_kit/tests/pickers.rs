//! `DatePicker`, `ColorPicker` and `ColorWell`.

use rndr_kit::{view, CalendarDate, Color, Cx, Harness, UiConsumer, View};

fn day(y: i32, m: u32, d: u32) -> CalendarDate {
    CalendarDate::new(y, m, d).unwrap()
}

struct Pick {
    due: Option<CalendarDate>,
    picks: Vec<CalendarDate>,
    tint: Color,
    live: usize,
    commits: Vec<Color>,
    accent: Color,
    accents: usize,
    enabled: bool,
}

#[derive(Clone)]
enum Act {
    Due(CalendarDate),
    Jump,
    Tint(Color),
    Commit(Color),
    Accent(Color),
}

impl UiConsumer for Pick {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            jump: Button("Jump", on_press = Jump),
            date: DatePicker(
                "Due",
                selected = self.due,
                today = Some(day(2026, 12, 25)),
                marked = [day(2026, 12, 31)],
                enabled = self.enabled,
                on_select = Due,
            ),
            tint: ColorPicker(
                "Tint",
                value = self.tint,
                swatches = [Color::rgb(1.0, 0.0, 0.0)],
                on_change = Tint,
                on_commit = Commit,
            ),
            accent: ColorWell(
                "Accent",
                value = self.accent,
                swatches = [Color::rgb(0.0, 0.6, 0.3)],
                on_commit = Accent,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Due(day) => {
                self.picks.push(day);
                self.due = Some(day);
            }
            Act::Jump => self.due = Some(day(2027, 3, 14)),
            Act::Tint(color) => {
                self.live += 1;
                self.tint = color;
            }
            Act::Commit(color) => self.commits.push(color),
            Act::Accent(color) => {
                self.accents += 1;
                self.accent = color;
            }
        }
    }
}

fn fresh() -> Pick {
    Pick {
        due: None,
        picks: Vec::new(),
        tint: Color::rgb(0.2, 0.4, 0.8),
        live: 0,
        commits: Vec::new(),
        accent: Color::rgb(0.9, 0.5, 0.1),
        accents: 0,
        enabled: true,
    }
}

fn pick() -> Harness<Pick> {
    let mut ui = Harness::build(fresh(), (520.0, 900.0), |_| {});
    ui.frame();
    ui
}

/// The month the header names.
fn month(ui: &mut Harness<Pick>) -> String {
    let world = ui.app().world();
    let host = rndr_kit::entity::<Pick>(world, "date").unwrap();
    let mut stack = vec![host];
    let mut names = Vec::new();
    while let Some(e) = stack.pop() {
        if let Some(label) = world.get::<rndr_core::Label>(e) {
            if label.text.ends_with(" 2026") || label.text.ends_with(" 2027") {
                names.push(label.text.clone());
            }
        }
        stack.extend(rndr_core::children_of(world, e));
    }
    assert_eq!(names.len(), 1, "one month name: {names:?}");
    names.remove(0)
}

#[test]
fn a_day_picked_is_sent_and_shown_chosen() {
    let mut ui = pick();
    assert_eq!(month(&mut ui), "December 2026", "opens on today");
    ui.press("date/day/9").unwrap();
    assert_eq!(ui.screen().picks, [day(2026, 12, 9)]);
    // Picking the chosen day again is the view's own echo.
    ui.press("date/day/9").unwrap();
    assert_eq!(ui.screen().picks.len(), 1);
    assert!(
        ui.tree().contains(
            "DatePicker \"Due\" selected=2026-12-09 today=2026-12-25 marked=1 [on_select]"
        ),
        "{}",
        ui.tree()
    );
}

#[test]
fn the_buttons_look_through_months_without_choosing() {
    let mut ui = pick();
    ui.press("date/next").unwrap();
    assert_eq!(month(&mut ui), "January 2027");
    ui.press("date/day/2").unwrap();
    assert_eq!(ui.screen().picks, [day(2027, 1, 2)]);
    ui.press("date/prev").unwrap();
    ui.press("date/prev").unwrap();
    assert_eq!(month(&mut ui), "November 2026");
    // November has no 31st to press.
    assert!(ui.press("date/day/31").is_err());
    assert_eq!(ui.screen().picks.len(), 1, "looking chooses nothing");
}

#[test]
fn the_month_follows_a_day_the_app_chooses() {
    let mut ui = pick();
    ui.press("jump").unwrap();
    assert_eq!(month(&mut ui), "March 2027");
    // Keys move the chosen day, a month at a time with Page Down.
    ui.press("date/day/14").unwrap();
    ui.key("PageUp").unwrap();
    assert_eq!(ui.screen().due, Some(day(2027, 2, 14)));
    assert_eq!(month(&mut ui), "February 2027");
    ui.key("right").unwrap();
    assert_eq!(ui.screen().due, Some(day(2027, 2, 15)));
}

#[test]
fn a_disabled_picker_sends_nothing_but_still_looks_through_months() {
    let mut ui = Harness::build(
        Pick {
            enabled: false,
            ..fresh()
        },
        (520.0, 900.0),
        |_| {},
    );
    ui.frame();
    let _ = ui.press("date/day/3");
    assert!(ui.screen().picks.is_empty());
    ui.press("date/next").unwrap();
    assert_eq!(month(&mut ui), "January 2027");
    assert!(ui.tree().contains("[disabled]"), "{}", ui.tree());
}

#[test]
fn the_colour_picker_sends_changes_and_commits() {
    let mut ui = pick();
    ui.press("tint/swatch/0").unwrap();
    let red = Color::rgb(1.0, 0.0, 0.0);
    assert_eq!(ui.screen().tint, red);
    assert_eq!(ui.screen().live, 1);
    assert_eq!(ui.screen().commits, [red], "a swatch is a finished change");
    assert!(
        ui.tree()
            .contains("ColorPicker \"Tint\" value=#FF0000 swatches=1 [on_change] [on_commit]"),
        "{}",
        ui.tree()
    );
}

#[test]
fn the_well_opens_a_picker_and_commits() {
    let mut ui = Harness::build(Pick { ..fresh() }, (520.0, 900.0), |_| {});
    ui.frame();
    ui.press("accent").unwrap();
    ui.settle().unwrap();
    ui.press("accent/swatch/0").unwrap();
    assert_eq!(ui.screen().accents, 1, "{}", ui.tree());
    assert_eq!(ui.screen().accent, Color::rgb(0.0, 0.6, 0.3));
}
