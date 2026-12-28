//! Search and find: filter a list of recipes by name and by tags, and find
//! words in a note, the app counting the matches. Run with `--help` to
//! drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

/// Tags a recipe can have, by id.
const TAGS: [(u32, &str); 5] = [
    (1, "Quick"),
    (2, "Vegetarian"),
    (3, "Spicy"),
    (4, "Baked"),
    (5, "Soup"),
];

/// Recipes: id, name and tags.
const RECIPES: [(u32, &str, &[u32]); 10] = [
    (1, "Tomato soup", &[1, 2, 5]),
    (2, "Chili con carne", &[3]),
    (3, "Banana bread", &[2, 4]),
    (4, "Pad thai", &[1, 3]),
    (5, "Mushroom risotto", &[2]),
    (6, "Lentil soup", &[2, 5]),
    (7, "Roast chicken", &[4]),
    (8, "Shakshuka", &[1, 2, 3]),
    (9, "Focaccia", &[2, 4]),
    (10, "Tom yum", &[3, 5]),
];

const NOTE: &str = "Soup keeps for three days. Make the soup the day before, \
let the soup cool, and warm it slowly: a soup that boils turns bitter.";

#[derive(Default)]
struct Kitchen {
    query: String,
    tags: Vec<u32>,
    find: String,
    current: Option<usize>,
    finding: bool,
}

#[derive(Clone)]
enum Act {
    Query(String),
    Tags(Vec<u32>),
    Find(String),
    Next,
    Previous,
    Close,
    Open,
}

impl Kitchen {
    fn recipes(&self) -> Vec<(u32, &'static str, String)> {
        let query = self.query.to_lowercase();
        RECIPES
            .iter()
            .filter(|(_, name, _)| name.to_lowercase().contains(query.trim()))
            .filter(|(_, _, tags)| self.tags.iter().all(|t| tags.contains(t)))
            .map(|&(id, name, tags)| {
                let names: Vec<&str> = tags
                    .iter()
                    .filter_map(|t| TAGS.iter().find(|(id, _)| id == t).map(|(_, n)| *n))
                    .collect();
                (id, name, names.join(" · "))
            })
            .collect()
    }

    /// Where each match of the query starts in the note, case ignored.
    fn matches(&self) -> Vec<usize> {
        let find = self.find.to_lowercase();
        if find.is_empty() {
            return Vec::new();
        }
        let note = NOTE.to_lowercase();
        note.match_indices(find.as_str())
            .map(|(at, _)| at)
            .collect()
    }

    /// The current match with a few words around it.
    fn context(&self) -> Option<String> {
        let at = *self.matches().get(self.current?)?;
        let end = at + self.find.len();
        let before: Vec<&str> = NOTE[..at].split(' ').collect();
        let before = before[before.len().saturating_sub(3)..].join(" ");
        let after: Vec<&str> = NOTE[end..].splitn(4, ' ').take(3).collect();
        Some(format!("…{before}[{}]{}…", &NOTE[at..end], after.join(" ")))
    }
}

impl UiConsumer for Kitchen {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let recipes = self.recipes();
        let count = recipes.len();
        let found = self.matches().len();
        Column {
            padding: 24,
            gap: 16,
            height: Fill,
            title: Text("Recipes", role = Title),
            filters: Row {
                gap: 12,
                align: Center,
                search: SearchField(
                    "Search recipes",
                    value = &self.query,
                    placeholder = "Search by name",
                    on_change = Query,
                ),
                tags: MultiSelect(
                    "Tags",
                    options = TAGS,
                    selected = self.tags.iter().copied(),
                    on_change = Tags,
                ),
            },
            shown: Text("{count} of {RECIPES.len()} recipes", role = Secondary),
            list: Scroll {
                gap: 4,
                height: Fill,
                recipes: for (id, name, tags) in &recipes {
                    Row {
                        key: *id,
                        gap: 12,
                        align: Center,
                        name: Text(*name),
                        fill: Spacer,
                        tags: Text(tags, role = Secondary),
                    }
                },
                none: if count == 0 {
                    Text("No recipe matches", role = Secondary)
                },
            },
            note: Column {
                gap: 8,
                head: Row {
                    gap: 8,
                    align: Center,
                    heading: Text("Kitchen note", role = Heading),
                    fill: Spacer,
                    open: if !self.finding {
                        Button("Find", variant = Quiet, keys = "Mod+F", on_press = Open)
                    },
                },
                find: if self.finding {
                    FindBar(
                        "Find in note",
                        query = &self.find,
                        placeholder = "Find in note",
                        matches = found,
                        current = self.current,
                        on_change = Find,
                        on_next = Next,
                        on_previous = Previous,
                        on_close = Close,
                    )
                },
                text: Text(NOTE),
                at: if let Some(context) = self.context() {
                    Text("{context}", role = Secondary)
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        let found = |s: &Self| s.matches().len();
        match action {
            Act::Query(query) => self.query = query,
            Act::Tags(tags) => self.tags = tags,
            Act::Find(find) => {
                self.find = find;
                self.current = (found(self) > 0).then_some(0);
            }
            Act::Next => {
                let n = found(self);
                self.current = self.current.map(|c| (c + 1) % n.max(1));
            }
            Act::Previous => {
                let n = found(self).max(1);
                self.current = self.current.map(|c| (c + n - 1) % n);
            }
            Act::Close => {
                self.finding = false;
                self.find.clear();
                self.current = None;
            }
            Act::Open => self.finding = true,
        }
    }
}

fn main() {
    Shell::new(Kitchen {
        finding: true,
        ..Kitchen::default()
    })
    .title("Recipes")
    .size(640.0, 640.0)
    .run();
}
