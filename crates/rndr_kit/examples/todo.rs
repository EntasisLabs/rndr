//! A todo list. Run with `--help` to drive it without a window.
use rndr_kit::{view, Shell, UiConsumer, View};

#[derive(Default)]
struct Todos {
    draft: String,
    items: Vec<Todo>,
    next: u32,
}

struct Todo {
    id: u32,
    title: String,
    done: bool,
}

#[derive(Clone)]
enum Act {
    Draft(String),
    Add(String),
    Check(u32, bool),
    Remove(u32),
}

impl UiConsumer for Todos {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let left = self.items.iter().filter(|t| !t.done).count();
        Column {
            gap: 12,
            padding: 24,
            title: Text("{left} left", role = Title),
            draft: TextField(
                "New todo",
                value = &self.draft,
                placeholder = "What needs doing?",
                on_change = Draft,
                on_submit = Add,
            ),
            items: for todo in &self.items {
                Row {
                    key: todo.id,
                    gap: 8,
                    align: Center,
                    done: Checkbox(&todo.title, checked = todo.done, on_change = Check(todo.id)),
                    remove: Button("Remove", variant = Quiet, on_press = Remove(todo.id)),
                }
            },
        }
    }

    fn handle(&mut self, action: Act) {
        match action {
            Act::Draft(text) => self.draft = text,
            Act::Add(title) if title.trim().is_empty() => {}
            Act::Add(title) => {
                self.next += 1;
                let todo = Todo {
                    id: self.next,
                    title,
                    done: false,
                };
                self.items.push(todo);
                self.draft.clear();
            }
            Act::Check(id, done) => {
                self.items
                    .iter_mut()
                    .filter(|t| t.id == id)
                    .for_each(|t| t.done = done);
            }
            Act::Remove(id) => self.items.retain(|t| t.id != id),
        }
    }
}

fn main() {
    Shell::new(Todos::default())
        .title("Todos")
        .size(420.0, 360.0)
        .run();
}
