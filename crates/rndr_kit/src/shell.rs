//! A whole app in one call: a window, or a headless run for tools and agents.

use std::sync::Arc;

use rndr_core::{App, LogicalSize, TextEngine, WindowConfig};
use rndr_render::{encode_png, Exporter, ParleyText};

use crate::harness::Harness;
use crate::surface;
use crate::tree::UiConsumer;

const USAGE: &str = "\
usage: APP [--tree] [--script FILE|-] [--snap FILE.png]

  (nothing)        open the window
  --tree           print what is on screen, with each node's path and place
  --script FILE    run commands from FILE, or stdin for `-`, without a window:
                     press PATH         click a button or checkbox
                     type PATH TEXT     focus a field and type
                     key COMBO          enter, escape, tab, shift+tab, left, ctrl+a, ...
                     drag PATH X,Y ...  drag on a canvas or slider, in points from its top left
                     wait MS            let time pass
                     tree               print what is on screen
                     expect PATH [TEXT] fail unless PATH is there and shows TEXT
                     gone PATH          fail if PATH is there
                     snap FILE.png      draw the screen to a PNG
  --snap FILE.png  draw the screen to a PNG at 2x, after any script

Paths are field names and row keys joined by `/`, as --tree shows them.
A failed command prints where and why and exits with status 1.
";

/// Run `screen` as an app with default settings. See [`Shell`].
pub fn run<C>(screen: C)
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    Shell::new(screen).run();
}

/// A window around one screen, with the theme, fonts and accessibility set up.
///
/// The same binary is also a headless tool, so a person or an agent can see
/// and drive the screen without opening it: `--tree`, `--script` and
/// `--snap` (run with `--help` to see them). They are laid out at the
/// window's size with the window's fonts, on a clock that moves 16 ms a
/// frame, so every run prints the same thing.
///
/// ```no_run
/// # use rndr_kit::{view, Shell, UiConsumer, View};
/// # #[derive(Default)] struct Todos;
/// # impl UiConsumer for Todos {
/// #     type Action = ();
/// #     #[view] fn view(&self) -> View<()> { Text("hi") }
/// #     fn handle(&mut self, (): ()) {}
/// # }
/// Shell::new(Todos::default()).title("Todos").size(420.0, 360.0).run();
/// ```
pub struct Shell<C> {
    screen: C,
    title: String,
    size: (f32, f32),
    setup: Vec<Setup>,
}

type Setup = Box<dyn FnOnce(&mut App)>;

impl<C> Shell<C>
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    /// An 800 by 600 window titled after the screen's type.
    pub fn new(screen: C) -> Self {
        let name = std::any::type_name::<C>();
        let title = name.rsplit("::").next().unwrap_or(name).to_owned();
        Self {
            screen,
            title,
            size: (800.0, 600.0),
            setup: Vec::new(),
        }
    }

    /// The window title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// The window's size in logical points.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    /// Change the app once the screen is mounted, such as to register a GPU
    /// effect, add a system or set the theme. Headless runs do it too.
    pub fn setup(mut self, setup: impl FnOnce(&mut App) + 'static) -> Self {
        self.setup.push(Box::new(setup));
        self
    }

    /// Open the window, or do what the command line asks. Returns when the
    /// window closes. A headless run that fails exits with status 1.
    pub fn run(self) {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match parse(&args) {
            Ok(Mode::Window) => self.window(),
            Ok(Mode::Help) => print!("{USAGE}"),
            Ok(Mode::Headless(plan)) => {
                if let Err(error) = self.headless(&plan) {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("{error}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }

    fn window(self) {
        let (width, height) = self.size;
        let mut app = rndr_core::App::new();
        app.add_plugin(rndr_ui::UiPlugin);
        // Or nothing would show that the pointer is on it before the next click.
        app.world_mut()
            .insert_resource(rndr_core::MotionWatch { active: true });
        let world = app.world_mut();
        rndr_ui::apply_theme_bridge(world, rndr_ui::UiTheme::default());
        world.insert_resource(fonts());
        world.insert_resource(WindowConfig {
            title: self.title,
            size: LogicalSize::new(width, height),
            ..WindowConfig::default()
        });
        let root = world.spawn((rndr_core::Layout {
            width: rndr_core::Size::Fill,
            height: rndr_core::Size::Fill,
            ..rndr_core::Layout::column()
        },));
        surface::mount(&mut app, root, self.screen);
        for setup in self.setup {
            setup(&mut app);
        }
        rndr_render::run(app);
    }

    fn headless(self, plan: &Plan) -> Result<(), Box<dyn std::error::Error>> {
        let mut ui = Harness::build(self.screen, self.size, |world| {
            world.insert_resource(fonts());
        });
        for setup in self.setup {
            setup(ui.app());
        }
        ui.frame();
        if plan.tree {
            print!("{}", ui.tree());
        }
        if let Some(source) = &plan.script {
            let script = match source.as_str() {
                "-" => std::io::read_to_string(std::io::stdin())?,
                file => std::fs::read_to_string(file)
                    .map_err(|e| format!("can't read script `{file}`: {e}"))?,
            };
            let printed = ui.run_with(&script, &mut |ui, path| snap(ui, path))?;
            print!("{printed}");
        }
        if let Some(path) = &plan.snap {
            snap(&mut ui, path)?;
        }
        Ok(())
    }
}

fn fonts() -> Arc<dyn TextEngine> {
    Arc::new(ParleyText::bundled())
}

/// Draw the screen to a PNG at twice its size.
fn snap<C>(ui: &mut Harness<C>, path: &str) -> Result<(), String>
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    if path.is_empty() {
        return Err("write `snap FILE.png`".into());
    }
    let (width, height) = ui.size();
    let app = ui.app();
    let frame = rndr_paint::frame(app);
    let image = Exporter::new()
        .and_then(|mut gpu| {
            gpu.render_frame(
                Some(app.world()),
                &frame,
                (width * 2.0) as u32,
                (height * 2.0) as u32,
                2.0,
            )
        })
        .map_err(|e| format!("can't draw: {e}"))?;
    let png = encode_png(&image).map_err(|e| format!("can't encode: {e}"))?;
    std::fs::write(path, png).map_err(|e| format!("can't write `{path}`: {e}"))
}

#[derive(Debug, PartialEq)]
enum Mode {
    Window,
    Help,
    Headless(Plan),
}

#[derive(Debug, Default, PartialEq)]
struct Plan {
    tree: bool,
    script: Option<String>,
    snap: Option<String>,
}

fn parse(args: &[String]) -> Result<Mode, String> {
    let mut plan = Plan::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .cloned()
                .ok_or_else(|| format!("`{name}` needs a value"))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(Mode::Help),
            "--tree" => plan.tree = true,
            "--script" => plan.script = Some(value("--script")?),
            "--snap" => plan.snap = Some(value("--snap")?),
            // Window toolkits and test runners pass their own flags.
            other if !other.starts_with("--") => {}
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    if plan == Plan::default() {
        Ok(Mode::Window)
    } else {
        Ok(Mode::Headless(plan))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_choose_the_mode() {
        assert_eq!(parse(&args(&[])), Ok(Mode::Window));
        assert_eq!(parse(&args(&["--help"])), Ok(Mode::Help));
        let plan = Plan {
            tree: true,
            script: Some("-".into()),
            snap: Some("a.png".into()),
        };
        let all = args(&["--tree", "--script", "-", "--snap", "a.png"]);
        assert_eq!(parse(&all), Ok(Mode::Headless(plan)));
        assert!(parse(&args(&["--snap"]))
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse(&args(&["--treee"]))
            .unwrap_err()
            .contains("unknown option"));
    }
}
