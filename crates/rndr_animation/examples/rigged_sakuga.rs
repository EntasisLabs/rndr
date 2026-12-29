//! "SHINOBI RIG — SPRING & STEEL" — 3-shot, 72-frame (3.0s @ 24fps) 1280x720
//! rigged anime sakuga showcase for `rndr_animation` Wave 2.
//!
//! Demonstrates every Wave 2 rigging and animation system inside a cohesive
//! three-shot twilight shinobi sequence:
//!
//! - Hierarchical [`Skeleton2d`] with cadence-aware [`PoseTrack`] blending
//! - Analytic [`AnimatedTwoBoneIk`] grounded feet and katana arm strikes
//! - 6-bone [`AnimatedFabrikChain`] curving plasma energy ribbon whip
//! - Deterministic Verlet [`SpringBoneChain`] secondary physics (hair, crimson scarf, haori cape)
//! - Weighted [`DeformMesh::ribbon_strip`] and [`DeformMesh::quad_grid`] [`MeshCel`]s with ink [`OutlineLoop`]s
//! - Volume-preserving [`Lattice2d::squash_stretch`] and [`Lattice2d::shear_smear`] on a [`LatticeTrack`]
//! - Head-mounted [`FaceAttachment`] with [`AnimeFaceRig`], [`LipSyncTrack::from_subtitle`], and [`BlinkTrack`]
//! - Animator [`OnionSkinConfig`] (cyan past / magenta future ghosts) and [`SkeletonDebugStyle`] overlays
//! - Sakuga [`SlashRibbon`], radial [`SpeedLines`], alternating B&W [`ImpactFrame`], [`HitStop`], [`TraumaShake`], and [`SubtitleEmphasis::TitleCard`]
//!
//! # Modes
//!
//! - Live interactive looping window (1280x720):
//!   `cargo run -p rndr_animation --example rigged_sakuga`
//! - Fast 8-frame showcase keyframe sheet (includes dedicated onion+skeleton frame):
//!   `cargo run -p rndr_animation --example rigged_sakuga -- --keyframes out/keyframes`
//! - Full 72-frame PNG sequence capture (supports `--frames N`, `--every K`, `--onion`, `--skeleton`, `--reduced-motion`):
//!   `cargo run -p rndr_animation --example rigged_sakuga -- --capture out/frames`
//! - Direct H.264 MP4 export via ffmpeg:
//!   `cargo run -p rndr_animation --example rigged_sakuga -- --mp4 out/shinobi_rig.mp4`

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rndr_animation::{
    hash_unit, lerp, AnimatedFabrikChain, AnimatedTwoBoneIk, AnimationPlugin, AnimationStage,
    AnimeFaceRig, AnimeFaceStyle, AudioChannel, AudioCue, BendDirection, BlinkTrack, BoneDef,
    BoneId, BoneLocal, BrowMood, Cadence, CameraMotion, CameraPose, CelFrame, CelPaint, CelShape,
    Curve, Cutscene, DeformMesh, EventCue, EyeState, FaceAttachment, FrameRate, HitStop,
    ImpactClip, ImpactFrame, ImpactPolarity, InkOutline, KeyTrack, Lattice2d, LatticeTrack,
    LayerAnimation, Letterbox, LipSyncTrack, LoopMode, MeshCel, OnionSkinConfig, ParallaxDepth,
    PoseTrack, RigLayer, RigSlot, Shot, ShotTransition, Skeleton2d, SkeletonDebugStyle, SlashClip,
    SlashRibbon, SpeedLineClip, SpeedLines, SpringBoneChain, SpringBoneConfig, SubtitleCue,
    SubtitleEmphasis, Transform2d, TraumaShake, Vec2, Viseme,
};
use rndr_core::{
    publish_system_appearance, App, Color, GradientStop, LogicalSize, Rect, Schedule,
    SystemAppearance, WindowConfig, World,
};
use rndr_paint::{frame_with_snapshot_frame, Path};
use rndr_render::sequence::{CaptureApp, FfmpegPipe, FrameSequence, PngSequence};
use rndr_render::{encode_png, run, Exporter};

const STAGE_W: f32 = 1280.0;
const STAGE_H: f32 = 720.0;
const CAPTURE_W: u32 = 1280;
const CAPTURE_H: u32 = 720;
const CAPTURE_SCALE: f32 = 1.0;
const CUTSCENE_FPS: f64 = 24.0;
const TOTAL_FRAMES: u64 = 72;

/// Descriptor for one storyboard frame in `--keyframes` mode.
struct KeyframeSpec {
    label: &'static str,
    frame: u64,
    force_animator_overlays: bool,
}

/// Eight showcase PNGs spanning all three shots and Wave 2 rigging features.
const SHOWCASE_KEYFRAMES: &[KeyframeSpec] = &[
    KeyframeSpec {
        label: "01_dialogue_open",
        frame: 6,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "02_dialogue_blink_glare",
        frame: 18,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "03_ik_crouch_squash",
        frame: 30,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "04_ik_dash_stretch",
        frame: 40,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "05_animator_onion_skeleton",
        frame: 38,
        force_animator_overlays: true,
    },
    KeyframeSpec {
        label: "06_fabrik_whip_slash",
        frame: 52,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "07_impact_flash",
        frame: 54,
        force_animator_overlays: false,
    },
    KeyframeSpec {
        label: "08_aftermath_title",
        frame: 66,
        force_animator_overlays: false,
    },
];

#[derive(Clone, Copy)]
struct VisualFlags {
    onion: bool,
    skeleton: bool,
    reduced_motion: bool,
}

enum RunMode {
    Live,
    Keyframes(PathBuf),
    Capture {
        dir: PathBuf,
        frames: u64,
        every: u64,
    },
    Mp4 {
        file: PathBuf,
        frames: u64,
    },
}

struct CliOptions {
    mode: RunMode,
    flags: VisualFlags,
}

/// Resource carrying CLI visual toggles into `Schedule::Startup` for live mode.
struct LiveFlags(VisualFlags);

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
        RunMode::Capture { dir, frames, every } => run_capture(&dir, frames, every, options.flags),
        RunMode::Mp4 { file, frames } => run_mp4(&file, frames, options.flags),
    };

    if let Err(err) = result {
        eprintln!("rigged_sakuga failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
SHINOBI RIG — SPRING & STEEL — rndr_animation Wave 2 showcase

USAGE:
    rigged_sakuga [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Render 8 showcase PNGs into <DIR> (fast visual sheet)
    --capture <DIR>     Render PNG sequence into <DIR>/frame_0000.png..
    --mp4 <FILE>        Encode H.264 MP4 directly via ffmpeg
    --frames <N>        Override frame count for --capture / --mp4 (default: 72)
    --every <K>         Render every K-th frame in --capture mode (default: 1)
    --onion             Enable animator OnionSkinConfig (cyan past / magenta future)
    --skeleton          Enable SkeletonDebugStyle bone diamonds & IK crosshairs
    --reduced-motion    Publish SystemAppearance::reduced_motion = true
    -h, --help          Show this help message

Without --keyframes, --capture, or --mp4, opens a live looping 1280x720 window."
    );
}

fn parse_args() -> Result<Option<CliOptions>, String> {
    let mut args = std::env::args().skip(1);
    let mut keyframes_dir: Option<PathBuf> = None;
    let mut capture_dir: Option<PathBuf> = None;
    let mut mp4_file: Option<PathBuf> = None;
    let mut frames = TOTAL_FRAMES;
    let mut every = 1u64;
    let mut onion = false;
    let mut skeleton = false;
    let mut reduced_motion = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--onion" => {
                onion = true;
            }
            "--skeleton" => {
                skeleton = true;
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
            "--every" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--every requires a positive integer".to_string())?;
                let parsed: u64 = value
                    .parse()
                    .map_err(|_| format!("invalid --every value: {value}"))?;
                if parsed == 0 {
                    return Err("--every must be at least 1".to_string());
                }
                every = parsed;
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
        RunMode::Capture { dir, frames, every }
    } else if let Some(file) = mp4_file {
        RunMode::Mp4 { file, frames }
    } else {
        RunMode::Live
    };

    Ok(Some(CliOptions {
        mode,
        flags: VisualFlags {
            onion,
            skeleton,
            reduced_motion,
        },
    }))
}

fn spawn_live_cutscene(world: &mut World) {
    let flags = world.resource::<LiveFlags>().map_or(
        VisualFlags {
            onion: false,
            skeleton: false,
            reduced_motion: false,
        },
        |res| res.0,
    );
    let cutscene = Arc::new(build_cutscene(LoopMode::Loop, flags.onion, flags.skeleton));
    let entity = AnimationStage::spawn(world, cutscene);
    if flags.reduced_motion {
        if let Some(stage) = world.get_mut::<AnimationStage>(entity) {
            stage.set_reduced_motion_override(Some(true));
        }
    }
}

fn run_live(flags: VisualFlags) {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "SHINOBI RIG — SPRING & STEEL".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.world_mut().insert_resource(LiveFlags(flags));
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
    app.add_system(Schedule::Startup, spawn_live_cutscene);
    run(app);
}

fn setup_headless_capture(
    cutscene: &Arc<Cutscene>,
    reduced_motion: bool,
) -> Result<(CaptureApp, rndr_core::Entity), Box<dyn std::error::Error>> {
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
    let entity = AnimationStage::spawn(capture.app.world_mut(), Arc::clone(cutscene));
    Ok((capture, entity))
}

fn render_sought_frame(
    capture: &mut CaptureApp,
    entity: rndr_core::Entity,
    gpu: &mut Exporter,
    frame_idx: u64,
    out_path: &FsPath,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(stage) = capture.app.world_mut().get_mut::<AnimationStage>(entity) {
        stage.player_mut().pause();
        stage.player_mut().seek_frame(frame_idx as f64);
    }
    let (_, image) = frame_with_snapshot_frame(&mut capture.app, |world, frame| {
        gpu.render_frame(Some(world), frame, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)
    });
    let rgba = image?;
    let png = encode_png(&rgba)?;
    std::fs::write(out_path, png)?;
    Ok(())
}

fn run_keyframes(out_dir: &FsPath, flags: VisualFlags) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let cutscene = Arc::new(build_cutscene(LoopMode::Once, flags.onion, flags.skeleton));
    let (mut capture, entity) = setup_headless_capture(&cutscene, flags.reduced_motion)?;

    // Dedicated animator-mode instance with BOTH onion skin and skeleton debug active
    // so `05_animator_onion_skeleton_f0038.png` always proves animator tooling.
    let anim_cutscene = Arc::new(build_cutscene(LoopMode::Once, true, true));
    let (mut anim_capture, anim_entity) =
        setup_headless_capture(&anim_cutscene, flags.reduced_motion)?;

    let mut gpu = Exporter::new()?;

    for spec in SHOWCASE_KEYFRAMES {
        let filename = format!("{}_f{:04}.png", spec.label, spec.frame);
        let path = out_dir.join(&filename);
        if spec.force_animator_overlays {
            render_sought_frame(&mut anim_capture, anim_entity, &mut gpu, spec.frame, &path)?;
        } else {
            render_sought_frame(&mut capture, entity, &mut gpu, spec.frame, &path)?;
        }
        println!("wrote {}", path.display());
    }

    println!(
        "rendered {} keyframes ({}x{}, onion={}, skeleton={}, reduced_motion={})",
        SHOWCASE_KEYFRAMES.len(),
        CAPTURE_W,
        CAPTURE_H,
        flags.onion,
        flags.skeleton,
        flags.reduced_motion,
    );
    Ok(())
}

fn run_capture(
    out_dir: &FsPath,
    frame_count: u64,
    every: u64,
    flags: VisualFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once, flags.onion, flags.skeleton));
    let (mut capture, entity) = setup_headless_capture(&cutscene, flags.reduced_motion)?;
    let mut gpu = Exporter::new()?;
    let mut sink = PngSequence::new(out_dir, "frame_{index:04}.png")?;

    if every == 1 {
        let sequence = FrameSequence::new(CUTSCENE_FPS, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?
            .with_max_substep(Duration::ZERO);
        sequence.render(
            &mut capture,
            &mut gpu,
            frame_count,
            &mut sink,
            |_index, _time, _app| {},
        )?;
        println!(
            "captured {} frames to {} ({}x{} @ {}fps, onion={}, skeleton={}, reduced_motion={})",
            sink.written(),
            out_dir.display(),
            CAPTURE_W,
            CAPTURE_H,
            CUTSCENE_FPS,
            flags.onion,
            flags.skeleton,
            flags.reduced_motion,
        );
    } else {
        let mut written = 0u64;
        let mut frame_idx = 0u64;
        while frame_idx < frame_count {
            let path = sink.path(frame_idx)?;
            render_sought_frame(&mut capture, entity, &mut gpu, frame_idx, &path)?;
            written += 1;
            frame_idx = frame_idx.saturating_add(every);
        }
        println!(
            "captured {written} strided frames (every {every}) to {} ({}x{}, onion={}, skeleton={}, reduced_motion={})",
            out_dir.display(),
            CAPTURE_W,
            CAPTURE_H,
            flags.onion,
            flags.skeleton,
            flags.reduced_motion,
        );
    }

    Ok(())
}

fn run_mp4(
    mp4_path: &FsPath,
    frame_count: u64,
    flags: VisualFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = mp4_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let cutscene = Arc::new(build_cutscene(LoopMode::Once, flags.onion, flags.skeleton));
    let (mut capture, _entity) = setup_headless_capture(&cutscene, flags.reduced_motion)?;
    let mut gpu = Exporter::new()?;
    let sequence = FrameSequence::new(CUTSCENE_FPS, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?
        .with_max_substep(Duration::ZERO);
    let mut pipe = FfmpegPipe::new(mp4_path, CAPTURE_W, CAPTURE_H, CUTSCENE_FPS)?;
    sequence.render(
        &mut capture,
        &mut gpu,
        frame_count,
        &mut pipe,
        |_index, _time, _app| {},
    )?;
    println!(
        "encoded {} ({frame_count} frames, {}x{} @ {}fps, onion={}, skeleton={}, reduced_motion={})",
        mp4_path.display(),
        CAPTURE_W,
        CAPTURE_H,
        CUTSCENE_FPS,
        flags.onion,
        flags.skeleton,
        flags.reduced_motion,
    );
    Ok(())
}

// ============================================================================
// Twilight Shinobi Palette
// ============================================================================

struct ShinobiPalette {
    skin_base: Color,
    skin_shadow: Color,
    hair_base: Color,
    hair_shadow: Color,
    suit_base: Color,
    suit_shadow: Color,
    armor_base: Color,
    armor_shadow: Color,
    scarf_root: Color,
    scarf_mid: Color,
    scarf_tip: Color,
    cape_root: Color,
    cape_mid: Color,
    cape_tip: Color,
    rim_violet: Color,
    rim_cyan: Color,
    gold_accent: Color,
    ink_bold: InkOutline,
    ink_fine: InkOutline,
}

fn palette() -> ShinobiPalette {
    ShinobiPalette {
        skin_base: Color::rgb(0.98, 0.87, 0.79),
        skin_shadow: Color::rgb(0.82, 0.65, 0.68),
        hair_base: Color::rgb(0.085, 0.105, 0.21),
        hair_shadow: Color::rgb(0.042, 0.050, 0.115),
        suit_base: Color::rgb(0.11, 0.125, 0.22),
        suit_shadow: Color::rgb(0.055, 0.062, 0.125),
        armor_base: Color::rgb(0.22, 0.24, 0.36),
        armor_shadow: Color::rgb(0.11, 0.12, 0.21),
        scarf_root: Color::rgb(0.74, 0.09, 0.20),
        scarf_mid: Color::rgb(0.94, 0.16, 0.25),
        scarf_tip: Color::rgb(1.0, 0.34, 0.30),
        cape_root: Color::rgb(0.13, 0.13, 0.25),
        cape_mid: Color::rgb(0.09, 0.09, 0.19),
        cape_tip: Color::rgb(0.24, 0.15, 0.38),
        rim_violet: Color::rgba(0.72, 0.50, 1.0, 0.85),
        rim_cyan: Color::rgba(0.26, 0.94, 1.0, 0.88),
        gold_accent: Color::rgb(0.98, 0.78, 0.36),
        ink_bold: InkOutline::new(Color::rgb(0.045, 0.035, 0.085), 2.8),
        ink_fine: InkOutline::new(Color::rgb(0.055, 0.045, 0.10), 1.9),
    }
}

fn animator_onion_config() -> OnionSkinConfig {
    OnionSkinConfig {
        past_frames: 3,
        future_frames: 2,
        frame_step: 2,
        cadence: Some(Cadence::OnTwos),
        past_rgba: [0.16, 0.84, 1.0, 0.86],
        future_rgba: [1.0, 0.28, 0.66, 0.86],
        max_alpha: 0.46,
        min_alpha: 0.14,
        fade_power: 1.25,
    }
}

fn animator_skeleton_style() -> SkeletonDebugStyle {
    SkeletonDebugStyle {
        bone_fill: Color::rgba(0.20, 0.86, 1.0, 0.36),
        bone_outline: Color::rgba(0.84, 0.97, 1.0, 0.96),
        joint_color: Color::rgba(1.0, 0.86, 0.26, 0.98),
        root_color: Color::rgba(0.24, 0.98, 0.56, 1.0),
        ik_target_color: Color::rgba(1.0, 0.26, 0.62, 1.0),
        bone_width: 13.0,
        joint_radius: 5.0,
        outline_width: 1.8,
    }
}

// ============================================================================
// Cutscene Director — "SHINOBI RIG — SPRING & STEEL" (3 shots, 72 frames @ 24fps)
// ============================================================================

fn build_cutscene(loop_mode: LoopMode, enable_onion: bool, enable_skeleton: bool) -> Cutscene {
    // Shot 1 subtitle drives live lip-sync via LipSyncTrack::from_subtitle.
    let shot1_subtitle = SubtitleCue::new("Feel the wind... watch the blade!", 2, 22)
        .with_speaker("REN")
        .with_emphasis(SubtitleEmphasis::Normal)
        .with_reveal_frames(8);

    let shot2_subtitle = SubtitleCue::new("SPRING & STEEL — LUNGE!", 34, 46)
        .with_speaker("REN")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(4);

    let title_card = SubtitleCue::new("SPRING & STEEL — WAVE II", 61, 71)
        .with_speaker("RNDR ANIMATION")
        .with_emphasis(SubtitleEmphasis::TitleCard);

    let shot1 = build_shot1_wind_and_resolve(&shot1_subtitle, enable_onion, enable_skeleton);
    let shot2 = build_shot2_spring_and_steel(enable_onion, enable_skeleton);
    let shot3 = build_shot3_phantom_whip(enable_onion, enable_skeleton);

    Cutscene::new("SHINOBI RIG — SPRING & STEEL")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(STAGE_W, STAGE_H))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(loop_mode)
        .add_shot(shot1)
        .add_shot(shot2)
        .add_shot(shot3)
        .add_subtitle(shot1_subtitle)
        .add_subtitle(shot2_subtitle)
        .add_subtitle(title_card)
        // Frame-accurate audio & SFX cues
        .add_audio(AudioCue::new("twilight_shinobi_ost", AudioChannel::Bgm, 0).with_volume(0.76))
        .add_audio(AudioCue::new("temple_wind_gust", AudioChannel::Ambience, 0).with_volume(0.62))
        .add_audio(AudioCue::new("scarf_snap_wind", AudioChannel::Sfx, 14).with_volume(0.80))
        .add_audio(AudioCue::new("terrace_foot_plant", AudioChannel::Sfx, 29).with_volume(0.88))
        .add_audio(
            AudioCue::new("katana_leap_draw", AudioChannel::Sfx, 36)
                .with_volume(0.95)
                .with_pitch(1.06),
        )
        .add_audio(AudioCue::new("phantom_whip_crack", AudioChannel::Sfx, 51).with_volume(1.0))
        .add_audio(AudioCue::new("final_cut_impact", AudioChannel::Sfx, 54).with_volume(1.0))
        // Application / choreography synchronization events
        .add_event(EventCue::new("dialogue_glare", 15).with_payload("ren_glare_shift"))
        .add_event(EventCue::new("dash_launch", 36).with_payload("squash_to_stretch"))
        .add_event(EventCue::new("whip_impact", 54).with_payload("hitstop_bw_flash"))
        .add_event(EventCue::new("title_card", 61).with_payload("SPRING & STEEL — WAVE II"))
}

// ============================================================================
// Shot 1 — "Wind & Resolve" (Global frames 0..24, 24 frames)
// ============================================================================

fn build_shot1_wind_and_resolve(
    subtitle: &SubtitleCue,
    enable_onion: bool,
    enable_skeleton: bool,
) -> Shot {
    let rig = build_closeup_rig(subtitle, enable_onion, enable_skeleton);

    let whip_out = ShotTransition::WhipPan {
        angle_rad: -0.14,
        duration_frames: 3,
        streak_rgba: [0.12, 0.07, 0.24, 0.92],
    };

    Shot::new("Wind & Resolve", 24)
        .with_background(Color::rgb(0.032, 0.042, 0.135))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(640.0, 355.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(626.0, 338.0)).with_zoom(1.15),
            ease_power: 1.8,
        })
        .with_layer(build_twilight_sky_layer(
            Vec2::new(925.0, 212.0),
            86.0,
            false,
        ))
        .with_layer(build_twilight_clouds_layer(-30, -18.0, 56.0, 24.0))
        .with_layer(build_distant_temple_layer(Vec2::new(955.0, 468.0), 0.96))
        .with_rig_layer(rig)
        .with_layer(build_wind_petals_layer(
            "fg_petals_shot1",
            24.0,
            Vec2::new(150.0, -24.0),
            Vec2::new(-290.0, 48.0),
            0x51A0_0001,
            24,
        ))
        .with_transition_in(ShotTransition::fade_black(4))
        .with_transition_out(whip_out)
}

fn build_closeup_rig(
    subtitle: &SubtitleCue,
    enable_onion: bool,
    enable_skeleton: bool,
) -> RigLayer {
    let p = palette();
    let mut skel = Skeleton2d::new();

    // Articulated upper-body spine -> chest -> neck -> head (pointing upward: -FRAC_PI_2).
    let spine =
        skel.add_bone(BoneDef::new("spine", None, 78.0).with_rest(
            BoneLocal::from_translation(Vec2::new(618.0, 566.0)).with_rotation(-FRAC_PI_2),
        ));
    let chest = skel.add_bone(
        BoneDef::new("chest", Some(spine), 74.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(78.0, 0.0)).with_rotation(0.02)),
    );
    let neck = skel.add_bone(
        BoneDef::new("neck", Some(chest), 32.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(74.0, 0.0)).with_rotation(-0.02)),
    );
    let head = skel.add_bone(
        BoneDef::new("head", Some(neck), 124.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(32.0, 0.0)).with_rotation(0.04)),
    );

    // 5-bone flowing side hair lock SpringBoneChain attached to left temple of head.
    let mut hair_bones = Vec::with_capacity(5);
    let hair_0 = skel.add_bone(
        BoneDef::new("hair_lock_0", Some(head), 36.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(76.0, -56.0)).with_rotation(-2.12)),
    );
    hair_bones.push(hair_0);
    let mut prev_hair = hair_0;
    for i in 1..5 {
        let seg = skel.add_bone(
            BoneDef::new(format!("hair_lock_{i}"), Some(prev_hair), 34.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(35.0, 0.0)).with_rotation(-0.08)),
        );
        hair_bones.push(seg);
        prev_hair = seg;
    }

    // 6-bone crimson scarf SpringBoneChain attached to neck collar, streaming leftward.
    let mut scarf_bones = Vec::with_capacity(6);
    let scarf_0 = skel.add_bone(
        BoneDef::new("scarf_0", Some(neck), 56.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(14.0, -44.0)).with_rotation(-1.72)),
    );
    scarf_bones.push(scarf_0);
    let mut prev_scarf = scarf_0;
    for i in 1..6 {
        let seg = skel.add_bone(
            BoneDef::new(format!("scarf_{i}"), Some(prev_scarf), 56.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(56.0, 0.0)).with_rotation(0.03)),
        );
        scarf_bones.push(seg);
        prev_scarf = seg;
    }

    // Weighted DeformMesh::ribbon_strip for the 6-bone crimson scarf with dark ink OutlineLoop.
    let scarf_mesh = DeformMesh::ribbon_strip(
        &scarf_bones,
        &skel,
        &[28.0, 32.0, 29.0, 24.0, 17.0, 6.0],
        &[p.scarf_root, p.scarf_mid, p.scarf_tip],
        4,
    );
    let scarf_cel = MeshCel::new(scarf_mesh)
        .with_outline(p.ink_bold)
        .with_z_order(-4);

    // Weighted DeformMesh::ribbon_strip for the 5-bone flowing hair lock.
    let hair_lock_mesh = DeformMesh::ribbon_strip(
        &hair_bones,
        &skel,
        &[15.0, 14.0, 11.5, 8.0, 2.5],
        &[
            p.hair_base,
            Color::rgb(0.11, 0.13, 0.28),
            Color::rgb(0.24, 0.22, 0.44),
        ],
        4,
    );
    let hair_lock_cel = MeshCel::new(hair_lock_mesh)
        .with_outline(p.ink_fine)
        .with_z_order(4);

    // Subtle breathing & intense resolve shift on spine/chest/neck/head.
    let pose_0 = skel.rest_pose();
    let mut pose_breath = skel.rest_pose();
    pose_breath.set_rotation(chest, 0.045);
    pose_breath.set_rotation(head, 0.085);

    let mut pose_glare = skel.rest_pose();
    pose_glare.set_rotation(spine, -FRAC_PI_2 + 0.05);
    pose_glare.set_rotation(chest, 0.05);
    pose_glare.set_rotation(neck, -0.04);
    pose_glare.set_rotation(head, -0.06);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnTwos)
        .with_key(0.0, pose_0, Curve::EASE_IN_OUT_CUBIC)
        .with_key(10.0, pose_breath, Curve::ANIME_SNAP)
        .with_key(16.0, pose_glare.clone(), Curve::EASE_OUT_EXPO)
        .with_key(23.0, pose_glare, Curve::Linear);

    // Gusting wind track sweeping scarf & hair locks into a vivid S-wave across the close-up.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-1850.0, -380.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(6.0, Vec2::new(-3100.0, -960.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(12.0, Vec2::new(-2200.0, 420.0), Curve::ANIME_SNAP)
        .with_key(18.0, Vec2::new(-3650.0, -820.0), Curve::EASE_OUT_EXPO)
        .with_key(23.0, Vec2::new(-2700.0, -240.0), Curve::Linear);

    // Live talking & blinking FaceAttachment mounted on the head bone.
    let lip_sync = LipSyncTrack::from_subtitle(subtitle, FrameRate::FPS_24, Cadence::OnTwos);
    let blinks = BlinkTrack::new(48, 0x51A0_B11A)
        // Natural 4-frame anime mid-shot blink around frame 11
        .with_eye_override(10, 11, EyeState::HalfBlink)
        .with_eye_override(11, 13, EyeState::Closed)
        .with_eye_override(13, 14, EyeState::HalfBlink)
        // Fierce battle glare shift for the second half of the line
        .with_eye_override(15, 24, EyeState::Glare)
        .with_brow_key(0, BrowMood::Neutral)
        .with_brow_key(14, BrowMood::Fierce);

    let face_style = AnimeFaceStyle {
        eye_color: Color::rgb(0.22, 0.44, 0.90),
        iris_highlight: Color::rgb(0.54, 0.96, 1.0),
        sclera_color: Color::rgb(0.98, 0.98, 1.0),
        skin_shadow: Color::rgba(0.80, 0.62, 0.68, 0.64),
        mouth_interior: Color::rgb(0.36, 0.08, 0.16),
        tongue_color: Color::rgb(0.88, 0.40, 0.46),
        teeth_color: Color::rgb(0.99, 0.99, 1.0),
        ink: InkOutline::new(Color::rgb(0.055, 0.04, 0.11), 2.7),
        eye_spacing: 62.0,
        eye_size: Vec2::new(29.0, 31.0),
        mouth_offset: Vec2::new(0.0, 44.0),
        mouth_scale: 1.16,
    };

    // Rotate +FRAC_PI_2 to cancel head's upward -FRAC_PI_2 so face renders upright.
    let face = FaceAttachment::new(head, AnimeFaceRig::new(face_style))
        .with_offset(Transform2d::from_position(Vec2::new(58.0, 2.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(lip_sync)
        .with_blinks(blinks)
        .with_z_order(2)
        .with_global_frame_sync(true);

    // Rigid bone-attached cel slots (shoulders/collar, back hair, head, front bangs, scarf collar).
    let upright_on_head = Transform2d::from_position(Vec2::new(58.0, 0.0)).with_rotation(FRAC_PI_2);
    let upright_on_chest =
        Transform2d::from_position(Vec2::new(42.0, 0.0)).with_rotation(FRAC_PI_2);
    let upright_on_neck = Transform2d::from_position(Vec2::new(14.0, 0.0)).with_rotation(FRAC_PI_2);

    let mut rig = RigLayer::new("ren_closeup", skel)
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(0)
        .with_poses(poses)
        .with_spring_chain(SpringBoneChain::new(
            "hair_lock",
            hair_bones,
            SpringBoneConfig::hair()
                .with_stiffness(26.0)
                .with_damping(0.14)
                .with_max_angle_rad(0.82),
        ))
        .with_spring_chain(SpringBoneChain::new(
            "crimson_scarf",
            scarf_bones,
            SpringBoneConfig::scarf()
                .with_stiffness(11.0)
                .with_damping(0.10)
                .with_max_angle_rad(1.05)
                .with_inertia(1.15),
        ))
        .with_wind(wind)
        .with_slot(
            RigSlot::new("back_hair", head, build_closeup_back_hair_cel(&p))
                .with_offset(upright_on_head)
                .with_z_order(-8),
        )
        .with_slot(
            RigSlot::new("shoulders", chest, build_closeup_shoulders_cel(&p))
                .with_offset(upright_on_chest)
                .with_z_order(-5),
        )
        .with_mesh(scarf_cel)
        .with_slot(
            RigSlot::new("neck_column", neck, build_closeup_neck_cel(&p))
                .with_offset(upright_on_neck)
                .with_z_order(-2),
        )
        .with_slot(
            RigSlot::new("head_sculpt", head, build_closeup_head_cel(&p))
                .with_offset(upright_on_head)
                .with_z_order(0),
        )
        .with_face(face)
        .with_mesh(hair_lock_cel)
        .with_slot(
            RigSlot::new("front_hair_spikes", head, build_closeup_front_hair_cel(&p))
                .with_offset(upright_on_head)
                .with_z_order(6),
        )
        .with_slot(
            RigSlot::new("scarf_collar", neck, build_closeup_collar_cel(&p))
                .with_offset(upright_on_neck)
                .with_z_order(8),
        );

    if enable_onion {
        rig = rig.with_onion_skin(animator_onion_config());
    }
    if enable_skeleton {
        rig = rig.with_debug_skeleton(animator_skeleton_style());
    }
    rig
}

fn build_closeup_back_hair_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let silhouette = Path::polygon(&[
        [-84.0, 26.0],
        [-118.0, 8.0],
        [-94.0, -14.0],
        [-126.0, -48.0],
        [-92.0, -64.0],
        [-106.0, -104.0],
        [-58.0, -102.0],
        [-42.0, -138.0],
        [4.0, -118.0],
        [38.0, -142.0],
        [56.0, -106.0],
        [102.0, -104.0],
        [84.0, -66.0],
        [116.0, -44.0],
        [86.0, -16.0],
        [106.0, 12.0],
        [72.0, 32.0],
        [52.0, 56.0],
        [-52.0, 56.0],
    ]);
    let rim = Path::polygon(&[
        [4.0, -120.0],
        [40.0, -144.0],
        [58.0, -108.0],
        [106.0, -106.0],
        [88.0, -66.0],
        [120.0, -44.0],
        [92.0, -14.0],
        [76.0, -24.0],
        [96.0, -48.0],
        [72.0, -66.0],
        [86.0, -96.0],
        [48.0, -94.0],
        [34.0, -124.0],
        [0.0, -104.0],
    ]);
    cel.push_shape(
        CelShape::new(silhouette)
            .with_fill(p.hair_shadow)
            .with_rim_highlight(rim, p.rim_violet)
            .with_outline(p.ink_bold),
    );
    cel
}

fn build_closeup_shoulders_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    // Broad shinobi coat shoulders extending across the lower close-up frame.
    let torso = Path::polygon(&[
        [-195.0, 170.0],
        [-168.0, 48.0],
        [-112.0, 6.0],
        [-52.0, -14.0],
        [54.0, -14.0],
        [118.0, 8.0],
        [174.0, 52.0],
        [202.0, 170.0],
    ]);
    let shadow = Path::polygon(&[
        [-205.0, 175.0],
        [-176.0, 44.0],
        [-45.0, -10.0],
        [-8.0, 175.0],
    ]);
    let right_rim = Path::polygon(&[
        [52.0, -16.0],
        [122.0, 4.0],
        [182.0, 50.0],
        [205.0, 165.0],
        [186.0, 165.0],
        [162.0, 58.0],
        [110.0, 18.0],
        [44.0, -4.0],
    ]);
    cel.push_shape(
        CelShape::new(torso)
            .with_fill(p.suit_base)
            .with_cel_shadow(shadow, p.suit_shadow)
            .with_rim_highlight(right_rim, p.rim_violet)
            .with_outline(p.ink_bold),
    );

    // Layered metallic shoulder pauldron plates with cyan edge highlights.
    for side in [-1.0_f32, 1.0_f32] {
        let pauldron = Path::polygon(&[
            [side * 76.0, -2.0],
            [side * 138.0, 14.0],
            [side * 168.0, 58.0],
            [side * 108.0, 54.0],
            [side * 66.0, 26.0],
        ]);
        let rim_strip = Path::polygon(&[
            [side * 76.0, -2.0],
            [side * 138.0, 14.0],
            [side * 168.0, 58.0],
            [side * 154.0, 58.0],
            [side * 128.0, 22.0],
            [side * 72.0, 8.0],
        ]);
        cel.push_shape(
            CelShape::new(pauldron)
                .with_fill(p.armor_base)
                .with_rim_highlight(rim_strip, p.rim_cyan)
                .with_outline(p.ink_fine),
        );
    }

    // Center shinobi wrap lapels + subtle gold clasp emblem.
    let lapel = Path::polygon(&[
        [-42.0, 0.0],
        [0.0, 86.0],
        [42.0, 0.0],
        [24.0, 155.0],
        [-24.0, 155.0],
    ]);
    cel.push_shape(
        CelShape::new(lapel)
            .with_fill(p.suit_shadow)
            .with_outline(p.ink_fine),
    );
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [0.0, 72.0],
            [11.0, 86.0],
            [0.0, 100.0],
            [-11.0, 86.0],
        ]))
        .with_fill(p.gold_accent)
        .with_outline(p.ink_fine),
    );
    cel
}

fn build_closeup_neck_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let neck = Path::polygon(&[[-28.0, -36.0], [28.0, -36.0], [34.0, 24.0], [-34.0, 24.0]]);
    let chin_shadow = Path::polygon(&[[-30.0, -36.0], [30.0, -36.0], [22.0, 2.0], [-24.0, 6.0]]);
    cel.push_shape(
        CelShape::new(neck)
            .with_fill(p.skin_base)
            .with_cel_shadow(chin_shadow, p.skin_shadow)
            .with_outline(p.ink_fine),
    );
    cel
}

fn build_closeup_head_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();

    // Ears
    for side in [-1.0_f32, 1.0_f32] {
        let ear = Path::polygon(&[
            [side * 66.0, -8.0],
            [side * 82.0, -14.0],
            [side * 80.0, 18.0],
            [side * 64.0, 24.0],
        ]);
        cel.push_shape(
            CelShape::new(ear)
                .with_fill(p.skin_base)
                .with_outline(p.ink_fine),
        );
    }

    // Crisp anime jawline & cheek silhouette centered on nose bridge (0, 0).
    let mut face = Path::builder();
    face.move_to([-68.0, -44.0])
        .line_to([68.0, -44.0])
        .cubic_to([70.0, 6.0], [64.0, 38.0], [42.0, 58.0])
        .cubic_to([22.0, 74.0], [8.0, 80.0], [0.0, 82.0])
        .cubic_to([-8.0, 80.0], [-22.0, 74.0], [-42.0, 58.0])
        .cubic_to([-64.0, 38.0], [-70.0, 6.0], [-68.0, -44.0])
        .close();

    // Cool left-side anime cel shadow along cheek and jaw.
    let cheek_shadow = Path::polygon(&[
        [-74.0, -50.0],
        [-36.0, -50.0],
        [-44.0, 34.0],
        [4.0, 78.0],
        [0.0, 88.0],
        [-74.0, 60.0],
    ]);
    // Subtle moonlit rim light along right cheekbone.
    let cheek_rim = Path::polygon(&[
        [58.0, -40.0],
        [74.0, -40.0],
        [72.0, 38.0],
        [42.0, 66.0],
        [36.0, 58.0],
        [58.0, 34.0],
    ]);

    cel.push_shape(
        CelShape::new(face.build())
            .with_fill(p.skin_base)
            .with_cel_shadow(cheek_shadow, p.skin_shadow)
            .with_rim_highlight(cheek_rim, Color::rgba(1.0, 0.94, 0.86, 0.65))
            .with_outline(p.ink_bold),
    );

    // Subtle anime nose bridge tick (positioned cleanly between eyes & mouth).
    let mut nose = Path::builder();
    nose.move_to([2.0, 14.0])
        .line_to([-3.0, 24.0])
        .line_to([4.0, 26.0]);
    cel.push_shape(CelShape::new(nose.build()).with_outline(p.ink_fine));
    cel
}

fn build_closeup_front_hair_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    // Swept anime bangs arching clearly ABOVE the eyes and brows so expressions read cleanly.
    let bangs = Path::polygon(&[
        [-84.0, -18.0],
        [-72.0, -68.0],
        [-38.0, -112.0],
        [8.0, -120.0],
        [56.0, -104.0],
        [84.0, -58.0],
        [86.0, -12.0],
        [68.0, 8.0],
        [64.0, -34.0],
        [46.0, -46.0],
        [32.0, -28.0],
        [18.0, -50.0],
        [2.0, -24.0],
        [-12.0, -52.0],
        [-34.0, -32.0],
        [-48.0, -48.0],
        [-64.0, -26.0],
        [-68.0, 10.0],
    ]);
    let bang_shadow = Path::polygon(&[[-88.0, -56.0], [0.0, -62.0], [-18.0, -18.0], [-88.0, 16.0]]);
    let crown_rim = Path::polygon(&[
        [-14.0, -122.0],
        [12.0, -124.0],
        [60.0, -108.0],
        [88.0, -58.0],
        [76.0, -52.0],
        [48.0, -94.0],
        [8.0, -108.0],
        [-22.0, -106.0],
    ]);
    cel.push_shape(
        CelShape::new(bangs)
            .with_fill(p.hair_base)
            .with_cel_shadow(bang_shadow, p.hair_shadow)
            .with_rim_highlight(crown_rim, p.rim_cyan)
            .with_outline(p.ink_bold),
    );

    // Classic anime hair sheen highlight band across upper crown.
    let sheen = Path::polygon(&[
        [-36.0, -76.0],
        [0.0, -86.0],
        [38.0, -74.0],
        [28.0, -64.0],
        [0.0, -74.0],
        [-26.0, -65.0],
    ]);
    cel.push_shape(CelShape::new(sheen).with_fill(Color::rgba(0.42, 0.56, 0.98, 0.42)));
    cel
}

fn build_closeup_collar_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    // High crimson shinobi scarf wrapped snugly around the neck.
    let wrap = Path::polygon(&[
        [-68.0, -8.0],
        [-44.0, -20.0],
        [44.0, -20.0],
        [68.0, -6.0],
        [62.0, 32.0],
        [14.0, 42.0],
        [-18.0, 42.0],
        [-64.0, 30.0],
    ]);
    let fold_shadow = Path::polygon(&[[-68.0, 8.0], [66.0, 4.0], [62.0, 36.0], [-64.0, 36.0]]);
    let rim = Path::polygon(&[[20.0, -22.0], [68.0, -8.0], [64.0, 6.0], [24.0, -8.0]]);
    cel.push_shape(
        CelShape::new(wrap)
            .with_fill(p.scarf_mid)
            .with_cel_shadow(fold_shadow, p.scarf_root)
            .with_rim_highlight(rim, p.scarf_tip)
            .with_outline(p.ink_bold),
    );

    // Dynamic cloth fold ink lines.
    cel.push_shape(CelShape::new(Path::line([-42.0, 6.0], [38.0, 14.0])).with_outline(p.ink_fine));
    cel.push_shape(CelShape::new(Path::line([-26.0, 22.0], [44.0, 24.0])).with_outline(p.ink_fine));
    cel
}

// ============================================================================
// Shot 2 — "Spring & Steel" (Global frames 24..48, 24 frames)
// ============================================================================

fn build_shot2_spring_and_steel(enable_onion: bool, enable_skeleton: bool) -> Shot {
    let rig = build_shot2_fullbody_rig(enable_onion, enable_skeleton);

    let whip_in = ShotTransition::WhipPan {
        angle_rad: -0.14,
        duration_frames: 3,
        streak_rgba: [0.12, 0.07, 0.24, 0.92],
    };
    let slash_out = ShotTransition::SlashCut {
        angle_rad: -0.34,
        duration_frames: 3,
        glow_rgba: [0.22, 0.94, 1.0, 1.0],
        slash_width: 15.0,
    };

    Shot::new("Spring & Steel", 24)
        .with_background(Color::rgb(0.032, 0.042, 0.135))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(590.0, 382.0))
                .with_zoom(1.02)
                .with_roll(-0.015),
            to: CameraPose::at(Vec2::new(685.0, 354.0))
                .with_zoom(1.08)
                .with_roll(-0.04),
            ease_power: 1.9,
        })
        .with_shake(TraumaShake::subtle_rumble(0x52A0_0002).to_impulse(10.0, 0.65, CUTSCENE_FPS))
        .with_layer(build_twilight_sky_layer(
            Vec2::new(980.0, 206.0),
            82.0,
            false,
        ))
        .with_layer(build_twilight_clouds_layer(-30, 12.0, -52.0, 24.0))
        .with_layer(build_distant_temple_layer(Vec2::new(980.0, 456.0), 0.92))
        .with_layer(build_shrine_terrace_layer())
        .with_rig_layer(rig)
        .with_layer(build_wind_petals_layer(
            "fg_petals_shot2",
            24.0,
            Vec2::new(220.0, 20.0),
            Vec2::new(-320.0, -54.0),
            0x51A0_0002,
            22,
        ))
        .with_transition_in(whip_in)
        .with_transition_out(slash_out)
}

/// Shared bone handles for the full-body articulated shinobi skeleton.
struct FullBodyBones {
    pelvis: BoneId,
    spine: BoneId,
    chest: BoneId,
    head: BoneId,
    l_thigh: BoneId,
    l_shin: BoneId,
    r_thigh: BoneId,
    r_shin: BoneId,
    l_upper_arm: BoneId,
    l_forearm: BoneId,
    r_upper_arm: BoneId,
    r_forearm: BoneId,
    scarf: Vec<BoneId>,
    cape: Vec<BoneId>,
}

fn build_fullbody_skeleton(root_pos: Vec2) -> (Skeleton2d, FullBodyBones) {
    let mut skel = Skeleton2d::new();

    // Spine hierarchy pointing upward (-FRAC_PI_2).
    let pelvis = skel.add_bone(
        BoneDef::new("pelvis", None, 34.0)
            .with_rest(BoneLocal::from_translation(root_pos).with_rotation(-FRAC_PI_2)),
    );
    let spine = skel.add_bone(
        BoneDef::new("spine", Some(pelvis), 44.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(34.0, 0.0)).with_rotation(0.06)),
    );
    let chest = skel.add_bone(
        BoneDef::new("chest", Some(spine), 42.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(44.0, 0.0)).with_rotation(0.06)),
    );
    let head = skel.add_bone(
        BoneDef::new("head", Some(chest), 56.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(42.0, 0.0)).with_rotation(-0.08)),
    );

    // Left (rear) 2-bone leg.
    let l_thigh = skel
        .add_bone(BoneDef::new("l_thigh", Some(pelvis), 66.0).with_rest(
            BoneLocal::from_translation(Vec2::new(4.0, -12.0)).with_rotation(PI - 0.16),
        ));
    let l_shin = skel.add_bone(
        BoneDef::new("l_shin", Some(l_thigh), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(66.0, 0.0)).with_rotation(0.24)),
    );

    // Right (front) 2-bone leg.
    let r_thigh = skel.add_bone(
        BoneDef::new("r_thigh", Some(pelvis), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(4.0, 12.0)).with_rotation(PI + 0.14)),
    );
    let r_shin = skel.add_bone(
        BoneDef::new("r_shin", Some(r_thigh), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(66.0, 0.0)).with_rotation(0.20)),
    );

    // Left (rear) 2-bone arm.
    let l_upper_arm = skel.add_bone(
        BoneDef::new("l_upper_arm", Some(chest), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(30.0, -15.0)).with_rotation(-2.15)),
    );
    let l_forearm = skel.add_bone(
        BoneDef::new("l_forearm", Some(l_upper_arm), 46.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 0.0)).with_rotation(-0.35)),
    );

    // Right (front / weapon) 2-bone arm.
    let r_upper_arm = skel.add_bone(
        BoneDef::new("r_upper_arm", Some(chest), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 15.0)).with_rotation(1.75)),
    );
    let r_forearm = skel.add_bone(
        BoneDef::new("r_forearm", Some(r_upper_arm), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0)).with_rotation(-0.32)),
    );

    // 6-bone crimson scarf spring chain anchored at chest collar, pointing left.
    let mut scarf = Vec::with_capacity(6);
    let scarf_0 = skel.add_bone(BoneDef::new("scarf_0", Some(chest), 38.0).with_rest(
        BoneLocal::from_translation(Vec2::new(38.0, -8.0)).with_rotation(-FRAC_PI_2 - 0.18),
    ));
    scarf.push(scarf_0);
    let mut prev_s = scarf_0;
    for i in 1..6 {
        let b = skel.add_bone(
            BoneDef::new(format!("scarf_{i}"), Some(prev_s), 38.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(38.0, 0.0))),
        );
        scarf.push(b);
        prev_s = b;
    }

    // 5-bone dark haori cape spring chain anchored at upper back, draping down-left.
    let mut cape = Vec::with_capacity(5);
    let cape_0 = skel.add_bone(
        BoneDef::new("cape_0", Some(chest), 40.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(28.0, -18.0)).with_rotation(-2.46)),
    );
    cape.push(cape_0);
    let mut prev_c = cape_0;
    for i in 1..5 {
        let b = skel.add_bone(
            BoneDef::new(format!("cape_{i}"), Some(prev_c), 40.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(40.0, 0.0)).with_rotation(-0.04)),
        );
        cape.push(b);
        prev_c = b;
    }

    let handles = FullBodyBones {
        pelvis,
        spine,
        chest,
        head,
        l_thigh,
        l_shin,
        r_thigh,
        r_shin,
        l_upper_arm,
        l_forearm,
        r_upper_arm,
        r_forearm,
        scarf,
        cape,
    };
    (skel, handles)
}

fn attach_fullbody_slots_and_meshes(
    mut rig: RigLayer,
    skel: &Skeleton2d,
    bones: &FullBodyBones,
    p: &ShinobiPalette,
    root_pos: Vec2,
    include_katana: bool,
) -> RigLayer {
    // 5-bone dark haori cape as a weighted ribbon MeshCel.
    let cape_mesh = DeformMesh::ribbon_strip(
        &bones.cape,
        skel,
        &[22.0, 32.0, 40.0, 44.0, 34.0],
        &[p.cape_root, p.cape_mid, p.cape_tip],
        4,
    );
    let cape_cel = MeshCel::new(cape_mesh)
        .with_outline(p.ink_bold)
        .with_z_order(-12);

    // 6-bone crimson scarf as a weighted ribbon MeshCel.
    let scarf_mesh = DeformMesh::ribbon_strip(
        &bones.scarf,
        skel,
        &[14.0, 17.5, 16.0, 13.0, 9.5, 3.5],
        &[p.scarf_root, p.scarf_mid, p.scarf_tip],
        4,
    );
    let scarf_cel = MeshCel::new(scarf_mesh)
        .with_outline(p.ink_bold)
        .with_z_order(-6);

    // Subdivided haori tunic torso grid bound to `spine` so Lattice2d squash-and-stretch
    // and shear-smear deform the torso cloth cohesively alongside scarf and cape.
    let tunic_rect = Rect {
        x: root_pos.x - 26.0,
        y: root_pos.y - 110.0,
        w: 52.0,
        h: 118.0,
    };
    let tunic_mesh = DeformMesh::quad_grid(tunic_rect, 4, 5, p.suit_base, bones.spine);
    let tunic_cel = MeshCel::new(tunic_mesh)
        .with_outline(p.ink_fine)
        .with_z_order(-2);

    let upright_head = Transform2d::from_position(Vec2::new(28.0, 0.0)).with_rotation(FRAC_PI_2);
    let upright_chest = Transform2d::from_position(Vec2::new(20.0, 0.0)).with_rotation(FRAC_PI_2);

    rig = rig
        .with_mesh(cape_cel)
        .with_slot(
            RigSlot::new(
                "l_thigh",
                bones.l_thigh,
                build_limb_cel(66.0, 14.0, 10.5, p.suit_shadow, p.ink_fine),
            )
            .with_z_order(-9),
        )
        .with_slot(
            RigSlot::new(
                "l_shin",
                bones.l_shin,
                build_shin_cel(66.0, p.suit_shadow, p.armor_shadow, p.ink_fine),
            )
            .with_z_order(-8),
        )
        .with_mesh(scarf_cel)
        .with_slot(
            RigSlot::new(
                "l_upper_arm",
                bones.l_upper_arm,
                build_limb_cel(48.0, 10.5, 8.5, p.suit_shadow, p.ink_fine),
            )
            .with_z_order(-5),
        )
        .with_slot(
            RigSlot::new(
                "l_forearm",
                bones.l_forearm,
                build_forearm_cel(46.0, p.armor_shadow, p.skin_base, p.ink_fine),
            )
            .with_z_order(-4),
        )
        .with_slot(
            RigSlot::new("pelvis_obi", bones.pelvis, build_pelvis_obi_cel(p))
                .with_offset(
                    Transform2d::from_position(Vec2::new(14.0, 0.0)).with_rotation(FRAC_PI_2),
                )
                .with_z_order(-3),
        )
        .with_mesh(tunic_cel)
        .with_slot(
            RigSlot::new("chest_armor", bones.chest, build_fullbody_chest_cel(p))
                .with_offset(upright_chest)
                .with_z_order(0),
        )
        .with_slot(
            RigSlot::new(
                "r_thigh",
                bones.r_thigh,
                build_limb_cel(66.0, 15.0, 11.0, p.suit_base, p.ink_bold),
            )
            .with_z_order(1),
        )
        .with_slot(
            RigSlot::new(
                "r_shin",
                bones.r_shin,
                build_shin_cel(66.0, p.suit_base, p.armor_base, p.ink_bold),
            )
            .with_z_order(2),
        )
        .with_slot(
            RigSlot::new("head_full", bones.head, build_fullbody_head_cel(p))
                .with_offset(upright_head)
                .with_z_order(3),
        )
        .with_slot(
            RigSlot::new("hair_full", bones.head, build_fullbody_hair_cel(p))
                .with_offset(upright_head)
                .with_z_order(5),
        )
        .with_slot(
            RigSlot::new(
                "r_upper_arm",
                bones.r_upper_arm,
                build_limb_cel(50.0, 11.5, 9.0, p.suit_base, p.ink_bold),
            )
            .with_z_order(6),
        )
        .with_slot(
            RigSlot::new(
                "r_forearm",
                bones.r_forearm,
                build_forearm_cel(48.0, p.armor_base, p.skin_base, p.ink_bold),
            )
            .with_z_order(7),
        );

    if include_katana {
        rig = rig.with_slot(
            RigSlot::new("katana", bones.r_forearm, build_katana_cel(p))
                .with_offset(Transform2d::from_position(Vec2::new(46.0, 0.0)).with_rotation(-0.26))
                .with_z_order(8),
        );
    }

    rig
}

fn build_shot2_fullbody_rig(enable_onion: bool, enable_skeleton: bool) -> RigLayer {
    let p = palette();
    let root_rest = Vec2::new(455.0, 446.0);
    let (skel, bones) = build_fullbody_skeleton(root_rest);

    // Keyframed skeletal poses: ready -> deep anticipation crouch -> explosive dash launch -> landing.
    let pose_ready = skel.rest_pose();

    let mut pose_crouch = skel.rest_pose();
    pose_crouch.set_translation(bones.pelvis, Vec2::new(432.0, 496.0));
    pose_crouch.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.24);
    pose_crouch.set_rotation(bones.spine, 0.22);
    pose_crouch.set_rotation(bones.chest, 0.14);
    pose_crouch.set_rotation(bones.head, -0.44);

    let mut pose_pushoff = skel.rest_pose();
    pose_pushoff.set_translation(bones.pelvis, Vec2::new(472.0, 466.0));
    pose_pushoff.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.34);
    pose_pushoff.set_rotation(bones.spine, 0.14);
    pose_pushoff.set_rotation(bones.chest, 0.10);
    pose_pushoff.set_rotation(bones.head, -0.42);

    let mut pose_launch_mid = skel.rest_pose();
    pose_launch_mid.set_translation(bones.pelvis, Vec2::new(592.0, 408.0));
    pose_launch_mid.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.38);
    pose_launch_mid.set_rotation(bones.spine, 0.12);
    pose_launch_mid.set_rotation(bones.chest, 0.08);
    pose_launch_mid.set_rotation(bones.head, -0.46);

    let mut pose_dash_peak = skel.rest_pose();
    pose_dash_peak.set_translation(bones.pelvis, Vec2::new(704.0, 372.0));
    pose_dash_peak.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.44);
    pose_dash_peak.set_rotation(bones.spine, 0.10);
    pose_dash_peak.set_rotation(bones.chest, 0.06);
    pose_dash_peak.set_rotation(bones.head, -0.48);

    let mut pose_land = skel.rest_pose();
    pose_land.set_translation(bones.pelvis, Vec2::new(828.0, 434.0));
    pose_land.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.18);
    pose_land.set_rotation(bones.spine, 0.10);
    pose_land.set_rotation(bones.chest, 0.08);
    pose_land.set_rotation(bones.head, -0.26);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, pose_ready, Curve::ANTICIPATION)
        .with_key(6.0, pose_crouch.clone(), Curve::Hold)
        .with_key(9.0, pose_crouch, Curve::ANIME_SNAP)
        .with_key(11.0, pose_pushoff, Curve::Linear)
        .with_key(14.0, pose_launch_mid, Curve::Linear)
        .with_key(16.0, pose_dash_peak, Curve::EASE_OUT_EXPO)
        .with_key(22.0, pose_land, Curve::Linear);

    // Left & right leg AnimatedTwoBoneIk: feet planted firmly on courtyard floor (y = 558)
    // during anticipation crouch, then kicking off dynamically during the aerial leap!
    let l_foot_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(386.0, 558.0), Curve::Linear)
        .with_key(6.0, Vec2::new(368.0, 558.0), Curve::Hold)
        .with_key(9.0, Vec2::new(368.0, 558.0), Curve::ANIME_SNAP)
        .with_key(11.0, Vec2::new(392.0, 554.0), Curve::Linear)
        .with_key(14.0, Vec2::new(492.0, 486.0), Curve::Linear)
        .with_key(16.0, Vec2::new(586.0, 444.0), Curve::EASE_OUT_EXPO)
        .with_key(22.0, Vec2::new(742.0, 558.0), Curve::Linear);

    let r_foot_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(496.0, 558.0), Curve::Linear)
        .with_key(6.0, Vec2::new(506.0, 558.0), Curve::Hold)
        .with_key(9.0, Vec2::new(506.0, 558.0), Curve::ANIME_SNAP)
        .with_key(11.0, Vec2::new(548.0, 534.0), Curve::Linear)
        .with_key(14.0, Vec2::new(664.0, 476.0), Curve::Linear)
        .with_key(16.0, Vec2::new(768.0, 448.0), Curve::EASE_OUT_EXPO)
        .with_key(22.0, Vec2::new(888.0, 558.0), Curve::Linear);

    // Left arm balance & right arm katana sweep via AnimatedTwoBoneIk.
    let l_hand_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(405.0, 398.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(6.0, Vec2::new(498.0, 456.0), Curve::ANIME_SNAP)
        .with_key(11.0, Vec2::new(418.0, 428.0), Curve::Linear)
        .with_key(14.0, Vec2::new(520.0, 382.0), Curve::Linear)
        .with_key(16.0, Vec2::new(618.0, 360.0), Curve::EASE_OUT_EXPO)
        .with_key(22.0, Vec2::new(768.0, 396.0), Curve::Linear);

    let r_hand_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(522.0, 408.0), Curve::ANTICIPATION)
        .with_key(6.0, Vec2::new(414.0, 456.0), Curve::Hold)
        .with_key(9.0, Vec2::new(414.0, 456.0), Curve::ANIME_SNAP)
        .with_key(11.0, Vec2::new(546.0, 392.0), Curve::Linear)
        .with_key(14.0, Vec2::new(698.0, 332.0), Curve::Linear)
        .with_key(16.0, Vec2::new(846.0, 286.0), Curve::EASE_OUT_EXPO)
        .with_key(22.0, Vec2::new(916.0, 384.0), Curve::Linear);

    // LatticeTrack: deep volume-preserving squash_stretch (0.78) at crouch ->
    // vertical stretch (1.24) + forward shear_smear during the explosive dash launch!
    let bounds_idle = Rect {
        x: 260.0,
        y: 280.0,
        w: 380.0,
        h: 280.0,
    };
    let bounds_crouch = Rect {
        x: 245.0,
        y: 300.0,
        w: 380.0,
        h: 260.0,
    };
    let bounds_push = Rect {
        x: 310.0,
        y: 270.0,
        w: 380.0,
        h: 280.0,
    };
    let bounds_dash = Rect {
        x: 495.0,
        y: 210.0,
        w: 420.0,
        h: 280.0,
    };
    let bounds_land = Rect {
        x: 635.0,
        y: 275.0,
        w: 380.0,
        h: 285.0,
    };

    let lattice_crouch = Lattice2d::squash_stretch(bounds_crouch, Vec2::new(0.5, 0.85), 0.82);
    let lattice_push = Lattice2d::shear_smear(bounds_push, 0.16, 0.75);
    let lattice_dash = combine_squash_and_shear(bounds_dash, Vec2::new(0.5, 0.65), 1.16, 0.18, 0.7);

    let lattice_track = LatticeTrack::new()
        .with_key(0.0, Lattice2d::new(bounds_idle, 3, 3), Curve::ANTICIPATION)
        .with_key(6.0, lattice_crouch.clone(), Curve::Hold)
        .with_key(9.0, lattice_crouch, Curve::ANIME_SNAP)
        .with_key(12.0, lattice_push, Curve::ANIME_SNAP)
        .with_key(16.0, lattice_dash, Curve::EASE_OUT_EXPO)
        .with_key(22.0, Lattice2d::new(bounds_land, 3, 3), Curve::Linear);

    // Fierce facial expression with Gritted teeth during the explosive leap.
    let mut leap_lips = LipSyncTrack::new().with_cadence(Cadence::OnTwos);
    leap_lips.push(24, Viseme::Closed);
    leap_lips.push(34, Viseme::Gritted);
    leap_lips.push(46, Viseme::Closed);

    let leap_blinks = BlinkTrack::new(0, 0x52A0_B11A)
        .with_eye_override(24, 48, EyeState::Glare)
        .with_brow_key(24, BrowMood::Fierce);

    let face = FaceAttachment::new(bones.head, AnimeFaceRig::new(fullbody_face_style()))
        .with_offset(Transform2d::from_position(Vec2::new(26.0, 5.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(leap_lips)
        .with_blinks(leap_blinks)
        .with_z_order(4)
        .with_global_frame_sync(true);

    // Strong trailing wind gust amplifying the Verlet scarf & cape whip during the dash.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-1400.0, -200.0), Curve::Linear)
        .with_key(9.0, Vec2::new(-1650.0, -280.0), Curve::ANIME_SNAP)
        .with_key(14.0, Vec2::new(-3800.0, -680.0), Curve::Linear)
        .with_key(16.0, Vec2::new(-4400.0, -920.0), Curve::EASE_OUT_EXPO)
        .with_key(23.0, Vec2::new(-1900.0, -180.0), Curve::Linear);

    let scarf_chain = SpringBoneChain::new(
        "scarf_dash",
        bones.scarf.clone(),
        SpringBoneConfig::scarf()
            .with_stiffness(10.0)
            .with_damping(0.10)
            .with_max_angle_rad(1.25)
            .with_inertia(1.35),
    );
    let cape_chain = SpringBoneChain::new(
        "haori_cape",
        bones.cape.clone(),
        SpringBoneConfig::cape()
            .with_stiffness(9.5)
            .with_damping(0.14)
            .with_max_angle_rad(1.20)
            .with_inertia(1.25),
    );

    let rig = RigLayer::new("ren_spring_steel", skel.clone())
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(0)
        .with_poses(poses)
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.l_thigh, bones.l_shin, l_foot_target)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.r_thigh, bones.r_shin, r_foot_target)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.l_upper_arm, bones.l_forearm, l_hand_target)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.r_upper_arm, bones.r_forearm, r_hand_target)
                .with_bend(BendDirection::CounterClockwise),
        )
        .with_spring_chain(scarf_chain)
        .with_spring_chain(cape_chain)
        .with_wind(wind)
        .with_lattice(lattice_track)
        .with_face(face);

    let mut rig = attach_fullbody_slots_and_meshes(rig, &skel, &bones, &p, root_rest, true);

    if enable_onion {
        rig = rig.with_onion_skin(animator_onion_config());
    }
    if enable_skeleton {
        rig = rig.with_debug_skeleton(animator_skeleton_style());
    }
    rig
}

/// Compose `Lattice2d::squash_stretch` and `Lattice2d::shear_smear` into one smooth 3x3 cage.
fn combine_squash_and_shear(
    bounds: Rect,
    pivot_norm: Vec2,
    stretch_y: f32,
    shear_x: f32,
    anchor_y_norm: f32,
) -> Lattice2d {
    let mut combined = Lattice2d::squash_stretch(bounds, pivot_norm, stretch_y);
    let smear = Lattice2d::shear_smear(bounds, shear_x, anchor_y_norm);
    for row in 0..combined.rows() {
        for col in 0..combined.cols() {
            if let Some(pt) = combined.control_point(col, row) {
                combined.set_control_point(col, row, smear.deform_point(pt));
            }
        }
    }
    combined
}

// ============================================================================
// Shot 3 — "Phantom Whip — Final Cut" (Global frames 48..72, 24 frames)
// ============================================================================

fn build_shot3_phantom_whip(enable_onion: bool, enable_skeleton: bool) -> Shot {
    let rig = build_shot3_whip_rig(enable_onion, enable_skeleton);

    // Primary luminous cyan-white curved SlashRibbon backing the FABRIK energy whip.
    let primary_slash = SlashRibbon {
        center: Vec2::new(675.0, 395.0),
        radius_x: 525.0,
        radius_y: 225.0,
        rotation: -0.26,
        start_angle: -2.68,
        end_angle: -0.22,
        max_width: 96.0,
        core_color: Color::WHITE,
        edge_color: Color::rgb(0.14, 0.92, 1.0),
        segments: 44,
    };

    // Secondary magenta plasma harmonic slash ribbon.
    let secondary_slash = SlashRibbon {
        center: Vec2::new(668.0, 385.0),
        radius_x: 465.0,
        radius_y: 180.0,
        rotation: -0.20,
        start_angle: -2.62,
        end_angle: -0.28,
        max_width: 48.0,
        core_color: Color::rgb(1.0, 0.88, 0.98),
        edge_color: Color::rgb(1.0, 0.20, 0.68),
        segments: 36,
    };

    // Radial manga speedlines flickering on 2s during the climax (fade out before TitleCard).
    let mut radial_lines = SpeedLines::radial(Vec2::new(745.0, 325.0), 195.0, 820.0);
    radial_lines.count = 68;
    radial_lines.color = Color::rgba(0.96, 0.99, 1.0, 0.86);
    radial_lines.accent_color = Some(Color::rgba(0.22, 0.94, 1.0, 0.94));
    radial_lines.min_thickness = 1.6;
    radial_lines.max_thickness = 7.2;
    radial_lines.opacity = 0.90;
    radial_lines.seed = 0x53A0_51A5;

    let speed_intensity = KeyTrack::new()
        .with_key(0.0, 0.82, Curve::ANIME_SNAP)
        .with_key(4.5, 1.0, Curve::Linear)
        .with_key(7.5, 0.86, Curve::EASE_OUT_EXPO)
        .with_key(12.0, 0.0, Curve::Linear);

    // 2-frame alternating B&W ImpactFrame firing at raw local frames 6 & 7 (global 54 & 55)
    // right during the 3-frame HitStop (raw local frames 6, 7, 8)!
    let impact = ImpactFrame {
        polarity: ImpactPolarity::BlackOnWhite,
        center: Vec2::new(765.0, 315.0),
        spike_count: 40,
        inner_radius: 54.0,
        outer_radius: 780.0,
        ring_radius: 158.0,
        seed: 0x53A0_0054,
    };

    let slash_in = ShotTransition::SlashCut {
        angle_rad: -0.34,
        duration_frames: 3,
        glow_rgba: [0.22, 0.94, 1.0, 1.0],
        slash_width: 15.0,
    };

    Shot::new("Phantom Whip — Final Cut", 24)
        .with_background(Color::rgb(0.030, 0.032, 0.115))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(622.0, 366.0))
                .with_zoom(1.10)
                .with_roll(-0.09),
            to: CameraPose::at(Vec2::new(640.0, 356.0))
                .with_zoom(1.0)
                .with_roll(0.0),
            ease_power: 1.8,
        })
        .with_hit_stop(HitStop::new(6, 3).with_micro_jitter(7.0))
        .with_shake(TraumaShake::heavy_impact(0x53A0_9003).to_impulse(6.0, 1.0, CUTSCENE_FPS))
        .with_layer(build_twilight_sky_layer(
            Vec2::new(820.0, 224.0),
            92.0,
            true,
        ))
        .with_layer(build_twilight_clouds_layer(-30, -24.0, 36.0, 24.0))
        .with_layer(build_distant_temple_layer(Vec2::new(850.0, 464.0), 0.96))
        .with_layer(build_shrine_terrace_layer())
        .with_rig_layer(rig)
        .with_layer(build_wind_petals_layer(
            "fg_petals_shot3",
            24.0,
            Vec2::new(180.0, -18.0),
            Vec2::new(-240.0, 42.0),
            0x51A0_0003,
            20,
        ))
        .with_slash(
            SlashClip::new(0.4, 11.5, primary_slash)
                .with_fade_tail_ratio(0.38)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_slash(
            SlashClip::new(1.0, 10.5, secondary_slash)
                .with_fade_tail_ratio(0.42)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_speed_lines(
            SpeedLineClip::new(0.0, 12.2, radial_lines)
                .with_cadence(Cadence::OnTwos)
                .with_intensity(speed_intensity)
                .with_screen_space(true),
        )
        .with_impact(ImpactClip::new(6, 2, impact).with_polarity_alternate(true))
        .with_transition_in(slash_in)
        .with_transition_out(ShotTransition::fade_black(4))
}

fn build_shot3_whip_rig(enable_onion: bool, enable_skeleton: bool) -> RigLayer {
    let p = palette();
    let root_rest = Vec2::new(385.0, 438.0);
    let (mut skel, bones) = build_fullbody_skeleton(root_rest);

    // 6-bone AnimatedFabrikChain luminous energy ribbon whip extending from the right hand.
    let mut whip_bones = Vec::with_capacity(6);
    let whip_0 = skel.add_bone(
        BoneDef::new("whip_0", Some(bones.r_forearm), 76.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 0.0))),
    );
    whip_bones.push(whip_0);
    let mut prev_w = whip_0;
    for i in 1..6 {
        let seg = skel.add_bone(
            BoneDef::new(format!("whip_{i}"), Some(prev_w), 76.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(76.0, 0.0))),
        );
        whip_bones.push(seg);
        prev_w = seg;
    }

    // Outer cyan-to-violet-to-magenta energy whip ribbon MeshCel.
    let whip_outer_mesh = DeformMesh::ribbon_strip(
        &whip_bones,
        &skel,
        &[10.0, 22.0, 26.0, 22.0, 15.0, 3.5],
        &[
            Color::rgb(0.14, 0.94, 1.0),
            Color::rgb(0.56, 0.30, 1.0),
            Color::rgb(1.0, 0.22, 0.70),
        ],
        4,
    );
    let whip_outer_cel = MeshCel::new(whip_outer_mesh)
        .with_outline(InkOutline::new(Color::rgba(0.72, 0.98, 1.0, 0.94), 2.4))
        .with_z_order(9);

    // Inner incandescent white-cyan plasma core ribbon layered over the outer energy sheath.
    let whip_core_mesh = DeformMesh::ribbon_strip(
        &whip_bones,
        &skel,
        &[4.0, 9.0, 10.5, 8.5, 5.5, 1.2],
        &[
            Color::WHITE,
            Color::rgb(0.84, 0.99, 1.0),
            Color::rgb(1.0, 0.84, 0.98),
        ],
        4,
    );
    let whip_core_cel = MeshCel::new(whip_core_mesh).with_z_order(10);

    // Lunging poses across effective shot frames (0..20 with 3-frame HitStop at raw 6..9).
    let mut pose_entry = skel.rest_pose();
    pose_entry.set_translation(bones.pelvis, Vec2::new(340.0, 444.0));
    pose_entry.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.34);
    pose_entry.set_rotation(bones.spine, 0.14);
    pose_entry.set_rotation(bones.chest, 0.10);
    pose_entry.set_rotation(bones.head, -0.44);

    let mut pose_strike = skel.rest_pose();
    pose_strike.set_translation(bones.pelvis, Vec2::new(455.0, 416.0));
    pose_strike.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.42);
    pose_strike.set_rotation(bones.spine, 0.12);
    pose_strike.set_rotation(bones.chest, 0.08);
    pose_strike.set_rotation(bones.head, -0.46);

    let mut pose_aftermath = skel.rest_pose();
    pose_aftermath.set_translation(bones.pelvis, Vec2::new(395.0, 452.0));
    pose_aftermath.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.08);
    pose_aftermath.set_rotation(bones.spine, 0.04);
    pose_aftermath.set_rotation(bones.chest, 0.04);
    pose_aftermath.set_rotation(bones.head, -0.10);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, pose_entry, Curve::ANIME_SNAP)
        .with_key(4.0, pose_strike.clone(), Curve::Linear)
        .with_key(6.5, pose_strike, Curve::EASE_OUT_EXPO)
        .with_key(14.0, pose_aftermath.clone(), Curve::Linear)
        .with_key(20.0, pose_aftermath, Curve::Linear);

    // Two-bone IK legs and arms anchoring the dramatic lunge and aftermath stance.
    let l_foot = KeyTrack::new()
        .with_key(0.0, Vec2::new(260.0, 558.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(348.0, 514.0), Curve::Linear)
        .with_key(6.5, Vec2::new(365.0, 526.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(334.0, 558.0), Curve::Linear);

    let r_foot = KeyTrack::new()
        .with_key(0.0, Vec2::new(418.0, 558.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(528.0, 502.0), Curve::Linear)
        .with_key(6.5, Vec2::new(548.0, 516.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(452.0, 558.0), Curve::Linear);

    let l_hand = KeyTrack::new()
        .with_key(0.0, Vec2::new(278.0, 396.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(384.0, 370.0), Curve::Linear)
        .with_key(14.0, Vec2::new(348.0, 412.0), Curve::Linear);

    let r_hand = KeyTrack::new()
        .with_key(0.0, Vec2::new(448.0, 376.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(568.0, 344.0), Curve::Linear)
        .with_key(6.5, Vec2::new(582.0, 336.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(466.0, 412.0), Curve::Linear);

    // Animated FABRIK whip target & pole hint driving a sweeping luminous S-curve lash
    // at effective frame 4.0 (global 52) before coiling calmly down for the TitleCard!
    let whip_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(765.0, 468.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(942.0, 242.0), Curve::Linear)
        .with_key(6.0, Vec2::new(988.0, 276.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(820.0, 536.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(20.0, Vec2::new(804.0, 544.0), Curve::Linear);

    let whip_pole = KeyTrack::new()
        .with_key(0.0, Vec2::new(620.0, 280.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(735.0, 520.0), Curve::Linear)
        .with_key(6.0, Vec2::new(768.0, 495.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(665.0, 425.0), Curve::Linear);

    let whip_ik = AnimatedFabrikChain::new(whip_bones, whip_target)
        .with_iterations(14)
        .with_tolerance(0.35)
        .with_pole_hint(whip_pole);

    // Expression transitions from battle glare + gritted teeth to serene aftermath resolve.
    let mut whip_lips = LipSyncTrack::new().with_cadence(Cadence::OnTwos);
    whip_lips.push(48, Viseme::Gritted);
    whip_lips.push(58, Viseme::Closed);

    let whip_blinks = BlinkTrack::new(0, 0x53A0_B11A)
        .with_eye_override(48, 59, EyeState::Glare)
        .with_eye_override(59, 72, EyeState::Open)
        .with_brow_key(48, BrowMood::Fierce)
        .with_brow_key(59, BrowMood::Neutral);

    let face = FaceAttachment::new(bones.head, AnimeFaceRig::new(fullbody_face_style()))
        .with_offset(Transform2d::from_position(Vec2::new(26.0, 5.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(whip_lips)
        .with_blinks(whip_blinks)
        .with_z_order(4)
        .with_global_frame_sync(true);

    // Breezy twilight wind streaming the crimson scarf and dark haori cape through the aftermath.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-3400.0, -680.0), Curve::Linear)
        .with_key(6.0, Vec2::new(-4200.0, -920.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(-2400.0, -480.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(20.0, Vec2::new(-2800.0, -640.0), Curve::Linear);

    let scarf_chain = SpringBoneChain::new(
        "scarf_finale",
        bones.scarf.clone(),
        SpringBoneConfig::scarf()
            .with_stiffness(10.5)
            .with_damping(0.11)
            .with_max_angle_rad(1.20)
            .with_inertia(1.25),
    );
    let cape_chain = SpringBoneChain::new(
        "cape_finale",
        bones.cape.clone(),
        SpringBoneConfig::cape()
            .with_stiffness(9.5)
            .with_damping(0.14)
            .with_max_angle_rad(1.15)
            .with_inertia(1.15),
    );

    let rig = RigLayer::new("ren_phantom_whip", skel.clone())
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(0)
        .with_poses(poses)
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.l_thigh, bones.l_shin, l_foot)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.r_thigh, bones.r_shin, r_foot)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.l_upper_arm, bones.l_forearm, l_hand)
                .with_bend(BendDirection::Clockwise),
        )
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(bones.r_upper_arm, bones.r_forearm, r_hand)
                .with_bend(BendDirection::CounterClockwise),
        )
        .with_fabrik_chain(whip_ik)
        .with_spring_chain(scarf_chain)
        .with_spring_chain(cape_chain)
        .with_wind(wind)
        .with_face(face);

    let mut rig = attach_fullbody_slots_and_meshes(rig, &skel, &bones, &p, root_rest, false)
        .with_mesh(whip_outer_cel)
        .with_mesh(whip_core_cel)
        .with_slot(
            RigSlot::new("whip_hilt", bones.r_forearm, build_whip_hilt_cel(&p))
                .with_offset(Transform2d::from_position(Vec2::new(46.0, 0.0)))
                .with_z_order(11),
        );

    if enable_onion {
        rig = rig.with_onion_skin(animator_onion_config());
    }
    if enable_skeleton {
        rig = rig.with_debug_skeleton(animator_skeleton_style());
    }
    rig
}

// ============================================================================
// Full-Body RigSlot Cel Art Builders (Bone-Local Coordinates)
// ============================================================================

fn fullbody_face_style() -> AnimeFaceStyle {
    AnimeFaceStyle {
        eye_color: Color::rgb(0.22, 0.48, 0.94),
        iris_highlight: Color::rgb(0.56, 0.96, 1.0),
        sclera_color: Color::rgb(0.98, 0.98, 1.0),
        skin_shadow: Color::rgba(0.80, 0.62, 0.68, 0.62),
        mouth_interior: Color::rgb(0.36, 0.08, 0.16),
        tongue_color: Color::rgb(0.86, 0.40, 0.46),
        teeth_color: Color::rgb(0.99, 0.99, 1.0),
        ink: InkOutline::new(Color::rgb(0.05, 0.04, 0.10), 1.6),
        eye_spacing: 21.0,
        eye_size: Vec2::new(9.5, 10.5),
        mouth_offset: Vec2::new(0.0, 15.0),
        mouth_scale: 0.68,
    }
}

fn build_limb_cel(
    len: f32,
    w_start: f32,
    w_end: f32,
    fill: Color,
    outline: InkOutline,
) -> CelFrame {
    let mut cel = CelFrame::new();
    let shape = Path::polygon(&[
        [-4.0, -w_start * 0.65],
        [len * 0.35, -w_start],
        [len + 3.0, -w_end],
        [len + 3.0, w_end],
        [len * 0.35, w_start],
        [-4.0, w_start * 0.65],
    ]);
    let rim = Path::polygon(&[
        [0.0, -w_start],
        [len, -w_end],
        [len, -w_end * 0.45],
        [0.0, -w_start * 0.45],
    ]);
    cel.push_shape(
        CelShape::new(shape)
            .with_fill(fill)
            .with_rim_highlight(rim, Color::rgba(0.60, 0.56, 1.0, 0.45))
            .with_outline(outline),
    );
    cel
}

fn build_shin_cel(len: f32, leg_fill: Color, greave_fill: Color, outline: InkOutline) -> CelFrame {
    let mut cel = CelFrame::new();
    // Tapered shinobi leg wrap + armored shin greave + tabi foot at tip.
    let shin = Path::polygon(&[
        [-3.0, -10.5],
        [len * 0.45, -11.5],
        [len - 4.0, -7.0],
        [len - 4.0, 7.0],
        [len * 0.45, 11.5],
        [-3.0, 10.5],
    ]);
    cel.push_shape(
        CelShape::new(shin)
            .with_fill(leg_fill)
            .with_outline(outline),
    );

    let greave = Path::polygon(&[
        [len * 0.25, -10.5],
        [len * 0.84, -8.0],
        [len * 0.84, 8.0],
        [len * 0.25, 10.5],
    ]);
    cel.push_shape(
        CelShape::new(greave)
            .with_fill(greave_fill)
            .with_outline(outline),
    );

    // Tabi boot angled forward along -Y (world +X when shin points down).
    let foot = Path::polygon(&[
        [len - 6.0, -8.0],
        [len + 6.0, -20.0],
        [len + 10.0, -6.0],
        [len + 7.0, 9.0],
        [len - 5.0, 8.0],
    ]);
    cel.push_shape(
        CelShape::new(foot)
            .with_fill(Color::rgb(0.07, 0.08, 0.14))
            .with_outline(outline),
    );
    cel
}

fn build_forearm_cel(
    len: f32,
    bracer_fill: Color,
    hand_fill: Color,
    outline: InkOutline,
) -> CelFrame {
    let mut cel = CelFrame::new();
    let bracer = Path::polygon(&[
        [-2.0, -8.5],
        [len * 0.82, -6.8],
        [len * 0.82, 6.8],
        [-2.0, 8.5],
    ]);
    let trim = Path::polygon(&[
        [len * 0.64, -7.2],
        [len * 0.82, -6.8],
        [len * 0.82, 6.8],
        [len * 0.64, 7.2],
    ]);
    cel.push_shape(
        CelShape::new(bracer)
            .with_fill(bracer_fill)
            .with_rim_highlight(trim, Color::rgba(0.28, 0.94, 1.0, 0.62))
            .with_outline(outline),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse([len - 1.0, 0.0], [7.5, 6.8]))
            .with_fill(hand_fill)
            .with_outline(outline),
    );
    cel
}

fn build_pelvis_obi_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let sash = Path::polygon(&[[-24.0, -10.0], [24.0, -10.0], [28.0, 14.0], [-28.0, 14.0]]);
    cel.push_shape(
        CelShape::new(sash)
            .with_fill(p.scarf_mid)
            .with_outline(p.ink_bold),
    );
    let skirt = Path::polygon(&[[-26.0, 10.0], [26.0, 10.0], [34.0, 34.0], [-34.0, 34.0]]);
    cel.push_shape(
        CelShape::new(skirt)
            .with_fill(p.suit_shadow)
            .with_outline(p.ink_fine),
    );
    cel
}

fn build_fullbody_chest_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let vest = Path::polygon(&[[-26.0, -18.0], [26.0, -18.0], [22.0, 26.0], [-22.0, 26.0]]);
    let rim = Path::polygon(&[[14.0, -18.0], [28.0, -18.0], [24.0, 26.0], [14.0, 24.0]]);
    cel.push_shape(
        CelShape::new(vest)
            .with_fill(p.armor_base)
            .with_rim_highlight(rim, p.rim_cyan)
            .with_outline(p.ink_bold),
    );
    // Crimson collar band at neck base.
    let collar = Path::polygon(&[[-22.0, -24.0], [22.0, -24.0], [20.0, -11.0], [-20.0, -11.0]]);
    cel.push_shape(
        CelShape::new(collar)
            .with_fill(p.scarf_mid)
            .with_outline(p.ink_fine),
    );
    cel
}

fn build_fullbody_head_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let mut head = Path::builder();
    head.move_to([-24.0, -18.0])
        .line_to([26.0, -18.0])
        .cubic_to([27.0, 4.0], [23.0, 18.0], [12.0, 26.0])
        .line_to([3.0, 30.0])
        .line_to([-14.0, 24.0])
        .cubic_to([-24.0, 14.0], [-25.0, 0.0], [-24.0, -18.0])
        .close();
    let shadow = Path::polygon(&[[-26.0, -20.0], [-10.0, -20.0], [-14.0, 26.0], [-26.0, 20.0]]);
    cel.push_shape(
        CelShape::new(head.build())
            .with_fill(p.skin_base)
            .with_cel_shadow(shadow, p.skin_shadow)
            .with_outline(p.ink_bold),
    );
    cel
}

fn build_fullbody_hair_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let hair = Path::polygon(&[
        [-28.0, 4.0],
        [-48.0, -6.0],
        [-34.0, -16.0],
        [-50.0, -30.0],
        [-26.0, -32.0],
        [-32.0, -50.0],
        [-4.0, -40.0],
        [16.0, -52.0],
        [26.0, -32.0],
        [40.0, -24.0],
        [28.0, -12.0],
        [18.0, -18.0],
        [6.0, -12.0],
        [-6.0, -18.0],
        [-18.0, -10.0],
        [-22.0, 6.0],
    ]);
    let rim = Path::polygon(&[
        [-4.0, -42.0],
        [16.0, -54.0],
        [42.0, -24.0],
        [30.0, -18.0],
        [14.0, -42.0],
    ]);
    cel.push_shape(
        CelShape::new(hair)
            .with_fill(p.hair_base)
            .with_rim_highlight(rim, p.rim_cyan)
            .with_outline(p.ink_bold),
    );
    cel
}

fn build_katana_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();

    // Outer luminous cyan energy aura hugging the katana blade.
    let aura = Path::polygon(&[
        [10.0, -9.0],
        [164.0, -13.0],
        [182.0, -4.0],
        [156.0, 7.0],
        [10.0, 7.0],
    ]);
    cel.push_shape(CelShape::new(aura).with_gradient(CelPaint::linear(
        Vec2::new(10.0, 0.0),
        Vec2::new(182.0, -4.0),
        vec![
            GradientStop::new(0.0, Color::rgba(0.16, 0.88, 1.0, 0.55)),
            GradientStop::new(0.7, Color::rgba(0.32, 0.96, 1.0, 0.88)),
            GradientStop::new(1.0, Color::rgba(0.90, 0.99, 1.0, 0.96)),
        ],
    )));

    // Curved steel katana blade with razor white edge and cool metallic back.
    let mut blade = Path::builder();
    blade
        .move_to([10.0, -4.2])
        .quad_to([98.0, -8.5], [174.0, -3.5])
        .line_to([158.0, 3.2])
        .quad_to([92.0, 1.2], [10.0, 3.6])
        .close();
    cel.push_shape(
        CelShape::new(blade.build())
            .with_gradient(CelPaint::linear(
                Vec2::new(10.0, -6.0),
                Vec2::new(10.0, 4.0),
                vec![
                    GradientStop::new(0.0, Color::WHITE),
                    GradientStop::new(0.45, Color::rgb(0.84, 0.96, 1.0)),
                    GradientStop::new(1.0, Color::rgb(0.38, 0.50, 0.68)),
                ],
            ))
            .with_outline(p.ink_fine),
    );

    // Tsuka hilt wrap & gold-rimmed tsuba guard.
    let hilt = Path::polygon(&[[-34.0, -4.2], [8.0, -4.2], [8.0, 4.2], [-34.0, 4.2]]);
    cel.push_shape(
        CelShape::new(hilt)
            .with_fill(Color::rgb(0.10, 0.08, 0.16))
            .with_outline(p.ink_fine),
    );
    let tsuba = Path::polygon(&[[6.0, -12.0], [13.0, -12.0], [13.0, 12.0], [6.0, 12.0]]);
    cel.push_shape(
        CelShape::new(tsuba)
            .with_fill(p.gold_accent)
            .with_outline(p.ink_fine),
    );
    cel
}

fn build_whip_hilt_cel(p: &ShinobiPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let grip = Path::polygon(&[[-24.0, -4.5], [8.0, -5.5], [8.0, 5.5], [-24.0, 4.5]]);
    cel.push_shape(
        CelShape::new(grip)
            .with_fill(p.armor_base)
            .with_outline(p.ink_fine),
    );
    // Glowing cyan plasma emitter ring at the whip root.
    cel.push_shape(
        CelShape::new(Path::ellipse([9.0, 0.0], [11.0, 11.0]))
            .with_fill(Color::rgba(0.24, 0.96, 1.0, 0.72)),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse([9.0, 0.0], [5.5, 5.5]))
            .with_fill(Color::WHITE)
            .with_outline(p.ink_fine),
    );
    cel
}

// ============================================================================
// Twilight Anime Scenery & Atmospheric Parallax Layers
// ============================================================================

/// Twilight indigo-to-violet-to-amber-gold anime sky with starfield and glowing crescent moon.
fn build_twilight_sky_layer(moon_center: Vec2, moon_r: f32, climax_tint: bool) -> LayerAnimation {
    let mut cel = CelFrame::new();

    let sky_rect = Rect {
        x: -260.0,
        y: -180.0,
        w: STAGE_W + 520.0,
        h: STAGE_H + 360.0,
    };
    let magenta_boost = if climax_tint { 0.14 } else { 0.0 };
    cel.push_shape(
        CelShape::new(rect_path(sky_rect)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 40.0),
            Vec2::new(STAGE_W * 0.5, 640.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.032, 0.042, 0.14)),
                GradientStop::new(0.32, Color::rgb(0.11 + magenta_boost, 0.075, 0.24)),
                GradientStop::new(0.62, Color::rgb(0.32 + magenta_boost, 0.15, 0.34)),
                GradientStop::new(0.84, Color::rgb(0.70, 0.36, 0.30)),
                GradientStop::new(1.0, Color::rgb(0.94, 0.64, 0.32)),
            ],
        )),
    );

    // Deterministic twilight starlight specks.
    const STAR_SEED: u64 = 0x71A1_1647;
    for i in 0..42u64 {
        let sx = lerp(-40.0, STAGE_W + 40.0, hash_unit(STAR_SEED, i * 3));
        let sy = lerp(65.0, 320.0, hash_unit(STAR_SEED, i * 3 + 1));
        if (Vec2::new(sx, sy) - moon_center).length() < moon_r * 1.45 {
            continue;
        }
        let size = lerp(1.2, 2.9, hash_unit(STAR_SEED, i * 3 + 2));
        let alpha = lerp(0.32, 0.86, hash_unit(STAR_SEED ^ 0xA55A, i));
        let tint = if i.is_multiple_of(4) {
            Color::rgba(1.0, 0.90, 0.72, alpha)
        } else {
            Color::rgba(0.82, 0.92, 1.0, alpha)
        };
        cel.push_shape(
            CelShape::new(star_glint_path(Vec2::new(sx, sy), size * 2.1, size * 0.55))
                .with_fill(tint),
        );
    }

    // Wide lavender-gold atmospheric bloom around the crescent moon.
    let halo_r = moon_r * 3.1;
    cel.push_shape(
        CelShape::new(Path::ellipse(moon_center.to_array(), [halo_r, halo_r])).with_gradient(
            CelPaint::radial(
                moon_center,
                halo_r,
                vec![
                    GradientStop::new(0.0, Color::rgba(1.0, 0.92, 0.70, 0.48)),
                    GradientStop::new(0.38, Color::rgba(0.76, 0.54, 0.98, 0.24)),
                    GradientStop::new(0.75, Color::rgba(0.38, 0.24, 0.64, 0.08)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Crisp luminous crescent moon constructed as a smooth twin-arc silhouette.
    let crescent = crescent_moon_path(moon_center, moon_r);
    cel.push_shape(CelShape::new(crescent).with_gradient(CelPaint::radial(
        moon_center + Vec2::new(-moon_r * 0.28, -moon_r * 0.16),
        moon_r * 1.4,
        vec![
            GradientStop::new(0.0, Color::rgb(1.0, 0.99, 0.92)),
            GradientStop::new(0.55, Color::rgb(1.0, 0.89, 0.64)),
            GradientStop::new(1.0, Color::rgb(0.95, 0.72, 0.44)),
        ],
    )));

    // Soft golden-violet horizon mist band.
    let mist_rect = Rect {
        x: -260.0,
        y: 390.0,
        w: STAGE_W + 520.0,
        h: 260.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(mist_rect)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 390.0),
            Vec2::new(STAGE_W * 0.5, 640.0),
            vec![
                GradientStop::new(0.0, Color::TRANSPARENT),
                GradientStop::new(0.52, Color::rgba(0.92, 0.58, 0.34, 0.24)),
                GradientStop::new(1.0, Color::rgba(0.24, 0.12, 0.32, 0.42)),
            ],
        )),
    );

    LayerAnimation::new("sky_twilight_moon")
        .with_depth(ParallaxDepth::SKY)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-40)
}

fn crescent_moon_path(c: Vec2, r: f32) -> Path {
    // Exact two-circle intersection crescent: cutout circle offset toward upper-right
    // so the glowing crescent faces lower-left with razor-sharp cusps.
    let steps = 28usize;
    let tilt = -0.36_f32;
    let d = r * 0.46;
    let r2 = r * 0.88;
    let x = (r * r - r2 * r2 + d * d) / (2.0 * d);
    let h = (r * r - x * x).max(0.0).sqrt();

    let alpha = h.atan2(x);
    let beta = h.atan2(x - d);
    let inner_center = c + Vec2::from_angle(tilt) * d;

    let mut b = Path::builder();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = tilt + lerp(alpha, TAU - alpha, t);
        let pt = c + Vec2::from_angle(a) * r;
        if i == 0 {
            b.move_to(pt.to_array());
        } else {
            b.line_to(pt.to_array());
        }
    }
    for i in 1..steps {
        let t = i as f32 / steps as f32;
        let a = tilt + lerp(TAU - beta, beta, t);
        let pt = inner_center + Vec2::from_angle(a) * r2;
        b.line_to(pt.to_array());
    }
    b.close();
    b.build()
}

/// Drifting twilight clouds catching warm amber-gold under-lighting.
fn build_twilight_clouds_layer(
    z_order: i32,
    start_x: f32,
    end_x: f32,
    duration: f64,
) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let cloud_dark = Color::rgba(0.11, 0.075, 0.21, 0.84);
    let cloud_rim = Color::rgba(0.98, 0.68, 0.38, 0.62);

    let clouds = [
        (Vec2::new(260.0, 290.0), 420.0, 32.0),
        (Vec2::new(760.0, 258.0), 460.0, 34.0),
        (Vec2::new(1120.0, 315.0), 340.0, 26.0),
        (Vec2::new(480.0, 198.0), 310.0, 22.0),
    ];

    for (center, width, height) in clouds {
        let body = cloud_ribbon_path(center, width, height);
        let rim = cloud_ribbon_path(
            center + Vec2::new(0.0, height * 0.50),
            width * 0.92,
            height * 0.42,
        );
        cel.push_shape(
            CelShape::new(body)
                .with_fill(cloud_dark)
                .with_rim_highlight(rim, cloud_rim),
        );
    }

    let drift = KeyTrack::new()
        .with_key(
            0.0,
            Transform2d::from_position(Vec2::new(start_x, 0.0)),
            Curve::Linear,
        )
        .with_key(
            duration,
            Transform2d::from_position(Vec2::new(end_x, 0.0)),
            Curve::Linear,
        );

    LayerAnimation::new("twilight_clouds")
        .with_depth(ParallaxDepth::new(0.08))
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(drift)
        .with_z_order(z_order)
}

fn cloud_ribbon_path(center: Vec2, w: f32, h: f32) -> Path {
    let x0 = center.x - w * 0.5;
    let x1 = center.x + w * 0.5;
    let y = center.y;
    let mut b = Path::builder();
    b.move_to([x0, y + h * 0.34])
        .cubic_to(
            [x0 + w * 0.16, y - h * 0.45],
            [x0 + w * 0.30, y - h * 0.55],
            [x0 + w * 0.42, y - h * 0.18],
        )
        .cubic_to(
            [x0 + w * 0.55, y - h * 0.92],
            [x0 + w * 0.72, y - h * 0.84],
            [x0 + w * 0.82, y - h * 0.14],
        )
        .cubic_to(
            [x0 + w * 0.90, y - h * 0.34],
            [x0 + w * 0.96, y + h * 0.06],
            [x1, y + h * 0.36],
        )
        .cubic_to(
            [x0 + w * 0.74, y + h * 0.50],
            [x0 + w * 0.26, y + h * 0.48],
            [x0, y + h * 0.34],
        )
        .close();
    b.build()
}

/// Distant twilight mountain range and tiered Japanese temple pagoda silhouette (`ParallaxDepth::FAR_BG`).
fn build_distant_temple_layer(temple_base: Vec2, scale: f32) -> LayerAnimation {
    let mut cel = CelFrame::new();

    // Far hazy violet mountain silhouette.
    let far_ridge = Path::polygon(&[
        [-240.0, 680.0],
        [-240.0, 472.0],
        [-20.0, 392.0],
        [185.0, 446.0],
        [370.0, 366.0],
        [560.0, 434.0],
        [755.0, 396.0],
        [950.0, 424.0],
        [1140.0, 358.0],
        [1360.0, 418.0],
        [1540.0, 468.0],
        [1540.0, 680.0],
    ]);
    cel.push_shape(CelShape::new(far_ridge).with_fill(Color::rgb(0.125, 0.075, 0.21)));

    // Near jagged ridge with subtle golden-violet backlight rim.
    let near_ridge = Path::polygon(&[
        [-240.0, 700.0],
        [-240.0, 514.0],
        [40.0, 456.0],
        [240.0, 492.0],
        [435.0, 444.0],
        [660.0, 478.0],
        [870.0, 448.0],
        [1060.0, 458.0],
        [1280.0, 426.0],
        [1540.0, 494.0],
        [1540.0, 700.0],
    ]);
    let ridge_rim = Path::polygon(&[
        [40.0, 456.0],
        [435.0, 444.0],
        [870.0, 448.0],
        [1280.0, 426.0],
        [1280.0, 436.0],
        [870.0, 458.0],
        [435.0, 454.0],
        [40.0, 466.0],
    ]);
    cel.push_shape(
        CelShape::new(near_ridge)
            .with_fill(Color::rgb(0.068, 0.048, 0.135))
            .with_rim_highlight(ridge_rim, Color::rgba(0.94, 0.62, 0.36, 0.45)),
    );

    // Three-tier temple pagoda silhouette standing on the distant ridge.
    add_temple_pagoda(&mut cel, temple_base, scale);

    LayerAnimation::new("far_temple_ridge")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-20)
}

fn add_temple_pagoda(cel: &mut CelFrame, base: Vec2, s: f32) {
    let dark = Color::rgb(0.055, 0.038, 0.11);
    let rim = Color::rgba(0.98, 0.68, 0.40, 0.72);
    let outline = InkOutline::new(Color::rgb(0.025, 0.018, 0.06), 1.6);

    // Spire (sorin)
    let spire = Path::polygon(&[
        [base.x - 3.0 * s, base.y - 166.0 * s],
        [base.x + 3.0 * s, base.y - 166.0 * s],
        [base.x + 1.4 * s, base.y - 216.0 * s],
        [base.x - 1.4 * s, base.y - 216.0 * s],
    ]);
    cel.push_shape(CelShape::new(spire).with_fill(dark).with_outline(outline));

    let tiers = [
        (0.0_f32, 82.0_f32, 46.0_f32),
        (56.0_f32, 66.0_f32, 42.0_f32),
        (108.0_f32, 50.0_f32, 36.0_f32),
    ];

    for (y_off, half_w, tier_h) in tiers {
        let y_bot = base.y - y_off * s;
        let y_top = y_bot - tier_h * s;
        let core_w = half_w * 0.56 * s;
        let core = Path::polygon(&[
            [base.x - core_w, y_bot],
            [base.x + core_w, y_bot],
            [base.x + core_w * 0.94, y_top],
            [base.x - core_w * 0.94, y_top],
        ]);
        cel.push_shape(CelShape::new(core).with_fill(dark).with_outline(outline));

        // Swept upturned pagoda roof eaves.
        let eave_w = half_w * s;
        let roof = Path::polygon(&[
            [base.x - eave_w, y_top - 4.0 * s],
            [base.x - core_w * 0.78, y_top - 18.0 * s],
            [base.x + core_w * 0.78, y_top - 18.0 * s],
            [base.x + eave_w, y_top - 4.0 * s],
            [base.x + eave_w * 0.86, y_top + 6.0 * s],
            [base.x - eave_w * 0.86, y_top + 6.0 * s],
        ]);
        let roof_rim = Path::polygon(&[
            [base.x - eave_w, y_top - 6.0 * s],
            [base.x - core_w * 0.78, y_top - 20.0 * s],
            [base.x + core_w * 0.78, y_top - 20.0 * s],
            [base.x + eave_w, y_top - 6.0 * s],
            [base.x + eave_w * 0.92, y_top - 1.0 * s],
            [base.x - eave_w * 0.92, y_top - 1.0 * s],
        ]);
        cel.push_shape(
            CelShape::new(roof)
                .with_fill(dark)
                .with_rim_highlight(roof_rim, rim)
                .with_outline(outline),
        );

        // Warm glowing paper-lantern window slit inside each tier.
        let win = Rect {
            x: base.x - 5.5 * s,
            y: y_top + 11.0 * s,
            w: 11.0 * s,
            h: 13.0 * s,
        };
        cel.push_shape(CelShape::new(rect_path(win)).with_fill(Color::rgba(1.0, 0.78, 0.40, 0.72)));
    }
}

/// Moonlit shrine stone courtyard terrace (`ParallaxDepth::MID_BG`) with glowing stone lanterns.
fn build_shrine_terrace_layer() -> LayerAnimation {
    let mut cel = CelFrame::new();
    let outline = InkOutline::new(Color::rgb(0.025, 0.02, 0.055), 2.0);

    // Stone courtyard floor starting at y = 516 (feet plant cleanly at y = 558).
    let ground = Rect {
        x: -260.0,
        y: 516.0,
        w: STAGE_W + 520.0,
        h: 280.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(ground)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 516.0),
            Vec2::new(STAGE_W * 0.5, 690.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.115, 0.088, 0.195)),
                GradientStop::new(0.38, Color::rgb(0.068, 0.055, 0.13)),
                GradientStop::new(1.0, Color::rgb(0.032, 0.028, 0.072)),
            ],
        )),
    );

    // Subtle golden-violet moonlight reflection sheen across the center terrace.
    cel.push_shape(
        CelShape::new(Path::ellipse([660.0, 560.0], [380.0, 32.0])).with_gradient(
            CelPaint::radial(
                Vec2::new(660.0, 558.0),
                380.0,
                vec![
                    GradientStop::new(0.0, Color::rgba(0.74, 0.62, 1.0, 0.24)),
                    GradientStop::new(0.55, Color::rgba(0.95, 0.64, 0.36, 0.10)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Terrace stone lip & perspective flagstone seams.
    cel.push_shape(
        CelShape::new(Path::line([-240.0, 518.0], [STAGE_W + 240.0, 518.0]))
            .with_outline(InkOutline::new(Color::rgba(0.86, 0.68, 0.98, 0.50), 2.2)),
    );
    for i in -4..=4 {
        let top_x = 640.0 + (i as f32) * 145.0;
        let bot_x = 640.0 + (i as f32) * 235.0;
        cel.push_shape(
            CelShape::new(Path::line([top_x, 518.0], [bot_x, 690.0]))
                .with_outline(InkOutline::new(Color::rgba(0.42, 0.34, 0.66, 0.26), 1.4)),
        );
    }

    // Twin stone toro shrine lanterns framing left and right edges of the terrace.
    for lx in [156.0_f32, 1126.0_f32] {
        add_stone_lantern(&mut cel, Vec2::new(lx, 526.0), outline);
    }

    LayerAnimation::new("shrine_terrace")
        .with_depth(ParallaxDepth::MID_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-10)
}

fn add_stone_lantern(cel: &mut CelFrame, base: Vec2, outline: InkOutline) {
    let stone = Color::rgb(0.085, 0.068, 0.145);
    let post = Path::polygon(&[
        [base.x - 10.0, base.y],
        [base.x + 10.0, base.y],
        [base.x + 7.5, base.y - 68.0],
        [base.x - 7.5, base.y - 68.0],
    ]);
    let chamber = Path::polygon(&[
        [base.x - 16.0, base.y - 68.0],
        [base.x + 16.0, base.y - 68.0],
        [base.x + 15.0, base.y - 98.0],
        [base.x - 15.0, base.y - 98.0],
    ]);
    let cap = Path::polygon(&[
        [base.x - 28.0, base.y - 96.0],
        [base.x, base.y - 116.0],
        [base.x + 28.0, base.y - 96.0],
    ]);
    cel.push_shape(CelShape::new(post).with_fill(stone).with_outline(outline));
    cel.push_shape(
        CelShape::new(chamber)
            .with_fill(stone)
            .with_outline(outline),
    );
    cel.push_shape(CelShape::new(cap).with_fill(stone).with_outline(outline));

    // Warm amber lantern flame glow.
    let glow_center = Vec2::new(base.x, base.y - 83.0);
    cel.push_shape(
        CelShape::new(Path::ellipse(glow_center.to_array(), [48.0, 48.0])).with_gradient(
            CelPaint::radial(
                glow_center,
                48.0,
                vec![
                    GradientStop::new(0.0, Color::rgba(1.0, 0.84, 0.44, 0.64)),
                    GradientStop::new(0.45, Color::rgba(1.0, 0.58, 0.24, 0.24)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );
    cel.push_shape(
        CelShape::new(rect_path(Rect {
            x: base.x - 7.5,
            y: base.y - 91.0,
            w: 15.0,
            h: 16.0,
        }))
        .with_fill(Color::rgb(1.0, 0.90, 0.56)),
    );
}

/// Foreground drifting twilight wind petals (`ParallaxDepth::FOREGROUND`).
fn build_wind_petals_layer(
    name: &str,
    duration: f64,
    start_offset: Vec2,
    end_offset: Vec2,
    seed: u64,
    count: u64,
) -> LayerAnimation {
    let mut cel = CelFrame::new();
    for i in 0..count {
        let px = lerp(-60.0, STAGE_W + 160.0, hash_unit(seed, i * 4));
        let py = lerp(110.0, 610.0, hash_unit(seed, i * 4 + 1));
        let len = lerp(10.0, 22.0, hash_unit(seed, i * 4 + 2));
        let width = len * lerp(0.32, 0.52, hash_unit(seed ^ 0x1337, i));
        let angle = lerp(-0.8, 0.8, hash_unit(seed, i * 4 + 3));
        let alpha = lerp(0.48, 0.88, hash_unit(seed ^ 0xBEEF, i));
        let color = match i % 3 {
            0 => Color::rgba(1.0, 0.72, 0.82, alpha),
            1 => Color::rgba(1.0, 0.78, 0.46, alpha),
            _ => Color::rgba(0.68, 0.86, 1.0, alpha * 0.85),
        };
        cel.push_shape(
            CelShape::new(petal_path(Vec2::new(px, py), len, width, angle)).with_fill(color),
        );
    }

    let drift = KeyTrack::new()
        .with_key(0.0, Transform2d::from_position(start_offset), Curve::Linear)
        .with_key(
            duration,
            Transform2d::from_position(end_offset),
            Curve::Linear,
        );

    LayerAnimation::new(name)
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(drift)
        .with_z_order(20)
}

// ============================================================================
// Reusable Vector Path Geometry Helpers
// ============================================================================

fn rect_path(rect: Rect) -> Path {
    Path::polygon(&[
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x + rect.w, rect.y + rect.h],
        [rect.x, rect.y + rect.h],
    ])
}

fn star_glint_path(center: Vec2, long_r: f32, short_r: f32) -> Path {
    let mut pts = [[0.0f32; 2]; 8];
    for (i, slot) in pts.iter_mut().enumerate() {
        let angle = (i as f32) * FRAC_PI_4;
        let radius = if i.is_multiple_of(2) { long_r } else { short_r };
        *slot = (center + Vec2::from_angle(angle) * radius).to_array();
    }
    Path::polygon(&pts)
}

fn petal_path(center: Vec2, len: f32, width: f32, angle: f32) -> Path {
    let dir = Vec2::from_angle(angle);
    let perp = dir.perp();
    let tip = center + dir * (len * 0.5);
    let base = center - dir * (len * 0.5);
    let mut b = Path::builder();
    b.move_to(base.to_array())
        .quad_to((center + perp * width).to_array(), tip.to_array())
        .quad_to((center - perp * width).to_array(), base.to_array())
        .close();
    b.build()
}
