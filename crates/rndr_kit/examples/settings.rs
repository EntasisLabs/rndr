//! Switches, a slider and a scrolling log. Run with `--help` to drive it
//! without a window.
use rndr_kit::{view, Shell, UiConsumer, View};

#[derive(Default)]
struct Settings {
    sync: bool,
    sounds: bool,
    volume: f64,
    log: Vec<(u32, String)>,
}

#[derive(Clone)]
enum Act {
    Sync(bool),
    Sounds(bool),
    Volume(f64),
}

impl UiConsumer for Settings {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 12,
            padding: 24,
            height: Fill,
            title: Text("Settings", role = Title),
            sync: Switch(
                "Sync over Wi-Fi only",
                checked = self.sync,
                on_change = Sync,
            ),
            sounds: Switch("Play sounds", checked = self.sounds, on_change = Sounds),
            volume: Slider(
                "Volume",
                value = self.volume,
                step = 5,
                enabled = self.sounds,
                on_change = Volume,
            ),
            heading: Text("Changes", role = Secondary),
            log: Scroll {
                gap: 4,
                lines: for (n, line) in &self.log {
                    Text(line, key = *n)
                },
            },
        }
    }

    fn handle(&mut self, action: Act) {
        let line = match action {
            Act::Sync(on) => {
                self.sync = on;
                format!("Sync on Wi-Fi only: {on}")
            }
            Act::Sounds(on) => {
                self.sounds = on;
                format!("Sounds: {on}")
            }
            Act::Volume(level) => {
                self.volume = level;
                format!("Volume: {level}")
            }
        };
        let n = self.log.len() as u32;
        self.log.insert(0, (n, line));
    }
}

fn main() {
    Shell::new(Settings::default())
        .title("Settings")
        .size(420.0, 420.0)
        .run();
}
