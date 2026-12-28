//! Report filters: a price span between two handles, the month to report
//! on and how to show it, with the filter they make written out. Run with
//! `--help` to drive it without a window.
use rndr_kit::{view, CalendarDate, Cx, Shell, UiConsumer, View};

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

#[derive(Clone, Copy, PartialEq)]
enum Show {
    Table,
    Chart,
    Summary,
}

struct Filters {
    price: (f64, f64),
    month: CalendarDate,
    show: Show,
}

#[derive(Clone)]
enum Act {
    Price((f64, f64)),
    Month(CalendarDate),
    Show(Show),
    Reset,
}

impl Filters {
    /// The filter, as a sentence.
    fn summary(&self) -> String {
        let (year, month, _) = self.month.ymd();
        let show = match self.show {
            Show::Table => "a table",
            Show::Chart => "a chart",
            Show::Summary => "a summary",
        };
        format!(
            "Orders from ${} to ${} in {} {year}, as {show}.",
            self.price.0,
            self.price.1,
            MONTHS[month as usize - 1],
        )
    }
}

impl UiConsumer for Filters {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 20,
            padding: 24,
            height: Fill,
            title: Text("Report", role = Title),
            price: Range(
                "Price",
                low = self.price.0,
                high = self.price.1,
                max = 500,
                step = 10,
                on_change = Price,
            ),
            shown: Text("${self.price.0} to ${self.price.1}", role = Secondary),
            month: MonthPicker("Report month", value = self.month, on_change = Month),
            show: Segmented(
                "View",
                options = [
                    (Show::Table, "Table"),
                    (Show::Chart, "Chart"),
                    (Show::Summary, "Summary"),
                ],
                selected = self.show,
                on_change = Show,
            ),
            filter: Text(self.summary(), role = Emphasis),
            reset: Button("Reset", on_press = Reset),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Price(span) => self.price = span,
            Act::Month(month) => self.month = month,
            Act::Show(show) => self.show = show,
            Act::Reset => *self = Filters::new(),
        }
    }
}

impl Filters {
    fn new() -> Self {
        Filters {
            price: (0.0, 500.0),
            // A fixed month, so scripted snapshots come out the same.
            month: CalendarDate::new(2026, 12, 1).expect("a real day"),
            show: Show::Table,
        }
    }
}

fn main() {
    Shell::new(Filters::new())
        .title("Filters")
        .size(520.0, 620.0)
        .run();
}
