//! A screen in a world: input through core, actions through `handle`, the
//! next view back on screen with entities kept.

use std::time::Duration;

use rndr_core::{
    children_of, try_activate, Caret, Entity, Focus, Input, KeyEvent, Label, Layout, Modifiers,
    NamedKey, Platform, Rect, Sim, Size, Viewport, World,
};
use rndr_kit::{entity, mount, problems, screen, update, view, Cx, UiConsumer, View};

#[derive(Default)]
struct Todos {
    draft: String,
    items: Vec<(u32, String, bool)>,
    next: u32,
    shout: bool,
}

#[derive(Clone, Debug, PartialEq)]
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
        let left = self.items.iter().filter(|t| !t.2).count();
        Column {
            gap: 8,
            title: Text("{left} left", role = Title),
            draft: TextField(
                "New todo",
                value = &self.draft,
                on_change = Draft,
                on_submit = Add,
            ),
            items: for (id, title, done) in &self.items {
                Row {
                    key: *id,
                    gap: 8,
                    done: Checkbox(title, checked = *done, on_change = Check(*id)),
                    remove: Button("Remove", on_press = Remove(*id)),
                }
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Draft(text) if self.shout => self.draft = text.to_uppercase(),
            Act::Draft(text) => self.draft = text,
            Act::Add(title) => {
                self.next += 1;
                self.items.push((self.next, title, false));
                self.draft.clear();
            }
            Act::Check(id, on) => self
                .items
                .iter_mut()
                .filter(|t| t.0 == id)
                .for_each(|t| t.2 = on),
            Act::Remove(id) => self.items.retain(|t| t.0 != id),
        }
    }
}

fn start(todos: Todos) -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(rndr_ui::UiPlugin);
    let world = sim.world();
    world.insert_resource(Platform::Mac);
    world.insert_resource(Viewport::new(480.0, 640.0));
    let root = world.spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    mount(&mut sim.app, root, todos);
    sim.update();
    (sim, root)
}

/// One frame, with time passing as it would on screen.
fn frame(sim: &mut Sim) {
    sim.advance(Duration::from_millis(16));
    sim.update();
}

fn at(sim: &mut Sim, path: &str) -> Entity {
    entity::<Todos>(sim.world(), path).unwrap_or_else(|| panic!("nothing at {path}"))
}

fn text(world: &World, entity: Entity) -> String {
    world.get::<Label>(entity).unwrap().text.clone()
}

fn keys(sim: &mut Sim, keys: Vec<KeyEvent>) {
    sim.world().resource_mut::<Input>().unwrap().keys = keys;
    frame(sim);
}

fn type_text(sim: &mut Sim, text: &str) {
    let keys_typed = text
        .chars()
        .map(|c| KeyEvent::character(c, Modifiers::new()));
    keys(sim, keys_typed.collect());
}

fn key(sim: &mut Sim, named: NamedKey) {
    keys(sim, vec![KeyEvent::named(named, Modifiers::new())]);
}

fn focus(sim: &mut Sim, path: &str) {
    let field = at(sim, path);
    sim.world().insert_resource(Focus {
        entity: Some(field),
    });
}

fn press(sim: &mut Sim, path: &str) {
    let target = at(sim, path);
    try_activate(sim.world(), target);
    frame(sim);
}

fn todos(sim: &mut Sim) -> &Todos {
    screen::<Todos>(sim.world()).unwrap()
}

#[test]
fn typing_goes_through_handle_and_leaves_the_caret_alone() {
    let (mut sim, _) = start(Todos::default());
    let field = at(&mut sim, "draft");
    focus(&mut sim, "draft");
    type_text(&mut sim, "Milk");
    assert_eq!(todos(&mut sim).draft, "Milk");
    assert_eq!(text(sim.world(), field), "Milk");

    // Caret in the middle, then type: the field must not jump to the end.
    key(&mut sim, NamedKey::ArrowLeft);
    key(&mut sim, NamedKey::ArrowLeft);
    type_text(&mut sim, "x");
    assert_eq!(todos(&mut sim).draft, "Mixlk");
    assert_eq!(sim.world().get::<Caret>(field).unwrap().index, 3);
    assert_eq!(at(&mut sim, "draft"), field, "same entity");
}

#[test]
fn a_value_the_app_changes_replaces_the_field() {
    let (mut sim, _) = start(Todos {
        shout: true,
        ..Todos::default()
    });
    let field = at(&mut sim, "draft");
    focus(&mut sim, "draft");
    type_text(&mut sim, "ab");
    assert_eq!(text(sim.world(), field), "AB");

    key(&mut sim, NamedKey::Enter);
    assert_eq!(todos(&mut sim).items, vec![(1, "AB".to_string(), false)]);
    assert_eq!(text(sim.world(), field), "", "cleared after submit");
    let title = at(&mut sim, "title");
    assert_eq!(text(sim.world(), title), "1 left");
}

#[test]
fn rows_keep_their_entities_and_removed_ones_fade_out() {
    let (mut sim, root) = start(Todos::default());
    focus(&mut sim, "draft");
    for title in ["Milk", "Eggs", "Tea"] {
        type_text(&mut sim, title);
        key(&mut sim, NamedKey::Enter);
    }
    let eggs = at(&mut sim, "items/2");
    let tea = at(&mut sim, "items/3");
    for _ in 0..30 {
        frame(&mut sim); // new rows fade in
    }

    press(&mut sim, "items/2/done");
    assert!(todos(&mut sim).items[1].2, "checked through handle");
    assert_eq!(at(&mut sim, "items/2"), eggs);

    let milk = at(&mut sim, "items/1");
    let milk_was = sim.world().get::<Rect>(milk).unwrap().y;
    let eggs_was = sim.world().get::<Rect>(eggs).unwrap().y;
    press(&mut sim, "items/1/remove");
    let milk_gone = entity::<Todos>(sim.world(), "items/1").is_none();
    assert!(milk_gone);
    assert_eq!(
        at(&mut sim, "items/2"),
        eggs,
        "neighbours keep their entity"
    );
    assert_eq!(at(&mut sim, "items/3"), tea);

    // The removed row is still drawn, in its old place, while it fades.
    let column = children_of(sim.world(), root)[0];
    let rows = children_of(sim.world(), column);
    assert_eq!(rows.len(), 5, "title, field, leaving Milk, Eggs, Tea");
    assert_eq!(rows[3], eggs);
    let leaving = rows[2];
    // A click on it while it fades does nothing.
    let remove = children_of(sim.world(), leaving)[1];
    try_activate(sim.world(), remove);
    frame(&mut sim);
    assert_eq!(todos(&mut sim).items.len(), 2);

    // The rows after it take its place at once; it fades where it was.
    frame(&mut sim);
    let world = sim.world();
    assert!(eggs_was > milk_was);
    assert_eq!(
        world.get::<Rect>(eggs).unwrap().y,
        milk_was,
        "Eggs moved up"
    );
    assert_eq!(
        world.get::<Rect>(leaving).unwrap().y,
        milk_was,
        "Milk stays put"
    );

    for _ in 0..40 {
        frame(&mut sim);
    }
    assert!(!sim.world().is_alive(leaving), "despawned after the fade");
    assert_eq!(children_of(sim.world(), column).len(), 4);
}

#[test]
fn changes_from_outside_an_event_reach_the_screen() {
    let (mut sim, _) = start(Todos::default());
    update::<Todos, _>(sim.world(), |t| {
        t.items.push((9, "Bread".into(), true));
        t.items.push((8, "Jam".into(), false));
    });
    let bread = at(&mut sim, "items/9");
    let title = at(&mut sim, "title");
    assert_eq!(text(sim.world(), title), "1 left");

    // Reordering moves entities and keeps them.
    update::<Todos, _>(sim.world(), |t| t.items.reverse());
    let parent = sim.world().get::<rndr_core::Parent>(title).unwrap().entity;
    let column = children_of(sim.world(), parent);
    assert_eq!(column[2], at(&mut sim, "items/8"));
    assert_eq!(column[3], bread);
    assert!(problems::<Todos>(sim.world()).is_empty());
}

// ---- Changing what kind of element a slot holds, and refusals ----

struct Swap {
    open: bool,
    label: &'static str,
}
impl UiConsumer for Swap {
    type Action = ();

    #[view]
    fn view(&self) -> View<()> {
        Column {
            body: if self.open {
                Column {
                    a: Text("open"),
                    b: Button(self.label, on_press = ()),
                }
            } else {
                Text("closed")
            },
        }
    }

    fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
}

#[test]
fn a_slot_that_changes_element_is_mounted_again() {
    let mut sim = Sim::new();
    sim.app.add_plugin(rndr_ui::UiPlugin);
    let root = sim.world().spawn((Layout::column(),));
    let swap = Swap {
        open: false,
        label: "Go",
    };
    mount(&mut sim.app, root, swap);
    sim.update();
    let closed = entity::<Swap>(sim.world(), "body").unwrap();
    update::<Swap, _>(sim.world(), |s| s.open = true);
    let open = entity::<Swap>(sim.world(), "body").unwrap();
    assert_ne!(open, closed);
    assert!(entity::<Swap>(sim.world(), "body/b").is_some());

    // rndr_ui refuses a blank label. The button that was there stays.
    let button = entity::<Swap>(sim.world(), "body/b").unwrap();
    update::<Swap, _>(sim.world(), |s| s.label = " ");
    let refused = problems::<Swap>(sim.world());
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].path, "body/b");
    assert_eq!(entity::<Swap>(sim.world(), "body/b"), Some(button));
}
