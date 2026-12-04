//! Rack focus through the post chain, written as a PNG sequence or an MP4.
//!
//! ```text
//! cargo run -p rndr --example lens_sequence --features capture,parley -- \
//!   --stills stills --frames 48 --fps 24
//! ```
//!
//! The UI is captured at `Stage::SUPERSAMPLE` (2×). Three cards sit at
//! different depths. Focus moves from the front card to the back card.
//! Depth of field, bloom, a light RGB stripe, and the filmic tonemap run in
//! that order. `--stills` writes one frame three ways: no post, depth of
//! field only, and the full chain. `--time` prints per-pass milliseconds at
//! 1920×1080 on the headless adapter, including the sRGB readback. There is
//! no audio.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rndr::glam::{Mat4, Vec3};
use rndr::post::{
    Bloom, DepthOfField, PostChain, PostConfig, SubpixelMask, SubpixelPattern, Tonemap,
};
use rndr::sequence::{
    CaptureApp, FfmpegPipe, FrameSequence, FrameSink, PngSequence, SequenceError,
};
use rndr::stage::{Camera, Lens, ProjectedQuad, Stage};
use rndr::{
    set_parent, App, Chrome, Color, Entity, Exporter, FrameFormat, FrameTexture, Label, Layout,
    Radius, Shell, Size,
};

const FOV: f32 = 0.7;

fn main() {
    if let Err(err) = run() {
        eprintln!("lens sequence: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!("{}", usage());
        return Ok(());
    }
    let dir = flag_path(&args, "--dir")?;
    let mp4 = flag_path(&args, "--mp4")?;
    let stills = flag_path(&args, "--stills")?;
    let time = args.iter().any(|arg| arg == "--time");
    let stage_w = number(&args, "--width", 640u32)?;
    let stage_h = number(&args, "--height", 360u32)?;
    let frames = number(&args, "--frames", 48u64)?;
    let fps = number(&args, "--fps", 24.0f64)?;
    reject_unknown(&args)?;
    if dir.is_none() && mp4.is_none() && stills.is_none() && !time {
        return Err("--dir, --mp4, --stills, or --time is required".into());
    }

    let stage = Stage::new(stage_w, stage_h).map_err(SequenceError::Export)?;
    let (width, height, scale) = stage.supersampled();
    let sequence = FrameSequence::new(fps, width, height, scale)?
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
    if time {
        time_passes(&gpu)?;
    }

    let solids = Solids::new(&gpu)?;
    let aspect = stage_w as f32 / stage_h as f32;
    if let Some(dir) = &stills {
        write_stills(&sequence, &mut capture, &mut gpu, &stage, &solids, dir)?;
    }
    if dir.is_some() || mp4.is_some() {
        let mut post = PostChain::new(stage_w, stage_h)
            .map_err(SequenceError::Export)?
            .with_config(full_chain());
        let mut stage = stage;
        let mut sink = Sinks::open(dir, mp4, stage_w, stage_h, fps)?;
        sequence.render_projected(
            &mut capture,
            &mut gpu,
            frames,
            &mut stage,
            &mut post,
            |index, _time, texture, _app| scene(index, frames, texture, &solids, true, aspect),
            &mut sink,
            |_index, _time, _app| {},
        )?;
    }
    Ok(())
}

struct Solids {
    background: FrameTexture,
    back: FrameTexture,
    front: FrameTexture,
    lamp: FrameTexture,
}

impl Solids {
    fn new(exporter: &Exporter) -> Result<Self, SequenceError> {
        Ok(Self {
            background: solid(exporter, 4, 4, [0.045, 0.05, 0.07, 1.0])?,
            back: solid(exporter, 4, 4, [0.16, 0.2, 0.26, 1.0])?,
            front: solid(exporter, 4, 4, [0.93, 0.9, 0.82, 1.0])?,
            lamp: solid(exporter, 2, 2, [7.0, 5.0, 2.4, 1.0])?,
        })
    }
}

fn scene(
    index: u64,
    frames: u64,
    ui: &FrameTexture,
    solids: &Solids,
    animate: bool,
    aspect: f32,
) -> (Camera, Vec<ProjectedQuad>) {
    let span = frames.max(2) - 1;
    let t = if animate {
        index as f32 / span as f32
    } else {
        0.45
    };
    let base = Camera::new(
        Camera::perspective(FOV, aspect, 0.1, 30.0),
        Camera::look_at(Vec3::new(0.0, 0.12, 3.5), Vec3::new(0.0, 0.0, 0.2), Vec3::Y),
    );
    let front_z = 0.85;
    let back_z = -0.9;
    let focus = base.linear_depth(Vec3::new(0.0, 0.0, front_z)) * (1.0 - t)
        + base.linear_depth(Vec3::new(0.0, 0.0, back_z)) * t;
    let camera = base.with_lens(Lens {
        focus,
        aperture: 1.8,
        focal_length: 1.0,
        fov_y: FOV,
    });
    let quads = vec![
        card(
            Vec3::new(0.0, -0.05, -1.7),
            Vec3::new(12.0, 8.0, 1.0),
            &solids.background,
        ),
        card(
            Vec3::new(0.15, 0.0, back_z),
            Vec3::new(1.8, 1.15, 1.0),
            &solids.back,
        ),
        card(Vec3::new(0.0, -0.02, 0.05), Vec3::new(1.85, 1.12, 1.0), ui),
        card(
            Vec3::new(-0.55, -0.08, front_z),
            Vec3::new(1.05, 0.7, 1.0),
            &solids.front,
        ),
        card(
            Vec3::new(0.72, 0.42, 1.05),
            Vec3::new(0.16, 0.16, 1.0),
            &solids.lamp,
        ),
    ];
    (camera, quads)
}

fn card(at: Vec3, scale: Vec3, frame: &FrameTexture) -> ProjectedQuad {
    ProjectedQuad::from_frame(Mat4::from_translation(at) * Mat4::from_scale(scale), frame)
}

fn full_chain() -> PostConfig {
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

fn write_stills(
    sequence: &FrameSequence,
    capture: &mut CaptureApp,
    exporter: &mut Exporter,
    stage: &Stage,
    solids: &Solids,
    dir: &PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let (width, height) = stage.size();
    let aspect = width as f32 / height as f32;
    std::fs::create_dir_all(dir).map_err(SequenceError::Io)?;
    let mut held = Hold::default();
    sequence.render_textures(capture, exporter, 1, &mut held, |_, _, _| {})?;
    let ui = held.0.ok_or("the still had no frame")?;
    let modes = [
        ("still_off.png", PostConfig::default()),
        (
            "still_dof.png",
            PostConfig {
                dof: Some(DepthOfField::new()),
                ..PostConfig::default()
            },
        ),
        ("still_full.png", full_chain()),
    ];
    for (name, config) in modes {
        let mut stage = Stage::new(width, height).map_err(SequenceError::Export)?;
        let mut post = PostChain::new(width, height)
            .map_err(SequenceError::Export)?
            .with_config(config);
        let (camera, quads) = scene(0, 2, &ui, solids, false, aspect);
        let frame = stage
            .project(exporter, &camera, &quads)
            .map_err(SequenceError::Export)?;
        let depth = stage
            .linear_depth()
            .ok_or(SequenceError::Export(rndr::ExportError::Device))?;
        let output = post
            .apply(exporter, &frame, &depth, &camera, 0)
            .map_err(SequenceError::Export)?;
        let image = post
            .read(exporter, &output)
            .map_err(SequenceError::Export)?;
        let png = rndr::encode_png(&image).map_err(SequenceError::Export)?;
        std::fs::write(dir.join(name), png).map_err(SequenceError::Io)?;
    }
    Ok(())
}

fn time_passes(exporter: &Exporter) -> Result<(), SequenceError> {
    let width = 1920u32;
    let height = 1080u32;
    eprintln!("adapter {}", exporter.adapter_name());
    let source = solid(exporter, 64, 64, [0.2, 0.45, 0.85, 1.0])?;
    let lamp = solid(exporter, 2, 2, [8.0, 6.0, 2.0, 1.0])?;
    let camera = Camera::new(
        Camera::perspective(FOV, width as f32 / height as f32, 0.1, 30.0),
        Camera::look_at(Vec3::new(0.0, 0.0, 3.2), Vec3::ZERO, Vec3::Y),
    )
    .with_lens(Lens {
        focus: 2.4,
        aperture: 1.6,
        focal_length: 1.0,
        fov_y: FOV,
    });
    let mut stage = Stage::new(width, height).map_err(SequenceError::Export)?;
    let quads = [
        card(Vec3::new(0.0, 0.0, 0.2), Vec3::new(2.2, 1.3, 1.0), &source),
        card(Vec3::new(0.7, 0.35, 0.9), Vec3::new(0.2, 0.2, 1.0), &lamp),
    ];
    let started = Instant::now();
    let frame = stage
        .project(exporter, &camera, &quads)
        .map_err(SequenceError::Export)?;
    let depth = stage
        .linear_depth()
        .ok_or(SequenceError::Export(rndr::ExportError::Device))?;
    let _ = stage
        .read(exporter, &frame)
        .map_err(SequenceError::Export)?;
    eprintln!(
        "project+read {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let configs = [
        (
            "dof",
            PostConfig {
                dof: Some(DepthOfField::new()),
                ..PostConfig::default()
            },
        ),
        (
            "bloom",
            PostConfig {
                bloom: Some(Bloom::new()),
                ..PostConfig::default()
            },
        ),
        (
            "subpixel",
            PostConfig {
                subpixel: Some(SubpixelMask::new()),
                ..PostConfig::default()
            },
        ),
        (
            "tonemap",
            PostConfig {
                tonemap: Some(Tonemap {
                    grain: 0.04,
                    ..Tonemap::new()
                }),
                ..PostConfig::default()
            },
        ),
        ("full", full_chain()),
    ];
    for (name, config) in configs {
        let mut post = PostChain::new(width, height)
            .map_err(SequenceError::Export)?
            .with_config(config);
        let started = Instant::now();
        let output = post
            .apply(exporter, &frame, &depth, &camera, 0)
            .map_err(SequenceError::Export)?;
        let _ = post
            .read(exporter, &output)
            .map_err(SequenceError::Export)?;
        eprintln!("{name} {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(())
}

#[derive(Default)]
struct Hold(Option<FrameTexture>);

impl rndr::sequence::GpuFrameSink for Hold {
    fn write_gpu_frame(
        &mut self,
        _index: u64,
        _time: Duration,
        texture: &FrameTexture,
        _exporter: &mut Exporter,
    ) -> Result<(), SequenceError> {
        self.0 = Some(texture.clone());
        Ok(())
    }
}

struct Sinks {
    png: Option<PngSequence>,
    mp4: Option<FfmpegPipe>,
}

impl Sinks {
    fn open(
        dir: Option<PathBuf>,
        mp4: Option<PathBuf>,
        width: u32,
        height: u32,
        fps: f64,
    ) -> Result<Self, SequenceError> {
        let png = match dir {
            Some(dir) => Some(PngSequence::new(dir, "frame_{index:04}.png")?),
            None => None,
        };
        let mp4 = match mp4 {
            Some(path) => Some(FfmpegPipe::new(path, width, height, fps)?),
            None => None,
        };
        Ok(Self { png, mp4 })
    }
}

impl FrameSink for Sinks {
    fn write_frame(
        &mut self,
        index: u64,
        time: Duration,
        image: &rndr::RgbaImage,
    ) -> Result<(), SequenceError> {
        if let Some(png) = &mut self.png {
            png.write_frame(index, time, image)?;
        }
        if let Some(mp4) = &mut self.mp4 {
            mp4.write_frame(index, time, image)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), SequenceError> {
        if let Some(png) = &mut self.png {
            png.finish()?;
        }
        if let Some(mp4) = &mut self.mp4 {
            mp4.finish()?;
        }
        Ok(())
    }
}

fn solid(
    exporter: &Exporter,
    width: u32,
    height: u32,
    color: [f32; 4],
) -> Result<FrameTexture, SequenceError> {
    let mut bytes = Vec::with_capacity((width * height * 8) as usize);
    for _ in 0..width * height {
        for channel in color {
            bytes.extend(f32_to_f16(channel).to_le_bytes());
        }
    }
    let texture = exporter
        .device()
        .create_texture(&rndr::wgpu::TextureDescriptor {
            label: Some("lens-solid"),
            size: rndr::wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: rndr::wgpu::TextureDimension::D2,
            format: rndr::wgpu::TextureFormat::Rgba16Float,
            usage: rndr::wgpu::TextureUsages::TEXTURE_BINDING
                | rndr::wgpu::TextureUsages::COPY_DST
                | rndr::wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
    let stride = width.saturating_mul(8).div_ceil(256) * 256;
    let mut padded = vec![0u8; stride as usize * height as usize];
    for y in 0..height as usize {
        let row = width as usize * 8;
        padded[y * stride as usize..y * stride as usize + row]
            .copy_from_slice(&bytes[y * row..(y + 1) * row]);
    }
    exporter.queue().write_texture(
        rndr::wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: rndr::wgpu::Origin3d::ZERO,
            aspect: rndr::wgpu::TextureAspect::All,
        },
        &padded,
        rndr::wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(height),
        },
        rndr::wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&Default::default());
    Ok(FrameTexture {
        texture,
        view,
        width,
        height,
        format: rndr::wgpu::TextureFormat::Rgba16Float,
    })
}

fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let mant = bits & 0x007f_ffff;
    let exp = ((bits >> 23) & 0xff) as i32;
    if exp == 0xff {
        return sign | 0x7c00 | u16::from(mant != 0);
    }
    let mut half_exp = exp - 127 + 15;
    if half_exp >= 31 {
        return sign | 0x7c00;
    }
    if half_exp <= 0 {
        if half_exp < -10 {
            return sign;
        }
        let mant = mant | 0x0080_0000;
        let shift = (14 - half_exp) as u32;
        let half_mant = mant >> shift;
        return sign | ((half_mant + ((mant >> (shift - 1)) & 1)) as u16);
    }
    let mut half_mant = (mant >> 13) + ((mant >> 12) & 1);
    if half_mant == 0x400 {
        half_mant = 0;
        half_exp += 1;
    }
    sign | ((half_exp as u16) << 10) | (half_mant as u16)
}

fn build(app: &mut App, width: f32, height: f32) {
    let root = app.world_mut().spawn((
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
}

fn spawn(app: &mut App, parent: Entity, layout: Layout, label: Label) -> Entity {
    let entity = app.world_mut().spawn((layout, label));
    set_parent(app.world_mut(), entity, parent);
    entity
}

fn usage() -> &'static str {
    "\
lens_sequence racks focus through depth of field, bloom, a subpixel mask, and tonemap.\n\
\n\
  --dir DIR            PNG sequence directory\n\
  --mp4 PATH           ffmpeg movie, when ffmpeg is on PATH\n\
  --stills DIR         still_off.png, still_dof.png, still_full.png\n\
  --time               print per-pass time at 1920x1080\n\
  --width PIXELS       stage width, default 640\n\
  --height PIXELS      stage height, default 360\n\
  --frames N           default 48\n\
  --fps N              default 24\n\
\n\
The UI capture is twice the stage on each side. One of --dir, --mp4, --stills, or --time is required."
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
        "--dir", "--mp4", "--stills", "--time", "--width", "--height", "--frames", "--fps",
    ];
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if !known.contains(&arg.as_str()) {
            return Err(format!("unknown option {arg}"));
        }
        if arg == "--time" {
            index += 1;
        } else {
            index += 2;
        }
    }
    Ok(())
}
