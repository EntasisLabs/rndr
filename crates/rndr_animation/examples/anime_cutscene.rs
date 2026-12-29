//! "CRIMSON MOON: ZERO SLASH" — 4-shot, 96-frame (4.0s @ 24fps) 1280x720 sakuga
//! anime duel cutscene showcase for `rndr_animation`.
//!
//! # Modes
//!
//! - Live interactive window (looping):
//!   `cargo run -p rndr_animation --example anime_cutscene`
//! - Fast 8-frame iconic storyboard strip (recommended for quick visual checks):
//!   `cargo run -p rndr_animation --example anime_cutscene -- --keyframes out/keyframes`
//! - Full 96-frame PNG sequence capture (supports `--frames N` and `--every K`):
//!   `cargo run -p rndr_animation --example anime_cutscene -- --capture out/frames`
//! - Direct H.264 MP4 export via ffmpeg:
//!   `cargo run -p rndr_animation --example anime_cutscene -- --mp4 out/zero_slash.mp4`
//! - Accessible reduced-motion mode (combine with any mode above):
//!   `cargo run -p rndr_animation --example anime_cutscene -- --reduced-motion --keyframes out/reduced`

use std::f32::consts::{FRAC_PI_4, TAU};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rndr_animation::{
    hash_unit, lerp, AfterimageConfig, AnimationPlugin, AnimationStage, AudioChannel, AudioCue,
    Cadence, CameraMotion, CameraPose, CelFrame, CelPaint, CelShape, Curve, Cutscene, EventCue,
    FrameRate, HitStop, ImpactClip, ImpactFrame, ImpactPolarity, InkOutline, KeyTrack,
    LayerAnimation, Letterbox, LoopMode, ParallaxDepth, Shot, ShotTransition, SlashClip,
    SlashRibbon, SmearArc, SmearClip, SpeedLineClip, SpeedLines, SubtitleCue, SubtitleEmphasis,
    TimeRemap, TimeRemapSegment, Transform2d, TraumaShake, Vec2, XSheet,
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
const TOTAL_FRAMES: u64 = 96;

/// Eight iconic storyboard moments across all four shots for `--keyframes`.
const STORYBOARD_KEYFRAMES: &[(&str, u64)] = &[
    ("01_standoff", 20),
    ("02_charge_hilt", 32),
    ("03_charge_lunge", 38),
    ("04_slash_buildup", 46),
    ("05_impact_bw", 48),
    ("06_impact_wb", 49),
    ("07_slash_followthrough", 54),
    ("08_aftermath_title", 82),
];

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
    reduced_motion: bool,
}

/// Marker resource carrying `--reduced-motion` into `Schedule::Startup` for live mode.
struct LiveReducedMotion(bool);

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
            run_live(options.reduced_motion);
            Ok(())
        }
        RunMode::Keyframes(dir) => run_keyframes(&dir, options.reduced_motion),
        RunMode::Capture { dir, frames, every } => {
            run_capture(&dir, frames, every, options.reduced_motion)
        }
        RunMode::Mp4 { file, frames } => run_mp4(&file, frames, options.reduced_motion),
    };

    if let Err(err) = result {
        eprintln!("anime_cutscene failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
CRIMSON MOON: ZERO SLASH — rndr_animation showcase

USAGE:
    anime_cutscene [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Render 8 iconic storyboard PNGs (fast visual preview)
    --capture <DIR>     Render PNG sequence into <DIR>/frame_0000.png..
    --mp4 <FILE>        Encode H.264 MP4 directly via ffmpeg
    --frames <N>        Override frame count for --capture / --mp4 (default: 96)
    --every <K>         Render every K-th frame in --capture mode (default: 1)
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
    let mut reduced_motion = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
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
        reduced_motion,
    }))
}

fn spawn_live_cutscene(world: &mut World) {
    let reduced = world
        .resource::<LiveReducedMotion>()
        .is_some_and(|flag| flag.0);
    let cutscene = Arc::new(build_cutscene(LoopMode::Loop));
    let entity = AnimationStage::spawn(world, cutscene);
    if reduced {
        if let Some(stage) = world.get_mut::<AnimationStage>(entity) {
            stage.set_reduced_motion_override(Some(true));
        }
    }
}

fn run_live(reduced_motion: bool) {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "CRIMSON MOON: ZERO SLASH".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.world_mut()
        .insert_resource(LiveReducedMotion(reduced_motion));
    if reduced_motion {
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

fn run_keyframes(out_dir: &FsPath, reduced_motion: bool) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let (mut capture, entity) = setup_headless_capture(&cutscene, reduced_motion)?;
    let mut gpu = Exporter::new()?;

    for &(label, frame_idx) in STORYBOARD_KEYFRAMES {
        let filename = format!("{label}_f{frame_idx:04}.png");
        let path = out_dir.join(&filename);
        render_sought_frame(&mut capture, entity, &mut gpu, frame_idx, &path)?;
        println!("wrote {}", path.display());
    }
    println!(
        "rendered {} keyframes ({}x{}, reduced_motion={reduced_motion})",
        STORYBOARD_KEYFRAMES.len(),
        CAPTURE_W,
        CAPTURE_H,
    );
    Ok(())
}

fn run_capture(
    out_dir: &FsPath,
    frame_count: u64,
    every: u64,
    reduced_motion: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let (mut capture, entity) = setup_headless_capture(&cutscene, reduced_motion)?;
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
            "captured {} frames to {} ({}x{} @ {}fps, reduced_motion={reduced_motion})",
            sink.written(),
            out_dir.display(),
            CAPTURE_W,
            CAPTURE_H,
            CUTSCENE_FPS,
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
            "captured {written} strided frames (every {every}) to {} ({}x{}, reduced_motion={reduced_motion})",
            out_dir.display(),
            CAPTURE_W,
            CAPTURE_H,
        );
    }

    Ok(())
}

fn run_mp4(
    mp4_path: &FsPath,
    frame_count: u64,
    reduced_motion: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = mp4_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let (mut capture, _entity) = setup_headless_capture(&cutscene, reduced_motion)?;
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
        "encoded {} ({frame_count} frames, {}x{} @ {}fps, reduced_motion={reduced_motion})",
        mp4_path.display(),
        CAPTURE_W,
        CAPTURE_H,
        CUTSCENE_FPS,
    );
    Ok(())
}

// ============================================================================
// Cutscene Director — "CRIMSON MOON: ZERO SLASH" (4 shots, 96 frames @ 24fps)
// ============================================================================

fn build_cutscene(loop_mode: LoopMode) -> Cutscene {
    let shot1 = build_shot1_standoff();
    let shot2 = build_shot2_zero_charge();
    let shot3 = build_shot3_zero_slash();
    let shot4 = build_shot4_crimson_aftermath();

    Cutscene::new("CRIMSON MOON: ZERO SLASH")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(STAGE_W, STAGE_H))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(loop_mode)
        .add_shot(shot1)
        .add_shot(shot2)
        .add_shot(shot3)
        .add_shot(shot4)
        // Subtitles & closing title card
        .add_subtitle(
            SubtitleCue::new("Blink... and you'll miss it.", 4, 22)
                .with_speaker("KAIRO")
                .with_emphasis(SubtitleEmphasis::Normal)
                .with_reveal_frames(11),
        )
        .add_subtitle(
            SubtitleCue::new("ZERO STYLE — FIRST FORM!", 26, 41)
                .with_speaker("KAIRO")
                .with_emphasis(SubtitleEmphasis::Dramatic)
                .with_reveal_frames(6),
        )
        .add_subtitle(
            SubtitleCue::new("ZERO SLASH — ACT I", 74, 92)
                .with_speaker("CRIMSON MOON")
                .with_emphasis(SubtitleEmphasis::TitleCard),
        )
        // Frame-accurate audio & SFX cues
        .add_audio(AudioCue::new("crimson_moon_ost", AudioChannel::Bgm, 0).with_volume(0.75))
        .add_audio(AudioCue::new("night_wind_shrine", AudioChannel::Ambience, 0).with_volume(0.55))
        .add_audio(AudioCue::new("katana_tsuba_click", AudioChannel::Sfx, 12).with_volume(0.85))
        .add_audio(
            AudioCue::new("katana_draw_ring", AudioChannel::Sfx, 28)
                .with_volume(1.0)
                .with_pitch(1.08),
        )
        .add_audio(AudioCue::new("zero_slash_impact", AudioChannel::Sfx, 48).with_volume(1.0))
        .add_audio(
            AudioCue::new("shockwave_release", AudioChannel::Sfx, 52)
                .with_volume(0.92)
                .with_pitch(0.86),
        )
        .add_audio(AudioCue::new("katana_sheathe_ring", AudioChannel::Sfx, 72).with_volume(0.82))
        // Application / gameplay synchronization events
        .add_event(EventCue::new("charge_peak", 34).with_payload("zero_style_hilt_flash"))
        .add_event(EventCue::new("impact_frame", 48).with_payload("bw_polarity_burst"))
        .add_event(EventCue::new("title_card", 74).with_payload("ZERO SLASH — ACT I"))
}

/// Shot 1 — "Moonlit Standoff" (Global frames 0..24, 24 frames).
fn build_shot1_standoff() -> Shot {
    let kairo_cels: Vec<CelFrame> = (0..4).map(build_kairo_standoff_cel).collect();
    let kairo_sheet = XSheet::from_pattern(&[0, 1, 2, 3], Cadence::OnTwos);

    let kairo_layer = LayerAnimation::new("kairo_standoff")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Loop)
        .with_cels(kairo_cels)
        .with_sheet(kairo_sheet)
        .with_z_order(0);

    let whip_out = ShotTransition::WhipPan {
        angle_rad: -0.18,
        duration_frames: 3,
        streak_rgba: [0.10, 0.05, 0.16, 0.90],
    };

    Shot::new("Moonlit Standoff", 24)
        .with_background(Color::rgb(0.035, 0.043, 0.102))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(640.0, 358.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(612.0, 348.0)).with_zoom(1.28),
            ease_power: 2.2,
        })
        .with_layer(build_sky_layer(Vec2::new(775.0, 248.0), 178.0, false))
        .with_layer(build_clouds_layer(-30, 0.0, 72.0, 24.0))
        .with_layer(build_far_bg_layer(Vec2::new(775.0, 448.0), 1.0))
        .with_layer(build_mid_bg_layer(true))
        .with_layer(kairo_layer)
        .with_layer(build_foreground_embers(
            "fg_embers_standoff",
            24.0,
            Vec2::new(110.0, 38.0),
            Vec2::new(-165.0, -58.0),
            0xE1BE_0001,
            2.2,
        ))
        .with_transition_in(ShotTransition::fade_black(6))
        .with_transition_out(whip_out)
}

/// Shot 2 — "Zero Charge" (Global frames 24..42, 18 frames).
fn build_shot2_zero_charge() -> Shot {
    let mut kairo_sheet = XSheet::new();
    kairo_sheet.push_cel(0, 6).push_cel(1, 6).push_cel(2, 6);

    let kairo_transform = KeyTrack::new()
        .with_key(0.0, Transform2d::IDENTITY, Curve::ANTICIPATION)
        .with_key(
            10.0,
            Transform2d::from_position(Vec2::new(-34.0, 14.0)).with_rotation(-0.045),
            Curve::ANIME_SNAP,
        )
        .with_key(
            17.0,
            Transform2d::from_position(Vec2::new(138.0, -24.0))
                .with_rotation(0.055)
                .with_scale(Vec2::new(1.06, 0.95)),
            Curve::Linear,
        );

    let kairo_layer = LayerAnimation::new("kairo_charge")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Once)
        .with_cels(build_kairo_charge_cels())
        .with_sheet(kairo_sheet)
        .with_transform_track(kairo_transform)
        .with_afterimage(AfterimageConfig {
            echo_count: 4,
            initial_alpha: 0.52,
            tint: Color::rgba(0.14, 0.92, 1.0, 0.78),
            offset_step: Vec2::new(-18.0, 4.0),
        })
        .with_z_order(0);

    let mut radial_lines = SpeedLines::radial(Vec2::new(628.0, 392.0), 145.0, 780.0);
    radial_lines.count = 64;
    radial_lines.color = Color::rgba(0.95, 0.98, 1.0, 0.88);
    radial_lines.accent_color = Some(Color::rgba(0.20, 0.92, 1.0, 0.95));
    radial_lines.min_thickness = 1.6;
    radial_lines.max_thickness = 7.5;
    radial_lines.opacity = 0.90;
    radial_lines.seed = 0xC4A2_5EED;

    let speedline_intensity = KeyTrack::new()
        .with_key(1.0, 0.28, Curve::EASE_IN_OUT_CUBIC)
        .with_key(8.0, 0.78, Curve::ANIME_SNAP)
        .with_key(14.0, 1.0, Curve::Linear);

    let charge_smear = SmearArc {
        center: Vec2::new(618.0, 398.0),
        inner_radius: 108.0,
        outer_radius: 255.0,
        start_angle: -2.45,
        end_angle: -0.52,
        bands: vec![
            Color::rgba(0.06, 0.45, 0.85, 0.50),
            Color::rgba(0.16, 0.88, 1.0, 0.82),
            Color::rgba(0.88, 0.99, 1.0, 0.95),
        ],
        ink_edges: Some(InkOutline::new(Color::rgba(0.03, 0.05, 0.12, 0.92), 2.4)),
        segments: 24,
    };

    let smear_opacity = KeyTrack::new()
        .with_key(8.0, 0.0, Curve::ANIME_SNAP)
        .with_key(12.0, 0.95, Curve::Linear)
        .with_key(17.5, 0.72, Curve::Linear);

    let whip_in = ShotTransition::WhipPan {
        angle_rad: -0.18,
        duration_frames: 4,
        streak_rgba: [0.10, 0.05, 0.16, 0.90],
    };
    let slash_out = ShotTransition::SlashCut {
        angle_rad: -0.38,
        duration_frames: 3,
        glow_rgba: [0.18, 0.92, 1.0, 1.0],
        slash_width: 14.0,
    };

    Shot::new("Zero Charge", 18)
        .with_background(Color::rgb(0.04, 0.025, 0.08))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(628.0, 362.0))
                .with_zoom(1.35)
                .with_roll(-0.14),
            to: CameraPose::at(Vec2::new(658.0, 352.0))
                .with_zoom(1.65)
                .with_roll(-0.17),
            ease_power: 2.4,
        })
        .with_shake(TraumaShake::subtle_rumble(0xC4A2_0007).to_impulse(4.0, 0.72, CUTSCENE_FPS))
        .with_layer(build_sky_layer(Vec2::new(700.0, 290.0), 225.0, true))
        .with_layer(build_far_bg_layer(Vec2::new(710.0, 480.0), 1.15))
        .with_layer(kairo_layer)
        .with_layer(build_charge_sparks(18.0))
        .with_smear(
            SmearClip::new(8.0, 18.0, charge_smear)
                .with_opacity(smear_opacity)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_speed_lines(
            SpeedLineClip::new(1.0, 18.0, radial_lines)
                .with_cadence(Cadence::OnTwos)
                .with_intensity(speedline_intensity)
                .with_screen_space(true),
        )
        .with_transition_in(whip_in)
        .with_transition_out(slash_out)
}

/// Shot 3 — "ZERO SLASH" (Global frames 42..68, 26 frames).
///
/// Includes a 4-frame `HitStop` at local frame 6 (with micro-jitter),
/// synchronized with a 2-frame alternating B&W `ImpactFrame` (local frames 6..8)
/// and heavy trauma camera shake!
fn build_shot3_zero_slash() -> Shot {
    // Remember: with a 4-frame HitStop at raw frame 6, raw frames 0..26 map to
    // effective frames 0..22 (holding at effective = 6.0 across raw frames 6..10).
    let mut kairo_sheet = XSheet::new();
    kairo_sheet.push_cel(0, 4).push_cel(1, 6).push_cel(2, 14);

    let kairo_transform = KeyTrack::new()
        .with_key(
            0.0,
            Transform2d::from_position(Vec2::new(-250.0, 22.0)).with_rotation(-0.08),
            Curve::ANIME_SNAP,
        )
        .with_key(
            6.0,
            Transform2d::from_position(Vec2::new(15.0, -16.0)).with_rotation(0.05),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            18.0,
            Transform2d::from_position(Vec2::new(265.0, 26.0)).with_rotation(0.0),
            Curve::Linear,
        );

    let kairo_layer = LayerAnimation::new("kairo_slash")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Once)
        .with_cels(build_kairo_slash_cels())
        .with_sheet(kairo_sheet)
        .with_transform_track(kairo_transform)
        .with_afterimage(AfterimageConfig {
            echo_count: 5,
            initial_alpha: 0.56,
            tint: Color::rgba(0.18, 0.94, 1.0, 0.84),
            offset_step: Vec2::new(-28.0, 6.0),
        })
        .with_z_order(0);

    // Bold crimson/magenta sakuga SmearArc backing the main slash ribbon.
    let crimson_smear = SmearArc {
        center: Vec2::new(620.0, 430.0),
        inner_radius: 175.0,
        outer_radius: 495.0,
        start_angle: -2.72,
        end_angle: -0.30,
        bands: vec![
            Color::rgba(0.55, 0.04, 0.22, 0.52),
            Color::rgba(0.92, 0.12, 0.36, 0.78),
            Color::rgba(1.0, 0.26, 0.56, 0.82),
            Color::rgba(0.28, 0.92, 1.0, 0.88),
        ],
        ink_edges: Some(InkOutline::new(Color::rgba(0.04, 0.02, 0.08, 0.95), 3.0)),
        segments: 36,
    };

    let smear_opacity = KeyTrack::new()
        .with_key(1.0, 0.0, Curve::ANIME_SNAP)
        .with_key(4.5, 0.92, Curve::Linear)
        .with_key(8.0, 0.88, Curve::EASE_OUT_EXPO)
        .with_key(15.5, 0.0, Curve::Linear);

    // Massive luminous cyan-to-white curved SlashRibbon sweeping diagonally across 1280x720.
    let primary_slash = SlashRibbon {
        center: Vec2::new(645.0, 455.0),
        radius_x: 615.0,
        radius_y: 268.0,
        rotation: -0.32,
        start_angle: -2.84,
        end_angle: -0.22,
        max_width: 122.0,
        core_color: Color::WHITE,
        edge_color: Color::rgb(0.08, 0.88, 1.0),
        segments: 48,
    };

    // Secondary crimson-plasma harmonic ribbon layered over the primary cleave.
    let secondary_slash = SlashRibbon {
        center: Vec2::new(638.0, 445.0),
        radius_x: 545.0,
        radius_y: 210.0,
        rotation: -0.27,
        start_angle: -2.78,
        end_angle: -0.26,
        max_width: 56.0,
        core_color: Color::rgb(0.92, 0.98, 1.0),
        edge_color: Color::rgb(1.0, 0.16, 0.42),
        segments: 40,
    };

    let mut action_lines = SpeedLines::radial(Vec2::new(675.0, 355.0), 215.0, 840.0);
    action_lines.count = 72;
    action_lines.color = Color::rgba(0.96, 0.99, 1.0, 0.86);
    action_lines.accent_color = Some(Color::rgba(1.0, 0.22, 0.38, 0.92));
    action_lines.min_thickness = 1.8;
    action_lines.max_thickness = 8.0;
    action_lines.opacity = 0.92;
    action_lines.seed = 0x2E20_51A5;

    let action_lines_intensity = KeyTrack::new()
        .with_key(0.0, 0.75, Curve::ANIME_SNAP)
        .with_key(5.0, 1.0, Curve::Linear)
        .with_key(12.0, 0.72, Curve::EASE_OUT_EXPO)
        .with_key(20.0, 0.0, Curve::Linear);

    let impact = ImpactFrame {
        polarity: ImpactPolarity::BlackOnWhite,
        center: Vec2::new(675.0, 352.0),
        spike_count: 38,
        inner_radius: 56.0,
        outer_radius: 760.0,
        ring_radius: 152.0,
        seed: 0x2E20_0048,
    };

    let slash_in = ShotTransition::SlashCut {
        angle_rad: -0.38,
        duration_frames: 4,
        glow_rgba: [0.18, 0.92, 1.0, 1.0],
        slash_width: 16.0,
    };

    Shot::new("ZERO SLASH", 26)
        .with_background(Color::rgb(0.03, 0.02, 0.06))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(608.0, 366.0))
                .with_zoom(1.25)
                .with_roll(0.08),
            to: CameraPose::at(Vec2::new(688.0, 350.0))
                .with_zoom(1.05)
                .with_roll(-0.02),
            ease_power: 2.0,
        })
        .with_hit_stop(HitStop::new(6, 4).with_micro_jitter(7.5))
        .with_shake(TraumaShake::heavy_impact(0x51A5_4001).to_impulse(6.0, 1.0, CUTSCENE_FPS))
        .with_layer(build_sky_layer(Vec2::new(660.0, 265.0), 192.0, true))
        .with_layer(build_far_bg_layer(Vec2::new(660.0, 455.0), 1.02))
        .with_layer(build_mid_bg_layer(false))
        .with_layer(kairo_layer)
        .with_layer(build_slash_sparks(22.0))
        .with_smear(
            SmearClip::new(1.0, 16.0, crimson_smear)
                .with_opacity(smear_opacity)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_slash(
            SlashClip::new(0.4, 18.5, primary_slash)
                .with_fade_tail_ratio(0.40)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_slash(
            SlashClip::new(1.8, 16.0, secondary_slash)
                .with_fade_tail_ratio(0.45)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_speed_lines(
            SpeedLineClip::new(0.0, 20.5, action_lines)
                .with_cadence(Cadence::OnTwos)
                .with_intensity(action_lines_intensity)
                .with_screen_space(true),
        )
        .with_impact(ImpactClip::new(6, 2, impact).with_polarity_alternate(true))
        .with_transition_in(slash_in)
        .with_transition_out(ShotTransition::flash_white(4))
}

/// Shot 4 — "Crimson Aftermath" (Global frames 68..96, 28 frames).
fn build_shot4_crimson_aftermath() -> Shot {
    let kairo_cels: Vec<CelFrame> = (0..4).map(build_kairo_aftermath_cel).collect();
    let kairo_sheet = XSheet::from_pattern(&[0, 1, 2, 3], Cadence::OnTwos);

    let kairo_layer = LayerAnimation::new("kairo_aftermath")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Loop)
        .with_cels(kairo_cels)
        .with_sheet(kairo_sheet)
        .with_z_order(0);

    // Slow-motion settle (0.45x -> 1.0x) across the first 18 frames of the shot.
    let slow_settle = TimeRemap::new().with_segment(TimeRemapSegment::ramp(0.0, 18.0, 0.45, 1.0));

    Shot::new("Crimson Aftermath", 28)
        .with_background(Color::rgb(0.035, 0.043, 0.102))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(664.0, 360.0))
                .with_zoom(1.15)
                .with_roll(0.0),
            to: CameraPose::at(Vec2::new(640.0, 352.0))
                .with_zoom(0.98)
                .with_roll(0.0),
            ease_power: 2.0,
        })
        .with_time_remap(slow_settle)
        .with_layer(build_sky_layer(Vec2::new(640.0, 260.0), 190.0, false))
        .with_layer(build_clouds_layer(-30, -24.0, 32.0, 24.0))
        .with_layer(build_far_bg_layer(Vec2::new(640.0, 452.0), 1.06))
        .with_layer(build_mid_bg_layer(true))
        .with_layer(kairo_layer)
        .with_layer(build_foreground_embers(
            "fg_embers_aftermath",
            24.0,
            Vec2::new(40.0, 56.0),
            Vec2::new(-85.0, -72.0),
            0xE1BE_0004,
            1.6,
        ))
        .with_transition_in(ShotTransition::flash_white(6))
        .with_transition_out(ShotTransition::fade_black(8))
}

// ============================================================================
// Scenery & Atmospheric Parallax Layers
// ============================================================================

/// Sky backdrop with midnight-indigo-to-crimson horizon gradient, starfield,
/// and giant luminous Crimson Blood Moon (`RadialGradient`).
fn build_sky_layer(moon_center: Vec2, moon_r: f32, intense_battle: bool) -> LayerAnimation {
    let mut cel = CelFrame::new();

    // Oversized backdrop rect so camera roll and trauma shake never expose bare edges.
    let sky_rect = Rect {
        x: -260.0,
        y: -180.0,
        w: STAGE_W + 520.0,
        h: STAGE_H + 360.0,
    };
    let horizon_boost = if intense_battle { 0.10 } else { 0.0 };
    cel.push_shape(
        CelShape::new(rect_path(sky_rect)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 40.0),
            Vec2::new(STAGE_W * 0.5, 650.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.028, 0.032, 0.088)),
                GradientStop::new(0.32, Color::rgb(0.082, 0.044, 0.145)),
                GradientStop::new(0.62, Color::rgb(0.24 + horizon_boost, 0.052, 0.15)),
                GradientStop::new(0.84, Color::rgb(0.50 + horizon_boost, 0.09, 0.16)),
                GradientStop::new(1.0, Color::rgb(0.74 + horizon_boost, 0.16, 0.21)),
            ],
        )),
    );

    // Crisp deterministic starlight specks across the upper midnight sky.
    const STAR_SEED: u64 = 0x57A2_F1ED;
    for i in 0..38u64 {
        let sx = lerp(-40.0, STAGE_W + 40.0, hash_unit(STAR_SEED, i * 3));
        let sy = lerp(70.0, 315.0, hash_unit(STAR_SEED, i * 3 + 1));
        let dist_moon = (Vec2::new(sx, sy) - moon_center).length();
        if dist_moon < moon_r * 1.18 {
            continue;
        }
        let size = lerp(1.2, 3.0, hash_unit(STAR_SEED, i * 3 + 2));
        let alpha = lerp(0.32, 0.85, hash_unit(STAR_SEED ^ 0x55AA, i));
        let tint = if i.is_multiple_of(5) {
            Color::rgba(1.0, 0.82, 0.84, alpha)
        } else {
            Color::rgba(0.86, 0.92, 1.0, alpha)
        };
        cel.push_shape(
            CelShape::new(star_glint_path(Vec2::new(sx, sy), size * 2.1, size * 0.55))
                .with_fill(tint),
        );
    }

    // Wide outer atmospheric crimson bloom around the blood moon.
    let halo_r = moon_r * 2.55;
    cel.push_shape(
        CelShape::new(Path::ellipse(moon_center.to_array(), [halo_r, halo_r])).with_gradient(
            CelPaint::radial(
                moon_center,
                halo_r,
                vec![
                    GradientStop::new(0.0, Color::rgba(1.0, 0.28, 0.26, 0.56)),
                    GradientStop::new(0.38, Color::rgba(0.86, 0.12, 0.20, 0.30)),
                    GradientStop::new(0.70, Color::rgba(0.55, 0.04, 0.14, 0.10)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Tight incandescent moon corona ring.
    let corona_r = moon_r * 1.18;
    cel.push_shape(
        CelShape::new(Path::ellipse(moon_center.to_array(), [corona_r, corona_r])).with_gradient(
            CelPaint::radial(
                moon_center,
                corona_r,
                vec![
                    GradientStop::new(0.72, Color::rgba(1.0, 0.52, 0.42, 0.42)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Main Blood Moon disc with off-center radial luminance and clipped lunar maria.
    let moon_disc = Path::ellipse(moon_center.to_array(), [moon_r, moon_r]);
    let lunar_maria = build_lunar_maria_path(moon_center, moon_r);
    cel.push_shape(
        CelShape::new(moon_disc)
            .with_gradient(CelPaint::radial(
                moon_center + Vec2::new(-moon_r * 0.20, -moon_r * 0.22),
                moon_r * 1.28,
                vec![
                    GradientStop::new(0.0, Color::rgb(1.0, 0.87, 0.78)),
                    GradientStop::new(0.32, Color::rgb(0.98, 0.42, 0.36)),
                    GradientStop::new(0.74, Color::rgb(0.82, 0.11, 0.20)),
                    GradientStop::new(1.0, Color::rgb(0.48, 0.04, 0.12)),
                ],
            ))
            .with_cel_shadow(lunar_maria, Color::rgba(0.42, 0.03, 0.11, 0.45)),
    );

    // Soft glowing horizon crimson mist band.
    let mist_rect = Rect {
        x: -260.0,
        y: 410.0,
        w: STAGE_W + 520.0,
        h: 260.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(mist_rect)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 410.0),
            Vec2::new(STAGE_W * 0.5, 650.0),
            vec![
                GradientStop::new(0.0, Color::TRANSPARENT),
                GradientStop::new(0.55, Color::rgba(0.82, 0.16, 0.24, 0.24)),
                GradientStop::new(1.0, Color::rgba(0.28, 0.05, 0.10, 0.45)),
            ],
        )),
    );

    LayerAnimation::new("sky_blood_moon")
        .with_depth(ParallaxDepth::SKY)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-40)
}

fn build_lunar_maria_path(c: Vec2, r: f32) -> Path {
    let mut b = Path::builder();
    // Stylized Japanese ukiyo-e lunar sea patches.
    b.move_to([c.x + r * 0.05, c.y - r * 0.58])
        .cubic_to(
            [c.x + r * 0.58, c.y - r * 0.52],
            [c.x + r * 0.74, c.y - r * 0.05],
            [c.x + r * 0.44, c.y + r * 0.25],
        )
        .cubic_to(
            [c.x + r * 0.18, c.y + r * 0.42],
            [c.x - r * 0.12, c.y + r * 0.10],
            [c.x + r * 0.08, c.y - r * 0.15],
        )
        .cubic_to(
            [c.x + r * 0.20, c.y - r * 0.32],
            [c.x - r * 0.15, c.y - r * 0.46],
            [c.x + r * 0.05, c.y - r * 0.58],
        )
        .close();
    b.move_to([c.x - r * 0.55, c.y + r * 0.18])
        .cubic_to(
            [c.x - r * 0.24, c.y + r * 0.08],
            [c.x - r * 0.02, c.y + r * 0.34],
            [c.x - r * 0.18, c.y + r * 0.62],
        )
        .cubic_to(
            [c.x - r * 0.46, c.y + r * 0.68],
            [c.x - r * 0.74, c.y + r * 0.36],
            [c.x - r * 0.55, c.y + r * 0.18],
        )
        .close();
    b.build()
}

/// Drifting stylized dusk clouds crossing the blood moon with crimson rim lighting.
fn build_clouds_layer(z_order: i32, start_x: f32, end_x: f32, duration: f64) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let cloud_dark = Color::rgba(0.085, 0.038, 0.118, 0.90);
    let cloud_rim = Color::rgba(0.95, 0.28, 0.30, 0.65);

    let clouds = [
        (Vec2::new(420.0, 322.0), 420.0, 34.0),
        (Vec2::new(860.0, 294.0), 480.0, 38.0),
        (Vec2::new(220.0, 212.0), 310.0, 24.0),
        (Vec2::new(1040.0, 198.0), 340.0, 26.0),
    ];

    for (center, width, height) in clouds {
        let body = cloud_ribbon_path(center, width, height);
        let rim = cloud_ribbon_path(
            center + Vec2::new(0.0, height * 0.52),
            width * 0.94,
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

    LayerAnimation::new("dusk_clouds")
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
    b.move_to([x0, y + h * 0.35])
        .cubic_to(
            [x0 + w * 0.16, y - h * 0.45],
            [x0 + w * 0.30, y - h * 0.55],
            [x0 + w * 0.42, y - h * 0.18],
        )
        .cubic_to(
            [x0 + w * 0.54, y - h * 0.95],
            [x0 + w * 0.72, y - h * 0.85],
            [x0 + w * 0.82, y - h * 0.12],
        )
        .cubic_to(
            [x0 + w * 0.90, y - h * 0.35],
            [x0 + w * 0.96, y + h * 0.05],
            [x1, y + h * 0.38],
        )
        .cubic_to(
            [x0 + w * 0.75, y + h * 0.52],
            [x0 + w * 0.25, y + h * 0.48],
            [x0, y + h * 0.35],
        )
        .close();
    b.build()
}

/// Distant jagged mountain ridge + iconic Japanese Shinto Torii Gate (`ParallaxDepth::FAR_BG`).
fn build_far_bg_layer(torii_base: Vec2, torii_scale: f32) -> LayerAnimation {
    let mut cel = CelFrame::new();

    // Far hazy mountain range.
    let far_ridge = Path::polygon(&[
        [-240.0, 660.0],
        [-240.0, 468.0],
        [-40.0, 396.0],
        [130.0, 442.0],
        [310.0, 352.0],
        [495.0, 428.0],
        [660.0, 385.0],
        [845.0, 434.0],
        [1035.0, 336.0],
        [1230.0, 412.0],
        [1460.0, 378.0],
        [1540.0, 660.0],
    ]);
    cel.push_shape(CelShape::new(far_ridge).with_fill(Color::rgb(0.115, 0.048, 0.125)));

    // Closer jagged volcanic silhouettes with subtle crimson backlight rim.
    let near_ridge = Path::polygon(&[
        [-240.0, 700.0],
        [-240.0, 505.0],
        [-60.0, 452.0],
        [115.0, 488.0],
        [275.0, 424.0],
        [440.0, 474.0],
        [635.0, 442.0],
        [820.0, 450.0],
        [980.0, 408.0],
        [1160.0, 465.0],
        [1360.0, 418.0],
        [1540.0, 490.0],
        [1540.0, 700.0],
    ]);
    let ridge_rim = Path::polygon(&[
        [-60.0, 452.0],
        [275.0, 424.0],
        [635.0, 442.0],
        [980.0, 408.0],
        [1360.0, 418.0],
        [1360.0, 428.0],
        [980.0, 418.0],
        [635.0, 451.0],
        [275.0, 434.0],
        [-60.0, 461.0],
    ]);
    cel.push_shape(
        CelShape::new(near_ridge)
            .with_fill(Color::rgb(0.068, 0.032, 0.088))
            .with_rim_highlight(ridge_rim, Color::rgba(0.84, 0.20, 0.28, 0.45)),
    );

    // Iconic Japanese Shinto Torii Gate standing on the moonlit ridge.
    add_torii_gate(&mut cel, torii_base, torii_scale);

    LayerAnimation::new("far_mountains_torii")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-20)
}

fn add_torii_gate(cel: &mut CelFrame, base: Vec2, s: f32) {
    let dark = Color::rgb(0.055, 0.024, 0.065);
    let rim = Color::rgba(0.92, 0.24, 0.30, 0.72);
    let outline = InkOutline::new(Color::rgb(0.025, 0.012, 0.04), 1.8);

    // Left and right slightly inward-battered hashira pillars.
    let left_pillar = Path::polygon(&[
        [base.x - 56.0 * s, base.y + 8.0 * s],
        [base.x - 42.0 * s, base.y + 8.0 * s],
        [base.x - 37.0 * s, base.y - 134.0 * s],
        [base.x - 49.0 * s, base.y - 134.0 * s],
    ]);
    let right_pillar = Path::polygon(&[
        [base.x + 42.0 * s, base.y + 8.0 * s],
        [base.x + 56.0 * s, base.y + 8.0 * s],
        [base.x + 49.0 * s, base.y - 134.0 * s],
        [base.x + 37.0 * s, base.y - 134.0 * s],
    ]);
    // Nemaki stone pedestal bases.
    let left_base = Path::polygon(&[
        [base.x - 62.0 * s, base.y + 10.0 * s],
        [base.x - 36.0 * s, base.y + 10.0 * s],
        [base.x - 39.0 * s, base.y - 12.0 * s],
        [base.x - 59.0 * s, base.y - 12.0 * s],
    ]);
    let right_base = Path::polygon(&[
        [base.x + 36.0 * s, base.y + 10.0 * s],
        [base.x + 62.0 * s, base.y + 10.0 * s],
        [base.x + 59.0 * s, base.y - 12.0 * s],
        [base.x + 39.0 * s, base.y - 12.0 * s],
    ]);

    // Nuki lower tie-beam protruding past both pillars.
    let nuki = Path::polygon(&[
        [base.x - 74.0 * s, base.y - 104.0 * s],
        [base.x + 74.0 * s, base.y - 104.0 * s],
        [base.x + 72.0 * s, base.y - 92.0 * s],
        [base.x - 72.0 * s, base.y - 92.0 * s],
    ]);

    // Gakuzuka center plaque tablet between shimaki and nuki.
    let gakuzuka = Path::polygon(&[
        [base.x - 8.5 * s, base.y - 130.0 * s],
        [base.x + 8.5 * s, base.y - 130.0 * s],
        [base.x + 7.5 * s, base.y - 102.0 * s],
        [base.x - 7.5 * s, base.y - 102.0 * s],
    ]);

    // Swept curved kasagi top lintel with upturned eaves and crisp top moonlit rim.
    let kasagi = torii_kasagi_path(base, s);
    let kasagi_rim = torii_kasagi_rim_path(base, s);

    for path in [
        left_pillar,
        right_pillar,
        left_base,
        right_base,
        nuki,
        gakuzuka,
    ] {
        cel.push_shape(CelShape::new(path).with_fill(dark).with_outline(outline));
    }
    cel.push_shape(
        CelShape::new(kasagi)
            .with_fill(dark)
            .with_rim_highlight(kasagi_rim, rim)
            .with_outline(outline),
    );
}

fn torii_kasagi_path(base: Vec2, s: f32) -> Path {
    let mut b = Path::builder();
    b.move_to([base.x - 98.0 * s, base.y - 148.0 * s])
        .cubic_to(
            [base.x - 42.0 * s, base.y - 136.0 * s],
            [base.x + 42.0 * s, base.y - 136.0 * s],
            [base.x + 98.0 * s, base.y - 148.0 * s],
        )
        .line_to([base.x + 90.0 * s, base.y - 129.0 * s])
        .cubic_to(
            [base.x + 38.0 * s, base.y - 124.0 * s],
            [base.x - 38.0 * s, base.y - 124.0 * s],
            [base.x - 90.0 * s, base.y - 129.0 * s],
        )
        .close();
    b.build()
}

fn torii_kasagi_rim_path(base: Vec2, s: f32) -> Path {
    let mut b = Path::builder();
    b.move_to([base.x - 100.0 * s, base.y - 150.0 * s])
        .cubic_to(
            [base.x - 42.0 * s, base.y - 138.0 * s],
            [base.x + 42.0 * s, base.y - 138.0 * s],
            [base.x + 100.0 * s, base.y - 150.0 * s],
        )
        .line_to([base.x + 98.0 * s, base.y - 143.5 * s])
        .cubic_to(
            [base.x + 42.0 * s, base.y - 132.0 * s],
            [base.x - 42.0 * s, base.y - 132.0 * s],
            [base.x - 98.0 * s, base.y - 143.5 * s],
        )
        .close();
    b.build()
}

/// Midground Japanese pagoda rooftops, stone shrine lanterns, and moonlit duel terrace.
fn build_mid_bg_layer(show_lanterns: bool) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let silhouette = Color::rgb(0.055, 0.035, 0.082);
    let roof_rim = Color::rgba(0.92, 0.25, 0.32, 0.68);
    let outline = InkOutline::new(Color::rgb(0.02, 0.015, 0.04), 2.0);

    // Left two-tier pagoda silhouette framing the arena.
    add_pagoda_wing(
        &mut cel,
        Vec2::new(112.0, 520.0),
        1.0,
        silhouette,
        roof_rim,
        outline,
    );
    // Right pagoda eave silhouette framing the opposite edge.
    add_pagoda_wing(
        &mut cel,
        Vec2::new(1178.0, 526.0),
        0.92,
        silhouette,
        roof_rim,
        outline,
    );

    // Stone courtyard terrace ground plane with subtle crimson moonlight reflection.
    let ground = Rect {
        x: -260.0,
        y: 518.0,
        w: STAGE_W + 520.0,
        h: 280.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(ground)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 518.0),
            Vec2::new(STAGE_W * 0.5, 680.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.11, 0.055, 0.11)),
                GradientStop::new(0.35, Color::rgb(0.068, 0.042, 0.088)),
                GradientStop::new(1.0, Color::rgb(0.032, 0.024, 0.055)),
            ],
        )),
    );

    // Crimson moon reflection pool across the center stone courtyard.
    cel.push_shape(
        CelShape::new(Path::ellipse([650.0, 558.0], [320.0, 34.0])).with_gradient(
            CelPaint::radial(
                Vec2::new(650.0, 555.0),
                320.0,
                vec![
                    GradientStop::new(0.0, Color::rgba(0.95, 0.25, 0.30, 0.30)),
                    GradientStop::new(0.60, Color::rgba(0.70, 0.12, 0.20, 0.12)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Stone terrace parapet lip & perspective flagstones.
    cel.push_shape(
        CelShape::new(Path::line([-220.0, 520.0], [STAGE_W + 220.0, 520.0]))
            .with_outline(InkOutline::new(Color::rgba(0.92, 0.32, 0.36, 0.50), 2.2)),
    );
    for i in -3..=3 {
        let top_x = 640.0 + i as f32 * 170.0;
        let bot_x = 640.0 + i as f32 * 290.0;
        cel.push_shape(
            CelShape::new(Path::line([top_x, 522.0], [bot_x, 665.0]))
                .with_outline(InkOutline::new(Color::rgba(0.18, 0.09, 0.16, 0.55), 1.6)),
        );
    }

    if show_lanterns {
        add_stone_lantern(&mut cel, Vec2::new(268.0, 520.0), 0.95);
        add_stone_lantern(&mut cel, Vec2::new(1024.0, 522.0), 0.90);
    }

    LayerAnimation::new("mid_pagoda_terrace")
        .with_depth(ParallaxDepth::MID_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-10)
}

fn add_pagoda_wing(
    cel: &mut CelFrame,
    base: Vec2,
    s: f32,
    fill: Color,
    rim: Color,
    outline: InkOutline,
) {
    // Lower wall tower
    let lower_wall = Path::polygon(&[
        [base.x - 86.0 * s, base.y + 8.0 * s],
        [base.x + 86.0 * s, base.y + 8.0 * s],
        [base.x + 76.0 * s, base.y - 102.0 * s],
        [base.x - 76.0 * s, base.y - 102.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(lower_wall)
            .with_fill(fill)
            .with_outline(outline),
    );

    // Lower curved pagoda eave
    let lower_c = Vec2::new(base.x, base.y - 102.0 * s);
    let lower_roof = pagoda_roof_path(lower_c, 132.0 * s, 44.0 * s);
    let lower_rim = pagoda_roof_rim_path(lower_c, 132.0 * s, 44.0 * s, 5.5 * s);
    cel.push_shape(
        CelShape::new(lower_roof)
            .with_fill(fill)
            .with_rim_highlight(lower_rim, rim)
            .with_outline(outline),
    );

    // Upper tier wall
    let upper_wall = Path::polygon(&[
        [base.x - 54.0 * s, base.y - 132.0 * s],
        [base.x + 54.0 * s, base.y - 132.0 * s],
        [base.x + 48.0 * s, base.y - 196.0 * s],
        [base.x - 48.0 * s, base.y - 196.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(upper_wall)
            .with_fill(fill)
            .with_outline(outline),
    );

    // Upper sweeping eave + spire finial
    let upper_c = Vec2::new(base.x, base.y - 196.0 * s);
    let upper_roof = pagoda_roof_path(upper_c, 98.0 * s, 38.0 * s);
    let upper_rim = pagoda_roof_rim_path(upper_c, 98.0 * s, 38.0 * s, 5.0 * s);
    cel.push_shape(
        CelShape::new(upper_roof)
            .with_fill(fill)
            .with_rim_highlight(upper_rim, rim)
            .with_outline(outline),
    );

    let finial = Path::polygon(&[
        [base.x - 4.0 * s, base.y - 230.0 * s],
        [base.x + 4.0 * s, base.y - 230.0 * s],
        [base.x, base.y - 274.0 * s],
    ]);
    cel.push_shape(CelShape::new(finial).with_fill(fill).with_outline(outline));
}

fn pagoda_roof_path(center: Vec2, half_w: f32, height: f32) -> Path {
    let mut b = Path::builder();
    b.move_to([center.x - half_w, center.y - height * 0.22])
        .cubic_to(
            [center.x - half_w * 0.45, center.y - height * 0.08],
            [center.x - half_w * 0.28, center.y - height * 0.72],
            [center.x, center.y - height],
        )
        .cubic_to(
            [center.x + half_w * 0.28, center.y - height * 0.72],
            [center.x + half_w * 0.45, center.y - height * 0.08],
            [center.x + half_w, center.y - height * 0.22],
        )
        .line_to([center.x + half_w * 0.86, center.y + height * 0.12])
        .line_to([center.x - half_w * 0.86, center.y + height * 0.12])
        .close();
    b.build()
}

fn pagoda_roof_rim_path(center: Vec2, half_w: f32, height: f32, thickness: f32) -> Path {
    let mut b = Path::builder();
    b.move_to([center.x - half_w, center.y - height * 0.22 - 2.0])
        .cubic_to(
            [center.x - half_w * 0.45, center.y - height * 0.08 - 2.0],
            [center.x - half_w * 0.28, center.y - height * 0.72 - 2.0],
            [center.x, center.y - height - 2.0],
        )
        .cubic_to(
            [center.x + half_w * 0.28, center.y - height * 0.72 - 2.0],
            [center.x + half_w * 0.45, center.y - height * 0.08 - 2.0],
            [center.x + half_w, center.y - height * 0.22 - 2.0],
        )
        .line_to([center.x + half_w, center.y - height * 0.22 + thickness])
        .cubic_to(
            [
                center.x + half_w * 0.45,
                center.y - height * 0.08 + thickness,
            ],
            [
                center.x + half_w * 0.28,
                center.y - height * 0.72 + thickness,
            ],
            [center.x, center.y - height + thickness],
        )
        .cubic_to(
            [
                center.x - half_w * 0.28,
                center.y - height * 0.72 + thickness,
            ],
            [
                center.x - half_w * 0.45,
                center.y - height * 0.08 + thickness,
            ],
            [center.x - half_w, center.y - height * 0.22 + thickness],
        )
        .close();
    b.build()
}

fn add_stone_lantern(cel: &mut CelFrame, base: Vec2, s: f32) {
    let stone = Color::rgb(0.085, 0.058, 0.11);
    let outline = InkOutline::new(Color::rgb(0.025, 0.015, 0.04), 1.6);
    let flame_pos = Vec2::new(base.x, base.y - 54.0 * s);

    // Warm candlelight radial aura
    cel.push_shape(
        CelShape::new(Path::ellipse(flame_pos.to_array(), [48.0 * s, 48.0 * s])).with_gradient(
            CelPaint::radial(
                flame_pos,
                48.0 * s,
                vec![
                    GradientStop::new(0.0, Color::rgba(1.0, 0.68, 0.30, 0.68)),
                    GradientStop::new(0.45, Color::rgba(0.96, 0.28, 0.22, 0.28)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Pedestal & shaft
    let post = Path::polygon(&[
        [base.x - 10.0 * s, base.y + 4.0 * s],
        [base.x + 10.0 * s, base.y + 4.0 * s],
        [base.x + 6.0 * s, base.y - 42.0 * s],
        [base.x - 6.0 * s, base.y - 42.0 * s],
    ]);
    // Firebox frame
    let box_rect = Rect {
        x: base.x - 11.0 * s,
        y: base.y - 66.0 * s,
        w: 22.0 * s,
        h: 24.0 * s,
    };
    let cap = pagoda_roof_path(Vec2::new(base.x, base.y - 66.0 * s), 22.0 * s, 14.0 * s);

    cel.push_shape(CelShape::new(post).with_fill(stone).with_outline(outline));
    cel.push_shape(
        CelShape::new(rect_path(box_rect))
            .with_fill(stone)
            .with_outline(outline),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(flame_pos.to_array(), [5.5 * s, 8.5 * s]))
            .with_fill(Color::rgb(1.0, 0.88, 0.56)),
    );
    cel.push_shape(CelShape::new(cap).with_fill(stone).with_outline(outline));
}

// ============================================================================
// Foreground Embers, Petals & Sakuga Sparks
// ============================================================================

fn build_foreground_embers(
    name: &str,
    duration: f64,
    start_offset: Vec2,
    end_offset: Vec2,
    seed: u64,
    blur: f32,
) -> LayerAnimation {
    let mut cel = CelFrame::new().with_blur(blur);
    for i in 0..28u64 {
        let px = lerp(-120.0, STAGE_W + 160.0, hash_unit(seed, i * 4));
        let py = lerp(120.0, 630.0, hash_unit(seed, i * 4 + 1));
        let size = lerp(3.5, 11.5, hash_unit(seed, i * 4 + 2));
        let angle = lerp(-0.9, 0.9, hash_unit(seed, i * 4 + 3));

        if i.is_multiple_of(3) {
            // Drifting crimson camellia / blossom petal.
            let petal = petal_path(Vec2::new(px, py), size * 1.4, size * 0.62, angle);
            let color = if i.is_multiple_of(6) {
                Color::rgba(0.98, 0.34, 0.42, 0.86)
            } else {
                Color::rgba(0.84, 0.16, 0.28, 0.82)
            };
            cel.push_shape(CelShape::new(petal).with_fill(color));
        } else {
            // Glowing floating ember spark with warm core.
            let ember = Path::ellipse([px, py], [size * 0.52, size * 0.34]);
            let glow = Path::ellipse([px, py], [size * 1.35, size * 1.15]);
            cel.push_shape(CelShape::new(glow).with_fill(Color::rgba(1.0, 0.30, 0.18, 0.28)));
            cel.push_shape(CelShape::new(ember).with_fill(Color::rgba(1.0, 0.82, 0.46, 0.92)));
        }
    }

    let track = KeyTrack::new()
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
        .with_transform_track(track)
        .with_z_order(12)
}

fn build_charge_sparks(duration: f64) -> LayerAnimation {
    let mut cel = CelFrame::new();
    const SEED: u64 = 0xC4A2_9911;
    for i in 0..24u64 {
        let px = lerp(180.0, 1120.0, hash_unit(SEED, i * 4));
        let py = lerp(130.0, 590.0, hash_unit(SEED, i * 4 + 1));
        let len = lerp(16.0, 52.0, hash_unit(SEED, i * 4 + 2));
        let angle = lerp(-0.55, -0.15, hash_unit(SEED, i * 4 + 3));
        let is_cyan = !i.is_multiple_of(3);
        let color = if is_cyan {
            Color::rgba(0.24, 0.94, 1.0, 0.90)
        } else {
            Color::rgba(1.0, 0.32, 0.44, 0.85)
        };
        cel.push_shape(
            CelShape::new(spark_shard_path(Vec2::new(px, py), len, 3.2, angle)).with_fill(color),
        );
    }

    let track = KeyTrack::new()
        .with_key(
            0.0,
            Transform2d::from_position(Vec2::new(75.0, 26.0)),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            duration,
            Transform2d::from_position(Vec2::new(-145.0, -48.0)),
            Curve::Linear,
        );

    LayerAnimation::new("charge_sparks")
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(track)
        .with_z_order(12)
}

fn build_slash_sparks(duration: f64) -> LayerAnimation {
    let mut cel = CelFrame::new();
    const SEED: u64 = 0x51A5_7788;
    for i in 0..34u64 {
        let px = lerp(80.0, 1200.0, hash_unit(SEED, i * 4));
        let py = lerp(110.0, 610.0, hash_unit(SEED, i * 4 + 1));
        let len = lerp(18.0, 68.0, hash_unit(SEED, i * 4 + 2));
        let angle = -0.34 + lerp(-0.18, 0.18, hash_unit(SEED, i * 4 + 3));
        let color = if i.is_multiple_of(4) {
            Color::rgba(1.0, 0.25, 0.45, 0.92)
        } else if i.is_multiple_of(2) {
            Color::rgba(0.18, 0.94, 1.0, 0.95)
        } else {
            Color::rgba(0.95, 0.99, 1.0, 0.96)
        };
        cel.push_shape(
            CelShape::new(spark_shard_path(Vec2::new(px, py), len, 3.8, angle)).with_fill(color),
        );
    }

    let track = KeyTrack::new()
        .with_key(
            0.0,
            Transform2d::from_position(Vec2::new(-180.0, 56.0)),
            Curve::ANIME_SNAP,
        )
        .with_key(
            duration,
            Transform2d::from_position(Vec2::new(240.0, -78.0)),
            Curve::Linear,
        );

    let opacity = KeyTrack::new()
        .with_key(0.0, 0.0, Curve::ANIME_SNAP)
        .with_key(2.5, 1.0, Curve::Linear)
        .with_key(15.0, 0.85, Curve::EASE_OUT_EXPO)
        .with_key(22.0, 0.0, Curve::Linear);

    LayerAnimation::new("slash_sparks")
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(track)
        .with_opacity_track(opacity)
        .with_z_order(15)
}

// ============================================================================
// Hero Character Art — Swordsman KAIRO (Layered Anime Cel Shapes)
// ============================================================================

struct KairoPalette {
    ink: InkOutline,
    ink_fine: InkOutline,
    hair_base: Color,
    hair_shadow: Color,
    rim_crimson: Color,
    haori_base: Color,
    haori_shadow: Color,
    hakama_base: Color,
    hakama_shadow: Color,
    scarf_base: Color,
    scarf_shadow: Color,
    scarf_rim: Color,
    skin_base: Color,
    skin_shadow: Color,
    gold: Color,
    cyan_glow: Color,
    blade_core: Color,
}

fn kairo_palette() -> KairoPalette {
    KairoPalette {
        ink: InkOutline::new(Color::rgb(0.035, 0.025, 0.06), 2.8),
        ink_fine: InkOutline::new(Color::rgb(0.035, 0.025, 0.06), 1.8),
        hair_base: Color::rgb(0.11, 0.13, 0.23),
        hair_shadow: Color::rgb(0.05, 0.06, 0.12),
        rim_crimson: Color::rgba(0.95, 0.26, 0.34, 0.90),
        haori_base: Color::rgb(0.13, 0.16, 0.26),
        haori_shadow: Color::rgb(0.065, 0.08, 0.145),
        hakama_base: Color::rgb(0.085, 0.10, 0.175),
        hakama_shadow: Color::rgb(0.042, 0.05, 0.095),
        scarf_base: Color::rgb(0.74, 0.11, 0.21),
        scarf_shadow: Color::rgb(0.42, 0.045, 0.11),
        scarf_rim: Color::rgba(1.0, 0.42, 0.48, 0.92),
        skin_base: Color::rgb(0.93, 0.87, 0.84),
        skin_shadow: Color::rgb(0.66, 0.56, 0.63),
        gold: Color::rgb(0.94, 0.75, 0.36),
        cyan_glow: Color::rgb(0.14, 0.95, 1.0),
        blade_core: Color::rgb(0.92, 0.99, 1.0),
    }
}

/// Shot 1: Low *battoujutsu* iai stance animated across 4 hand-crafted cel phases on 2s.
fn build_kairo_standoff_cel(phase: usize) -> CelFrame {
    let p = kairo_palette();
    let mut cel = CelFrame::new();
    let phase_rad = (phase as f32 / 4.0) * TAU;
    let breath = phase_rad.sin() * 2.5;
    let wind_a = phase_rad.sin();
    let wind_b = (phase_rad + 1.15).sin();

    let origin = Vec2::new(545.0, 445.0 + breath);

    // Ground contact shadow ellipse.
    cel.push_shape(
        CelShape::new(Path::ellipse([origin.x + 8.0, 560.0], [112.0, 17.0]))
            .with_fill(Color::rgba(0.02, 0.01, 0.04, 0.68)),
    );

    // 1. Long billowing crimson scarf tail trailing left behind Kairo (4-phase wave).
    let scarf_tail = scarf_ribbon_path(
        origin + Vec2::new(-16.0, -76.0),
        Vec2::new(-225.0, -34.0 + wind_a * 24.0),
        wind_a * 26.0,
        wind_b * 28.0,
        24.0,
        9.0,
    );
    let scarf_tail_shadow = scarf_ribbon_path(
        origin + Vec2::new(-16.0, -68.0),
        Vec2::new(-225.0, -24.0 + wind_a * 24.0),
        wind_a * 26.0 + 10.0,
        wind_b * 28.0 + 10.0,
        16.0,
        6.0,
    );
    let scarf_tail_rim = scarf_ribbon_path(
        origin + Vec2::new(-16.0, -82.0),
        Vec2::new(-225.0, -40.0 + wind_a * 24.0),
        wind_a * 26.0 - 6.0,
        wind_b * 28.0 - 6.0,
        8.0,
        3.5,
    );
    cel.push_shape(
        CelShape::new(scarf_tail)
            .with_fill(p.scarf_base)
            .with_cel_shadow(scarf_tail_shadow, p.scarf_shadow)
            .with_rim_highlight(scarf_tail_rim, p.scarf_rim)
            .with_outline(p.ink),
    );

    // 2. Flowing back haori cloak tails billowing in wind across 4 phases.
    let cloak_back = Path::polygon(&[
        [origin.x - 24.0, origin.y - 46.0],
        [origin.x + 28.0, origin.y - 36.0],
        [origin.x - 36.0 - wind_b * 12.0, origin.y + 72.0],
        [
            origin.x - 118.0 - wind_a * 20.0,
            origin.y + 52.0 + wind_b * 8.0,
        ],
        [origin.x - 102.0 - wind_b * 14.0, origin.y + 8.0],
    ]);
    let cloak_back_rim = Path::polygon(&[
        [origin.x - 26.0, origin.y - 46.0],
        [origin.x - 14.0, origin.y - 44.0],
        [origin.x - 94.0 - wind_b * 14.0, origin.y + 12.0],
        [
            origin.x - 118.0 - wind_a * 20.0,
            origin.y + 52.0 + wind_b * 8.0,
        ],
        [
            origin.x - 108.0 - wind_a * 20.0,
            origin.y + 52.0 + wind_b * 8.0,
        ],
    ]);
    cel.push_shape(
        CelShape::new(cloak_back)
            .with_fill(p.haori_shadow)
            .with_rim_highlight(cloak_back_rim, p.rim_crimson)
            .with_outline(p.ink),
    );

    // 3. Wide low battoujutsu hakama legs & wrapped shin guards.
    let back_leg = Path::polygon(&[
        [origin.x - 30.0, origin.y + 12.0],
        [origin.x + 12.0, origin.y + 14.0],
        [origin.x - 38.0, 548.0],
        [origin.x - 74.0, 544.0],
        [origin.x - 56.0, origin.y + 62.0],
    ]);
    let front_leg = Path::polygon(&[
        [origin.x + 4.0, origin.y + 8.0],
        [origin.x + 56.0, origin.y + 14.0],
        [origin.x + 88.0, origin.y + 62.0],
        [origin.x + 74.0, 552.0],
        [origin.x + 42.0, 550.0],
        [origin.x + 36.0, origin.y + 68.0],
    ]);
    let front_leg_shadow = Path::polygon(&[
        [origin.x + 4.0, origin.y + 8.0],
        [origin.x + 30.0, origin.y + 16.0],
        [origin.x + 56.0, 552.0],
        [origin.x + 42.0, 550.0],
        [origin.x + 34.0, origin.y + 68.0],
    ]);
    cel.push_shape(
        CelShape::new(back_leg)
            .with_fill(p.hakama_shadow)
            .with_outline(p.ink),
    );
    cel.push_shape(
        CelShape::new(front_leg)
            .with_fill(p.hakama_base)
            .with_cel_shadow(front_leg_shadow, p.hakama_shadow)
            .with_outline(p.ink),
    );

    // 4. Curved black katana scabbard (saya) angled across hip with crimson cord.
    let saya = Path::polygon(&[
        [origin.x - 118.0, origin.y + 24.0],
        [origin.x + 36.0, origin.y - 2.0],
        [origin.x + 38.0, origin.y + 11.0],
        [origin.x - 116.0, origin.y + 35.0],
    ]);
    cel.push_shape(
        CelShape::new(saya)
            .with_fill(Color::rgb(0.05, 0.05, 0.09))
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x - 118.0, origin.y + 24.0],
                    [origin.x + 36.0, origin.y - 2.0],
                    [origin.x + 36.0, origin.y + 2.0],
                    [origin.x - 118.0, origin.y + 28.0],
                ]),
                Color::rgba(0.65, 0.92, 1.0, 0.55),
            )
            .with_outline(p.ink_fine),
    );

    // 5. Haori torso, shoulders & dramatic geometric crimson hem stripe.
    let torso = Path::polygon(&[
        [origin.x - 32.0, origin.y - 76.0],
        [origin.x + 34.0, origin.y - 72.0],
        [origin.x + 58.0, origin.y - 16.0],
        [origin.x + 48.0, origin.y + 30.0],
        [origin.x - 42.0, origin.y + 32.0],
        [origin.x - 48.0, origin.y - 24.0],
    ]);
    let torso_shadow = Path::polygon(&[
        [origin.x - 32.0, origin.y - 76.0],
        [origin.x - 4.0, origin.y - 68.0],
        [origin.x + 6.0, origin.y + 32.0],
        [origin.x - 42.0, origin.y + 32.0],
        [origin.x - 48.0, origin.y - 24.0],
    ]);
    let torso_rim = Path::polygon(&[
        [origin.x + 22.0, origin.y - 74.0],
        [origin.x + 38.0, origin.y - 72.0],
        [origin.x + 60.0, origin.y - 16.0],
        [origin.x + 50.0, origin.y + 30.0],
        [origin.x + 41.0, origin.y + 28.0],
        [origin.x + 48.0, origin.y - 16.0],
    ]);
    cel.push_shape(
        CelShape::new(torso)
            .with_fill(p.haori_base)
            .with_cel_shadow(torso_shadow, p.haori_shadow)
            .with_rim_highlight(torso_rim, p.rim_crimson)
            .with_outline(p.ink),
    );

    // Crimson obi sash & haori gold trim accent.
    let obi = Path::polygon(&[
        [origin.x - 38.0, origin.y + 2.0],
        [origin.x + 46.0, origin.y + 4.0],
        [origin.x + 44.0, origin.y + 20.0],
        [origin.x - 40.0, origin.y + 18.0],
    ]);
    cel.push_shape(
        CelShape::new(obi)
            .with_fill(p.scarf_base)
            .with_outline(p.ink_fine),
    );

    // 6. Katana tsuba (gold guard), tsuka (wrapped hilt), and poised hands.
    let hilt_pos = origin + Vec2::new(40.0, 2.0);
    let tsuka = Path::polygon(&[
        [hilt_pos.x, hilt_pos.y - 6.0],
        [hilt_pos.x + 54.0, hilt_pos.y - 16.0],
        [hilt_pos.x + 56.0, hilt_pos.y - 3.0],
        [hilt_pos.x + 2.0, hilt_pos.y + 7.0],
    ]);
    cel.push_shape(
        CelShape::new(tsuka)
            .with_fill(Color::rgb(0.14, 0.08, 0.16))
            .with_outline(p.ink_fine),
    );
    // Gold tsuba guard
    cel.push_shape(
        CelShape::new(Path::ellipse([hilt_pos.x, hilt_pos.y + 1.0], [6.5, 16.0]))
            .with_fill(p.gold)
            .with_outline(p.ink_fine),
    );
    // Right hand resting taut over the katana hilt
    cel.push_shape(
        CelShape::new(Path::ellipse(
            [hilt_pos.x + 26.0, hilt_pos.y - 8.0],
            [14.0, 10.0],
        ))
        .with_fill(p.skin_base)
        .with_cel_shadow(
            Path::ellipse([hilt_pos.x + 22.0, hilt_pos.y - 3.0], [14.0, 8.0]),
            p.skin_shadow,
        )
        .with_outline(p.ink_fine),
    );

    // 7. Head, sharp anime profile, glowing cyan eye & spiky hair silhouette.
    let head = origin + Vec2::new(14.0, -104.0);
    add_kairo_head(&mut cel, head, 1.0, wind_a, false, &p);

    // 8. Front crimson scarf collar & trailing chest fold.
    let collar = Path::polygon(&[
        [origin.x - 22.0, origin.y - 84.0],
        [origin.x + 36.0, origin.y - 80.0],
        [origin.x + 42.0, origin.y - 58.0],
        [origin.x + 12.0, origin.y - 48.0],
        [origin.x - 28.0, origin.y - 60.0],
    ]);
    let collar_shadow = Path::polygon(&[
        [origin.x - 28.0, origin.y - 60.0],
        [origin.x + 38.0, origin.y - 62.0],
        [origin.x + 12.0, origin.y - 48.0],
    ]);
    cel.push_shape(
        CelShape::new(collar)
            .with_fill(p.scarf_base)
            .with_cel_shadow(collar_shadow, p.scarf_shadow)
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x - 20.0, origin.y - 84.0],
                    [origin.x + 36.0, origin.y - 80.0],
                    [origin.x + 34.0, origin.y - 74.0],
                    [origin.x - 22.0, origin.y - 78.0],
                ]),
                p.scarf_rim,
            )
            .with_outline(p.ink),
    );

    // 9. Metallic starlight glint pulsing sharply on the katana hilt (peaks on phases 2..3!).
    let glint_scale = match phase {
        0 => 0.45,
        1 => 0.68,
        2 => 1.25,
        _ => 0.92,
    };
    let glint_center = hilt_pos + Vec2::new(3.0, -5.0);
    cel.push_shape(
        CelShape::new(Path::ellipse(
            glint_center.to_array(),
            [22.0 * glint_scale, 22.0 * glint_scale],
        ))
        .with_gradient(CelPaint::radial(
            glint_center,
            22.0 * glint_scale,
            vec![
                GradientStop::new(0.0, Color::rgba(0.75, 0.99, 1.0, 0.85)),
                GradientStop::new(0.50, Color::rgba(0.18, 0.88, 1.0, 0.35)),
                GradientStop::new(1.0, Color::TRANSPARENT),
            ],
        )),
    );
    cel.push_shape(
        CelShape::new(star_glint_path(
            glint_center,
            28.0 * glint_scale,
            3.6 * glint_scale,
        ))
        .with_fill(p.blade_core),
    );

    cel
}

/// Shot 2: 3 keyframed close-up anticipation-to-lunge cels (coiled -> hilt flash -> dash launch).
fn build_kairo_charge_cels() -> Vec<CelFrame> {
    let p = kairo_palette();
    vec![
        build_kairo_charge_pose(0, &p),
        build_kairo_charge_pose(1, &p),
        build_kairo_charge_pose(2, &p),
    ]
}

fn build_kairo_charge_pose(stage: u8, p: &KairoPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    if stage == 2 {
        // Directional cel motion smear on explosive launch frame!
        cel = cel.with_smear(Vec2::new(15.0, -3.5));
    }

    let (origin, lean_x, crouch_y) = match stage {
        0 => (Vec2::new(595.0, 405.0), 0.0, 10.0),
        1 => (Vec2::new(602.0, 400.0), 12.0, 4.0),
        _ => (Vec2::new(626.0, 386.0), 38.0, -10.0),
    };
    let s = 1.42;

    // Whipping crimson scarf streaming violently behind Kairo.
    let whip = match stage {
        0 => -22.0,
        1 => -44.0,
        _ => -68.0,
    };
    let scarf_back = scarf_ribbon_path(
        origin + Vec2::new(-24.0 * s, (-66.0 + crouch_y) * s),
        Vec2::new(-270.0 * s, whip * s),
        -16.0 * s,
        24.0 * s,
        30.0 * s,
        10.0 * s,
    );
    cel.push_shape(
        CelShape::new(scarf_back)
            .with_fill(p.scarf_base)
            .with_cel_shadow(
                scarf_ribbon_path(
                    origin + Vec2::new(-24.0 * s, (-56.0 + crouch_y) * s),
                    Vec2::new(-270.0 * s, (whip + 12.0) * s),
                    -6.0 * s,
                    34.0 * s,
                    18.0 * s,
                    6.0 * s,
                ),
                p.scarf_shadow,
            )
            .with_rim_highlight(
                scarf_ribbon_path(
                    origin + Vec2::new(-24.0 * s, (-72.0 + crouch_y) * s),
                    Vec2::new(-270.0 * s, (whip - 8.0) * s),
                    -22.0 * s,
                    18.0 * s,
                    9.0 * s,
                    3.0 * s,
                ),
                p.scarf_rim,
            )
            .with_outline(p.ink),
    );

    // Broad dramatic close-up haori torso & shoulders.
    let torso = Path::polygon(&[
        [origin.x - 58.0 * s, origin.y + (-64.0 + crouch_y) * s],
        [
            origin.x + (48.0 + lean_x) * s,
            origin.y + (-58.0 + crouch_y) * s,
        ],
        [origin.x + (86.0 + lean_x) * s, origin.y + 42.0 * s],
        [origin.x + 62.0 * s, origin.y + 135.0 * s],
        [origin.x - 95.0 * s, origin.y + 135.0 * s],
        [origin.x - 86.0 * s, origin.y + 18.0 * s],
    ]);
    let torso_shadow = Path::polygon(&[
        [origin.x - 58.0 * s, origin.y + (-64.0 + crouch_y) * s],
        [origin.x + 4.0 * s, origin.y + (-42.0 + crouch_y) * s],
        [origin.x + 12.0 * s, origin.y + 135.0 * s],
        [origin.x - 95.0 * s, origin.y + 135.0 * s],
    ]);
    let torso_rim = Path::polygon(&[
        [
            origin.x + (32.0 + lean_x) * s,
            origin.y + (-58.0 + crouch_y) * s,
        ],
        [
            origin.x + (50.0 + lean_x) * s,
            origin.y + (-58.0 + crouch_y) * s,
        ],
        [origin.x + (86.0 + lean_x) * s, origin.y + 42.0 * s],
        [origin.x + (74.0 + lean_x) * s, origin.y + 48.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(torso)
            .with_fill(p.haori_base)
            .with_cel_shadow(torso_shadow, p.haori_shadow)
            .with_rim_highlight(torso_rim, p.rim_crimson)
            .with_outline(p.ink),
    );

    // Scabbard + glowing katana draw across the lower close-up foreground.
    let hilt = origin + Vec2::new((26.0 + lean_x * 0.6) * s, 12.0 * s);
    let saya = Path::polygon(&[
        [hilt.x - 195.0 * s, hilt.y + 42.0 * s],
        [hilt.x, hilt.y - 6.0 * s],
        [hilt.x + 3.0 * s, hilt.y + 10.0 * s],
        [hilt.x - 192.0 * s, hilt.y + 56.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(saya)
            .with_fill(Color::rgb(0.04, 0.04, 0.08))
            .with_outline(p.ink),
    );

    // Drawn luminous blade sliver on stage 1 (popped) & stage 2 (explosive half-draw).
    let draw_len = match stage {
        0 => 0.0,
        1 => 32.0 * s,
        _ => 175.0 * s,
    };
    if draw_len > 0.0 {
        let blade = Path::polygon(&[
            [hilt.x, hilt.y - 5.0 * s],
            [hilt.x + draw_len, hilt.y - 5.0 * s - draw_len * 0.24],
            [hilt.x + draw_len + 16.0, hilt.y - draw_len * 0.24],
            [hilt.x + 2.0 * s, hilt.y + 6.0 * s],
        ]);
        cel.push_shape(
            CelShape::new(blade)
                .with_fill(p.blade_core)
                .with_outline(InkOutline::new(p.cyan_glow, 3.2)),
        );
    }

    // Gold tsuba + hilt + gripping hand shifted by draw_len.
    let tsuba_pos = hilt + Vec2::new(draw_len, -draw_len * 0.24);
    let tsuka = Path::polygon(&[
        [tsuba_pos.x, tsuba_pos.y - 7.0 * s],
        [tsuba_pos.x + 68.0 * s, tsuba_pos.y - 23.0 * s],
        [tsuba_pos.x + 71.0 * s, tsuba_pos.y - 7.0 * s],
        [tsuba_pos.x + 3.0 * s, tsuba_pos.y + 8.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(tsuka)
            .with_fill(Color::rgb(0.14, 0.07, 0.16))
            .with_outline(p.ink),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(tsuba_pos.to_array(), [7.5 * s, 19.0 * s]))
            .with_fill(p.gold)
            .with_outline(p.ink_fine),
    );

    // Head with fierce glowing cyan eye & trailing aura.
    let head = origin + Vec2::new((16.0 + lean_x) * s, (-92.0 + crouch_y) * s);
    add_kairo_head(
        &mut cel,
        head,
        s,
        if stage == 0 { -0.4 } else { 1.0 },
        true,
        p,
    );

    // Front crimson scarf collar wrapped tightly around chin.
    let collar = Path::polygon(&[
        [origin.x - 32.0 * s, origin.y + (-76.0 + crouch_y) * s],
        [
            origin.x + (48.0 + lean_x) * s,
            origin.y + (-70.0 + crouch_y) * s,
        ],
        [
            origin.x + (54.0 + lean_x) * s,
            origin.y + (-42.0 + crouch_y) * s,
        ],
        [
            origin.x + (12.0 + lean_x * 0.5) * s,
            origin.y + (-28.0 + crouch_y) * s,
        ],
        [origin.x - 42.0 * s, origin.y + (-46.0 + crouch_y) * s],
    ]);
    cel.push_shape(
        CelShape::new(collar)
            .with_fill(p.scarf_base)
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x - 30.0 * s, origin.y + (-76.0 + crouch_y) * s],
                    [
                        origin.x + (48.0 + lean_x) * s,
                        origin.y + (-70.0 + crouch_y) * s,
                    ],
                    [
                        origin.x + (46.0 + lean_x) * s,
                        origin.y + (-62.0 + crouch_y) * s,
                    ],
                    [origin.x - 30.0 * s, origin.y + (-68.0 + crouch_y) * s],
                ]),
                p.scarf_rim,
            )
            .with_outline(p.ink),
    );

    // Blinding cyan-white hilt flash burst on stage 1 & intense plasma glow on stage 2!
    if stage >= 1 {
        let burst_r = if stage == 1 { 115.0 } else { 88.0 };
        cel.push_shape(
            CelShape::new(Path::ellipse(hilt.to_array(), [burst_r, burst_r])).with_gradient(
                CelPaint::radial(
                    hilt,
                    burst_r,
                    vec![
                        GradientStop::new(0.0, Color::rgba(1.0, 1.0, 1.0, 0.98)),
                        GradientStop::new(0.30, Color::rgba(0.22, 0.95, 1.0, 0.85)),
                        GradientStop::new(0.68, Color::rgba(0.08, 0.52, 1.0, 0.25)),
                        GradientStop::new(1.0, Color::TRANSPARENT),
                    ],
                ),
            ),
        );
        cel.push_shape(
            CelShape::new(star_glint_path(hilt, burst_r * 1.45, 9.5)).with_fill(Color::WHITE),
        );
        cel.push_shape(
            CelShape::new(star_glint_path_rotated(
                hilt,
                burst_r * 0.85,
                5.5,
                FRAC_PI_4,
            ))
            .with_fill(p.cyan_glow),
        );
    }

    cel
}

/// Shot 3: 3 dynamic ZERO SLASH cels (horizontal blitz -> slash apex -> follow-through crouch).
fn build_kairo_slash_cels() -> Vec<CelFrame> {
    let p = kairo_palette();
    vec![
        build_kairo_slash_blitz(&p),
        build_kairo_slash_apex(&p),
        build_kairo_slash_followthrough(&p),
    ]
}

fn build_kairo_slash_blitz(p: &KairoPalette) -> CelFrame {
    let mut cel = CelFrame::new().with_smear(Vec2::new(22.0, -6.0));
    let origin = Vec2::new(620.0, 415.0);

    // Long streaming crimson scarf jet.
    cel.push_shape(
        CelShape::new(scarf_ribbon_path(
            origin + Vec2::new(-32.0, -34.0),
            Vec2::new(-300.0, 26.0),
            -12.0,
            14.0,
            26.0,
            6.0,
        ))
        .with_fill(p.scarf_base)
        .with_outline(p.ink),
    );

    // Horizontal forward-leaning blitz silhouette.
    let body = Path::polygon(&[
        [origin.x - 86.0, origin.y + 42.0],
        [origin.x - 24.0, origin.y - 46.0],
        [origin.x + 88.0, origin.y - 54.0],
        [origin.x + 106.0, origin.y - 12.0],
        [origin.x + 18.0, origin.y + 38.0],
        [origin.x - 42.0, origin.y + 68.0],
    ]);
    cel.push_shape(
        CelShape::new(body)
            .with_fill(p.haori_base)
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x - 24.0, origin.y - 46.0],
                    [origin.x + 88.0, origin.y - 54.0],
                    [origin.x + 84.0, origin.y - 44.0],
                    [origin.x - 20.0, origin.y - 36.0],
                ]),
                p.cyan_glow,
            )
            .with_outline(p.ink),
    );

    // Drawn katana swept low trailing electric cyan energy.
    let blade = Path::polygon(&[
        [origin.x + 28.0, origin.y + 4.0],
        [origin.x - 195.0, origin.y + 68.0],
        [origin.x - 206.0, origin.y + 62.0],
        [origin.x + 22.0, origin.y - 8.0],
    ]);
    cel.push_shape(
        CelShape::new(blade)
            .with_fill(p.blade_core)
            .with_outline(InkOutline::new(p.cyan_glow, 3.6)),
    );

    add_kairo_head(
        &mut cel,
        origin + Vec2::new(72.0, -54.0),
        0.96,
        1.0,
        true,
        p,
    );
    cel
}

fn build_kairo_slash_apex(p: &KairoPalette) -> CelFrame {
    let mut cel = CelFrame::new().with_smear(Vec2::new(14.0, -4.0));
    let origin = Vec2::new(625.0, 415.0);

    // Explosive splayed crimson scarf whipping overhead.
    cel.push_shape(
        CelShape::new(scarf_ribbon_path(
            origin + Vec2::new(-18.0, -64.0),
            Vec2::new(-285.0, -96.0),
            -46.0,
            24.0,
            28.0,
            7.0,
        ))
        .with_fill(p.scarf_base)
        .with_rim_highlight(
            scarf_ribbon_path(
                origin + Vec2::new(-18.0, -70.0),
                Vec2::new(-285.0, -104.0),
                -52.0,
                18.0,
                9.0,
                3.0,
            ),
            p.scarf_rim,
        )
        .with_outline(p.ink),
    );

    // Splayed wide action legs & billowing haori cloak.
    let cloak = Path::polygon(&[
        [origin.x - 42.0, origin.y - 54.0],
        [origin.x + 52.0, origin.y - 62.0],
        [origin.x + 76.0, origin.y + 18.0],
        [origin.x - 12.0, origin.y + 78.0],
        [origin.x - 134.0, origin.y + 52.0],
    ]);
    cel.push_shape(
        CelShape::new(cloak)
            .with_fill(p.haori_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [origin.x - 42.0, origin.y - 54.0],
                    [origin.x + 4.0, origin.y - 42.0],
                    [origin.x - 12.0, origin.y + 78.0],
                    [origin.x - 134.0, origin.y + 52.0],
                ]),
                p.haori_shadow,
            )
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x + 36.0, origin.y - 62.0],
                    [origin.x + 54.0, origin.y - 62.0],
                    [origin.x + 78.0, origin.y + 18.0],
                    [origin.x + 64.0, origin.y + 20.0],
                ]),
                p.cyan_glow,
            )
            .with_outline(p.ink),
    );

    // Sweeping right arm & razor-extended katana blazing cyan-white!
    let arm = Path::polygon(&[
        [origin.x + 32.0, origin.y - 46.0],
        [origin.x + 122.0, origin.y - 98.0],
        [origin.x + 132.0, origin.y - 80.0],
        [origin.x + 44.0, origin.y - 22.0],
    ]);
    cel.push_shape(
        CelShape::new(arm)
            .with_fill(p.haori_base)
            .with_outline(p.ink),
    );

    let blade = Path::polygon(&[
        [origin.x + 124.0, origin.y - 92.0],
        [origin.x + 355.0, origin.y - 196.0],
        [origin.x + 368.0, origin.y - 188.0],
        [origin.x + 132.0, origin.y - 76.0],
    ]);
    cel.push_shape(
        CelShape::new(blade)
            .with_fill(p.blade_core)
            .with_outline(InkOutline::new(p.cyan_glow, 4.2)),
    );

    add_kairo_head(
        &mut cel,
        origin + Vec2::new(26.0, -88.0),
        1.04,
        1.0,
        true,
        p,
    );
    cel
}

fn build_kairo_slash_followthrough(p: &KairoPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let origin = Vec2::new(625.0, 445.0);

    // Ground landing shadow & dust shockwave ring.
    cel.push_shape(
        CelShape::new(Path::ellipse([origin.x, 558.0], [128.0, 18.0]))
            .with_fill(Color::rgba(0.02, 0.01, 0.04, 0.72)),
    );

    // Scarf whipping forward with post-dash inertia!
    cel.push_shape(
        CelShape::new(scarf_ribbon_path(
            origin + Vec2::new(14.0, -68.0),
            Vec2::new(210.0, -48.0),
            -26.0,
            22.0,
            22.0,
            7.0,
        ))
        .with_fill(p.scarf_base)
        .with_rim_highlight(
            scarf_ribbon_path(
                origin + Vec2::new(14.0, -74.0),
                Vec2::new(210.0, -54.0),
                -30.0,
                16.0,
                7.0,
                2.5,
            ),
            p.scarf_rim,
        )
        .with_outline(p.ink),
    );

    // Low dramatic follow-through crouch stance.
    let legs = Path::polygon(&[
        [origin.x - 56.0, origin.y + 18.0],
        [origin.x + 56.0, origin.y + 18.0],
        [origin.x + 104.0, 552.0],
        [origin.x + 62.0, 552.0],
        [origin.x + 8.0, origin.y + 52.0],
        [origin.x - 62.0, 550.0],
        [origin.x - 98.0, 546.0],
    ]);
    cel.push_shape(
        CelShape::new(legs)
            .with_fill(p.hakama_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [origin.x - 56.0, origin.y + 18.0],
                    [origin.x + 4.0, origin.y + 24.0],
                    [origin.x - 62.0, 550.0],
                    [origin.x - 98.0, 546.0],
                ]),
                p.hakama_shadow,
            )
            .with_outline(p.ink),
    );

    let torso = Path::polygon(&[
        [origin.x - 36.0, origin.y - 68.0],
        [origin.x + 42.0, origin.y - 64.0],
        [origin.x + 66.0, origin.y + 24.0],
        [origin.x - 58.0, origin.y + 34.0],
    ]);
    cel.push_shape(
        CelShape::new(torso)
            .with_fill(p.haori_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [origin.x - 36.0, origin.y - 68.0],
                    [origin.x + 4.0, origin.y - 58.0],
                    [origin.x - 6.0, origin.y + 32.0],
                    [origin.x - 58.0, origin.y + 34.0],
                ]),
                p.haori_shadow,
            )
            .with_rim_highlight(
                Path::polygon(&[
                    [origin.x + 28.0, origin.y - 64.0],
                    [origin.x + 44.0, origin.y - 64.0],
                    [origin.x + 68.0, origin.y + 24.0],
                    [origin.x + 56.0, origin.y + 24.0],
                ]),
                p.rim_crimson,
            )
            .with_outline(p.ink),
    );

    // Katana held swept low & wide behind Kairo, still glowing faintly cyan.
    let blade = Path::polygon(&[
        [origin.x - 32.0, origin.y - 8.0],
        [origin.x - 245.0, origin.y + 62.0],
        [origin.x - 256.0, origin.y + 56.0],
        [origin.x - 38.0, origin.y - 18.0],
    ]);
    cel.push_shape(
        CelShape::new(blade)
            .with_fill(p.blade_core)
            .with_outline(InkOutline::new(p.cyan_glow, 3.0)),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(
            [origin.x - 30.0, origin.y - 12.0],
            [6.5, 14.0],
        ))
        .with_fill(p.gold)
        .with_outline(p.ink_fine),
    );

    add_kairo_head(&mut cel, origin + Vec2::new(16.0, -94.0), 1.0, 0.4, true, p);
    cel
}

/// Shot 4: Serene standing sheathed aftermath pose with gently billowing scarf (4 phases on 2s).
fn build_kairo_aftermath_cel(phase: usize) -> CelFrame {
    let p = kairo_palette();
    let mut cel = CelFrame::new();
    let phase_rad = (phase as f32 / 4.0) * TAU;
    let wind_a = phase_rad.sin();
    let wind_b = (phase_rad + 1.25).sin();
    let origin = Vec2::new(780.0, 428.0);

    // Ground shadow.
    cel.push_shape(
        CelShape::new(Path::ellipse([origin.x, 560.0], [72.0, 13.0]))
            .with_fill(Color::rgba(0.02, 0.01, 0.04, 0.65)),
    );

    // Long crimson scarf billowing calmly left across the moonlit sky.
    let scarf = scarf_ribbon_path(
        origin + Vec2::new(-10.0, -82.0),
        Vec2::new(-188.0, -14.0 + wind_a * 16.0),
        wind_a * 18.0,
        wind_b * 20.0,
        20.0,
        8.0,
    );
    cel.push_shape(
        CelShape::new(scarf)
            .with_fill(p.scarf_base)
            .with_cel_shadow(
                scarf_ribbon_path(
                    origin + Vec2::new(-10.0, -75.0),
                    Vec2::new(-188.0, -6.0 + wind_a * 16.0),
                    wind_a * 18.0 + 8.0,
                    wind_b * 20.0 + 8.0,
                    12.0,
                    5.0,
                ),
                p.scarf_shadow,
            )
            .with_rim_highlight(
                scarf_ribbon_path(
                    origin + Vec2::new(-10.0, -87.0),
                    Vec2::new(-188.0, -20.0 + wind_a * 16.0),
                    wind_a * 18.0 - 5.0,
                    wind_b * 20.0 - 5.0,
                    6.5,
                    2.5,
                ),
                p.scarf_rim,
            )
            .with_outline(p.ink),
    );

    // Calm upright standing hakama legs.
    let hakama = Path::polygon(&[
        [origin.x - 28.0, origin.y + 8.0],
        [origin.x + 28.0, origin.y + 8.0],
        [origin.x + 42.0, 554.0],
        [origin.x + 6.0, 554.0],
        [origin.x, origin.y + 58.0],
        [origin.x - 8.0, 554.0],
        [origin.x - 42.0, 554.0],
    ]);
    cel.push_shape(
        CelShape::new(hakama)
            .with_fill(p.hakama_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [origin.x + 2.0, origin.y + 8.0],
                    [origin.x + 28.0, origin.y + 8.0],
                    [origin.x + 42.0, 554.0],
                    [origin.x + 6.0, 554.0],
                ]),
                p.hakama_shadow,
            )
            .with_outline(p.ink),
    );

    // Tall poised haori coat gently fluttering on the left hem.
    let haori = Path::polygon(&[
        [origin.x - 32.0, origin.y - 78.0],
        [origin.x + 30.0, origin.y - 76.0],
        [origin.x + 40.0, origin.y + 42.0],
        [origin.x - 48.0 - wind_b * 8.0, origin.y + 48.0],
        [origin.x - 44.0 - wind_a * 6.0, origin.y - 12.0],
    ]);
    let haori_rim = Path::polygon(&[
        [origin.x - 34.0, origin.y - 78.0],
        [origin.x - 22.0, origin.y - 76.0],
        [origin.x - 34.0 - wind_a * 6.0, origin.y - 12.0],
        [origin.x - 38.0 - wind_b * 8.0, origin.y + 48.0],
        [origin.x - 48.0 - wind_b * 8.0, origin.y + 48.0],
    ]);
    cel.push_shape(
        CelShape::new(haori)
            .with_fill(p.haori_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [origin.x + 4.0, origin.y - 76.0],
                    [origin.x + 30.0, origin.y - 76.0],
                    [origin.x + 40.0, origin.y + 42.0],
                    [origin.x + 6.0, origin.y + 42.0],
                ]),
                p.haori_shadow,
            )
            .with_rim_highlight(haori_rim, p.rim_crimson)
            .with_outline(p.ink),
    );

    // Cleanly sheathed katana angled calmly at Kairo's side + tiny metallic glint.
    let saya = Path::polygon(&[
        [origin.x + 66.0, origin.y + 56.0],
        [origin.x - 52.0, origin.y - 4.0],
        [origin.x - 48.0, origin.y - 13.0],
        [origin.x + 70.0, origin.y + 47.0],
    ]);
    cel.push_shape(
        CelShape::new(saya)
            .with_fill(Color::rgb(0.05, 0.05, 0.09))
            .with_outline(p.ink_fine),
    );
    let tsuba_pos = origin + Vec2::new(-50.0, -8.0);
    cel.push_shape(
        CelShape::new(Path::ellipse(tsuba_pos.to_array(), [5.5, 13.0]))
            .with_fill(p.gold)
            .with_outline(p.ink_fine),
    );
    if phase == 1 || phase == 2 {
        cel.push_shape(
            CelShape::new(star_glint_path(tsuba_pos, 18.0, 2.5)).with_fill(p.blade_core),
        );
    }

    // Calm upright head facing slightly left toward the blood moon & torii.
    let head = origin + Vec2::new(-2.0, -108.0);
    add_kairo_head_left(&mut cel, head, 0.96, wind_a, &p);

    // Front crimson scarf wrap.
    let collar = Path::polygon(&[
        [origin.x - 26.0, origin.y - 84.0],
        [origin.x + 24.0, origin.y - 82.0],
        [origin.x + 22.0, origin.y - 62.0],
        [origin.x - 28.0, origin.y - 60.0],
    ]);
    cel.push_shape(
        CelShape::new(collar)
            .with_fill(p.scarf_base)
            .with_outline(p.ink),
    );

    cel
}

/// Draw Kairo's anime head facing right with spiky hair, cel shadow, crimson rim,
/// and glowing cyan eye.
fn add_kairo_head(
    cel: &mut CelFrame,
    c: Vec2,
    s: f32,
    wind: f32,
    eye_flare: bool,
    p: &KairoPalette,
) {
    // Face & sharp anime jaw contour.
    let face = Path::polygon(&[
        [c.x - 16.0 * s, c.y - 16.0 * s],
        [c.x + 17.0 * s, c.y - 14.0 * s],
        [c.x + 20.0 * s, c.y + 6.0 * s],
        [c.x + 8.0 * s, c.y + 22.0 * s],
        [c.x - 12.0 * s, c.y + 18.0 * s],
    ]);
    let face_shadow = Path::polygon(&[
        [c.x - 16.0 * s, c.y - 16.0 * s],
        [c.x + 18.0 * s, c.y - 14.0 * s],
        [c.x + 18.0 * s, c.y - 1.0 * s],
        [c.x - 4.0 * s, c.y + 2.0 * s],
        [c.x - 12.0 * s, c.y + 18.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(face)
            .with_fill(p.skin_base)
            .with_cel_shadow(face_shadow, p.skin_shadow)
            .with_outline(p.ink_fine),
    );

    // Glowing cyan anime eye with outer electric aura and sharp iris highlight.
    let eye = c + Vec2::new(10.0 * s, 1.5 * s);
    let glow_r = if eye_flare { 17.0 * s } else { 10.5 * s };
    cel.push_shape(
        CelShape::new(Path::ellipse(eye.to_array(), [glow_r, glow_r * 0.72])).with_gradient(
            CelPaint::radial(
                eye,
                glow_r,
                vec![
                    GradientStop::new(0.0, Color::rgba(0.20, 0.96, 1.0, 0.85)),
                    GradientStop::new(0.55, Color::rgba(0.10, 0.78, 1.0, 0.30)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );
    let eye_slit = Path::polygon(&[
        [eye.x - 6.5 * s, eye.y - 1.5 * s],
        [eye.x + 6.5 * s, eye.y - 3.5 * s],
        [eye.x + 5.0 * s, eye.y + 2.5 * s],
        [eye.x - 5.0 * s, eye.y + 2.5 * s],
    ]);
    cel.push_shape(
        CelShape::new(eye_slit)
            .with_fill(Color::WHITE)
            .with_outline(p.ink_fine),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(
            [eye.x + 1.5 * s, eye.y - 0.5 * s],
            [2.6 * s, 2.6 * s],
        ))
        .with_fill(p.cyan_glow),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(
            [eye.x + 2.2 * s, eye.y - 1.2 * s],
            [1.1 * s, 1.1 * s],
        ))
        .with_fill(Color::WHITE),
    );
    if eye_flare {
        // Luminous anime eye-trail streak when charging/slashing.
        cel.push_shape(
            CelShape::new(spark_shard_path(
                eye + Vec2::new(-10.0 * s, 1.0 * s),
                28.0 * s,
                2.6 * s,
                -0.12,
            ))
            .with_fill(Color::rgba(0.30, 0.98, 1.0, 0.90)),
        );
    }

    // Dynamic spiky anime hair silhouette + cel shadow + crimson moon rim highlight!
    let hair = spiky_hair_path(c, s, wind, 1.0);
    let hair_shadow = spiky_hair_shadow_path(c, s, 1.0);
    let hair_rim = spiky_hair_rim_path(c, s, wind, 1.0);
    cel.push_shape(
        CelShape::new(hair)
            .with_fill(p.hair_base)
            .with_cel_shadow(hair_shadow, p.hair_shadow)
            .with_rim_highlight(hair_rim, p.rim_crimson)
            .with_outline(p.ink),
    );
}

/// Mirror head facing left for Shot 4's serene aftermath silhouette.
fn add_kairo_head_left(cel: &mut CelFrame, c: Vec2, s: f32, wind: f32, p: &KairoPalette) {
    let face = Path::polygon(&[
        [c.x + 15.0 * s, c.y - 15.0 * s],
        [c.x - 16.0 * s, c.y - 13.0 * s],
        [c.x - 19.0 * s, c.y + 6.0 * s],
        [c.x - 8.0 * s, c.y + 21.0 * s],
        [c.x + 12.0 * s, c.y + 17.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(face)
            .with_fill(p.skin_base)
            .with_cel_shadow(
                Path::polygon(&[
                    [c.x + 15.0 * s, c.y - 15.0 * s],
                    [c.x - 2.0 * s, c.y - 14.0 * s],
                    [c.x + 2.0 * s, c.y + 20.0 * s],
                    [c.x + 12.0 * s, c.y + 17.0 * s],
                ]),
                p.skin_shadow,
            )
            .with_outline(p.ink_fine),
    );

    let eye = c + Vec2::new(-9.5 * s, 1.0 * s);
    cel.push_shape(
        CelShape::new(Path::ellipse(eye.to_array(), [8.0 * s, 6.0 * s]))
            .with_fill(Color::rgba(0.18, 0.92, 1.0, 0.40)),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse(eye.to_array(), [3.6 * s, 2.0 * s])).with_fill(p.cyan_glow),
    );

    let hair = spiky_hair_path(c, s, wind, -1.0);
    let hair_shadow = spiky_hair_shadow_path(c, s, -1.0);
    let hair_rim = spiky_hair_rim_path(c, s, wind, -1.0);
    cel.push_shape(
        CelShape::new(hair)
            .with_fill(p.hair_base)
            .with_cel_shadow(hair_shadow, p.hair_shadow)
            .with_rim_highlight(hair_rim, p.rim_crimson)
            .with_outline(p.ink),
    );
}

fn spiky_hair_path(c: Vec2, s: f32, wind: f32, dir: f32) -> Path {
    let w = wind * 5.0 * s;
    Path::polygon(&[
        [c.x - 16.0 * s * dir, c.y + 12.0 * s],
        [c.x - 36.0 * s * dir - w, c.y + 2.0 * s],
        [c.x - 24.0 * s * dir, c.y - 4.0 * s],
        [c.x - 42.0 * s * dir - w, c.y - 16.0 * s],
        [c.x - 22.0 * s * dir, c.y - 18.0 * s],
        [c.x - 28.0 * s * dir - w * 0.6, c.y - 34.0 * s],
        [c.x - 6.0 * s * dir, c.y - 26.0 * s],
        [c.x + 8.0 * s * dir, c.y - 38.0 * s],
        [c.x + 16.0 * s * dir, c.y - 22.0 * s],
        [c.x + 30.0 * s * dir + w * 0.4, c.y - 18.0 * s],
        [c.x + 19.0 * s * dir, c.y - 8.0 * s],
        [c.x + 25.0 * s * dir + w * 0.3, c.y + 1.0 * s],
        [c.x + 10.0 * s * dir, c.y - 5.0 * s],
        [c.x + 1.0 * s * dir, c.y + 4.0 * s],
        [c.x - 6.0 * s * dir, c.y - 4.0 * s],
    ])
}

/// Diagonal cel shadow covering only the lower-rear half of Kairo's spiky hair.
fn spiky_hair_shadow_path(c: Vec2, s: f32, dir: f32) -> Path {
    Path::polygon(&[
        [c.x - 52.0 * s * dir, c.y - 8.0 * s],
        [c.x + 4.0 * s * dir, c.y - 16.0 * s],
        [c.x + 34.0 * s * dir, c.y + 18.0 * s],
        [c.x - 52.0 * s * dir, c.y + 22.0 * s],
    ])
}

/// Narrow crimson backlight rim strip hugging the upper moonlit crown spikes.
fn spiky_hair_rim_path(c: Vec2, s: f32, wind: f32, dir: f32) -> Path {
    let w = wind * 5.0 * s;
    Path::polygon(&[
        [c.x - 32.0 * s * dir - w * 0.6, c.y - 37.0 * s],
        [c.x + 10.0 * s * dir, c.y - 42.0 * s],
        [c.x + 34.0 * s * dir + w * 0.4, c.y - 20.0 * s],
        [c.x + 27.0 * s * dir + w * 0.4, c.y - 13.0 * s],
        [c.x + 12.0 * s * dir, c.y - 19.0 * s],
        [c.x + 6.0 * s * dir, c.y - 30.0 * s],
        [c.x - 10.0 * s * dir, c.y - 21.0 * s],
        [c.x - 28.0 * s * dir - w * 0.6, c.y - 27.0 * s],
    ])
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

fn scarf_ribbon_path(
    start: Vec2,
    delta: Vec2,
    wave_a: f32,
    wave_b: f32,
    start_w: f32,
    tip_w: f32,
) -> Path {
    let end = start + delta;
    let c1 = start + delta * 0.33 + Vec2::new(0.0, wave_a);
    let c2 = start + delta * 0.68 + Vec2::new(0.0, wave_b);
    let mut b = Path::builder();
    b.move_to([start.x, start.y - start_w * 0.5])
        .cubic_to(
            [c1.x, c1.y - start_w * 0.42],
            [c2.x, c2.y - tip_w * 0.72],
            [end.x, end.y - tip_w * 0.5],
        )
        .line_to([end.x, end.y + tip_w * 0.5])
        .cubic_to(
            [c2.x, c2.y + tip_w * 0.72],
            [c1.x, c1.y + start_w * 0.42],
            [start.x, start.y + start_w * 0.5],
        )
        .close();
    b.build()
}

fn star_glint_path(center: Vec2, long_r: f32, short_r: f32) -> Path {
    star_glint_path_rotated(center, long_r, short_r, 0.0)
}

fn star_glint_path_rotated(center: Vec2, long_r: f32, short_r: f32, rot: f32) -> Path {
    let mut pts = [[0.0f32; 2]; 8];
    for (i, slot) in pts.iter_mut().enumerate() {
        let angle = rot + (i as f32) * FRAC_PI_4;
        let radius = if i.is_multiple_of(2) { long_r } else { short_r };
        let offset = Vec2::from_angle(angle) * radius;
        *slot = (center + offset).to_array();
    }
    Path::polygon(&pts)
}

fn spark_shard_path(center: Vec2, len: f32, half_w: f32, angle: f32) -> Path {
    let dir = Vec2::from_angle(angle);
    let perp = dir.perp();
    Path::polygon(&[
        (center - dir * (len * 0.55)).to_array(),
        (center + perp * half_w).to_array(),
        (center + dir * (len * 0.45)).to_array(),
        (center - perp * half_w).to_array(),
    ])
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
