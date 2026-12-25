//! `ImageZoom`: where it looks, the app's and the user's.

use rndr_kit::{view, Cx, Harness, ImageId, UiConsumer, View, ZoomPan};
use rndr_ui::ImageZoomHandle;

static PHOTO: &[u8] = include_bytes!("../../../examples/desktop/icons/window.png");

struct Viewer {
    view: ZoomPan,
    keep: bool,
    changes: usize,
    commits: Vec<ZoomPan>,
    texture: bool,
    other: u32,
}

#[derive(Clone)]
enum Act {
    Look(ZoomPan),
    Done(ZoomPan),
    Closer,
    Other,
}

impl UiConsumer for Viewer {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            height: Fill,
            bar: Row {
                closer: Button("Closer", on_press = Closer),
                other: Button("Other {self.other}", on_press = Other),
            },
            photo: ImageZoom(
                PHOTO,
                label = "Icon",
                view = self.view,
                on_change = Look,
                on_commit = Done,
            ),
            texture: if self.texture {
                ImageZoom(ImageId(7), label = "No size")
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Look(view) => {
                self.changes += 1;
                if self.keep {
                    self.view = view;
                }
            }
            Act::Done(view) => self.commits.push(view),
            Act::Closer => {
                self.view = ZoomPan {
                    zoom: 4.0,
                    center: [0.25, 0.25],
                }
            }
            Act::Other => self.other += 1,
        }
    }
}

fn viewer(keep: bool, texture: bool) -> Harness<Viewer> {
    let screen = Viewer {
        view: ZoomPan::FIT,
        keep,
        changes: 0,
        commits: Vec::new(),
        texture,
        other: 0,
    };
    let mut ui = Harness::build(screen, (480.0, 480.0), |_| {});
    ui.frame();
    ui
}

fn shown(ui: &mut Harness<Viewer>) -> ZoomPan {
    let world = ui.app().world();
    let root = rndr_kit::entity::<Viewer>(world, "photo").unwrap();
    ImageZoomHandle { root, image: root }.view(world).unwrap()
}

fn focus(ui: &mut Harness<Viewer>) {
    let root = rndr_kit::entity::<Viewer>(ui.app().world(), "photo").unwrap();
    assert!(rndr_core::request_focus(ui.app().world_mut(), root));
    ui.frame();
}

#[test]
fn keys_zoom_and_the_app_hears_each_finished_move() {
    let mut ui = viewer(true, false);
    focus(&mut ui);
    ui.key("+").unwrap();
    assert!(ui.screen().view.zoom > 1.0, "{:?}", ui.screen().view);
    assert_eq!(ui.screen().commits.len(), 1);
    assert!(ui.screen().changes >= 1);
    ui.key("0").unwrap();
    assert_eq!(ui.screen().view, ZoomPan::FIT);
    assert_eq!(ui.screen().commits.last(), Some(&ZoomPan::FIT));
}

#[test]
fn a_new_view_from_the_app_moves_it() {
    let mut ui = viewer(true, false);
    ui.press("bar/closer").unwrap();
    assert_eq!(shown(&mut ui).zoom, 4.0);
    assert_eq!(
        ui.screen().commits.len(),
        0,
        "the app's own view is not sent back"
    );
    assert!(
        ui.tree()
            .contains("ImageZoom \"Icon\" zoom=4 center=[0.25, 0.25] [on_change] [on_commit]"),
        "{}",
        ui.tree()
    );
}

#[test]
fn the_same_view_again_leaves_the_users_alone() {
    // The app hears moves but keeps its own view: the user's stays.
    let mut ui = viewer(false, false);
    focus(&mut ui);
    ui.key("+").unwrap();
    let zoomed = shown(&mut ui);
    assert!(zoomed.zoom > 1.0);
    ui.press("bar/other").unwrap();
    assert_eq!(shown(&mut ui), zoomed);
}

#[test]
fn a_texture_needs_its_size() {
    let ui = viewer(true, true);
    assert!(
        ui.tree().contains("! texture: InvalidProps"),
        "{}",
        ui.tree()
    );
}
