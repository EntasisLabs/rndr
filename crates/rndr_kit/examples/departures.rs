//! A departure board: split-flap cards that roll to each new time and gate,
//! a ticket that flips over to show its barcode side, and pages that turn
//! or wipe in, as the picker above them says. Run with `--help` to drive
//! it without a window, for instance:
//!
//! ```text
//! cargo run -p rndr_kit --example departures --features desktop -- --script - <<'EOF'
//! press next
//! wait 900
//! snap board.png
//! EOF
//! ```
use rndr_kit::{view, Cx, PageTransition, Shell, UiConsumer, View};

const DEPARTURES: [[(&str, &str, &str); 3]; 3] = [
    [
        ("09:41", "LISBON", "A12"),
        ("09:55", "OSLO", "B04"),
        ("10:10", "KYOTO", "C21"),
    ],
    [
        ("09:55", "OSLO", "B04"),
        ("10:10", "KYOTO", "C21"),
        ("10:25", "QUITO", "A07"),
    ],
    [
        ("10:10", "KYOTO", "C21"),
        ("10:25", "QUITO", "A07"),
        ("10:40", "DAKAR", "D16"),
    ],
];

const TRANSITIONS: [(u32, &str, PageTransition); 6] = [
    (0, "Slide", PageTransition::Slide),
    (1, "Flip", PageTransition::Flip),
    (2, "Fold", PageTransition::Fold),
    (3, "Blinds", PageTransition::Blinds),
    (4, "Iris", PageTransition::Iris),
    (5, "Fade", PageTransition::Fade),
];

struct Board {
    /// How far the board has moved on.
    tick: usize,
    flipped: bool,
    transition: u32,
    pages: Vec<u32>,
}

#[derive(Clone)]
enum Act {
    Next,
    Turn,
    Pick(u32),
    Open,
    Back,
}

impl UiConsumer for Board {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            padding: 16,
            gap: 16,
            bar: Row {
                align: Center,
                gap: 8,
                next: Button("Next departure", on_press = Next),
                turn: Button("Turn ticket", on_press = Turn),
                push: Spacer,
                pick: Segmented(
                    "Page transition",
                    options = TRANSITIONS.iter().map(|(id, name, _)| (*id, *name)),
                    selected = self.transition,
                    on_change = Pick,
                ),
            },
            pages: Pages {
                transition: TRANSITIONS[self.transition as usize].2,
                on_back: Back,
                list: for n in &self.pages {
                    Page {
                        key: *n,
                        title: if *n == 0 { "Departures" } else { "Your ticket" },
                        gap: 12,
                        body: if *n == 0 { self.board() } else { self.ticket() },
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Next => self.tick = (self.tick + 1) % DEPARTURES.len(),
            Act::Turn => self.flipped = !self.flipped,
            Act::Pick(id) => self.transition = id,
            Act::Open => self.pages.push(1),
            Act::Back => {
                self.pages.truncate(1);
            }
        }
    }
}

impl Board {
    #[view]
    fn board(&self) -> View<Act> {
        Column {
            gap: 8,
            rows: for (i, (time, place, gate)) in DEPARTURES[self.tick].iter().enumerate() {
                Row {
                    key: i,
                    gap: 16,
                    time: SplitFlap(*time, cells = 5),
                    place: SplitFlap(*place, cycle = true, cells = 6),
                    gate: SplitFlap(*gate, cycle = true, cells = 3),
                }
            },
            open: Button("Show my ticket", on_press = Open),
        }
    }

    #[view]
    fn ticket(&self) -> View<Act> {
        let (time, place, gate) = DEPARTURES[self.tick][0];
        Column {
            gap: 12,
            ticket: FlipCard {
                flipped: self.flipped,
                front: Card {
                    gap: 8,
                    to: Text("To {place}", role = Title),
                    when: Text("Leaves {time} from gate {gate}"),
                    turn: Button("Show barcode", on_press = Turn),
                },
                back: Card {
                    gap: 8,
                    code: Text("|| ||| | |||| || ||| |", role = Title),
                    seat: Text("Seat 14C, boarding group 2"),
                    turn: Button("Show details", on_press = Turn),
                },
            },
        }
    }
}

fn main() {
    let board = Board {
        tick: 0,
        flipped: false,
        transition: 1,
        pages: vec![0],
    };
    Shell::new(board)
        .title("Departures")
        .size(800.0, 520.0)
        .run();
}
