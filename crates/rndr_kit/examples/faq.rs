//! Questions and answers that open one at a time, and a section of the
//! reader's own: a note they can start, close, and find again when they
//! open it. "Close all" closes the open question. Run with `--help` to
//! drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

const QUESTIONS: [(&str, &str); 4] = [
    (
        "When does my order ship?",
        "Orders placed before two in the afternoon leave the same day. \
         Everything else goes out the next morning.",
    ),
    (
        "Can I send something back?",
        "Within thirty days, unused and in its box. The label is in the parcel.",
    ),
    (
        "Do you ship abroad?",
        "To most of Europe and North America. Duties are paid at the door.",
    ),
    (
        "How do I change my address?",
        "Until an order ships, change it from the order's page.",
    ),
];

struct Faq {
    /// Which question is open, as the app last heard.
    open: Option<usize>,
    note: String,
    asked: u32,
}

#[derive(Clone)]
enum Act {
    Toggle(usize, bool),
    Note(String),
    Ask,
    Close,
}

impl UiConsumer for Faq {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Scroll {
            height: Fill,
            padding: 16,
            gap: 12,
            head: Row {
                align: Center,
                title: Text("Help", role = Title),
                push: Spacer,
                close: Button("Close all", on_press = Close),
            },
            questions: Accordion {
                single: true,
                rows: for (i, (question, answer)) in QUESTIONS.iter().enumerate() {
                    AccordionSection {
                        key: i,
                        title: *question,
                        open: self.open == Some(i),
                        on_toggle: Toggle(i),
                        answer: Text(*answer),
                    }
                },
            },
            mine: Accordion {
                ask: AccordionSection {
                    title: "Still stuck?",
                    gap: 8,
                    note: TextField(
                        "Your question",
                        value = &self.note,
                        placeholder = "What would you like to know?",
                        on_change = Note,
                    ),
                    send: Row {
                        align: Center,
                        sent: Text(if self.asked == 0 {
                            "We answer within a day."
                        } else {
                            "Sent. We'll write back soon."
                        }),
                        push: Spacer,
                        ask: Button(
                            "Ask",
                            enabled = !self.note.trim().is_empty(),
                            on_press = Ask,
                        ),
                    },
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Toggle(i, true) => self.open = Some(i),
            // Opening another closes this one first; it may already be gone.
            Act::Toggle(i, false) if self.open == Some(i) => self.open = None,
            Act::Toggle(..) => {}
            Act::Note(text) => self.note = text,
            Act::Ask => {
                self.asked += 1;
                self.note.clear();
            }
            Act::Close => self.open = None,
        }
    }
}

fn main() {
    let faq = Faq {
        open: Some(0),
        note: String::new(),
        asked: 0,
    };
    Shell::new(faq).title("Help").size(520.0, 640.0).run();
}
