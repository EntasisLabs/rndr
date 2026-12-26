//! `ProgressRing`, `Skeleton` and `RollingNumber`.

use rndr_kit::{view, Cx, Harness, UiConsumer, View};
use rndr_ui::FeedbackHandle;

struct Upload {
    done: Option<f32>,
    count: u32,
    loading: bool,
    broken: bool,
}

#[derive(Clone)]
enum Act {
    Step,
}

impl UiConsumer for Upload {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 8,
            width: 400,
            step: Button("Step", on_press = Step),
            ring: ProgressRing("Uploading", value = self.done, size = 32),
            count: RollingNumber("{self.count} files", role = Title),
            plain: RollingNumber("{self.count} files"),
            title: if self.loading {
                Skeleton(width = 180, height = 20)
            },
            line: if self.loading {
                Skeleton()
            },
            broken: if self.broken {
                Skeleton(height = 0)
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Step => {
                self.done = Some(self.done.map_or(0.25, |d| d + 0.25));
                self.count += 7;
            }
        }
    }
}

fn upload(broken: bool) -> Harness<Upload> {
    let screen = Upload {
        done: None,
        count: 3,
        loading: true,
        broken,
    };
    let mut ui = Harness::build(screen, (480.0, 400.0), |_| {});
    ui.frame();
    ui
}

fn ring(ui: &mut Harness<Upload>) -> (rndr_core::Entity, Option<f32>) {
    let world = ui.app().world();
    let root = rndr_kit::entity::<Upload>(world, "ring").unwrap();
    (root, FeedbackHandle { root }.value(world).unwrap())
}

fn name(ui: &mut Harness<Upload>, path: &str) -> String {
    let world = ui.app().world();
    let e = rndr_kit::entity::<Upload>(world, path).unwrap();
    world
        .get::<rndr_core::Semantics>(e)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
}

#[test]
fn a_ring_spins_then_fills_in_place() {
    let mut ui = upload(false);
    let (busy, value) = ring(&mut ui);
    assert_eq!(value, None);
    ui.press("step").unwrap();
    ui.press("step").unwrap();
    let (filled, value) = ring(&mut ui);
    assert_eq!(filled, busy, "the ring keeps its entity");
    assert_eq!(value, Some(0.5));
    assert!(
        ui.tree()
            .contains("ProgressRing \"Uploading\" size=32 value=0.5"),
        "{}",
        ui.tree()
    );
}

#[test]
fn a_rolling_number_keeps_its_place_and_reads_its_text() {
    let mut ui = upload(false);
    let before = rndr_kit::entity::<Upload>(ui.app().world(), "count").unwrap();
    assert_eq!(name(&mut ui, "count"), "3 files");
    ui.press("step").unwrap();
    ui.press("step").unwrap();
    assert_eq!(
        rndr_kit::entity::<Upload>(ui.app().world(), "count"),
        Some(before)
    );
    assert_eq!(name(&mut ui, "count"), "17 files");
    // Set in title type, it stands taller than the same figure in reading type.
    let world = ui.app().world();
    let tall = |path: &str| {
        let e = rndr_kit::entity::<Upload>(world, path).unwrap();
        world.get::<rndr_core::Rect>(e).unwrap().h
    };
    assert!(
        tall("count") > tall("plain"),
        "{} vs {}",
        tall("count"),
        tall("plain")
    );
    let tree = ui.tree();
    assert!(
        tree.contains("RollingNumber \"17 files\" role=Title"),
        "{tree}"
    );
}

#[test]
fn skeletons_take_the_size_they_are_given() {
    let ui = upload(false);
    let tree = ui.tree();
    assert!(
        tree.contains("title: Skeleton width=Px(180.0) height=20 @0,"),
        "{tree}"
    );
    // A line fills the column and is as tall as body text.
    assert!(tree.contains("line: Skeleton @0,"), "{tree}");
    assert!(tree.contains(" 400x14"), "{tree}");
}

#[test]
fn a_flat_skeleton_is_refused() {
    let ui = upload(true);
    assert!(
        ui.tree().contains("! broken: InvalidProps"),
        "{}",
        ui.tree()
    );
}
