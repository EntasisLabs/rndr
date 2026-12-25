//! An image viewer: drag to pan, Ctrl/⌘ and the wheel or a pinch to zoom,
//! double-click to go closer, or use the buttons. The readout follows the
//! view as it moves. Run with `--help` to drive it without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View, ZoomPan};

static PHOTO: &[u8] = include_bytes!("../../../docs/images/effects.png");

struct Viewer {
    view: ZoomPan,
}

#[derive(Clone)]
enum Act {
    Look(ZoomPan),
    Zoom(f32),
}

impl UiConsumer for Viewer {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let percent = (self.view.zoom * 100.0).round();
        Column {
            height: Fill,
            bar: Row {
                gap: 8,
                padding: 12,
                align: Center,
                whole: Button("Whole", on_press = Zoom(1.0)),
                twice: Button("2×", on_press = Zoom(2.0)),
                four: Button("4×", on_press = Zoom(4.0)),
                push: Spacer,
                readout: Text("{percent}%", role = Secondary),
            },
            photo: ImageZoom(
                PHOTO,
                label = "Effects gallery",
                view = self.view,
                radius = 8,
                on_change = Look,
            ),
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        match action {
            Act::Look(view) => self.view = view,
            // Closer about the middle of what is shown now.
            Act::Zoom(zoom) => {
                self.view = ZoomPan {
                    zoom,
                    center: if zoom == 1.0 {
                        [0.5, 0.5]
                    } else {
                        self.view.center
                    },
                }
            }
        }
    }
}

fn main() {
    let viewer = Viewer { view: ZoomPan::FIT };
    Shell::new(viewer).title("Viewer").size(720.0, 520.0).run();
}
