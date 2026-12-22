//! A todo list. `--capture PATH` types a few items and writes a 2x PNG.
use rndr::ui::{apply_theme_bridge, UiPlugin, UiTheme};
use rndr::*;
use rndr_kit::{mount, view, UiConsumer, View};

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
                self.items.push(Todo {
                    id: self.next,
                    title,
                    done: false,
                });
                self.draft.clear();
            }
            Act::Check(id, done) => self
                .items
                .iter_mut()
                .filter(|t| t.id == id)
                .for_each(|t| t.done = done),
            Act::Remove(id) => self.items.retain(|t| t.id != id),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new();
    app.add_plugin(UiPlugin);
    let world = app.world_mut();
    world.insert_resource(Viewport::new(420.0, 360.0));
    world.insert_resource::<std::sync::Arc<dyn TextEngine>>(std::sync::Arc::new(
        ParleyText::bundled(),
    ));
    apply_theme_bridge(world, UiTheme::default());
    let root = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    mount(&mut app, root, Todos::default());
    match std::env::args().skip_while(|a| a != "--capture").nth(1) {
        Some(path) => capture::run(app, &path),
        None => {
            app.world_mut().insert_resource(WindowConfig {
                title: "Todos".into(),
                size: LogicalSize::new(420.0, 360.0),
                ..Default::default()
            });
            rndr::run(app);
            Ok(())
        }
    }
}

/// Types three items through core's own input path, ticks one, and draws it.
mod capture {
    use super::Todos;
    use rndr::*;

    pub fn run(mut app: App, path: &str) -> Result<(), Box<dyn std::error::Error>> {
        app.update();
        let field = rndr_kit::entity::<Todos>(app.world(), "draft").ok_or("no field")?;
        app.world_mut().insert_resource(Focus {
            entity: Some(field),
        });
        for title in ["Buy milk", "Water the plants", "Call the bank"] {
            let mut keys: Vec<_> = title
                .chars()
                .map(|c| KeyEvent::character(c, Modifiers::new()))
                .collect();
            keys.push(KeyEvent::named(NamedKey::Enter, Modifiers::new()));
            for key in keys {
                if let Some(input) = app.world_mut().resource_mut::<Input>() {
                    input.keys = vec![key];
                }
                app.update();
            }
        }
        let check = rndr_kit::entity::<Todos>(app.world(), "items/2/done").ok_or("no row")?;
        try_activate(app.world_mut(), check);
        type_draft(&mut app, "Pay rent");
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(16));
            app.update();
        }
        let frame = rndr_paint::frame(&mut app);
        let image = Exporter::new()?.render_frame(Some(app.world()), &frame, 840, 720, 2.0)?;
        std::fs::write(path, encode_png(&image)?)?;
        Ok(())
    }

    fn type_draft(app: &mut App, text: &str) {
        for c in text.chars() {
            if let Some(input) = app.world_mut().resource_mut::<Input>() {
                input.keys = vec![KeyEvent::character(c, Modifiers::new())];
            }
            app.update();
        }
    }
}
