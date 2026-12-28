//! A slider sends numbers while it is dragged, and says when that is over.

use rndr_core::{Label, NumericAccess, Parent, Semantics};
use rndr_kit::{entity, view, Cx, Harness, UiConsumer, View};

#[derive(Clone, Debug, PartialEq)]
enum Act {
    Volume(f64),
    Done,
}
use Act::*;

#[derive(Default)]
struct Player {
    volume: f64,
    said: Vec<Act>,
}

impl UiConsumer for Player {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            width: 300,
            volume: Slider(
                "Volume",
                value = self.volume,
                max = 2,
                step = 0.02,
                show_label = false,
                on_change = Volume,
                on_release = Done,
            ),
            off: Slider(
                "Balance",
                max = 1,
                step = 0.1,
                value = 0.5,
                enabled = false,
                on_change = Volume,
            ),
        }
    }

    fn handle(&mut self, act: Act, _: &mut Cx<Self>) {
        if let Volume(volume) = act {
            self.volume = volume;
        }
        self.said.push(act);
    }
}

#[test]
fn a_drag_ends_once() {
    let mut ui = Harness::new(Player::default());
    let path = "volume";
    ui.drag_on(path, &[[150.0, 16.0], [220.0, 16.0], [600.0, 16.0]])
        .unwrap();
    let said = &ui.screen().said;
    let (last, changes) = said.split_last().unwrap();
    assert_eq!(*last, Done);
    assert!(changes.len() >= 3, "{said:?}");
    assert!(!changes.contains(&Done));
    assert_eq!(ui.screen().volume, 2.0);
}

#[test]
fn a_key_is_a_change_of_its_own() {
    let mut ui = Harness::new(Player::default());
    ui.run("key tab\nkey right\nkey right").unwrap();
    assert_eq!(ui.screen().said, [Volume(0.02), Done, Volume(0.04), Done]);
}

#[test]
fn a_disabled_one_stays() {
    let mut ui = Harness::new(Player::default());
    ui.drag_on("off", &[[10.0, 16.0], [200.0, 16.0]]).unwrap();
    assert_eq!(ui.screen().said, []);
    let view = ui.screen().view();
    assert_eq!(view.slide("off", 0.1), None);
    assert_eq!(view.slide("volume", 0.1), Some(Volume(0.1)));
    let outline = view.outline();
    assert!(outline.contains(
        "Slider \"Volume\" value=0 range=0..=2 step=0.02 [label_hidden] [on_change] [on_release]"
    ));
    assert!(outline
        .contains("Slider \"Balance\" value=0.5 range=0..=1 step=0.1 [disabled] [on_change]"));
}

#[test]
fn its_name_is_only_read_out() {
    let mut ui = Harness::new(Player::default());
    let world = ui.app().world();
    let slider = entity::<Player>(world, "volume").unwrap();
    let name = world.get::<Semantics>(slider).unwrap().name.clone();
    assert_eq!(name.as_deref(), Some("Volume"));
    assert_eq!(world.get::<NumericAccess>(slider).unwrap().max, 2.0);
    let labels = world.entities_with::<Label>();
    let shown = |label: &rndr_core::Entity| {
        world.get::<Parent>(*label).map(|p| p.entity) == Some(slider)
            && !world.has::<rndr_core::Hidden>(*label)
    };
    assert!(!labels.iter().any(shown));
    let rect = world.get::<rndr_core::Rect>(slider).unwrap();
    assert_eq!([rect.w, rect.h], [300.0, 32.0]);
}
