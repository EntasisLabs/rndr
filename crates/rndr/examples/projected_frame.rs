//! One UI frame, drawn as a yawed quad and written to a PNG.
//!
//! ```text
//! cargo run -p rndr --example projected_frame --features capture,parley -- \
//!   --output tilted.png
//! ```
//!
//! The capture is `Stage::SUPERSAMPLE` (2×) the stage size, so the texture is
//! finer than the quad it lands on. The stage is multisampled at
//! `Stage::DEFAULT_SAMPLES` (4) when the adapter can resolve `Rgba16Float`,
//! so the silhouette has fractional coverage. The PNG is premultiplied 8-bit
//! sRGB, top row first. `--width` and `--height` are the stage, default 960×540.

use std::path::PathBuf;
use std::time::Duration;

use rndr::glam::{Mat4, Vec3};
use rndr::sequence::{CaptureApp, FrameSequence, GpuFrameSink, SequenceError};
use rndr::stage::{Camera, ProjectedQuad, Stage};
use rndr::{
    set_parent, App, Chrome, Color, Entity, Exporter, FrameFormat, FrameTexture, Label, Layout,
    Radius, Shell, Size,
};

fn main() {
    if let Err(err) = run() {
        eprintln!("projected frame: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!("{}", usage());
        return Ok(());
    }
    let output = flag(&args, "--output")?.ok_or("--output is required")?;
    let stage_w = number(&args, "--width", 960u32)?;
    let stage_h = number(&args, "--height", 540u32)?;
    reject_unknown(&args)?;

    let stage = Stage::new(stage_w, stage_h).map_err(SequenceError::Export)?;
    let (width, height, scale) = stage.supersampled();
    let sequence = FrameSequence::new(24.0, width, height, scale)?
        .with_format(FrameFormat::Linear16)
        .with_max_substep(Duration::ZERO);
    let mut capture = CaptureApp::new(width, height, scale)?;
    capture.app.add_plugin(Shell);
    capture.app.add_plugin(Chrome);
    build(
        &mut capture.app,
        width as f32 / scale,
        height as f32 / scale,
    );
    let mut gpu = Exporter::new().map_err(SequenceError::Export)?;
    let camera = Camera::new(
        Camera::perspective(0.9, stage_w as f32 / stage_h as f32, 0.1, 20.0),
        Camera::look_at(Vec3::new(0.0, 0.35, 2.4), Vec3::ZERO, Vec3::Y),
    );
    let model = Mat4::from_rotation_y(0.55) * Mat4::from_scale(Vec3::new(1.7, 0.96, 1.0));
    let mut sink = Project {
        stage,
        camera,
        model,
        output,
    };
    sequence.render_textures(
        &mut capture,
        &mut gpu,
        1,
        &mut sink,
        |_index, _time, _app| {},
    )?;
    Ok(())
}

struct Project {
    stage: Stage,
    camera: Camera,
    model: Mat4,
    output: PathBuf,
}

impl GpuFrameSink for Project {
    fn write_gpu_frame(
        &mut self,
        _index: u64,
        _time: Duration,
        texture: &FrameTexture,
        exporter: &mut Exporter,
    ) -> Result<(), SequenceError> {
        let quad = ProjectedQuad::from_frame(self.model, texture);
        let frame = self
            .stage
            .project(exporter, &self.camera, &[quad])
            .map_err(SequenceError::Export)?;
        let image = self
            .stage
            .read(exporter, &frame)
            .map_err(SequenceError::Export)?;
        let png = rndr::encode_png(&image).map_err(SequenceError::Export)?;
        std::fs::write(&self.output, png).map_err(|_| SequenceError::OutputPath)?;
        Ok(())
    }
}

fn build(app: &mut App, width: f32, height: f32) {
    let root = app.world_mut().spawn((
        Layout {
            width: Size::Px(width),
            height: Size::Px(height),
            padding: 48.0,
            gap: 20.0,
            ..Layout::column()
        },
        Color::rgb(0.96, 0.96, 0.97),
    ));
    spawn(
        app,
        root,
        Layout {
            width: Size::Px(width - 96.0),
            height: Size::Px(36.0),
            ..Layout::row()
        },
        Label::new("Notes").with_color(Color::rgb(0.12, 0.13, 0.16)),
    );
    let card = app.world_mut().spawn((
        Layout {
            width: Size::Px(width - 96.0),
            height: Size::Px(120.0),
            padding: 28.0,
            ..Layout::row()
        },
        Color::rgb(0.18, 0.42, 0.86),
        Label::new("Today").with_color(Color::rgb(1.0, 1.0, 1.0)),
        Radius(16.0),
    ));
    set_parent(app.world_mut(), card, root);
}

fn spawn(app: &mut App, parent: Entity, layout: Layout, label: Label) -> Entity {
    let entity = app.world_mut().spawn((layout, label));
    set_parent(app.world_mut(), entity, parent);
    entity
}

fn usage() -> &'static str {
    "\
projected_frame writes one tilted UI frame.\n\
\n\
  --output PATH        PNG path (required)\n\
  --width PIXELS       stage width, default 960\n\
  --height PIXELS      stage height, default 540\n\
\n\
The capture is twice the stage on each side."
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

fn reject_unknown(args: &[String]) -> Result<(), String> {
    let known = ["--output", "--width", "--height"];
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if !known.contains(&arg.as_str()) {
            return Err(format!("unknown option {arg}"));
        }
        index += 2;
    }
    Ok(())
}
