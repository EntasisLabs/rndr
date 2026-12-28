//! A day planner: a month to choose a day from, the plans made for that
//! day beside it, each with a colour that can be changed. Days with plans carry a dot. Run
//! with `--help` to drive it without a window.
use rndr_kit::{view, CalendarDate, Color, Cx, Shell, UiConsumer, View};

struct Plan {
    id: u32,
    day: CalendarDate,
    title: String,
    color: Color,
}

struct Planner {
    today: CalendarDate,
    day: CalendarDate,
    draft: String,
    color: Color,
    plans: Vec<Plan>,
    next: u32,
}

#[derive(Clone)]
enum Act {
    Day(CalendarDate),
    Draft(String),
    Color(Color),
    Add(String),
    Recolor(u32, Color),
    Remove(u32),
}

/// Colours offered beside the free choice.
fn swatches() -> [Color; 4] {
    [
        Color::rgb(0.86, 0.24, 0.22),
        Color::rgb(0.95, 0.62, 0.11),
        Color::rgb(0.20, 0.62, 0.36),
        Color::rgb(0.24, 0.45, 0.89),
    ]
}

impl UiConsumer for Planner {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let marked: Vec<CalendarDate> = self.plans.iter().map(|plan| plan.day).collect();
        let count = self
            .plans
            .iter()
            .filter(|plan| plan.day == self.day)
            .count();
        Row {
            gap: 24,
            padding: 24,
            height: Fill,
            date: DatePicker(
                "Day",
                selected = Some(self.day),
                today = Some(self.today),
                marked = marked,
                on_select = Day,
            ),
            day: Column {
                gap: 12,
                width: Fill,
                title: Text(self.day.long_name(), role = Title),
                what: Text(
                    if count == 0 {
                        "Nothing planned".to_string()
                    } else {
                        format!("{count} planned")
                    },
                    role = Secondary,
                ),
                add: Row {
                    gap: 8,
                    align: Center,
                    draft: TextField(
                        "New plan",
                        value = &self.draft,
                        placeholder = "What's happening?",
                        on_change = Draft,
                        on_submit = Add,
                    ),
                    color: ColorWell(
                        "Colour",
                        value = self.color,
                        swatches = swatches(),
                        on_commit = Color,
                    ),
                },
                plans: for plan in self.plans.iter().filter(|plan| plan.day == self.day) {
                    Row {
                        key: plan.id,
                        gap: 8,
                        align: Center,
                        color: ColorWell(
                            "Colour of {plan.title}",
                            value = plan.color,
                            swatches = swatches(),
                            on_commit = Recolor(plan.id),
                        ),
                        title: Text(&plan.title),
                        push: Spacer,
                        remove: Button("Remove", variant = Quiet, on_press = Remove(plan.id)),
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Day(day) => self.day = day,
            Act::Draft(text) => self.draft = text,
            Act::Color(color) => self.color = color,
            Act::Add(text) => {
                let title = text.trim().to_string();
                if !title.is_empty() {
                    self.plans.push(Plan {
                        id: self.next,
                        day: self.day,
                        title,
                        color: self.color,
                    });
                    self.next += 1;
                    self.draft.clear();
                }
            }
            Act::Recolor(id, color) => {
                if let Some(plan) = self.plans.iter_mut().find(|plan| plan.id == id) {
                    plan.color = color;
                }
            }
            Act::Remove(id) => self.plans.retain(|plan| plan.id != id),
        }
    }
}

fn main() {
    // A fixed day, so scripted snapshots come out the same.
    let today = CalendarDate::new(2026, 12, 24).expect("a real day");
    let plan = |id, days, title: &str, color| Plan {
        id,
        day: today.add_days(days),
        title: title.into(),
        color,
    };
    let [red, orange, green, blue] = swatches();
    let planner = Planner {
        today,
        day: today,
        draft: String::new(),
        color: blue,
        plans: vec![
            plan(0, 0, "Wrap presents", red),
            plan(1, 0, "Call the family", green),
            plan(2, 1, "Lunch at noon", orange),
            plan(3, 7, "Return the library books", blue),
        ],
        next: 4,
    };
    Shell::new(planner)
        .title("Planner")
        .size(760.0, 560.0)
        .run();
}
