//! A whole app in one call: a window, or a headless run for tools and agents.

use std::sync::Arc;

use rndr_core::{App, LogicalSize, Schedule, SystemAppearance, TextEngine, WindowConfig};
use rndr_render::{encode_png, ExportError, Exporter, ParleyText};

use crate::appearance::{self, Appearance};
use crate::harness::Harness;
use crate::mount::ImageLoader;
use crate::surface;
use crate::tree::UiConsumer;

const USAGE: &str = "\
usage: APP [--tree] [--script FILE|-] [--snap FILE.png] [--dark]

  (nothing)        open the window
  --tree           print what is on screen, with each node's path and place
  --script FILE    run commands from FILE, or stdin for `-`, without a window:
                     press PATH         click a button or checkbox, or pick a menu item
                     rightclick PATH    right-click, opening a context menu
                     point PATH         rest the pointer on PATH (point away)
                     drop PATH FILE ..  drag files from the desktop onto PATH
                     hover PATH FILE ..  drag them over it (hover off)
                     drag PATH before|after|into PATH
                                        drag a list row or tree node
                     drag PATH left|right|above|below PATH
                                        drag a document's tab onto a pane's edge
                     drag PATH X,Y ...  drag on a canvas or slider, in points from its top left
                     type PATH TEXT     focus a field and type
                     key COMBO          enter, escape, tab, shift+tab, left, mod+s, ...
                     hold COMBO         keep a key down, as in a game (release COMBO)
                     wait MS            let time pass
                     settle             until background work is done
                     file PATH          answer an open or save dialog (file cancel)
                     clipboard TEXT     put text on the clipboard
                     tree               print what is on screen
                     expect PATH [TEXT] fail unless PATH is there and shows TEXT
                                        (expect focus PATH, expect clipboard TEXT)
                     gone PATH          fail if PATH is there
                     snap FILE.png      draw the screen to a PNG
  --snap FILE.png  draw the screen to a PNG at 2x, after any script
  --dark           run as on a desktop that prefers dark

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
/// # use rndr_kit::{view, Cx, Shell, UiConsumer, View};
/// # #[derive(Default)] struct Todos;
/// # impl UiConsumer for Todos {
/// #     type Action = ();
/// #     #[view] fn view(&self) -> View<()> { Text("hi") }
/// #     fn handle(&mut self, (): (), _: &mut Cx<Self>) {}
/// # }
/// Shell::new(Todos::default()).title("Todos").size(420.0, 360.0).run();
/// ```
pub struct Shell<C> {
    screen: C,
    title: String,
    size: (f32, f32),
    min_size: Option<(f32, f32)>,
    appearance: Appearance,
    setup: Vec<Setup>,
}

type Setup = Box<dyn FnOnce(&mut App)>;

impl<C> Shell<C>
where
    C: UiConsumer + 'static,
    C::Action: Clone + 'static,
{
    /// An 800 by 600 window titled after the screen's type, light or dark
    /// as the desktop prefers.
    pub fn new(screen: C) -> Self {
        let name = std::any::type_name::<C>();
        let title = name.rsplit("::").next().unwrap_or(name).to_owned();
        Self {
            screen,
            title,
            size: (800.0, 600.0),
            min_size: None,
            appearance: Appearance::System,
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

    /// The smallest the user can make the window, in logical points.
    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some((width, height));
        self
    }

    /// Light, dark, or what the desktop prefers, which is the default and
    /// follows the desktop when it changes. A headless run has no desktop:
    /// `--dark` stands in for one that prefers dark.
    pub fn appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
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
        let world = app.world_mut();
        // Or nothing would show that the pointer is on it before the next click.
        world.insert_resource(rndr_core::MotionWatch { active: true });
        rndr_ui::apply_theme_bridge(world, rndr_ui::UiTheme::default());
        world.insert_resource(fonts());
        load_images(&mut app);
        let world = app.world_mut();
        world.insert_resource(WindowConfig {
            title: self.title,
            size: LogicalSize::new(width, height),
            min_size: self.min_size.map(|(w, h)| LogicalSize::new(w, h)),
            ..WindowConfig::default()
        });
        appearance::install(&mut app, self.appearance);
        let world = app.world_mut();
        let root = surface::window_root(world);
        surface::mount(&mut app, root, self.screen);
        for setup in self.setup {
            setup(&mut app);
        }
        rndr_render::run(app);
    }

    fn headless(self, plan: &Plan) -> Result<(), Box<dyn std::error::Error>> {
        let mut ui = Harness::build(self.screen, self.size, |world| {
            world.insert_resource(fonts());
            world.insert_local(ImageLoader(decode_now));
            if plan.dark {
                let dark = SystemAppearance {
                    dark: Some(true),
                    ..SystemAppearance::default()
                };
                rndr_core::publish_system_appearance(world, dark);
            }
        });
        ui.appearance(self.appearance);
        for setup in self.setup {
            setup(ui.app());
        }
        ui.frame();
        if plan.tree {
            print!("{}", ui.tree());
        }
        let mut gpu = None;
        if let Some(source) = &plan.script {
            let script = match source.as_str() {
                "-" => std::io::read_to_string(std::io::stdin())?,
                file => std::fs::read_to_string(file)
                    .map_err(|e| format!("can't read script `{file}`: {e}"))?,
            };
            let printed = ui.run_with(&script, &mut |ui, path| snap(ui, &mut gpu, path))?;
            print!("{printed}");
        }
        if let Some(path) = &plan.snap {
            snap(&mut ui, &mut gpu, path)?;
        }
        Ok(())
    }
}

/// Off the UI thread; the picture shows a frame or so later.
/// Images that are on the screen before the window runs.
#[derive(Default)]
struct Early(Vec<(u64, Vec<u8>)>);

/// Have the images of a window decoded beside it. Those of the first screen wait until it
/// starts, as it brings its own background executor and drops what the one before had to do.
fn load_images(app: &mut App) {
    let world = app.world_mut();
    world.insert_local(Early::default());
    world.insert_local(ImageLoader(|world, id, bytes| {
        if let Some(early) = world.local_mut::<Early>() {
            early.0.push((id, bytes.to_vec()));
        }
    }));
    app.add_system_front(Schedule::Startup, |world| {
        world.insert_local(ImageLoader(decode_later));
        let early = world.local_mut::<Early>().map(std::mem::take);
        for (id, bytes) in early.unwrap_or_default().0 {
            rndr_render::load_image(world, id, bytes);
        }
    });
}

fn decode_later(world: &mut rndr_core::World, id: u64, bytes: &[u8]) {
    rndr_render::load_image(world, id, bytes.to_vec());
}

/// Before the next draw, so a snapshot has it. Bad bytes draw nothing.
fn decode_now(world: &mut rndr_core::World, id: u64, bytes: &[u8]) {
    if let Ok(raster) = rndr_render::decode(bytes) {
        let _ = rndr_render::load_rgba(world, id, raster.width, raster.height, raster.rgba);
    }
}

fn fonts() -> Arc<dyn TextEngine> {
    Arc::new(ParleyText::bundled())
}

/// Draw the screen to a PNG at twice its size. All pictures of a run are drawn by one
/// `gpu`: an effect keeps what it made on it.
fn snap<C>(ui: &mut Harness<C>, gpu: &mut Option<Exporter>, path: &str) -> Result<(), String>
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
    let cannot = |e: ExportError| format!("can't draw: {e}");
    let gpu = match gpu {
        Some(gpu) => gpu,
        None => gpu.insert(Exporter::new().map_err(cannot)?),
    };
    let image = gpu
        .render_frame(
            Some(app.world()),
            &frame,
            (width * 2.0) as u32,
            (height * 2.0) as u32,
            2.0,
        )
        .map_err(cannot)?;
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
    dark: bool,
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
            "--dark" => plan.dark = true,
            // Window toolkits and test runners pass their own flags.
            other if !other.starts_with("--") => {}
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    // `--dark` only changes a headless run.
    if !plan.tree && plan.script.is_none() && plan.snap.is_none() {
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
    fn an_image_on_the_first_screen_of_a_window_is_loaded() {
        use rndr_core::InlineExecutor;
        use rndr_render::DecodedImage;

        let mut app = App::new();
        load_images(&mut app);
        let dot = rndr_render::RgbaImage {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        };
        // As the first screen does, before the window is there.
        let load = *app.world().local::<ImageLoader>().unwrap();
        (load.0)(app.world_mut(), 7, &encode_png(&dot).unwrap());
        app.set_executor(Arc::new(InlineExecutor::new(None)));
        let came = (0..5).any(|_| {
            app.update();
            let images = rndr_core::events::<DecodedImage>(app.world());
            images.iter().any(|image| image.id == 7)
        });
        assert!(came);
    }

    #[test]
    fn options_choose_the_mode() {
        assert_eq!(parse(&args(&[])), Ok(Mode::Window));
        assert_eq!(parse(&args(&["--help"])), Ok(Mode::Help));
        assert_eq!(parse(&args(&["--dark"])), Ok(Mode::Window));
        let plan = Plan {
            tree: true,
            script: Some("-".into()),
            snap: Some("a.png".into()),
            dark: true,
        };
        let all = args(&["--tree", "--script", "-", "--snap", "a.png", "--dark"]);
        assert_eq!(parse(&all), Ok(Mode::Headless(plan)));
        assert!(parse(&args(&["--snap"]))
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse(&args(&["--treee"]))
            .unwrap_err()
            .contains("unknown option"));
    }
}
