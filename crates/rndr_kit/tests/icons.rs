//! Buttons with a picture on them, and what they say when pointed at.

use rndr_core::{
    access_id, access_tree, children_of, DescribedBy, Entity, Hidden, Icon, Input, Label, Rect,
    Sim, Viewport, World,
};
use rndr_kit::{entity, mount, update, view, Cx, UiConsumer, View};

#[derive(Default)]
struct Player {
    plays: bool,
    is_closed: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Toggle,
}

impl UiConsumer for Player {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            toggle: if !self.is_closed {
                IconButton(
                    if self.plays { Pause } else { Play },
                    label = if self.plays { "Stop" } else { "Play" },
                    on_press = Toggle,
                )
            },
            named: IconButton(
                Save,
                label = "Save",
                tooltip = "Save it. Key S",
                variant = Primary,
                on_press = Toggle,
            ),
            both: Button("Save", icon = Save, tooltip = "Key S", on_press = Toggle),
        }
    }

    fn handle(&mut self, _: Act, _: &mut Cx<Self>) {
        self.plays = !self.plays;
    }
}

/// What is written in it.
fn text(world: &World, part: Entity) -> Option<String> {
    let own = world.get::<Label>(part).map(|label| label.text.clone());
    let own = own.filter(|text| !text.is_empty());
    own.or_else(|| {
        let mut inside = children_of(world, part).into_iter();
        inside.find_map(|part| text(world, part))
    })
}

fn hint(world: &World, button: Entity) -> Option<String> {
    let tips = &world.get::<DescribedBy>(button)?.0;
    text(world, *tips.first()?)
}

#[test]
fn a_picture_has_a_name_and_a_hint_that_go_with_it() {
    let mut sim = Sim::new();
    sim.app.add_plugin(rndr_ui::UiPlugin);
    sim.world().insert_resource(Viewport::new(400.0, 300.0));
    let root = sim.world().spawn(rndr_core::Layout {
        width: rndr_core::Size::Fill,
        height: rndr_core::Size::Fill,
        ..rndr_core::Layout::column()
    });
    mount(&mut sim.app, root, Player::default());
    sim.update();
    let shown = |world: &World, path: &str| {
        let button = entity::<Player>(world, path).unwrap();
        let label = text(world, button).unwrap();
        let tree = access_tree(world);
        let node = tree.nodes.iter().find(|node| node.id == access_id(button));
        (label, node.unwrap().name.clone(), hint(world, button))
    };
    let of = |icon: Icon| icon.scalar().to_string();
    let says = |text: &str| Some(text.to_owned());
    let world = sim.world();
    let first = (of(Icon::Play), "Play".to_owned(), says("Play"));
    assert_eq!(shown(world, "toggle"), first);
    let both = format!("{} Save", Icon::Save.scalar());
    assert_eq!(shown(world, "both"), (both, "Save".into(), says("Key S")));

    let named = (of(Icon::Save), "Save".into(), says("Save it. Key S"));
    assert_eq!(shown(world, "named"), named);

    let count = |world: &World| world.entities_with::<Label>().len();
    let before = count(world);
    let button = entity::<Player>(world, "toggle").unwrap();
    let tip = world.get::<DescribedBy>(button).unwrap().0[0];
    // Pointing at it shows the hint.
    let place = *world.get::<Rect>(button).unwrap();
    let input = world.resource_mut::<Input>().unwrap();
    input.pointer.position = [place.x + 9.0, place.y + 9.0];
    sim.update();
    sim.update();
    assert!(!sim.world().has::<Hidden>(tip));
    let world = sim.world();
    update(world, |p: &mut Player| p.plays = true);
    sim.update();
    let world = sim.world();
    let next = (of(Icon::Pause), "Stop".to_owned(), says("Stop"));
    assert_eq!(shown(world, "toggle"), next);
    assert_eq!(count(world), before, "no hints are left behind");
    update(world, |p: &mut Player| p.is_closed = true);
    sim.update();
    let gone = |world: &World| entity::<Player>(world, "toggle").is_none();
    assert!(gone(sim.world()) && !sim.world().is_alive(tip));
}
