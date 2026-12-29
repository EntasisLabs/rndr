//! "NEON RONIN — 3D SAKUGA" — 3-shot, 72-frame (3.0s @ 24fps) 1280x720
//! hybrid 3D + 2D cel-shaded anime cutscene showcase for `rndr_animation` Wave 4B.
//!
//! Combines procedural 3D rigged [`rndr_character::Person`] fighters (`Style::Simple`),
//! a cyber-shrine rooftop 3D set built in [`rndr_motion::Project`], smooth `OnOnes`
//! [`rndr_motion::Sequencer`] camera rails, stepped `OnTwos` 3D character animation
//! with 3-frame [`HitStop`] freezes, WGSL 3D-to-anime cel/toon shading + Sobel ink
//! outlines (`anime_cel3d.wgsl`), 2D sakuga overlays (`SlashRibbon`, `SmearArc`,
//! `SpeedLines`, `ImpactFrame`, `Letterbox::CINEMASCOPE`, `SubtitleTrack`), and
//! WGSL procedural VFX + post-processing (`anime_vfx.wgsl` + `anime_post.wgsl`).
//!
//! # Shots (72 frames @ 24 fps)
//!
//! - **Shot 0 — "Rooftop Standoff" (frames 0..24, 24f):** Twilight cyber-shrine
//!   rooftop standoff between Aoi and Kuro on `OnTwos` cadence under a smooth
//!   `OnOnes` dolly-orbit camera, `Cel3dParams::GUILTY_ANIME`, atmospheric rain/wind
//!   streaks & cyan ki embers, opening dialogue subtitle, and subtle halation bloom.
//! - **Shot 1 — "3D Sakuga Clash" (frames 24..52, 28f):** High-energy 3D `"Slash"`
//!   vs `"Block"`/`"Kick"`/`"Hurt"` clash with a 3-frame `HitStop` (shot frames
//!   14..17, global 38..41) where the 3D fighters freeze while the camera pushes in,
//!   `Cel3dTrack` snapping into `Cel3dParams::NOIR_MANGA` at impact, 2D `SlashRibbon`,
//!   `SmearArc`, radial `SpeedLines`, 2-frame B&W/W&B `ImpactFrame`, and
//!   synchronized GPU ki aura, shockwave ring, radial zoom blur, and chromatic split.
//! - **Shot 2 — "Neon Aftermath" (frames 52..72, 20f):** Flash-white cut into a low
//!   heroic pull-back under `Cel3dParams::SOFT_THEATRICAL`, drifting embers, soft
//!   cinema bloom, and the centered `"EPISODE 04"` / `"NEON RONIN"` title card.
//!
//! # CLI Modes
//!
//! - Live interactive 1280x720 window (`Space` play/pause, `R` reset, `C` cycle cel preset):
//!   `cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime`
//! - Export 7 comparison & showcase keyframes (including raw 3D vs cel 3D at frame 8):
//!   `cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --keyframes out/hybrid_kf`
//! - Export full 72-frame PNG sequence (`frame_0000.png`..`frame_0071.png`):
//!   `cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --capture out/hybrid_frames`
//! - Export H.264 MP4 via `ffmpeg`:
//!   `cargo run -p rndr_animation --features scene3d,export --example hybrid_3d_anime -- --mp4 out/neon_ronin.mp4`
//! - Optional flags: `--raw-3d` (disable cel-3D pass), `--reduced-motion`, `--frames <N>`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rndr_animation::gpu::AnimationGpuPlugin;
use rndr_animation::{
    hash_unit, lerp, AnimationPlugin, AnimationScene3dPlugin, AnimationStage, AnimePostParams,
    AnimePostTrack, AnimeVfxParams, AnimeVfxTrack, AudioChannel, AudioCue, Cadence, Cel3dParams,
    Cel3dTrack, CelFrame, CelPaint, CelShape, Character3dActor, CharacterCue, Curve, Cutscene,
    EventCue, FrameRate, HitStop, HybridStage3d, HybridStageEntities, ImpactClip, ImpactFrame,
    ImpactPolarity, InkOutline, KeyTrack, LayerAnimation, Letterbox, LoopMode, ParallaxDepth, Shot,
    Shot3dBackdrop, ShotTransition, SlashClip, SlashRibbon, SmearArc, SmearClip, SpeedLineClip,
    SpeedLines, SubtitleCue, SubtitleEmphasis, Transform2d, TraumaShake, Vec2, XSheet,
};
use rndr_character::{Build, Cut, Finish, Garment, Hair, Person, Style};
use rndr_core::{
    frame_wake, publish_system_appearance, App, Color, GradientStop, Input, KeyCode, LogicalKey,
    LogicalSize, NamedKey, Schedule, SystemAppearance, WindowConfig, World,
};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    CameraRail, CameraShot, CameraTarget, Ease, Edit, Floor, Fog, Light, LocalLight, Look, Model,
    Object, OrbitCamera, Project, Property, ScalarTrack, Sequencer, Shape, Sky, SkyKind,
    TRACK_EXPOSURE, TRACK_LIGHT_INTENSITY,
};
use rndr_paint::{frame_with_snapshot_frame, Path};
use rndr_render::sequence::{CaptureApp, FfmpegPipe, FrameSequence, FrameSink, PngSequence};
use rndr_render::{encode_png, run, Exporter};

const STAGE_W: f32 = 1280.0;
const STAGE_H: f32 = 720.0;
const CAPTURE_W: u32 = 1280;
const CAPTURE_H: u32 = 720;
const CAPTURE_SCALE: f32 = 1.0;
const CUTSCENE_FPS: f64 = 24.0;
const TOTAL_FRAMES: u64 = 72;

const SHOT0_FRAMES: u64 = 24;
const SHOT1_FRAMES: u64 = 28;
const SHOT2_FRAMES: u64 = 20;

/// Ordered presets cycled by pressing `C` in interactive live window mode.
const LIVE_CEL_PRESETS: &[(&str, Cel3dParams)] = &[
    ("GUILTY_ANIME", Cel3dParams::GUILTY_ANIME),
    ("SOFT_THEATRICAL", Cel3dParams::SOFT_THEATRICAL),
    ("NOIR_MANGA", Cel3dParams::NOIR_MANGA),
    ("OFF (Raw 3D)", Cel3dParams::OFF),
];

#[derive(Clone, Copy)]
struct ShowcaseFlags {
    raw_3d: bool,
    reduced_motion: bool,
}

enum RunMode {
    Live,
    Keyframes(PathBuf),
    Capture { dir: PathBuf, frames: u64 },
    Mp4 { file: PathBuf, frames: u64 },
}

struct CliOptions {
    mode: RunMode,
    flags: ShowcaseFlags,
}

/// World resource holding live interactive showcase handles and controls state.
struct LiveShowcaseState {
    entities: HybridStageEntities,
    flags: ShowcaseFlags,
    cel_preset_idx: Option<usize>,
}

/// World resource carrying startup CLI flags into [`spawn_live_showcase`].
struct LiveLaunchFlags(ShowcaseFlags);

fn main() {
    let options = match parse_args() {
        Ok(Some(opts)) => opts,
        Ok(None) => return,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            std::process::exit(2);
        }
    };

    let result = match options.mode {
        RunMode::Live => {
            run_live(options.flags);
            Ok(())
        }
        RunMode::Keyframes(dir) => run_keyframes(&dir, options.flags),
        RunMode::Capture { dir, frames } => run_capture(&dir, frames, options.flags),
        RunMode::Mp4 { file, frames } => run_mp4(&file, frames, options.flags),
    };

    if let Err(err) = result {
        eprintln!("hybrid_3d_anime failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
NEON RONIN — 3D SAKUGA — rndr_animation Wave 4B hybrid 3D + 2D cel-anime showcase

USAGE:
    hybrid_3d_anime [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Export 7 showcase & comparison PNGs (1280x720) into <DIR>
    --capture <DIR>     Export 72-frame PNG sequence into <DIR>/frame_0000.png..
    --mp4 <FILE>        Export H.264 MP4 movie via ffmpeg
    --frames <N>        Override frame count for --capture / --mp4 (default: 72)
    --raw-3d            Disable cel-3D shading (Cel3dParams::OFF)
    --reduced-motion    Enable reduced-motion override on the stage
    -h, --help          Show this help message

Interactive live window controls (no export flags):
    Space               Play / pause playback
    R                   Reset cutscene to frame 0
    C                   Cycle Cel3dParams preset (GUILTY_ANIME / SOFT_THEATRICAL / NOIR_MANGA / OFF)"
    );
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut args = std::env::args().skip(1);
    let mut keyframes_dir: Option<PathBuf> = None;
    let mut capture_dir: Option<PathBuf> = None;
    let mut mp4_file: Option<PathBuf> = None;
    let mut frames = TOTAL_FRAMES;
    let mut raw_3d = false;
    let mut reduced_motion = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--raw-3d" => {
                raw_3d = true;
            }
            "--reduced-motion" => {
                reduced_motion = true;
            }
            "--keyframes" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--keyframes requires a directory path".to_string())?;
                keyframes_dir = Some(PathBuf::from(value));
            }
            "--capture" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--capture requires a directory path".to_string())?;
                capture_dir = Some(PathBuf::from(value));
            }
            "--mp4" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--mp4 requires an output file path".to_string())?;
                mp4_file = Some(PathBuf::from(value));
            }
            "--frames" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--frames requires a positive integer".to_string())?;
                let parsed: u64 = value
                    .parse()
                    .map_err(|_| format!("invalid --frames value: {value}"))?;
                if parsed == 0 {
                    return Err("--frames must be at least 1".to_string());
                }
                frames = parsed;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    let mode_count = usize::from(keyframes_dir.is_some())
        + usize::from(capture_dir.is_some())
        + usize::from(mp4_file.is_some());
    if mode_count > 1 {
        return Err("specify at most one of --keyframes, --capture, or --mp4".to_string());
    }

    let mode = if let Some(dir) = keyframes_dir {
        RunMode::Keyframes(dir)
    } else if let Some(dir) = capture_dir {
        RunMode::Capture { dir, frames }
    } else if let Some(file) = mp4_file {
        RunMode::Mp4 { file, frames }
    } else {
        RunMode::Live
    };

    Ok(Some(CliOptions {
        mode,
        flags: ShowcaseFlags {
            raw_3d,
            reduced_motion,
        },
    }))
}

// ============================================================================
// Live Interactive Window Mode
// ============================================================================

fn run_live(flags: ShowcaseFlags) {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "NEON RONIN — 3D SAKUGA".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.world_mut().insert_resource(LiveLaunchFlags(flags));
    if flags.reduced_motion {
        publish_system_appearance(
            app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
    }
    app.add_plugin(AnimationPlugin);
    app.add_plugin(AnimationGpuPlugin);
    app.add_plugin(AnimationScene3dPlugin);
    app.add_system(Schedule::Startup, spawn_live_showcase);
    app.add_system(Schedule::Update, handle_live_controls);
    run(app);
}

fn spawn_live_showcase(world: &mut World) {
    let flags = world.resource::<LiveLaunchFlags>().map_or(
        ShowcaseFlags {
            raw_3d: false,
            reduced_motion: false,
        },
        |f| f.0,
    );
    let cutscene = Arc::new(build_cutscene(LoopMode::Loop));
    let backdrops = build_shot_backdrops(flags.raw_3d)
        .expect("failed to compile procedural 3D characters and rooftop stage");
    let entities = HybridStage3d::spawn(world, cutscene, backdrops);
    if flags.reduced_motion {
        if let Some(stage) = world.get_mut::<AnimationStage>(entities.stage2d) {
            stage.set_reduced_motion_override(Some(true));
        }
    }
    world.insert_resource(LiveShowcaseState {
        entities,
        flags,
        cel_preset_idx: flags.raw_3d.then_some(LIVE_CEL_PRESETS.len() - 1),
    });
    eprintln!(
        "NEON RONIN live controls: [Space] play/pause | [R] reset | [C] cycle Cel3dParams preset"
    );
}

fn handle_live_controls(world: &mut World) {
    let mut toggle_play = false;
    let mut reset = false;
    let mut cycle_cel = false;

    if let Some(input) = world.resource::<Input>() {
        for ev in &input.keys {
            if ev.released || ev.repeat || ev.synthetic {
                continue;
            }
            if ev.code == Some(KeyCode::Space)
                || matches!(ev.logical, LogicalKey::Named(NamedKey::Space))
                || matches!(ev.logical, LogicalKey::Character(' '))
            {
                toggle_play = true;
            } else if ev.code == Some(KeyCode::Letter('r'))
                || matches!(ev.logical, LogicalKey::Character('r' | 'R'))
            {
                reset = true;
            } else if ev.code == Some(KeyCode::Letter('c'))
                || matches!(ev.logical, LogicalKey::Character('c' | 'C'))
            {
                cycle_cel = true;
            }
        }
    }

    if !toggle_play && !reset && !cycle_cel {
        return;
    }

    let Some((entities, reduced_motion, next_preset)) =
        world.resource_mut::<LiveShowcaseState>().map(|state| {
            let next = if cycle_cel {
                let idx = match state.cel_preset_idx {
                    Some(i) => (i + 1) % LIVE_CEL_PRESETS.len(),
                    None => 0,
                };
                state.cel_preset_idx = Some(idx);
                Some(LIVE_CEL_PRESETS[idx])
            } else {
                None
            };
            (state.entities, state.flags.reduced_motion, next)
        })
    else {
        return;
    };

    if let Some(stage) = world.get_mut::<AnimationStage>(entities.stage2d) {
        if toggle_play {
            if stage.player().is_playing() {
                stage.player_mut().pause();
                eprintln!(
                    "playback: paused (frame {:.1})",
                    stage.player().global_frame()
                );
            } else {
                stage.player_mut().play();
                eprintln!("playback: playing");
            }
        }
        if reset {
            stage.player_mut().seek_frame(0.0);
            stage.sync_fx_params(reduced_motion);
            eprintln!("playback: reset to frame 0");
        }
    }

    if let Some((label, params)) = next_preset {
        if let Some(hybrid) = world.get_mut::<HybridStage3d>(entities.root) {
            for backdrop in hybrid.backdrops.values_mut() {
                backdrop.cel_shading = Cel3dTrack::constant(params);
            }
        }
        eprintln!("cel-3D preset: {label}");
    }

    frame_wake(world);
}

// ============================================================================
// Headless Hybrid 3D+2D Renderer (Keyframes, PNG Sequence, MP4)
// ============================================================================

fn setup_headless_hybrid(
    cutscene: Arc<Cutscene>,
    backdrops: BTreeMap<usize, Shot3dBackdrop>,
    reduced_motion: bool,
) -> Result<(CaptureApp, HybridStageEntities), Box<dyn std::error::Error>> {
    let mut capture = CaptureApp::new(CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?;
    if reduced_motion {
        publish_system_appearance(
            capture.app.world_mut(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
    }
    capture.app.add_plugin(AnimationPlugin);
    capture.app.add_plugin(AnimationGpuPlugin);
    capture.app.add_plugin(AnimationScene3dPlugin);
    let entities = HybridStage3d::spawn(capture.app.world_mut(), cutscene, backdrops);
    if reduced_motion {
        if let Some(stage) = capture
            .app
            .world_mut()
            .get_mut::<AnimationStage>(entities.stage2d)
        {
            stage.set_reduced_motion_override(Some(true));
        }
    }
    Ok((capture, entities))
}

fn render_hybrid_sought_frame(
    capture: &mut CaptureApp,
    entities: HybridStageEntities,
    exporter: &mut Exporter,
    frame: f64,
    reduced_motion: bool,
) -> Result<rndr_render::RgbaImage, Box<dyn std::error::Error>> {
    if let Some(stage) = capture
        .app
        .world_mut()
        .get_mut::<AnimationStage>(entities.stage2d)
    {
        stage.player_mut().pause();
        stage.player_mut().seek_frame(frame);
        stage.sync_fx_params(reduced_motion);
    }
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)
    });
    Ok(rendered?)
}

fn run_keyframes(out_dir: &FsPath, flags: ShowcaseFlags) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let backdrops = build_shot_backdrops(false)?;
    let default_shot0_cel = backdrops
        .get(&0)
        .map(|b| b.cel_shading.clone())
        .unwrap_or_else(|| Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME));

    let (mut capture, entities) = setup_headless_hybrid(cutscene, backdrops, flags.reduced_motion)?;
    let mut exporter = Exporter::new()?;

    // 7 iconic 1280x720 keyframes: raw 3D baseline + cel-3D direct comparison + full 3-shot arc.
    let plan: &[(&str, f64, bool)] = &[
        ("01_raw3d_standoff_f0008.png", 8.0, true),
        ("02_cel3d_standoff_f0008.png", 8.0, false),
        ("03_cel3d_approach_f0020.png", 20.0, false),
        ("04_sakuga_clash_f0035.png", 35.0, false),
        ("05_noir_impact_f0039.png", 39.0, false),
        ("06_shockwave_burst_f0044.png", 44.0, false),
        ("07_aftermath_title_f0066.png", 66.0, false),
    ];

    for &(filename, frame, force_raw_3d) in plan {
        if let Some(hybrid) = capture
            .app
            .world_mut()
            .get_mut::<HybridStage3d>(entities.root)
        {
            if let Some(backdrop0) = hybrid.backdrop_mut(0) {
                backdrop0.cel_shading = if force_raw_3d || flags.raw_3d {
                    Cel3dTrack::constant(Cel3dParams::OFF)
                } else {
                    default_shot0_cel.clone()
                };
            }
            if flags.raw_3d {
                for backdrop in hybrid.backdrops.values_mut() {
                    backdrop.cel_shading = Cel3dTrack::constant(Cel3dParams::OFF);
                }
            }
        }

        let image = render_hybrid_sought_frame(
            &mut capture,
            entities,
            &mut exporter,
            frame,
            flags.reduced_motion,
        )?;
        let png = encode_png(&image)?;
        let target = out_dir.join(filename);
        fs::write(&target, png)?;
        println!("wrote {}", target.display());
    }

    println!(
        "rendered {} hybrid 3D+2D keyframes ({}x{}, reduced_motion={})",
        plan.len(),
        CAPTURE_W,
        CAPTURE_H,
        flags.reduced_motion
    );
    Ok(())
}

fn run_hybrid_sequence<S: FrameSink>(
    frames: u64,
    flags: ShowcaseFlags,
    sink: &mut S,
) -> Result<usize, Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let backdrops = build_shot_backdrops(flags.raw_3d)?;
    let (mut capture, entities) = setup_headless_hybrid(cutscene, backdrops, flags.reduced_motion)?;
    let mut exporter = Exporter::new()?;
    let sequence = FrameSequence::new(CUTSCENE_FPS, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?
        .with_max_substep(Duration::ZERO);

    let mut cues_fired = 0usize;
    sequence.render(
        &mut capture,
        &mut exporter,
        frames,
        sink,
        |_index, _time, app| {
            if let Some(stage) = app.world_mut().get_mut::<AnimationStage>(entities.stage2d) {
                cues_fired += stage.take_cues().len();
            }
        },
    )?;
    if let Some(stage) = capture
        .app
        .world_mut()
        .get_mut::<AnimationStage>(entities.stage2d)
    {
        cues_fired += stage.take_cues().len();
    }
    Ok(cues_fired)
}

fn run_capture(
    out_dir: &FsPath,
    frames: u64,
    flags: ShowcaseFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut sink = PngSequence::new(out_dir.to_path_buf(), "frame_{index:04}.png")?;
    let cues = run_hybrid_sequence(frames, flags, &mut sink)?;
    println!(
        "captured {frames} hybrid frames to {} ({CAPTURE_W}x{CAPTURE_H} @ {CUTSCENE_FPS}fps, raw_3d={}, reduced_motion={}, cues={cues})",
        out_dir.display(),
        flags.raw_3d,
        flags.reduced_motion,
    );
    Ok(())
}

fn run_mp4(
    mp4_path: &FsPath,
    frames: u64,
    flags: ShowcaseFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = mp4_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut pipe = FfmpegPipe::new(mp4_path, CAPTURE_W, CAPTURE_H, CUTSCENE_FPS)?;
    let cues = run_hybrid_sequence(frames, flags, &mut pipe)?;
    println!(
        "encoded {} ({frames} frames, {CAPTURE_W}x{CAPTURE_H} @ {CUTSCENE_FPS}fps, raw_3d={}, reduced_motion={}, cues={cues})",
        mp4_path.display(),
        flags.raw_3d,
        flags.reduced_motion,
    );
    Ok(())
}

// ============================================================================
// Procedural 3D Fighters (rndr_character::Person, Style::Simple)
// ============================================================================

/// Hero ("Aoi"): athletic ronin with vibrant cyan spiky hair, open dark-navy jacket
/// over a crisp white tee, and bold crimson headband, belt, and combat gloves.
fn build_aoi_person() -> Person {
    Person {
        build: Build {
            man: 0.65,
            age: 22.0,
            muscle: 0.72,
            weight: 0.42,
            tall: 1.76,
            ideal: 0.86,
            ..Build::default()
        },
        style: Style::Simple,
        skin: Finish::new(0.93, 0.79, 0.71, 0.0, 0.56),
        eyes: Color::rgb(0.14, 0.90, 1.0),
        hair: Some(Hair::Spiky),
        hair_color: Finish::new(0.12, 0.68, 0.98, 0.0, 0.36),
        clothes: vec![
            Garment::new(Cut::Tee, Finish::cloth(0.90, 0.94, 0.98)),
            Garment::new(Cut::Jacket, Finish::leather(0.14, 0.22, 0.48)),
            Garment::new(Cut::Trousers, Finish::cloth(0.16, 0.21, 0.36)),
            Garment::new(Cut::Belt, Finish::leather(0.94, 0.16, 0.24)),
            Garment::new(Cut::Gloves, Finish::leather(0.92, 0.15, 0.24)),
            Garment::new(Cut::Headband, Finish::cloth(0.96, 0.16, 0.24)),
            Garment::new(Cut::Boots, Finish::leather(0.12, 0.14, 0.22)),
        ],
        ..Person::default()
    }
}

/// Rival ("Kuro"): taller, broader cyber-shrine rival with swept silver-white hair,
/// crimson-charcoal tailored blazer over a dark turtleneck, steel belt, and dark boots.
fn build_kuro_person() -> Person {
    Person {
        build: Build {
            man: 1.0,
            age: 27.0,
            muscle: 0.88,
            weight: 0.54,
            tall: 1.88,
            ideal: 0.82,
            ..Build::default()
        },
        style: Style::Simple,
        skin: Finish::new(0.89, 0.76, 0.69, 0.0, 0.56),
        eyes: Color::rgb(0.98, 0.16, 0.28),
        hair: Some(Hair::Swept),
        hair_color: Finish::new(0.88, 0.92, 0.98, 0.0, 0.34),
        clothes: vec![
            Garment::new(Cut::Turtleneck, Finish::cloth(0.14, 0.13, 0.19)),
            Garment::new(Cut::Blazer, Finish::cloth(0.62, 0.12, 0.22)),
            Garment::new(Cut::Trousers, Finish::cloth(0.15, 0.15, 0.21)),
            Garment::new(Cut::Belt, Finish::leather(0.76, 0.80, 0.88)),
            Garment::new(Cut::Gloves, Finish::leather(0.20, 0.17, 0.24)),
            Garment::new(Cut::Boots, Finish::leather(0.12, 0.11, 0.16)),
        ],
        ..Person::default()
    }
}

// ============================================================================
// 3D Rooftop Cyber-Shrine Set & Per-Shot Backdrops
// ============================================================================

fn add_box(
    project: &mut Project,
    name: &str,
    color: Color,
    pos: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    let id = project
        .add(Object::cube(name, color))
        .map_err(|e| format!("failed to add box '{name}': {e}"))?;
    project
        .edit(Edit::Set {
            id,
            property: Property::Position,
            frame: 0,
            value: pos,
        })
        .map_err(|e| format!("failed to position box '{name}': {e}"))?;
    project
        .edit(Edit::Set {
            id,
            property: Property::Scale,
            frame: 0,
            value: scale,
        })
        .map_err(|e| format!("failed to scale box '{name}': {e}"))?;
    if let Some(l) = look {
        project
            .edit(Edit::SetLook(id, Some(l)))
            .map_err(|e| format!("failed to style box '{name}': {e}"))?;
    }
    Ok(())
}

fn add_cylinder(
    project: &mut Project,
    name: &str,
    color: Color,
    pos: Vec3,
    scale: Vec3,
    look: Option<Look>,
) -> Result<(), String> {
    let id = project
        .add(Object::new(Shape::Cylinder, name, color))
        .map_err(|e| format!("failed to add cylinder '{name}': {e}"))?;
    project
        .edit(Edit::Set {
            id,
            property: Property::Position,
            frame: 0,
            value: pos,
        })
        .map_err(|e| format!("failed to position cylinder '{name}': {e}"))?;
    project
        .edit(Edit::Set {
            id,
            property: Property::Scale,
            frame: 0,
            value: scale,
        })
        .map_err(|e| format!("failed to scale cylinder '{name}': {e}"))?;
    if let Some(l) = look {
        project
            .edit(Edit::SetLook(id, Some(l)))
            .map_err(|e| format!("failed to style cylinder '{name}': {e}"))?;
    }
    Ok(())
}

/// Builds the shared neo-Tokyo cyber-shrine rooftop set, twilight sky, key directional
/// light, and cyan/magenta rim point lights so `anime_cel3d.wgsl` produces bold toon
/// luminance bands and crisp Sobel ink contours.
fn build_rooftop_project(last_frame: u32) -> Result<Project, String> {
    let mut project = Project::default();
    project
        .edit(Edit::SetFps(24))
        .map_err(|e| format!("SetFps failed: {e}"))?;
    project
        .edit(Edit::SetLastFrame(last_frame))
        .map_err(|e| format!("SetLastFrame failed: {e}"))?;

    // Dramatic twilight/midnight cyber-shrine sky with electric indigo horizon.
    let sky = Sky {
        kind: SkyKind::Night,
        top: Color::rgb(0.03, 0.05, 0.16),
        horizon: Color::rgb(0.22, 0.15, 0.40),
        ground: Color::rgb(0.07, 0.08, 0.14),
        fog: 0.16,
    };
    project
        .edit(Edit::SetSky(Some(sky)))
        .map_err(|e| format!("SetSky failed: {e}"))?;

    // Subtle low height fog separating background neon skyline towers from the rooftop.
    project
        .edit(Edit::SetFog(Some(Fog {
            density: 0.014,
            height_falloff: 0.30,
            base_height: 0.0,
            inscattering: 0.35,
            color: Some(Color::rgb(0.16, 0.12, 0.32)),
            shafts: 0.0,
        })))
        .map_err(|e| format!("SetFog failed: {e}"))?;

    // Strong 3/4 directional key light for unmistakable 4-band anime toon shading.
    let key_light = Light {
        color: Color::rgb(1.0, 0.95, 0.90),
        intensity: 1.55,
        ambient: 0.38,
        softness: 0.025,
        ..Light::default()
    }
    .at_angles([-38.0, 36.0]);
    project
        .edit(Edit::SetLight(key_light))
        .map_err(|e| format!("SetLight failed: {e}"))?;

    // Dual neon rim lights (cyan left behind Aoi, magenta-crimson right behind Kuro) + front fill.
    project
        .edit(Edit::SetLights(vec![
            LocalLight::point(
                Vec3::new(-2.4, 2.3, -1.2),
                Color::rgb(0.16, 0.92, 1.0),
                4.2,
                9.5,
            ),
            LocalLight::point(
                Vec3::new(2.4, 2.3, -1.2),
                Color::rgb(1.0, 0.18, 0.48),
                4.2,
                9.5,
            ),
            LocalLight::point(
                Vec3::new(0.0, 2.1, 3.3),
                Color::rgb(0.94, 0.92, 1.0),
                2.6,
                10.0,
            ),
        ]))
        .map_err(|e| format!("SetLights failed: {e}"))?;

    let slate_look = Look {
        shine: 0.35,
        metallic: 0.15,
        roughness: Some(0.38),
        ..Look::default()
    };
    let lacquer_look = Look {
        shine: 0.55,
        metallic: 0.10,
        roughness: Some(0.28),
        clearcoat: 0.5,
        ..Look::default()
    };
    let neon_look = Look {
        glow: 0.95,
        shine: 0.4,
        ..Look::default()
    };
    let tower_look = Look {
        shine: 0.25,
        metallic: 0.20,
        roughness: Some(0.48),
        ..Look::default()
    };

    // Rooftop combat deck sitting just beneath y = 0 so Floor::Plain catches crisp shadows.
    add_box(
        &mut project,
        "RooftopDeck",
        Color::rgb(0.12, 0.14, 0.22),
        Vec3::new(0.0, -0.10, -0.3),
        Vec3::new(9.6, 0.16, 6.8),
        Some(slate_look),
    )?;
    // Raised center battle ring trim slab.
    add_box(
        &mut project,
        "BattlePlinth",
        Color::rgb(0.16, 0.18, 0.28),
        Vec3::new(0.0, -0.025, 0.0),
        Vec3::new(4.8, 0.02, 3.2),
        Some(slate_look),
    )?;

    // Glowing cyan & magenta perimeter neon edge strips on the rooftop deck.
    add_box(
        &mut project,
        "NeonRailBack",
        Color::rgb(0.14, 0.95, 1.0),
        Vec3::new(0.0, 0.02, -3.10),
        Vec3::new(8.8, 0.05, 0.08),
        Some(neon_look),
    )?;
    add_box(
        &mut project,
        "NeonRailLeft",
        Color::rgb(0.14, 0.92, 1.0),
        Vec3::new(-4.45, 0.02, -0.2),
        Vec3::new(0.08, 0.05, 5.8),
        Some(neon_look),
    )?;
    add_box(
        &mut project,
        "NeonRailRight",
        Color::rgb(1.0, 0.18, 0.48),
        Vec3::new(4.45, 0.02, -0.2),
        Vec3::new(0.08, 0.05, 5.8),
        Some(neon_look),
    )?;

    // Low rooftop parapet walls flanking the shrine Torii gate.
    add_box(
        &mut project,
        "ParapetLeft",
        Color::rgb(0.15, 0.17, 0.26),
        Vec3::new(-3.7, 0.36, -3.25),
        Vec3::new(2.0, 0.72, 0.32),
        Some(slate_look),
    )?;
    add_box(
        &mut project,
        "ParapetRight",
        Color::rgb(0.15, 0.17, 0.26),
        Vec3::new(3.7, 0.36, -3.25),
        Vec3::new(2.0, 0.72, 0.32),
        Some(slate_look),
    )?;

    // Iconic crimson cyber-shrine Torii gate framing the duelists.
    let torii_red = Color::rgb(0.68, 0.11, 0.18);
    let torii_dark = Color::rgb(0.10, 0.10, 0.16);
    add_cylinder(
        &mut project,
        "ToriiPillarLeft",
        torii_red,
        Vec3::new(-2.25, 1.75, -3.35),
        Vec3::new(0.28, 3.50, 0.28),
        Some(lacquer_look),
    )?;
    add_cylinder(
        &mut project,
        "ToriiPillarRight",
        torii_red,
        Vec3::new(2.25, 1.75, -3.35),
        Vec3::new(0.28, 3.50, 0.28),
        Some(lacquer_look),
    )?;
    // Pedestal bases for Torii pillars.
    add_box(
        &mut project,
        "ToriiBaseLeft",
        torii_dark,
        Vec3::new(-2.25, 0.22, -3.35),
        Vec3::new(0.50, 0.44, 0.50),
        Some(slate_look),
    )?;
    add_box(
        &mut project,
        "ToriiBaseRight",
        torii_dark,
        Vec3::new(2.25, 0.22, -3.35),
        Vec3::new(0.50, 0.44, 0.50),
        Some(slate_look),
    )?;
    // Lower tie-beam (nuki) + upper lintel (kasagi) + neon under-bar + central plaque.
    add_box(
        &mut project,
        "ToriiNuki",
        torii_red,
        Vec3::new(0.0, 2.86, -3.35),
        Vec3::new(5.45, 0.18, 0.22),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ToriiKasagi",
        torii_dark,
        Vec3::new(0.0, 3.48, -3.35),
        Vec3::new(6.30, 0.26, 0.42),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ToriiNeonUnderbar",
        Color::rgb(1.0, 0.20, 0.45),
        Vec3::new(0.0, 3.31, -3.35),
        Vec3::new(5.80, 0.06, 0.14),
        Some(neon_look),
    )?;
    add_box(
        &mut project,
        "ToriiEmblemPlaque",
        Color::rgb(0.16, 0.94, 1.0),
        Vec3::new(0.0, 3.16, -3.26),
        Vec3::new(0.52, 0.42, 0.10),
        Some(neon_look),
    )?;

    // Cyber-lantern pylons left & right of the dais for dramatic depth silhouette.
    add_box(
        &mut project,
        "LanternLeftPost",
        torii_dark,
        Vec3::new(-3.45, 0.95, -1.65),
        Vec3::new(0.24, 1.90, 0.24),
        Some(slate_look),
    )?;
    add_box(
        &mut project,
        "LanternLeftGlow",
        Color::rgb(0.16, 0.94, 1.0),
        Vec3::new(-3.45, 1.72, -1.65),
        Vec3::new(0.30, 0.34, 0.30),
        Some(neon_look),
    )?;
    add_box(
        &mut project,
        "LanternRightPost",
        torii_dark,
        Vec3::new(3.45, 0.95, -1.65),
        Vec3::new(0.24, 1.90, 0.24),
        Some(slate_look),
    )?;
    add_box(
        &mut project,
        "LanternRightGlow",
        Color::rgb(1.0, 0.20, 0.46),
        Vec3::new(3.45, 1.72, -1.65),
        Vec3::new(0.30, 0.34, 0.30),
        Some(neon_look),
    )?;

    // Distant neo-Tokyo skyscraper monoliths with vertical neon sign bars.
    let towers: &[(&str, Vec3, Vec3, Color, f32)] = &[
        (
            "TowerFarLeft",
            Vec3::new(-6.6, 3.4, -9.8),
            Vec3::new(2.2, 8.8, 2.2),
            Color::rgb(0.14, 0.92, 1.0),
            1.15,
        ),
        (
            "TowerMidLeft",
            Vec3::new(-3.5, 2.6, -11.4),
            Vec3::new(1.8, 7.2, 1.8),
            Color::rgb(0.98, 0.22, 0.56),
            0.95,
        ),
        (
            "TowerMidRight",
            Vec3::new(3.8, 3.1, -11.0),
            Vec3::new(2.0, 8.2, 2.0),
            Color::rgb(0.18, 0.92, 1.0),
            -1.05,
        ),
        (
            "TowerFarRight",
            Vec3::new(6.9, 3.8, -9.4),
            Vec3::new(2.3, 9.6, 2.2),
            Color::rgb(1.0, 0.24, 0.52),
            -1.20,
        ),
    ];
    for &(name, pos, scale, sign_color, sign_dx) in towers {
        add_box(
            &mut project,
            name,
            Color::rgb(0.09, 0.11, 0.20),
            pos,
            scale,
            Some(tower_look),
        )?;
        add_box(
            &mut project,
            &format!("{name}Sign"),
            sign_color,
            Vec3::new(pos.x + sign_dx * 0.5, pos.y + 0.6, pos.z + scale.z * 0.52),
            Vec3::new(0.18, scale.y * 0.52, 0.08),
            Some(neon_look),
        )?;
    }

    Ok(project)
}

fn build_shot_backdrops(raw_3d: bool) -> Result<BTreeMap<usize, Shot3dBackdrop>, String> {
    // Compile each procedural Style::Simple Person to a shared Model once.
    let aoi_model = Arc::new(
        build_aoi_person()
            .model()
            .map_err(|e| format!("failed to build Aoi 3D model: {e}"))?,
    );
    let kuro_model = Arc::new(
        build_kuro_person()
            .model()
            .map_err(|e| format!("failed to build Kuro 3D model: {e}"))?,
    );

    let mut backdrops = BTreeMap::new();
    backdrops.insert(
        0,
        build_shot0_backdrop(Arc::clone(&aoi_model), Arc::clone(&kuro_model), raw_3d)?,
    );
    backdrops.insert(
        1,
        build_shot1_backdrop(Arc::clone(&aoi_model), Arc::clone(&kuro_model), raw_3d)?,
    );
    backdrops.insert(2, build_shot2_backdrop(aoi_model, kuro_model, raw_3d)?);
    Ok(backdrops)
}

/// Shot 0 ("Rooftop Standoff", frames 0..24): standoff -> pre-draw coil, smooth
/// orbit/dolly-in across Aoi and Kuro under `Cel3dParams::GUILTY_ANIME`.
fn build_shot0_backdrop(
    aoi_model: Arc<Model>,
    kuro_model: Arc<Model>,
    raw_3d: bool,
) -> Result<Shot3dBackdrop, String> {
    let mut project = build_rooftop_project(SHOT0_FRAMES as u32 + 6)?;

    // Aoi on left facing right & 3/4 toward camera (+X, +Z); raises blade arm at frame 16.
    let aoi = Character3dActor::from_model("Aoi", aoi_model)
        .at([-1.04, 0.0, 0.14])
        .with_yaw(1.12)
        .with_cues([
            CharacterCue::new("Idle", 0, true),
            CharacterCue::new("Slash", 16, false),
        ]);
    aoi.spawn_into(&mut project)?;

    // Kuro on right facing left & 3/4 toward camera (-X, +Z); shifts into combat stance at 16.
    let kuro = Character3dActor::from_model("Kuro", kuro_model)
        .at([1.04, 0.0, -0.10])
        .with_yaw(-1.14)
        .with_cues([
            CharacterCue::new("Idle", 0, true),
            CharacterCue::new("Punch", 16, false),
        ]);
    kuro.spawn_into(&mut project)?;

    let duration_secs = SHOT0_FRAMES as f32 / CUTSCENE_FPS as f32;
    let mut sequencer = Sequencer::new(duration_secs);
    sequencer.add_shot(CameraShot {
        name: "rooftop_standoff_dolly".into(),
        start: 0.0,
        end: duration_secs,
        rail: CameraRail::new(
            vec![
                Vec3::new(-1.15, 1.28, 4.30),
                Vec3::new(-0.22, 1.22, 3.95),
                Vec3::new(0.40, 1.18, 3.30),
            ],
            false,
        ),
        target: CameraTarget::Fixed(Vec3::new(0.0, 1.04, 0.0)),
        fov_start_deg: 40.0,
        fov_end_deg: 36.0,
        focus_distance: None,
        ease: Ease::Smooth,
    });

    let cel_track = if raw_3d {
        Cel3dTrack::constant(Cel3dParams::OFF)
    } else {
        Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME)
    };

    let fallback_cam =
        OrbitCamera::looking(Vec3::new(-0.22, 1.22, 3.95), Vec3::new(0.0, 1.04, 0.0));
    Ok(Shot3dBackdrop::from_project(&project, fallback_cam)
        .with_sequencer(sequencer)
        .with_character_cadence(Cadence::OnTwos)
        .with_camera_cadence(Cadence::OnOnes)
        .with_cel_shading(cel_track)
        .with_floor(Floor::Plain))
}

/// Shot 1 ("3D Sakuga Clash", frames 24..52, 28f): Aoi `"Slash"` vs Kuro `"Block"`/`"Kick"`/`"Hurt"`,
/// 3-frame HitStop at shot frames 14..17 while the `OnOnes` camera pushes in, and `Cel3dTrack`
/// snapping into `NOIR_MANGA` during impact before returning to `GUILTY_ANIME`.
fn build_shot1_backdrop(
    aoi_model: Arc<Model>,
    kuro_model: Arc<Model>,
    raw_3d: bool,
) -> Result<Shot3dBackdrop, String> {
    let mut project = build_rooftop_project(SHOT1_FRAMES as u32 + 6)?;

    // Fighters locked at dynamic clash range, framed cleanly inside CinemaScope bars.
    let aoi = Character3dActor::from_model("Aoi", aoi_model)
        .at([-0.72, 0.0, 0.14])
        .with_yaw(1.22)
        .with_cues([
            CharacterCue::new("Jump", 0, false),
            CharacterCue::new("Slash", 4, false),
            CharacterCue::new("Block", 22, true),
        ]);
    aoi.spawn_into(&mut project)?;

    let kuro = Character3dActor::from_model("Kuro", kuro_model)
        .at([0.74, 0.0, -0.08])
        .with_yaw(-1.24)
        .with_cues([
            CharacterCue::new("Block", 0, false),
            CharacterCue::new("Kick", 6, false),
            CharacterCue::new("Hurt", 16, false),
        ]);
    kuro.spawn_into(&mut project)?;

    let duration_secs = SHOT1_FRAMES as f32 / CUTSCENE_FPS as f32;
    let mut sequencer = Sequencer::new(duration_secs);
    sequencer.add_shot(CameraShot {
        name: "sakuga_clash_push".into(),
        start: 0.0,
        end: duration_secs,
        rail: CameraRail::new(
            vec![
                Vec3::new(-0.96, 1.06, 3.65),
                Vec3::new(-0.20, 1.12, 3.32),
                Vec3::new(0.24, 1.15, 3.05),
                Vec3::new(0.86, 1.20, 3.58),
            ],
            false,
        ),
        target: CameraTarget::Fixed(Vec3::new(0.02, 1.02, 0.02)),
        fov_start_deg: 40.0,
        fov_end_deg: 37.0,
        focus_distance: None,
        ease: Ease::Smooth,
    });

    // Spike directional key light & exposure briefly at the slash impact apex.
    let mut light_track = ScalarTrack::new(TRACK_LIGHT_INTENSITY);
    light_track.add_key(0.0, 1.55, Ease::Smooth);
    light_track.add_key(14.0 / 24.0, 2.25, Ease::Linear);
    light_track.add_key(17.0 / 24.0, 2.25, Ease::Smooth);
    light_track.add_key(1.0, 1.65, Ease::Smooth);
    sequencer.add_scalar_track(light_track);

    let mut exposure_track = ScalarTrack::new(TRACK_EXPOSURE);
    exposure_track.add_key(0.0, 0.05, Ease::Smooth);
    exposure_track.add_key(15.0 / 24.0, 0.24, Ease::Linear);
    exposure_track.add_key(22.0 / 24.0, 0.08, Ease::Smooth);
    sequencer.add_scalar_track(exposure_track);

    let cel_track = if raw_3d {
        Cel3dTrack::constant(Cel3dParams::OFF)
    } else {
        Cel3dTrack::new()
            .with_key(0.0, Cel3dParams::GUILTY_ANIME, Curve::Hold)
            .with_key(13.0, Cel3dParams::GUILTY_ANIME, Curve::ANIME_SNAP)
            .with_key(14.0, Cel3dParams::NOIR_MANGA, Curve::Hold)
            .with_key(16.5, Cel3dParams::NOIR_MANGA, Curve::ANIME_SNAP)
            .with_key(18.0, Cel3dParams::GUILTY_ANIME, Curve::Hold)
    };

    let fallback_cam =
        OrbitCamera::looking(Vec3::new(-0.20, 1.12, 3.32), Vec3::new(0.02, 1.02, 0.02));
    Ok(Shot3dBackdrop::from_project(&project, fallback_cam)
        .with_sequencer(sequencer)
        .with_character_cadence(Cadence::OnTwos)
        .with_camera_cadence(Cadence::OnOnes)
        .with_cel_shading(cel_track)
        .with_floor(Floor::Plain))
}

/// Shot 2 ("Neon Aftermath", frames 52..72, 20f): heroic low-angle pull-back under
/// `Cel3dParams::SOFT_THEATRICAL` with Aoi and Kuro cleanly flanking the centered title card.
fn build_shot2_backdrop(
    aoi_model: Arc<Model>,
    kuro_model: Arc<Model>,
    raw_3d: bool,
) -> Result<Shot3dBackdrop, String> {
    let mut project = build_rooftop_project(SHOT2_FRAMES as u32 + 4)?;

    // Wide symmetrical heroic staging leaving clean negative space in the center for the TitleCard.
    let aoi = Character3dActor::from_model("Aoi", aoi_model)
        .at([-1.46, 0.0, 0.28])
        .with_yaw(0.46)
        .with_cues([CharacterCue::new("Idle", 0, true)]);
    aoi.spawn_into(&mut project)?;

    let kuro = Character3dActor::from_model("Kuro", kuro_model)
        .at([1.50, 0.0, -0.32])
        .with_yaw(-0.74)
        .with_cues([
            CharacterCue::new("Hurt", 0, false),
            CharacterCue::new("Idle", 12, true),
        ]);
    kuro.spawn_into(&mut project)?;

    let duration_secs = SHOT2_FRAMES as f32 / CUTSCENE_FPS as f32;
    let mut sequencer = Sequencer::new(duration_secs);
    sequencer.add_shot(CameraShot {
        name: "aftermath_heroic_pullback".into(),
        start: 0.0,
        end: duration_secs,
        rail: CameraRail::new(
            vec![Vec3::new(-0.28, 0.90, 3.85), Vec3::new(0.10, 1.00, 4.75)],
            false,
        ),
        target: CameraTarget::Fixed(Vec3::new(0.02, 1.12, -0.05)),
        fov_start_deg: 36.0,
        fov_end_deg: 41.0,
        focus_distance: None,
        ease: Ease::Smooth,
    });

    let cel_track = if raw_3d {
        Cel3dTrack::constant(Cel3dParams::OFF)
    } else {
        Cel3dTrack::constant(Cel3dParams::SOFT_THEATRICAL)
    };

    let fallback_cam =
        OrbitCamera::looking(Vec3::new(0.10, 1.00, 4.75), Vec3::new(0.02, 1.12, -0.05));
    Ok(Shot3dBackdrop::from_project(&project, fallback_cam)
        .with_sequencer(sequencer)
        .with_character_cadence(Cadence::OnTwos)
        .with_camera_cadence(Cadence::OnOnes)
        .with_cel_shading(cel_track)
        .with_floor(Floor::Plain))
}

// ============================================================================
// 2D Sakuga Overlays, Tracks & 3-Shot Cutscene Director (72 frames @ 24fps)
// ============================================================================

fn build_cutscene(loop_mode: LoopMode) -> Cutscene {
    let shot0_sub = SubtitleCue::new("Three seconds. That's all it takes.", 1, 22)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Normal)
        .with_reveal_frames(6);

    let shot1_sub = SubtitleCue::new("—ZERO POINT SLASH!", 26, 48)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(5);

    let title_card = SubtitleCue::new("NEON RONIN", 56, 72)
        .with_speaker("EPISODE 04  •  3D CEL-ANIME")
        .with_emphasis(SubtitleEmphasis::TitleCard);

    Cutscene::new("NEON RONIN — 3D SAKUGA")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(STAGE_W, STAGE_H))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(loop_mode)
        .add_shot(build_shot0_standoff())
        .add_shot(build_shot1_sakuga_clash())
        .add_shot(build_shot2_aftermath())
        .add_subtitle(shot0_sub)
        .add_subtitle(shot1_sub)
        .add_subtitle(title_card)
        // Frame-accurate audio & choreography cues
        .add_audio(AudioCue::new("neon_ronin_theme", AudioChannel::Bgm, 0).with_volume(0.82))
        .add_audio(AudioCue::new("rooftop_rain_wind", AudioChannel::Ambience, 0).with_volume(0.48))
        .add_audio(AudioCue::new("blade_draw_ring", AudioChannel::Sfx, 20).with_volume(0.92))
        .add_audio(AudioCue::new("zero_point_slash", AudioChannel::Sfx, 35).with_volume(1.0))
        .add_audio(AudioCue::new("hitstop_clash_crack", AudioChannel::Sfx, 38).with_volume(1.0))
        .add_audio(
            AudioCue::new("shockwave_release", AudioChannel::Sfx, 42)
                .with_volume(0.96)
                .with_pitch(0.90),
        )
        .add_audio(AudioCue::new("aftermath_koto_chime", AudioChannel::Sfx, 56).with_volume(0.75))
        .add_event(EventCue::new("standoff_cel_reveal", 8).with_payload("guilty_anime_3d"))
        .add_event(EventCue::new("sakuga_slash_peak", 35).with_payload("slash_ribbon_smear"))
        .add_event(EventCue::new("noir_hitstop_impact", 39).with_payload("noir_manga_freeze"))
        .add_event(EventCue::new("shockwave_burst", 44).with_payload("uv_refraction_ring"))
        .add_event(EventCue::new("episode_title_card", 56).with_payload("EPISODE 04 — NEON RONIN"))
}

/// Shot 0 (frames 0..24): Transparent 2D stage over the cel-shaded 3D rooftop standoff,
/// subtle atmospheric rain streaks + cyan ki embers, and soft halation bloom.
fn build_shot0_standoff() -> Shot {
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.72, 0.36)
                .with_vignette(0.24)
                .with_grain(0.035),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            23.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.66, 0.48)
                .with_vignette(0.28)
                .with_grain(0.045),
            Curve::Linear,
        );

    Shot::new("Rooftop Standoff", SHOT0_FRAMES)
        .with_background(Color::TRANSPARENT)
        .with_layer(build_rain_wind_layer("shot0_rain_wind", 0x9E01_2A10, 24))
        .with_layer(build_ki_embers_layer(
            "shot0_ki_embers",
            SHOT0_FRAMES as f64,
            Vec2::new(20.0, 48.0),
            Vec2::new(-42.0, -130.0),
            0x9E01_E000,
            20,
            false,
        ))
        .with_post_fx(post_track)
        .with_transition_in(ShotTransition::fade_black(3))
}

/// Shot 1 (frames 24..52, 28f): 3D Sakuga Clash with 3-frame HitStop (shot frames 14..17),
/// 2D `SlashRibbon`, tapered `SmearArc`, radial `SpeedLines`, 2-frame B&W/W&B `ImpactFrame`,
/// and balanced GPU `AnimeVfxTrack` + `AnimePostTrack` so both 3D fighters stay crisp.
fn build_shot1_sakuga_clash() -> Shot {
    let clash_center = Vec2::new(640.0, 352.0);
    let focal = [0.50, 0.49];

    // Primary cyan-white hero slash ribbon sweeping diagonally across the 3D clash.
    let hero_slash = SlashClip::new(
        7.0,
        18.0,
        SlashRibbon {
            center: Vec2::new(636.0, 354.0),
            radius_x: 360.0,
            radius_y: 158.0,
            rotation: -0.25,
            start_angle: -2.42,
            end_angle: 0.48,
            max_width: 70.0,
            core_color: Color::rgba(0.98, 0.99, 1.0, 0.98),
            edge_color: Color::rgba(0.12, 0.90, 1.0, 0.94),
            segments: 28,
        },
    )
    .with_fade_tail_ratio(0.32);

    // Secondary crimson counter-slash flash from Kuro crossing the apex.
    let rival_slash = SlashClip::new(
        9.0,
        17.5,
        SlashRibbon {
            center: Vec2::new(654.0, 346.0),
            radius_x: 278.0,
            radius_y: 124.0,
            rotation: 0.40,
            start_angle: 0.65,
            end_angle: 3.12,
            max_width: 44.0,
            core_color: Color::rgba(1.0, 0.94, 0.96, 0.95),
            edge_color: Color::rgba(1.0, 0.16, 0.42, 0.88),
            segments: 24,
        },
    )
    .with_fade_tail_ratio(0.35);

    // Tapered multi-band sakuga smear arc framing Aoi's diagonal sword sweep.
    let smear_opacity = KeyTrack::new()
        .with_key(8.0, 0.0, Curve::ANIME_SNAP)
        .with_key(9.5, 0.85, Curve::Hold)
        .with_key(13.5, 0.76, Curve::EASE_OUT_EXPO)
        .with_key(16.0, 0.0, Curve::Linear);
    let slash_smear = SmearClip::new(
        8.0,
        16.0,
        SmearArc {
            center: Vec2::new(614.0, 364.0),
            inner_radius: 178.0,
            outer_radius: 266.0,
            start_angle: -2.08,
            end_angle: -0.18,
            bands: vec![
                Color::rgba(0.10, 0.46, 0.92, 0.30),
                Color::rgba(0.24, 0.88, 1.0, 0.50),
                Color::rgba(0.96, 0.99, 1.0, 0.64),
            ],
            ink_edges: Some(InkOutline::new(Color::rgba(0.05, 0.04, 0.12, 0.88), 2.5)),
            segments: 24,
        },
    )
    .with_opacity(smear_opacity);

    // Radial manga focus speedlines with a wide clear center so both 3D fighters pop cleanly.
    let speedline_intensity = KeyTrack::new()
        .with_key(5.0, 0.0, Curve::ANIME_SNAP)
        .with_key(8.0, 0.78, Curve::Linear)
        .with_key(15.0, 0.96, Curve::Linear)
        .with_key(20.0, 0.72, Curve::EASE_OUT_EXPO)
        .with_key(25.0, 0.0, Curve::Linear);
    let mut radial_lines = SpeedLines::radial(clash_center, 310.0, 780.0);
    radial_lines.count = 56;
    radial_lines.color = Color::rgba(0.92, 0.98, 1.0, 0.85);
    radial_lines.accent_color = Some(Color::rgba(1.0, 0.24, 0.52, 0.82));
    radial_lines.min_thickness = 1.6;
    radial_lines.max_thickness = 5.4;
    radial_lines.opacity = 0.74;
    radial_lines.seed = 0x9E01_5EED;
    let speed_lines = SpeedLineClip::new(5.0, 25.5, radial_lines)
        .with_cadence(Cadence::OnTwos)
        .with_intensity(speedline_intensity)
        .with_screen_space(true);

    // 2-frame B&W / W&B alternating anime ImpactFrame right as the HitStop cracks into release
    // (shot frames 16..18 = global frames 40..42), while shot frame 15 (global 39) showcases
    // the frozen 3D NOIR_MANGA + manga screen-tone halftone impact with both fighters stark & clear!
    let mut impact_frame = ImpactFrame::new(ImpactPolarity::BlackOnWhite, clash_center);
    impact_frame.spike_count = 32;
    impact_frame.inner_radius = 68.0;
    impact_frame.outer_radius = 520.0;
    impact_frame.ring_radius = 128.0;
    impact_frame.seed = 0x9E01_1A9C;
    let impact_clip = ImpactClip::new(16, 2, impact_frame).with_polarity_alternate(true);

    // GPU VFX: restrained cyan/crimson ki aura & diagonal slash flare -> crisp expanding
    // shockwave ring (zero center cloud wash-out so both 3D fighters stay razor sharp!).
    let vfx_track = AnimeVfxTrack::new()
        .with_key(
            0.0,
            AnimeVfxParams::NONE
                .with_center(focal)
                .with_aura(0.12, 0.20, [0.80, 0.98, 1.0, 0.75], [0.12, 0.76, 1.0, 0.70])
                .with_speedlines(0.12, 64.0, 0.44, [0.75, 0.96, 1.0, 0.62]),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            11.0,
            AnimeVfxParams::NONE
                .with_center(focal)
                .with_aura(
                    0.22,
                    0.22,
                    [0.82, 0.99, 1.0, 0.80],
                    [0.98, 0.18, 0.46, 0.76],
                )
                .with_beam(0.42, -0.25, 0.018, [0.30, 0.95, 1.0, 0.90])
                .with_speedlines(0.24, 72.0, 0.38, [0.85, 0.97, 1.0, 0.68]),
            Curve::ANIME_SNAP,
        )
        .with_key(
            15.0,
            AnimeVfxParams::NONE
                .with_center(focal)
                .with_beam(0.58, -0.25, 0.022, [0.95, 0.99, 1.0, 0.96])
                .with_ring(0.62, 0.15, 0.036)
                .with_speedlines(0.42, 86.0, 0.34, [1.0, 1.0, 1.0, 0.86]),
            Curve::ANIME_SNAP,
        )
        .with_key(
            18.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(0.96, 0.26, 0.062)
                .with_speedlines(0.36, 80.0, 0.34, [0.95, 0.98, 1.0, 0.75]),
            Curve::Linear,
        )
        .with_key(
            20.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(0.92, 0.45, 0.066)
                .with_speedlines(0.32, 76.0, 0.38, [0.90, 0.96, 1.0, 0.70]),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            27.0,
            AnimeVfxParams::NONE
                .with_center(focal)
                .with_ring(0.0, 0.95, 0.05),
            Curve::Linear,
        );

    // GPU Post-FX: radial zoom blur + chromatic split + halation bloom + manga screentone
    // halftone on the noir HitStop + UV shockwave refraction on the clash release.
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_bloom(0.64, 0.46)
                .with_vignette(0.28)
                .with_grain(0.05),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            11.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.20)
                .with_chromatic(0.26)
                .with_bloom(0.62, 0.56)
                .with_vignette(0.32)
                .with_grain(0.06),
            Curve::ANIME_SNAP,
        )
        .with_key(
            15.0,
            AnimePostParams::MANGA_SCREENTONE
                .with_focal_point(focal)
                .with_radial_blur(0.22)
                .with_chromatic(0.45)
                .with_halftone(0.62, 5.2)
                .with_bloom(0.60, 0.64)
                .with_vignette(0.42)
                .with_grain(0.09),
            Curve::ANIME_SNAP,
        )
        .with_key(
            18.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_radial_blur(0.38)
                .with_chromatic(0.60)
                .with_shockwave(0.26, 0.090, 0.76)
                .with_bloom(0.60, 0.72)
                .with_vignette(0.36)
                .with_grain(0.08),
            Curve::Linear,
        )
        .with_key(
            20.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_radial_blur(0.32)
                .with_chromatic(0.56)
                .with_shockwave(0.45, 0.098, 0.74)
                .with_bloom(0.60, 0.70)
                .with_vignette(0.34)
                .with_grain(0.075),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            27.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_shockwave(0.95, 0.08, 0.0)
                .with_bloom(0.66, 0.45)
                .with_vignette(0.28)
                .with_grain(0.05),
            Curve::Linear,
        );

    Shot::new("3D Sakuga Clash", SHOT1_FRAMES)
        .with_background(Color::TRANSPARENT)
        .with_hit_stop(HitStop::new(14, 3))
        .with_shake(TraumaShake::heavy_impact(0x9E01_C1A5).to_impulse(14.0, 0.85, CUTSCENE_FPS))
        .with_speed_lines(speed_lines)
        .with_smear(slash_smear)
        .with_slash(hero_slash)
        .with_slash(rival_slash)
        .with_impact(impact_clip)
        .with_vfx(vfx_track)
        .with_post_fx(post_track)
        .with_transition_out(ShotTransition::flash_white(2))
}

/// Shot 2 (frames 52..72, 20f): Soft theatrical 3D aftermath, floating warm/cyan embers,
/// gentle cinema bloom, and centered `"EPISODE 04"` / `"NEON RONIN"` title card.
fn build_shot2_aftermath() -> Shot {
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.62, 0.62)
                .with_vignette(0.26)
                .with_grain(0.045),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            14.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.66, 0.48)
                .with_vignette(0.30)
                .with_grain(0.05),
            Curve::Linear,
        );

    Shot::new("Neon Aftermath", SHOT2_FRAMES)
        .with_background(Color::TRANSPARENT)
        .with_layer(build_ki_embers_layer(
            "shot2_aftermath_embers",
            SHOT2_FRAMES as f64,
            Vec2::new(16.0, 44.0),
            Vec2::new(-30.0, -104.0),
            0x9E01_AF7E,
            24,
            true,
        ))
        .with_post_fx(post_track)
        .with_transition_in(ShotTransition::flash_white(3))
}

// ============================================================================
// Subtle 2D Atmospheric Overlays (Rain/Wind Streaks & Glowing Ki Embers)
// ============================================================================

fn build_rain_wind_layer(name: &str, seed: u64, count: u32) -> LayerAnimation {
    let mut cels = Vec::with_capacity(4);
    for step in 0..4u64 {
        let mut cel = CelFrame::new();
        let step_seed = seed ^ step.wrapping_mul(0x9E37_79B9);
        for i in 0..count {
            let k = u64::from(i) * 5;
            let x = lerp(40.0, STAGE_W - 40.0, hash_unit(step_seed, k));
            let y = lerp(95.0, STAGE_H - 95.0, hash_unit(step_seed, k + 1));
            let len = lerp(46.0, 128.0, hash_unit(step_seed, k + 2));
            let width = lerp(1.0, 2.0, hash_unit(step_seed, k + 3));
            let alpha = lerp(0.12, 0.28, hash_unit(step_seed, k + 4));

            // Sleek diagonal rooftop wind/rain streak angled gently down-left.
            let dx = -len * 0.42;
            let dy = len * 0.90;
            let mut pb = Path::builder();
            pb.move_to([x, y]);
            pb.line_to([x + dx, y + dy]);
            let tint = if i % 4 == 0 {
                Color::rgba(0.32, 0.94, 1.0, alpha)
            } else {
                Color::rgba(0.84, 0.92, 1.0, alpha * 0.85)
            };
            cel.push_shape(CelShape::new(pb.build()).with_outline(InkOutline::new(tint, width)));
        }
        cels.push(cel);
    }

    let mut sheet = XSheet::new();
    for idx in 0..cels.len() {
        sheet.push_cel(idx, 2);
    }

    LayerAnimation::new(name)
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Loop)
        .with_cels(cels)
        .with_sheet(sheet)
        .with_z_order(10)
}

fn build_ki_embers_layer(
    name: &str,
    duration: f64,
    start_pos: Vec2,
    end_pos: Vec2,
    seed: u64,
    count: u32,
    warm_gold: bool,
) -> LayerAnimation {
    let mut cel = CelFrame::new();
    for i in 0..count {
        let k = u64::from(i) * 5;
        let x = lerp(60.0, STAGE_W - 60.0, hash_unit(seed, k));
        let y = lerp(110.0, STAGE_H - 95.0, hash_unit(seed, k + 1));
        let r = lerp(1.4, 3.6, hash_unit(seed, k + 2));
        let alpha = lerp(0.28, 0.72, hash_unit(seed, k + 3));
        let accent = hash_unit(seed, k + 4);

        let color = if warm_gold && accent > 0.45 {
            Color::rgba(1.0, 0.82, 0.36, alpha)
        } else if accent > 0.68 {
            Color::rgba(1.0, 0.26, 0.56, alpha)
        } else {
            Color::rgba(0.24, 0.96, 1.0, alpha)
        };

        let glow = CelPaint::radial(
            Vec2::new(x, y),
            r * 2.3,
            vec![
                GradientStop::new(0.0, Color::rgba(1.0, 1.0, 1.0, alpha)),
                GradientStop::new(0.36, color),
                GradientStop::new(1.0, color.with_alpha(0.0)),
            ],
        );
        cel.push_shape(CelShape::new(Path::ellipse([x, y], [r * 2.3, r * 2.3])).with_fill(glow));
    }

    let drift = KeyTrack::new()
        .with_key(0.0, Transform2d::from_position(start_pos), Curve::Linear)
        .with_key(duration, Transform2d::from_position(end_pos), Curve::Linear);

    LayerAnimation::new(name)
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(drift)
        .with_z_order(12)
}
