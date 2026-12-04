//! A text field, a moving card, and a scrolling list, recorded from a manual clock.
//!
//! ```text
//! cargo run -p rndr --example frame_sequence --features capture,parley -- \
//!   --dir frames --mp4 clip.mp4
//! ```
//!
//! Defaults are 3840×2160 physical pixels, scale 2 (1920×1080 points), 24 fps,
//! and 72 frames. `--reduced-motion` publishes reduced motion, which keeps the
//! caret shown and jumps the card's offset. Text is the bundled Inter face
//! when `parley` is enabled.
//!
//! Browser, media, and terminal views are not in this scene. They follow wall
//! time and are not deterministic under capture.

use std::path::PathBuf;
use std::time::Duration;

use rndr::motion::{self, Prop, ScrollPhysics, Spring};
use rndr::sequence::{
    CaptureApp, FfmpegPipe, FrameSequence, FrameSink, PngSequence, SequenceError,
};
use rndr::{
    publish_system_appearance, set_parent, App, Chrome, Color, Entity, Exporter, Focusable, Input,
    KeyEvent, Label, Layout, Modifiers, Platform, Pointer, Radius, Rect, RgbaImage, Scroll, Shell,
    Size, SystemAppearance, TextField, World,
};

const HELLO: &str = "Hello";

struct Demo {
    field: Entity,
    card: Entity,
    list: Entity,
}

struct Script {
    clicked: bool,
    release: bool,
    typed: usize,
    moved: bool,
    drag: Option<[f32; 2]>,
    released_drag: bool,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("frame sequence: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!("{}", usage());
        return Ok(());
    }
    let dir = flag(&args, "--dir")?;
    let mp4 = flag(&args, "--mp4")?;
    let width = number(&args, "--width", 3840u32)?;
    let height = number(&args, "--height", 2160u32)?;
    let scale = float(&args, "--scale", 2.0f32)?;
    let fps = float(&args, "--fps", 24.0f64)?;
    let frames = number(&args, "--frames", 72u64)?;
    let reduced = args.iter().any(|arg| arg == "--reduced-motion");
    reject_unknown(&args)?;
    if dir.is_none() && mp4.is_none() {
        eprintln!("{}", usage());
        std::process::exit(2);
    }

    let sequence = FrameSequence::new(fps, width, height, scale)?;
    let mut capture = CaptureApp::new(width, height, scale)?;
    capture.app.add_plugin(Shell);
    capture.app.add_plugin(Chrome);
    build(
        &mut capture.app,
        width as f32 / scale,
        height as f32 / scale,
    );
    if reduced {
        publish_system_appearance(
            capture.app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
    }
    let mut gpu = Exporter::new().map_err(SequenceError::Export)?;
    let mut script = Script {
        clicked: false,
        release: false,
        typed: 0,
        moved: false,
        drag: None,
        released_drag: false,
    };
    let step = Duration::from_secs_f64(1.0 / fps);
    let drive = |index, time, app: &mut App| script_frame(index, time, step, app, &mut script);
    match (dir, mp4) {
        (Some(dir), Some(mp4)) => {
            let mut sink = Both(
                PngSequence::new(dir, "frame_{index:06}.png")?,
                FfmpegPipe::new(mp4, width, height, fps)?,
            );
            sequence.render(&mut capture, &mut gpu, frames, &mut sink, drive)?;
        }
        (Some(dir), None) => {
            let mut sink = PngSequence::new(dir, "frame_{index:06}.png")?;
            sequence.render(&mut capture, &mut gpu, frames, &mut sink, drive)?;
        }
        (None, Some(mp4)) => {
            let mut sink = FfmpegPipe::new(mp4, width, height, fps)?;
            sequence.render(&mut capture, &mut gpu, frames, &mut sink, drive)?;
        }
        (None, None) => unreachable!(),
    }
    Ok(())
}

fn script_frame(index: u64, time: Duration, step: Duration, app: &mut App, script: &mut Script) {
    let _ = index;
    let demo = {
        let demo = app.world().resource::<Demo>().unwrap();
        Demo {
            field: demo.field,
            card: demo.card,
            list: demo.list,
        }
    };
    let seconds = time.as_secs_f64();
    if !script.clicked && seconds > 0.0 {
        if let Some(pos) = center(app.world(), demo.field) {
            set_pointer(app, pos, true, true);
            script.clicked = true;
            script.release = true;
            return;
        }
    }
    if script.release {
        let pos = app.world().resource::<Input>().unwrap().pointer.position;
        set_pointer(app, pos, false, false);
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .released = true;
        script.release = false;
    }
    let due = if seconds < 0.16 {
        0
    } else {
        ((seconds - 0.16) / 0.10).floor() as usize + 1
    };
    if script.typed < due.min(HELLO.len()) {
        let ch = HELLO[script.typed..].chars().next().unwrap();
        app.world_mut().resource_mut::<Input>().unwrap().push_key(
            KeyEvent::character(ch, Modifiers::default()),
            Platform::host(),
        );
        script.typed += 1;
    }
    if !script.moved && seconds >= 0.55 {
        motion::animate(
            app.world_mut(),
            demo.card,
            Prop::Opacity,
            1.0,
            Spring::SMOOTH,
        );
        motion::animate(app.world_mut(), demo.card, Prop::Y, 0.0, Spring::SMOOTH);
        script.moved = true;
    }
    if (1.30..1.90).contains(&seconds) {
        if let Some(origin) = center(app.world(), demo.list) {
            let start = *script.drag.get_or_insert(origin);
            let progress = ((seconds - 1.30) / 0.60) as f32;
            let pos = [start[0], start[1] - 220.0 * progress];
            let pressed = (seconds - 1.30) < step.as_secs_f64();
            set_pointer(app, pos, true, pressed);
        }
    } else if script.drag.is_some() && !script.released_drag {
        let pos = app.world().resource::<Input>().unwrap().pointer.position;
        set_pointer(app, pos, false, false);
        app.world_mut()
            .resource_mut::<Input>()
            .unwrap()
            .pointer
            .released = true;
        script.released_drag = true;
    }
}

fn set_pointer(app: &mut App, position: [f32; 2], down: bool, pressed: bool) {
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .set_pointer(Pointer {
            position,
            pressed,
            down,
            press_at: pressed.then_some(position),
            ..Pointer::default()
        });
}

fn center(world: &World, entity: Entity) -> Option<[f32; 2]> {
    world
        .get::<Rect>(entity)
        .map(|rect| [rect.x + rect.w * 0.5, rect.y + rect.h * 0.5])
}

fn build(app: &mut App, width: f32, height: f32) {
    let ink = Color::rgb(0.12, 0.13, 0.16);
    let root = app.world_mut().spawn((
        Layout {
            width: Size::Px(width),
            height: Size::Px(height),
            padding: 72.0,
            gap: 28.0,
            ..Layout::column()
        },
        Color::rgb(0.96, 0.96, 0.97),
    ));
    spawn(
        app,
        root,
        Layout {
            width: Size::Px(640.0),
            height: Size::Px(40.0),
            ..Layout::row()
        },
        Label::new("Notes").with_color(ink),
    );
    let field = app.world_mut().spawn((
        Layout {
            width: Size::Px(640.0),
            height: Size::Px(56.0),
            padding: 16.0,
            ..Layout::row()
        },
        Color::rgb(1.0, 1.0, 1.0),
        Label::new("").with_color(ink),
        TextField,
        Focusable,
        Radius(10.0),
    ));
    set_parent(app.world_mut(), field, root);
    let card = app.world_mut().spawn((
        Layout {
            width: Size::Px(640.0),
            height: Size::Px(96.0),
            padding: 24.0,
            ..Layout::row()
        },
        Color::rgb(0.18, 0.42, 0.86),
        Label::new("Today").with_color(Color::rgb(1.0, 1.0, 1.0)),
        Radius(16.0),
    ));
    set_parent(app.world_mut(), card, root);
    motion::set(app.world_mut(), card, Prop::Opacity, 0.0);
    motion::set(app.world_mut(), card, Prop::Y, 36.0);
    let list = app.world_mut().spawn((
        Layout {
            width: Size::Px(640.0),
            height: Size::Px(420.0),
            gap: 8.0,
            padding: 8.0,
            ..Layout::column()
        },
        Scroll::default(),
        ScrollPhysics::default(),
        Color::rgb(0.90, 0.91, 0.93),
        Radius(12.0),
    ));
    set_parent(app.world_mut(), list, root);
    for index in 1..=18 {
        let shade = if index % 2 == 0 { 0.97 } else { 1.0 };
        let row = app.world_mut().spawn((
            Layout {
                width: Size::Px(624.0),
                height: Size::Px(48.0),
                padding: 12.0,
                ..Layout::row()
            },
            Color::rgb(shade, shade, shade),
            Label::new(format!("Row {index:02}")).with_color(ink),
            Radius(8.0),
        ));
        set_parent(app.world_mut(), row, list);
    }
    app.world_mut().insert_resource(Demo { field, card, list });
}

fn spawn(app: &mut App, parent: Entity, layout: Layout, label: Label) -> Entity {
    let entity = app.world_mut().spawn((layout, label));
    set_parent(app.world_mut(), entity, parent);
    entity
}

struct Both(PngSequence, FfmpegPipe);

impl FrameSink for Both {
    fn write_frame(
        &mut self,
        index: u64,
        time: Duration,
        image: &RgbaImage,
    ) -> Result<(), SequenceError> {
        self.0.write_frame(index, time, image)?;
        self.1.write_frame(index, time, image)?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), SequenceError> {
        self.0.finish()?;
        self.1.finish()?;
        Ok(())
    }
}

fn usage() -> &'static str {
    "\
frame_sequence writes a headless UI recording.\n\
\n\
  --dir DIR            PNG sequence (frame_000000.png, ...)\n\
  --mp4 PATH           movie via ffmpeg on PATH\n\
  --width PIXELS       default 3840\n\
  --height PIXELS      default 2160\n\
  --scale FACTOR       physical pixels per point, default 2\n\
  --fps N              default 24\n\
  --frames N           default 72\n\
  --reduced-motion     solid caret, jumped offset\n\
\n\
One of --dir or --mp4 is required."
}

fn flag(args: &[String], name: &str) -> Result<Option<PathBuf>, String> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(None);
    };
    let value = args
        .get(index + 1)
        .filter(|value| !value.starts_with("--"))
        .ok_or_else(|| format!("{name} needs a path"))?;
    Ok(Some(PathBuf::from(value)))
}

fn number<T>(args: &[String], name: &str, default: T) -> Result<T, String>
where
    T: std::str::FromStr + Copy,
{
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(default);
    };
    args.get(index + 1)
        .ok_or_else(|| format!("{name} needs a number"))?
        .parse()
        .map_err(|_| format!("{name} is not an integer"))
}

fn float<T>(args: &[String], name: &str, default: T) -> Result<T, String>
where
    T: std::str::FromStr + Copy,
{
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(default);
    };
    args.get(index + 1)
        .ok_or_else(|| format!("{name} needs a number"))?
        .parse()
        .map_err(|_| format!("{name} is not a number"))
}

fn reject_unknown(args: &[String]) -> Result<(), String> {
    let known = [
        "--dir",
        "--mp4",
        "--width",
        "--height",
        "--scale",
        "--fps",
        "--frames",
        "--reduced-motion",
    ];
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if !known.contains(&arg.as_str()) {
            return Err(format!("unknown option {arg}"));
        }
        if *arg != "--reduced-motion" {
            index += 1;
        }
        index += 1;
    }
    Ok(())
}
