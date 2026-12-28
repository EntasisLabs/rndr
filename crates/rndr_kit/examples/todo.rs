//! A todo list. Clearing the done ones asks first and can be undone. Run
//! with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

#[derive(Default)]
struct Todos {
    draft: String,
    items: Vec<Todo>,
    next: u32,
    asking: bool,
    cleared: Vec<Todo>,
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
    Ask,
    Cancel,
    Clear,
    Restore,
    Forget,
}

impl UiConsumer for Todos {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let left = self.items.iter().filter(|t| !t.done).count();
        let done = self.items.len() - left;
        let cleared = self.cleared.len();
        Column {
            gap: 12,
            padding: 24,
            height: Fill,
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
            clear: if done > 0 {
                Button("Clear {done} done", on_press = Ask)
            },
            ask: if self.asking {
                Dialog {
                    title: "Clear {done} done?",
                    on_close: Cancel,
                    why: Text("You can undo it for a few seconds."),
                    buttons: Row {
                        gap: 8,
                        justify: End,
                        cancel: Button("Cancel", on_press = Cancel),
                        clear: Button("Clear", variant = Primary, on_press = Clear),
                    },
                }
            },
            toast: if cleared > 0 {
                Toast(
                    "Cleared {cleared}",
                    undo = "Undo",
                    on_undo = Restore,
                    on_close = Forget,
                )
            },
        }
    }

    fn start(&mut self, cx: &mut Cx<Self>) {
        cx.focus("draft");
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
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
            Act::Ask => self.asking = true,
            Act::Cancel => self.asking = false,
            Act::Clear => {
                self.asking = false;
                let (done, left) = std::mem::take(&mut self.items)
                    .into_iter()
                    .partition(|t| t.done);
                self.items = left;
                self.cleared = done;
            }
            Act::Restore => {
                self.items.append(&mut self.cleared);
                self.items.sort_by_key(|t| t.id);
            }
            Act::Forget => self.cleared.clear(),
        }
    }
}

fn main() {
    Shell::new(Todos::default())
        .title("Todos")
        .size(420.0, 360.0)
        .run();
}
