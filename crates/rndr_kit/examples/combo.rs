//! Fields that filter as you type: pick a city from a long list, or name a
//! typeface, one of the list or any other. The form says what is missing
//! when it is sent. Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

/// Cities to stay in, by id.
const CITIES: [(u32, &str); 16] = [
    (1, "Amsterdam"),
    (2, "Barcelona"),
    (3, "Berlin"),
    (4, "Buenos Aires"),
    (5, "Cape Town"),
    (6, "Copenhagen"),
    (7, "Istanbul"),
    (8, "Kyoto"),
    (9, "Lisbon"),
    (10, "Marrakesh"),
    (11, "Mexico City"),
    (12, "Montreal"),
    (13, "Oslo"),
    (14, "Seoul"),
    (15, "Singapore"),
    (16, "Vienna"),
];

const FONTS: [(&str, &str); 6] = [
    ("georgia", "Georgia"),
    ("helvetica", "Helvetica"),
    ("inter", "Inter"),
    ("menlo", "Menlo"),
    ("palatino", "Palatino"),
    ("times", "Times New Roman"),
];

#[derive(Default)]
struct Trip {
    city: Option<u32>,
    /// What is typed for the typeface: one of the list, or any other.
    font: String,
    /// Errors show once the form has been sent.
    tried: bool,
    booked: Option<String>,
}

#[derive(Clone)]
enum Act {
    City(u32),
    Font(String),
    Book,
}

impl Trip {
    fn city_error(&self) -> Option<&'static str> {
        (self.tried && self.city.is_none()).then_some("Pick a city from the list")
    }

    fn city_name(&self) -> Option<&'static str> {
        let id = self.city?;
        CITIES.iter().find(|(c, _)| *c == id).map(|(_, name)| *name)
    }
}

impl UiConsumer for Trip {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let font = if self.font.trim().is_empty() {
            "the house typeface".to_string()
        } else {
            self.font.trim().to_string()
        };
        Column {
            padding: 24,
            gap: 16,
            height: Fill,
            title: Text("Plan a stay", role = Title),
            form: Form {
                gap: 12,
                submit: "Book",
                on_submit: Book,
                city: ComboBox(
                    "City",
                    options = CITIES,
                    selected = self.city,
                    placeholder = "Type to find a city",
                    width = 372,
                    help = "Sixteen cities, so far",
                    error = self.city_error(),
                    on_change = City,
                ),
                font: ComboBox(
                    "Typeface for the itinerary",
                    options = FONTS,
                    placeholder = "Any typeface",
                    width = 372,
                    help = "One of these, or name your own",
                    on_text = Font,
                ),
            },
            booked: if let Some(summary) = &self.booked {
                Text("{summary}", role = Secondary)
            } else {
                Text("Booked in {font}, once a city is picked.", role = Secondary)
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::City(id) => {
                self.city = Some(id);
                self.booked = None;
            }
            Act::Font(font) => self.font = font,
            Act::Book => {
                self.tried = true;
                self.booked = self.city_name().map(|city| {
                    let font = self.font.trim();
                    let font = if font.is_empty() {
                        "the house typeface"
                    } else {
                        font
                    };
                    format!("Booked: {city}, with the itinerary set in {font}.")
                });
            }
        }
    }
}

fn main() {
    Shell::new(Trip::default())
        .title("Plan a stay")
        .size(420.0, 480.0)
        .run();
}
