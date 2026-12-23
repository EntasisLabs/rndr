//! Switches, a slider, a select, radios, a segmented control, progress, an
//! image and a scrolling log. Run with `--help` to drive it
//! without a window.
use rndr_kit::{view, Cx, Shell, UiConsumer, View};

static ICON: &[u8] = include_bytes!("../../../examples/desktop/icons/window.png");

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Theme {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Default)]
struct Settings {
    theme: Theme,
    sync: bool,
    sounds: bool,
    volume: f64,
    quality: u8,
    updates: &'static str,
    log: Vec<(u32, String)>,
}

#[derive(Clone)]
enum Act {
    Theme(Theme),
    Sync(bool),
    Sounds(bool),
    Volume(f64),
    Quality(u8),
    Updates(&'static str),
}

impl UiConsumer for Settings {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            gap: 12,
            padding: 24,
            height: Fill,
            title: Row {
                align: Center,
                gap: 12,
                icon: Image(
                    ICON,
                    width = 32,
                    height = 32,
                    radius = 8,
                    label = "App icon",
                ),
                text: Text("Settings", role = Title),
                push: Spacer,
                theme: Select(
                    "Theme",
                    options = [
                        (Theme::Light, "Light"),
                        (Theme::Dark, "Dark"),
                        (Theme::System, "System"),
                    ],
                    selected = self.theme,
                    on_change = Theme,
                ),
            },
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
            quality_heading: Text("Quality"),
            quality: Segmented(
                "Quality",
                options = [(0, "Low"), (1, "Medium"), (2, "High")],
                selected = self.quality,
                on_change = Quality,
            ),
            updates: Radio(
                "Updates",
                options = [
                    ("auto", "Install automatically"),
                    ("ask", "Ask first"),
                    ("off", "Never"),
                ],
                selected = self.updates,
                on_change = Updates,
            ),
            syncing: if self.sync {
                Progress("Syncing", value = self.volume / 100.0)
            },
            line: Divider,
            heading: Text("Changes", role = Secondary),
            log: Scroll {
                gap: 4,
                lines: for (n, line) in &self.log {
                    Text(line, key = *n)
                },
            },
        }
    }

    fn handle(&mut self, action: Act, _: &mut Cx<Self>) {
        let line = match action {
            Act::Theme(theme) => {
                self.theme = theme;
                format!("Theme: {theme:?}")
            }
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
            Act::Quality(q) => {
                self.quality = q;
                format!("Quality: {q}")
            }
            Act::Updates(u) => {
                self.updates = u;
                format!("Updates: {u}")
            }
        };
        let n = self.log.len() as u32;
        self.log.insert(0, (n, line));
    }
}

fn main() {
    Shell::new(Settings::default())
        .title("Settings")
        .size(420.0, 600.0)
        .run();
}
