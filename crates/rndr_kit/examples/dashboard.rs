//! A sales dashboard: a toolbar of icon buttons, figures in cards, a
//! warning that can be dismissed, and filters in a sheet that slides in
//! from the right. Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

#[derive(Clone, Copy, PartialEq)]
enum Period {
    Week,
    Month,
    Quarter,
}

struct Figure {
    name: &'static str,
    /// For a week; a longer period scales it.
    value: u32,
    unit: &'static str,
    change: i32,
}

struct Dashboard {
    figures: Vec<Figure>,
    period: Period,
    paid_only: bool,
    filters: bool,
    warning: bool,
    refreshed: u32,
}

#[derive(Clone)]
enum Act {
    Refresh,
    OpenFilters,
    CloseFilters,
    Period(Period),
    PaidOnly(bool),
    Dismiss,
}

impl Dashboard {
    fn scale(&self) -> u32 {
        match self.period {
            Period::Week => 1,
            Period::Month => 4,
            Period::Quarter => 13,
        }
    }

    fn period(&self) -> &'static str {
        match self.period {
            Period::Week => "This week",
            Period::Month => "This month",
            Period::Quarter => "This quarter",
        }
    }
}

/// `12345` as `12,345`.
fn grouped(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl UiConsumer for Dashboard {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let scale = self.scale();
        let paid = if self.paid_only { 9 } else { 10 };
        Column {
            height: Fill,
            body: Column {
                gap: 16,
                padding: 16,
                tools: Toolbar {
                    label: "Dashboard",
                    refresh: IconButton(
                        RefreshCw,
                        label = "Refresh",
                        keys = "Mod+R",
                        on_press = Refresh,
                    ),
                    filters: IconButton(
                        SlidersHorizontal,
                        label = "Filters",
                        keys = "Mod+F",
                        on_press = OpenFilters,
                    ),
                    export: IconButton(Download, label = "Export", enabled = false),
                },
                head: Row {
                    gap: 8,
                    align: Center,
                    title: Text("Sales", role = Title),
                    period: Badge(self.period()),
                    paid: if self.paid_only {
                        Badge("Paid only", tone = Accent)
                    },
                    push: Spacer,
                },
                disk: if self.warning {
                    Callout {
                        tone: Warning,
                        title: "Reports are 2 days behind",
                        text: "The nightly import failed on Tuesday. Figures after that are estimates.",
                        on_dismiss: Dismiss,
                    }
                },
                figures: Row {
                    gap: 12,
                    cards: for f in &self.figures {
                        Card {
                            key: f.name,
                            title: f.name,
                            gap: 4,
                            value: Text(
                                "{f.unit}{grouped(f.value * scale * paid / 10)}",
                                role = Title,
                            ),
                            change: if f.change >= 0 {
                                Badge("+{f.change}%", tone = Success)
                            } else {
                                Badge("{f.change}%", tone = Danger)
                            },
                        }
                    },
                },
                notes: Card {
                    title: "Refreshes: {self.refreshed}",
                    about: Text(
                        "Press Refresh, or Mod+R, to fetch the latest figures. Filters change the period and which orders count.",
                        role = Secondary,
                    ),
                },
            },
            filters: Sheet {
                title: "Filters",
                open: self.filters,
                edge: Right,
                size: 300,
                on_close: CloseFilters,
                period: Select(
                    "Period",
                    options = [
                        (Period::Week, "This week"),
                        (Period::Month, "This month"),
                        (Period::Quarter, "This quarter"),
                    ],
                    selected = self.period,
                    on_change = Period,
                ),
                paid: Switch("Only paid orders", checked = self.paid_only, on_change = PaidOnly),
                info: Callout {
                    title: "Refunds always count",
                    text: "A refund lowers the period it was paid in.",
                },
                done: Button("Done", variant = Primary, on_press = CloseFilters),
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Refresh => {
                self.refreshed += 1;
                for (i, f) in self.figures.iter_mut().enumerate() {
                    f.value += 7 * (i as u32 + 1);
                }
            }
            Act::OpenFilters => self.filters = true,
            Act::CloseFilters => self.filters = false,
            Act::Period(period) => self.period = period,
            Act::PaidOnly(on) => self.paid_only = on,
            Act::Dismiss => self.warning = false,
        }
    }
}

fn main() {
    let figure = |name, value, unit, change| Figure {
        name,
        value,
        unit,
        change,
    };
    let dashboard = Dashboard {
        figures: vec![
            figure("Revenue", 48_200, "$", 12),
            figure("Orders", 1_284, "", 4),
            figure("Refunds", 3_150, "$", -3),
        ],
        period: Period::Week,
        paid_only: false,
        filters: false,
        warning: true,
        refreshed: 0,
    };
    Shell::new(dashboard)
        .title("Sales")
        .size(760.0, 520.0)
        .run();
}
