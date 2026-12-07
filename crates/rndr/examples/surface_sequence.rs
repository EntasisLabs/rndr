//! Tilt and rack focus from a `ProjectedSurface`, written as a PNG or an MP4.
//!
//! ```text
//! cargo run -p rndr --example surface_sequence --features capture,parley -- \
//!   --still card.png --mp4 card.mp4 --frames 24 --fps 24
//! ```
//!
//! The card is the same UI `lens_sequence` paints. Here that subtree is one
//! entity with a `ProjectedSurface`: the component holds the camera, the quad
//! model, and the post chain. Each frame yaws the quad and racks focus from
//! the card to the edge that swings toward the camera. The chain matches
//! `lens_sequence`. The stage is 640×360 and the capture is
//! `Stage::SUPERSAMPLE` (2×). `--still` writes the middle frame. There is no
//! audio.
//!
//! `projected::tests::ecs_matches_the_manual_stage_and_post_chain` is the
//! comparison against a hand-built `Stage` and `PostChain`.

use std::path::PathBuf;
use std::time::Duration;

use rndr::glam::{Mat4, Vec3, Vec4};
use rndr::post::{Bloom, DepthOfField, PostConfig, SubpixelMask, SubpixelPattern, Tonemap};
use rndr::projected::{ProjectedSurface, ProjectedSurfacePlugin};
use rndr::sequence::{CaptureApp, FfmpegPipe, FrameSequence, FrameSink, SequenceError};
use rndr::stage::{Camera, Lens, Stage};
use rndr::{set_parent, App, Chrome, Color, Entity, Label, Layout, Radius, Shell, Size};

const FOV: f32 = 0.7;

fn main() {
    if let Err(err) = run() {
        eprintln!("surface sequence: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!("{}", usage());
        return Ok(());
    }
    let still = flag_path(&args, "--still")?;
    let mp4 = flag_path(&args, "--mp4")?;
    let stage_w = number(&args, "--width", 640u32)?;
    let stage_h = number(&args, "--height", 360u32)?;
    let frames = number(&args, "--frames", 24u64)?;
    let fps = number(&args, "--fps", 24.0f64)?;
    reject_unknown(&args)?;
    if still.is_none() && mp4.is_none() {
        return Err("--still or --mp4 is required".into());
    }
    if frames == 0 {
        return Err("--frames must be at least 1".into());
    }

    let scale = Stage::SUPERSAMPLE;
    let capture_w = (stage_w as f32 * scale).round() as u32;
    let capture_h = (stage_h as f32 * scale).round() as u32;
    let sequence =
        FrameSequence::new(fps, capture_w, capture_h, scale)?.with_max_substep(Duration::ZERO);
    let mut capture = CaptureApp::new(capture_w, capture_h, scale)?;
    capture.app.add_plugin(Shell);
    capture.app.add_plugin(Chrome);
    capture.app.add_plugin(ProjectedSurfacePlugin);
    let root = build(&mut capture.app, stage_w, stage_h, scale);
    let aspect = stage_w as f32 / stage_h as f32;
    let mut gpu = rndr::Exporter::new().map_err(SequenceError::Export)?;
    let mut sink = Out::open(still, mp4, frames / 2, stage_w, stage_h, fps)?;
    sequence.render_surface(
        &mut capture,
        &mut gpu,
        frames,
        &mut sink,
        move |index, _time, app| {
            let (camera, model) = pose(index, frames, aspect);
            let surface = app
                .world_mut()
                .get_mut::<ProjectedSurface>(root)
                .expect("surface");
            surface.camera = camera;
            surface.model = model;
        },
    )?;
    Ok(())
}

fn pose(index: u64, frames: u64, aspect: f32) -> (Camera, Mat4) {
    let t = index as f32 / (frames.max(2) - 1) as f32;
    let yaw = t * 0.55;
    let model = Mat4::from_translation(Vec3::new(0.0, -0.02, 0.05))
        * Mat4::from_rotation_y(yaw)
        * Mat4::from_scale(Vec3::new(1.85, 1.12, 1.0));
    let camera = Camera::new(
        Camera::perspective(FOV, aspect, 0.1, 30.0),
        Camera::look_at(Vec3::new(0.0, 0.12, 3.5), Vec3::new(0.0, 0.0, 0.2), Vec3::Y),
    );
    let center = camera.linear_depth(Vec3::new(0.0, -0.02, 0.05));
    let near = (model * Vec4::new(-0.5, 0.0, 0.0, 1.0)).truncate();
    let focus = center * (1.0 - t) + camera.linear_depth(near) * t;
    let camera = camera.with_lens(Lens {
        focus,
        aperture: 1.6,
        focal_length: 1.0,
        fov_y: FOV,
    });
    (camera, model)
}

fn chain() -> PostConfig {
    PostConfig {
        dof: Some(DepthOfField::new()),
        bloom: Some(Bloom {
            threshold: 0.9,
            knee: 0.25,
            intensity: 0.55,
            radius: 1.0,
            levels: 5,
        }),
        subpixel: Some(SubpixelMask {
            pattern: SubpixelPattern::Stripe,
            strength: 0.28,
            pitch: 3.0,
        }),
        tonemap: Some(Tonemap {
            exposure: 1.05,
            vignette: 0.4,
            grain: 0.04,
            grain_size: 1.4,
            seed: 7,
            ..Tonemap::new()
        }),
    }
}

fn build(app: &mut App, stage_w: u32, stage_h: u32, scale: f32) -> Entity {
    let width = stage_w as f32;
    let height = stage_h as f32;
    let (camera, model) = pose(0, 2, width / height);
    let root = app.world_mut().spawn((
        ProjectedSurface::new(stage_w, stage_h, camera)
            .with_scale(scale)
            .with_model(model)
            .with_post(Some(chain())),
        Layout {
            width: Size::Px(width),
            height: Size::Px(height),
            padding: 36.0,
            gap: 16.0,
            ..Layout::column()
        },
        Color::rgb(0.95, 0.95, 0.96),
    ));
    spawn(
        app,
        root,
        Layout {
            width: Size::Px(width - 72.0),
            height: Size::Px(28.0),
            ..Layout::row()
        },
        Label::new("Field notes").with_color(Color::rgb(0.12, 0.13, 0.16)),
    );
    let card = app.world_mut().spawn((
        Layout {
            width: Size::Px(width - 72.0),
            height: Size::Px(96.0),
            padding: 22.0,
            ..Layout::row()
        },
        Color::rgb(0.16, 0.38, 0.78),
        Label::new("Rack").with_color(Color::rgb(1.0, 1.0, 1.0)),
        Radius(14.0),
    ));
    set_parent(app.world_mut(), card, root);
    root
}

fn spawn(app: &mut App, parent: Entity, layout: Layout, label: Label) -> Entity {
    let entity = app.world_mut().spawn((layout, label));
    set_parent(app.world_mut(), entity, parent);
    entity
}

struct Out {
    still: Option<(PathBuf, u64)>,
    mp4: Option<FfmpegPipe>,
}

impl Out {
    fn open(
        still: Option<PathBuf>,
        mp4: Option<PathBuf>,
        at: u64,
        width: u32,
        height: u32,
        fps: f64,
    ) -> Result<Self, SequenceError> {
        let mp4 = match mp4 {
            Some(path) => Some(FfmpegPipe::new(path, width, height, fps)?),
            None => None,
        };
        Ok(Self {
            still: still.map(|path| (path, at)),
            mp4,
        })
    }
}

impl FrameSink for Out {
    fn write_frame(
        &mut self,
        index: u64,
        time: Duration,
        image: &rndr::RgbaImage,
    ) -> Result<(), SequenceError> {
        if let Some((path, at)) = &self.still {
            if index == *at {
                let png = rndr::encode_png(image).map_err(SequenceError::Export)?;
                if let Some(dir) = path.parent() {
                    if !dir.as_os_str().is_empty() {
                        std::fs::create_dir_all(dir).map_err(SequenceError::Io)?;
                    }
                }
                std::fs::write(path, png).map_err(SequenceError::Io)?;
            }
        }
        if let Some(mp4) = &mut self.mp4 {
            mp4.write_frame(index, time, image)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), SequenceError> {
        if let Some(mp4) = &mut self.mp4 {
            mp4.finish()?;
        }
        Ok(())
    }
}

fn usage() -> &'static str {
    "\
surface_sequence tilts a ProjectedSurface and racks its focus.\n\
\n\
  --still PATH         middle frame, PNG\n\
  --mp4 PATH           ffmpeg movie, when ffmpeg is on PATH\n\
  --width PIXELS       stage width, default 640\n\
  --height PIXELS      stage height, default 360\n\
  --frames N           default 24\n\
  --fps N              default 24\n\
\n\
The UI capture is twice the stage on each side. The movie is the stage size.\n\
One of --still or --mp4 is required."
}

fn flag_path(args: &[String], name: &str) -> Result<Option<PathBuf>, String> {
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
        .map_err(|_| format!("{name} is not a number"))
}

fn reject_unknown(args: &[String]) -> Result<(), String> {
    let known = [
        "--still", "--mp4", "--width", "--height", "--frames", "--fps",
    ];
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
