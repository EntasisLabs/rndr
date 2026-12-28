//! A table the app sorts: click a header to ask, and the rows come back in
//! that order. Selecting a row opens it in an inspector beside the table,
//! where each field is edited and committed. Run with `--help` to drive it
//! without a window.
use rndr_kit::{view, Cx, Shell, Sort, UiConsumer, View};

struct Person {
    id: u32,
    name: String,
    born: u32,
    field: &'static str,
}

struct People {
    people: Vec<Person>,
    sort: Sort,
    selected: Option<u32>,
}

#[derive(Clone)]
enum Act {
    Sort(Sort),
    Select(u32),
    Name(String),
    Born(f64),
    Field(&'static str),
}

/// What people can have worked in.
const FIELDS: [&str; 4] = ["Computing", "Engineering", "Mathematics", "Physics"];

impl UiConsumer for People {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let chosen = self.people.iter().find(|p| Some(p.id) == self.selected);
        Row {
            gap: 16,
            padding: 16,
            height: Fill,
            list: Column {
                gap: 12,
                width: 450,
                title: Text("People", role = Title),
                table: Table {
                    label: "People",
                    height: 220,
                    sort: Some(self.sort),
                    selected: self.selected,
                    on_sort: Act::Sort,
                    on_select: Select,
                    name: TableColumn("Name", width = 180, sortable = true),
                    field: TableColumn("Field", width = 160, sortable = true),
                    born: TableColumn("Born", width = 80, align = End, sortable = true),
                    rows: for person in &self.people {
                        Row {
                            key: person.id,
                            name: Text(&person.name),
                            field: Text(person.field),
                            born: Text("{person.born}"),
                        }
                    },
                },
            },
            chosen: if let Some(person) = chosen {
                Inspector {
                    label: "Person",
                    object: person.id,
                    about: Group {
                        label: "About",
                        name: TextProperty(
                            "Name",
                            value = &person.name,
                            max = 40,
                            on_commit = Name,
                        ),
                        born: NumberProperty(
                            "Born",
                            value = person.born as f64,
                            min = 1000,
                            max = 2100,
                            description = "The year",
                            on_commit = Born,
                        ),
                        field: ChoiceProperty(
                            "Field",
                            options = FIELDS.map(|f| (f, f)),
                            selected = person.field,
                            on_commit = Field,
                        ),
                    },
                }
            } else {
                Text("Select someone to edit them.", role = Secondary)
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Sort(sort) => {
                self.sort = sort;
                self.order();
            }
            Act::Select(id) => self.selected = Some(id),
            Act::Name(name) => self.edit(|p| p.name = name),
            Act::Born(year) => self.edit(|p| p.born = year as u32),
            Act::Field(field) => self.edit(|p| p.field = field),
        }
    }
}

impl People {
    /// Change the selected person, and keep the order.
    fn edit(&mut self, change: impl FnOnce(&mut Person)) {
        if let Some(person) = self.people.iter_mut().find(|p| Some(p.id) == self.selected) {
            change(person);
        }
        self.order();
    }

    /// Put the people in the order `sort` asks for.
    fn order(&mut self) {
        let sort = self.sort;
        self.people.sort_by(|a, b| {
            let order = match sort.column {
                "born" => a.born.cmp(&b.born),
                "field" => a.field.cmp(b.field).then(a.name.cmp(&b.name)),
                _ => a.name.cmp(&b.name),
            };
            if sort.ascending {
                order
            } else {
                order.reverse()
            }
        });
    }
}

fn main() {
    let people = [
        ("Ada Lovelace", 1815, "Mathematics"),
        ("Grace Hopper", 1906, "Computing"),
        ("Katherine Johnson", 1918, "Mathematics"),
        ("Alan Turing", 1912, "Computing"),
        ("Hedy Lamarr", 1914, "Engineering"),
        ("Margaret Hamilton", 1936, "Computing"),
        ("Emmy Noether", 1882, "Mathematics"),
        ("Claude Shannon", 1916, "Engineering"),
    ];
    let mut screen = People {
        people: people
            .iter()
            .zip(1..)
            .map(|(&(name, born, field), id)| Person {
                id,
                name: name.to_string(),
                born,
                field,
            })
            .collect(),
        sort: Sort {
            column: "name",
            ascending: true,
        },
        selected: None,
    };
    screen.order();
    Shell::new(screen).title("People").size(880.0, 460.0).run();
}
