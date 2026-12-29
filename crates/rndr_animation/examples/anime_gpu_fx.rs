//! "ASTRAL OVERDRIVE — SHADER SAKUGA" — 4-shot, 96-frame (4.0s @ 24fps) 1280x720
//! theatrical GPU sakuga shader showcase for `rndr_animation` Wave 3.
//!
//! Combines Wave 1 multi-plane parallax & cel compositing, Wave 2 articulated 2D
//! skeletal rigging (`RigLayer`, `AnimatedTwoBoneIk`, Verlet `SpringBoneChain`
//! scarf/hair/cape physics, LBS `DeformMesh` ribbons, `LatticeTrack`, and
//! `FaceAttachment` with `LipSyncTrack::from_subtitle`), and every Wave 3 WGSL
//! GPU shader pass (`anime_vfx.wgsl` + `anime_post.wgsl`):
//!
//! - Shot 1 ("Astral Ki Awakening", frames 0–23): Midnight cyberpunk-shrine skyline,
//!   talking/glaring articulated hero, rising electric-cyan `AnimeVfxParams::KI_CHARGE`
//!   turbulent ki flames + outer GPU speedlines, and `AnimePostParams::CINEMA_BLOOM`
//!   halation bloom + vignette + 35mm cel grain.
//! - Shot 2 ("Manga Freeze-Cut", frames 24–41): Dutch-angle close-up (`roll: -0.11`,
//!   zoom `1.28 -> 1.48`) drawing the glowing katana against crimson-gold backlighting
//!   with `AnimePostParams::MANGA_SCREENTONE` 45° halftone dots + subtle GPU speedlines.
//! - Shot 3 ("Astral Beam & Shockwave Impact", frames 42–71): Wide action lunge with
//!   diagonal `AnimeVfxParams::ENERGY_BEAM` + `AnimePostParams::SAKUGA_ACTION` radial
//!   zoom blur & chromatic split, a 2-frame `HitStop` + GPU `impact_invert: 0.92`
//!   manga ink impact punch + heavy `TraumaShake`, and a synchronized expanding
//!   `AnimeVfxParams::SHOCKWAVE_BURST` + `AnimePostParams::IMPACT_SHOCKWAVE` UV
//!   refraction ring (`0.12 -> 0.95`).
//! - Shot 4 ("Radiant Aftermath", frames 72–95): White flash transition into a serene
//!   dolly-out over the moonlit cyber-shrine with soft `AnimePostParams::CINEMA_BLOOM`,
//!   settling spring scarf, drifting embers, and centered `TitleCard`.
//!
//! # Modes
//!
//! - Live interactive looping window (1280x720) with `AnimationPlugin` + `AnimationGpuPlugin`:
//!   `cargo run -p rndr_animation --features export --example anime_gpu_fx`
//! - Export 8 showcase keyframe PNGs (includes dedicated reduced-motion comparison):
//!   `cargo run -p rndr_animation --features export --example anime_gpu_fx -- --keyframes out/gpu_keyframes`
//! - Full 96-frame PNG sequence via `export_png_sequence`:
//!   `cargo run -p rndr_animation --features export --example anime_gpu_fx -- --capture out/gpu_frames`
//! - One-call H.264 MP4 export via `export_mp4` (requires `ffmpeg` on PATH):
//!   `cargo run -p rndr_animation --features export --example anime_gpu_fx -- --mp4 out/astral_overdrive.mp4`

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use rndr_animation::export::{
    export_keyframes, export_mp4, export_png_sequence, CutsceneExportConfig,
};
use rndr_animation::gpu::AnimationGpuPlugin;
use rndr_animation::{
    hash_unit, lerp, AnimatedTwoBoneIk, AnimationPlugin, AnimationStage, AnimeFaceRig,
    AnimeFaceStyle, AnimePostParams, AnimePostTrack, AnimeVfxParams, AnimeVfxTrack, AudioChannel,
    AudioCue, BendDirection, BlinkTrack, BoneDef, BoneId, BoneLocal, BrowMood, Cadence,
    CameraMotion, CameraPose, CelFrame, CelPaint, CelShape, Curve, Cutscene, DeformMesh, EventCue,
    EyeState, FaceAttachment, FrameRate, HitStop, InkOutline, KeyTrack, Lattice2d, LatticeTrack,
    LayerAnimation, Letterbox, LipSyncTrack, LoopMode, MeshCel, ParallaxDepth, PoseTrack, RigLayer,
    RigSlot, Shot, ShotTransition, Skeleton2d, SlashClip, SlashRibbon, SmearArc, SmearClip,
    SpringBoneChain, SpringBoneConfig, SubtitleCue, SubtitleEmphasis, Transform2d, TraumaShake,
    Vec2, Viseme,
};
use rndr_core::{
    publish_system_appearance, App, Color, GradientStop, LogicalSize, Rect, Schedule,
    SystemAppearance, WindowConfig, World,
};
use rndr_paint::Path;
use rndr_render::run;

const STAGE_W: f32 = 1280.0;
const STAGE_H: f32 = 720.0;
const CAPTURE_W: u32 = 1280;
const CAPTURE_H: u32 = 720;
const CAPTURE_SCALE: f32 = 1.0;
const CUTSCENE_FPS: f64 = 24.0;
const TOTAL_FRAMES: u64 = 96;

/// Seven primary showcase keyframes spanning all 4 shots and every WGSL GPU effect.
const PRIMARY_KEYFRAMES: &[(&str, f64)] = &[
    ("01_ki_aura_bloom_f0016.png", 16.0),
    ("02_manga_screentone_f0032.png", 32.0),
    ("03_energy_beam_blur_f0046.png", 46.0),
    ("04_gpu_impact_invert_f0050.png", 50.0),
    ("05_shockwave_ring_f0055.png", 55.0),
    ("06_shockwave_wide_f0060.png", 60.0),
    ("08_aftermath_cinema_bloom_f0084.png", 84.0),
];

/// Dedicated accessible comparison frame rendered with `reduced_motion = true`.
const REDUCED_MOTION_KEYFRAMES: &[(&str, f64)] = &[("07_reduced_motion_safe_f0055.png", 55.0)];

#[derive(Clone, Copy)]
struct FxFlags {
    reduced_motion: bool,
    enable_gpu_fx: bool,
}

enum RunMode {
    Live,
    Keyframes(PathBuf),
    Capture { dir: PathBuf, frames: u64 },
    Mp4 { file: PathBuf, frames: u64 },
}

struct CliOptions {
    mode: RunMode,
    flags: FxFlags,
}

/// Resource passing `--reduced-motion` into `Schedule::Startup`.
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
            run_live(options.flags);
            Ok(())
        }
        RunMode::Keyframes(dir) => run_keyframes(&dir, options.flags),
        RunMode::Capture { dir, frames } => run_capture(&dir, frames, options.flags),
        RunMode::Mp4 { file, frames } => run_mp4(&file, frames, options.flags),
    };

    if let Err(err) = result {
        eprintln!("anime_gpu_fx failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
ASTRAL OVERDRIVE — SHADER SAKUGA — rndr_animation Wave 3 GPU showcase

USAGE:
    anime_gpu_fx [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Export 8 showcase PNGs into <DIR> (includes reduced-motion comparison)
    --capture <DIR>     Export numbered PNG sequence into <DIR>/frame_0000.png..
    --mp4 <FILE>        Export H.264 MP4 movie directly via ffmpeg
    --frames <N>        Override frame count for --capture / --mp4 (default: 96)
    --reduced-motion    Publish SystemAppearance::reduced_motion = true
    --no-gpu-fx         Disable AnimationGpuPlugin WGSL VFX/post-FX passes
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
    let mut reduced_motion = false;
    let mut enable_gpu_fx = true;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--reduced-motion" => {
                reduced_motion = true;
            }
            "--no-gpu-fx" => {
                enable_gpu_fx = false;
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
        flags: FxFlags {
            reduced_motion,
            enable_gpu_fx,
        },
    }))
}

fn spawn_live_cutscene(world: &mut World) {
    let reduced = world
        .resource::<LiveReducedMotion>()
        .is_some_and(|res| res.0);
    let cutscene = Arc::new(build_cutscene(LoopMode::Loop));
    let entity = AnimationStage::spawn(world, cutscene);
    if reduced {
        if let Some(stage) = world.get_mut::<AnimationStage>(entity) {
            stage.set_reduced_motion_override(Some(true));
        }
    }
}

fn run_live(flags: FxFlags) {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "ASTRAL OVERDRIVE — SHADER SAKUGA".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.world_mut()
        .insert_resource(LiveReducedMotion(flags.reduced_motion));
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
    if flags.enable_gpu_fx {
        app.add_plugin(AnimationGpuPlugin);
    }
    app.add_system(Schedule::Startup, spawn_live_cutscene);
    run(app);
}

fn build_export_config(frames: Option<u64>, flags: FxFlags) -> CutsceneExportConfig {
    let mut config = CutsceneExportConfig::new(CAPTURE_W, CAPTURE_H)
        .with_scale(CAPTURE_SCALE)
        .with_fps(CUTSCENE_FPS)
        .with_reduced_motion(flags.reduced_motion)
        .with_gpu_fx(flags.enable_gpu_fx);
    if let Some(count) = frames {
        config = config.with_frame_count(count);
    }
    config
}

fn run_keyframes(out_dir: &FsPath, flags: FxFlags) -> Result<(), Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let primary_config = build_export_config(None, flags);
    let primary_report = export_keyframes(
        Arc::clone(&cutscene),
        PRIMARY_KEYFRAMES,
        out_dir,
        &primary_config,
    )?;

    let reduced_config = primary_config.with_reduced_motion(true);
    let reduced_report = export_keyframes(
        Arc::clone(&cutscene),
        REDUCED_MOTION_KEYFRAMES,
        out_dir,
        &reduced_config,
    )?;

    for &(name, _) in PRIMARY_KEYFRAMES.iter().chain(REDUCED_MOTION_KEYFRAMES) {
        println!("wrote {}", out_dir.join(name).display());
    }
    let total_written = primary_report.frames_rendered + reduced_report.frames_rendered;
    println!(
        "rendered {total_written} keyframes ({}x{}, gpu_fx={}, reduced_motion={})",
        primary_report.width, primary_report.height, flags.enable_gpu_fx, flags.reduced_motion,
    );
    Ok(())
}

fn run_capture(
    out_dir: &FsPath,
    frames: u64,
    flags: FxFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let config = build_export_config(Some(frames), flags);
    let report = export_png_sequence(
        Arc::clone(&cutscene),
        out_dir,
        "frame_{index:04}.png",
        &config,
    )?;
    println!(
        "captured {} frames to {} ({}x{} @ {}fps, gpu_fx={}, reduced_motion={}, cues={})",
        report.frames_rendered,
        out_dir.display(),
        report.width,
        report.height,
        report.fps,
        flags.enable_gpu_fx,
        flags.reduced_motion,
        report.cues_fired.len(),
    );
    Ok(())
}

fn run_mp4(
    mp4_path: &FsPath,
    frames: u64,
    flags: FxFlags,
) -> Result<(), Box<dyn std::error::Error>> {
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let config = build_export_config(Some(frames), flags);
    let report = export_mp4(Arc::clone(&cutscene), mp4_path, &config)?;
    println!(
        "encoded {} ({} frames, {}x{} @ {}fps, gpu_fx={}, reduced_motion={}, cues={})",
        mp4_path.display(),
        report.frames_rendered,
        report.width,
        report.height,
        report.fps,
        flags.enable_gpu_fx,
        flags.reduced_motion,
        report.cues_fired.len(),
    );
    Ok(())
}

// ============================================================================
// Astral Cyberpunk-Shrine Palette
// ============================================================================

struct AstralPalette {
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
    neon_cyan: Color,
    gold_accent: Color,
    ink_bold: InkOutline,
    ink_fine: InkOutline,
}

fn palette() -> AstralPalette {
    AstralPalette {
        skin_base: Color::rgb(0.98, 0.87, 0.80),
        skin_shadow: Color::rgb(0.79, 0.61, 0.72),
        hair_base: Color::rgb(0.075, 0.095, 0.21),
        hair_shadow: Color::rgb(0.036, 0.044, 0.115),
        suit_base: Color::rgb(0.095, 0.115, 0.21),
        suit_shadow: Color::rgb(0.048, 0.056, 0.12),
        armor_base: Color::rgb(0.20, 0.24, 0.38),
        armor_shadow: Color::rgb(0.10, 0.12, 0.22),
        scarf_root: Color::rgb(0.74, 0.07, 0.20),
        scarf_mid: Color::rgb(0.96, 0.15, 0.28),
        scarf_tip: Color::rgb(1.0, 0.38, 0.40),
        cape_root: Color::rgb(0.11, 0.12, 0.24),
        cape_mid: Color::rgb(0.07, 0.08, 0.18),
        cape_tip: Color::rgb(0.20, 0.14, 0.36),
        neon_cyan: Color::rgb(0.24, 0.96, 1.0),
        gold_accent: Color::rgb(1.0, 0.80, 0.34),
        ink_bold: InkOutline::new(Color::rgb(0.035, 0.030, 0.085), 2.8),
        ink_fine: InkOutline::new(Color::rgb(0.045, 0.040, 0.10), 1.9),
    }
}

// ============================================================================
// Cutscene Director — "ASTRAL OVERDRIVE — SHADER SAKUGA" (4 shots, 96 frames)
// ============================================================================

fn build_cutscene(loop_mode: LoopMode) -> Cutscene {
    // Shot 1 subtitle drives live lip-sync via LipSyncTrack::from_subtitle.
    let shot1_subtitle = SubtitleCue::new("Limit break... OVERDRIVE!", 2, 23)
        .with_speaker("SORA")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(9);

    let shot2_subtitle = SubtitleCue::new("ZERO GATE — UNSHEATHE!", 26, 40)
        .with_speaker("SORA")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(5);

    let shot3_subtitle = SubtitleCue::new("ASTRAL OVERDRIVE!!", 43, 49)
        .with_speaker("SORA")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(3);

    let title_card = SubtitleCue::new("ASTRAL OVERDRIVE — WAVE III", 78, 95)
        .with_speaker("RNDR ANIMATION GPU")
        .with_emphasis(SubtitleEmphasis::TitleCard);

    let shot1 = build_shot1_ki_awakening(&shot1_subtitle);
    let shot2 = build_shot2_manga_freeze_cut();
    let shot3 = build_shot3_beam_and_shockwave();
    let shot4 = build_shot4_radiant_aftermath();

    Cutscene::new("ASTRAL OVERDRIVE — SHADER SAKUGA")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(STAGE_W, STAGE_H))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(loop_mode)
        .add_shot(shot1)
        .add_shot(shot2)
        .add_shot(shot3)
        .add_shot(shot4)
        .add_subtitle(shot1_subtitle)
        .add_subtitle(shot2_subtitle)
        .add_subtitle(shot3_subtitle)
        .add_subtitle(title_card)
        // Frame-accurate audio & SFX cues
        .add_audio(AudioCue::new("astral_overdrive_ost", AudioChannel::Bgm, 0).with_volume(0.80))
        .add_audio(
            AudioCue::new("cyber_shrine_rain_wind", AudioChannel::Ambience, 0).with_volume(0.55),
        )
        .add_audio(AudioCue::new("ki_charge_ignite", AudioChannel::Sfx, 10).with_volume(0.92))
        .add_audio(
            AudioCue::new("katana_unsheathe_ring", AudioChannel::Sfx, 28)
                .with_volume(0.96)
                .with_pitch(1.08),
        )
        .add_audio(AudioCue::new("astral_beam_fire", AudioChannel::Sfx, 43).with_volume(1.0))
        .add_audio(AudioCue::new("gpu_impact_punch", AudioChannel::Sfx, 50).with_volume(1.0))
        .add_audio(
            AudioCue::new("shockwave_detonation", AudioChannel::Sfx, 52)
                .with_volume(0.98)
                .with_pitch(0.88),
        )
        .add_audio(AudioCue::new("aftermath_chime", AudioChannel::Sfx, 76).with_volume(0.75))
        // Application / choreography synchronization events
        .add_event(EventCue::new("ki_awakening_peak", 16).with_payload("ki_charge_bloom"))
        .add_event(EventCue::new("manga_freeze_cut", 32).with_payload("halftone_screentone"))
        .add_event(EventCue::new("beam_ignition", 46).with_payload("energy_beam_radial_blur"))
        .add_event(EventCue::new("gpu_impact_invert", 50).with_payload("hitstop_ink_punch"))
        .add_event(EventCue::new("shockwave_ring", 55).with_payload("uv_refraction_burst"))
        .add_event(EventCue::new("title_card", 78).with_payload("ASTRAL OVERDRIVE — WAVE III"))
}

// ============================================================================
// Shot 1 — "Astral Ki Awakening" (Global frames 0..24, 24 frames)
// ============================================================================

fn build_shot1_ki_awakening(subtitle: &SubtitleCue) -> Shot {
    let hero_rig = build_shot1_awakening_rig(subtitle);
    let focal = [0.50, 0.56];

    // GPU VFX: Electric-cyan rising turbulent ki flames + outer radial speedlines.
    let vfx_track = AnimeVfxTrack::new()
        .with_key(
            0.0,
            AnimeVfxParams::KI_CHARGE
                .with_center(focal)
                .with_aura(0.26, 0.20, [0.86, 0.99, 1.0, 0.95], [0.10, 0.72, 1.0, 0.85])
                .with_speedlines(0.08, 56.0, 0.42, [0.70, 0.94, 1.0, 0.65]),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            10.0,
            AnimeVfxParams::KI_CHARGE
                .with_center(focal)
                .with_aura(0.82, 0.28, [0.88, 0.99, 1.0, 1.0], [0.10, 0.72, 1.0, 0.94])
                .with_speedlines(0.34, 64.0, 0.36, [0.74, 0.96, 1.0, 0.76]),
            Curve::ANIME_SNAP,
        )
        .with_key(
            16.0,
            AnimeVfxParams::KI_CHARGE
                .with_center(focal)
                .with_aura(1.18, 0.34, [0.92, 0.99, 1.0, 1.0], [0.08, 0.74, 1.0, 0.96])
                .with_speedlines(0.48, 68.0, 0.33, [0.78, 0.96, 1.0, 0.80]),
            Curve::Linear,
        )
        .with_key(
            23.0,
            AnimeVfxParams::KI_CHARGE
                .with_center(focal)
                .with_aura(1.34, 0.37, [0.95, 1.0, 1.0, 1.0], [0.12, 0.78, 1.0, 0.98])
                .with_speedlines(0.58, 72.0, 0.30, [0.84, 0.97, 1.0, 0.84]),
            Curve::Linear,
        );

    // GPU Post-FX: Genuine anime halation bloom + subtle cinema vignette & 35mm grain.
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_bloom(0.64, 0.50)
                .with_vignette(0.28)
                .with_grain(0.05),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            16.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_bloom(0.56, 0.86)
                .with_vignette(0.30)
                .with_grain(0.065),
            Curve::Linear,
        )
        .with_key(
            23.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_bloom(0.54, 0.98)
                .with_vignette(0.32)
                .with_grain(0.07),
            Curve::Linear,
        );

    let whip_out = ShotTransition::WhipPan {
        angle_rad: -0.15,
        duration_frames: 3,
        streak_rgba: [0.06, 0.16, 0.32, 0.92],
    };

    Shot::new("Astral Ki Awakening", 24)
        .with_background(Color::rgb(0.018, 0.024, 0.082))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(640.0, 366.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(640.0, 350.0)).with_zoom(1.12),
            ease_power: 1.8,
        })
        .with_shake(TraumaShake::subtle_rumble(0xA572_0001).to_impulse(11.0, 0.52, CUTSCENE_FPS))
        .with_layer(build_cyber_night_sky_layer(
            Vec2::new(960.0, 178.0),
            76.0,
            false,
        ))
        .with_layer(build_cyber_skyline_layer(false))
        .with_layer(build_neon_torii_mid_layer(
            Vec2::new(640.0, 440.0),
            1.0,
            true,
        ))
        .with_rig_layer(hero_rig)
        .with_layer(build_astral_embers_layer(
            "fg_embers_shot1",
            24.0,
            Vec2::new(40.0, 80.0),
            Vec2::new(-80.0, -240.0),
            0xA572_E001,
            28,
        ))
        .with_vfx(vfx_track)
        .with_post_fx(post_track)
        .with_transition_in(ShotTransition::fade_black(4))
        .with_transition_out(whip_out)
}

fn build_shot1_awakening_rig(subtitle: &SubtitleCue) -> RigLayer {
    let p = palette();
    let mut skel = Skeleton2d::new();

    // Articulated upper-body hero centered at x = 640 so the ki core sits at [0.50, 0.56].
    let spine =
        skel.add_bone(BoneDef::new("spine", None, 72.0).with_rest(
            BoneLocal::from_translation(Vec2::new(640.0, 548.0)).with_rotation(-FRAC_PI_2),
        ));
    let chest = skel.add_bone(
        BoneDef::new("chest", Some(spine), 70.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(72.0, 0.0)).with_rotation(0.02)),
    );
    let neck = skel.add_bone(
        BoneDef::new("neck", Some(chest), 28.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(70.0, 0.0)).with_rotation(-0.02)),
    );
    let head = skel.add_bone(
        BoneDef::new("head", Some(neck), 110.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(28.0, 0.0)).with_rotation(0.02)),
    );

    // Weapon arm holding glowing astral katana angled boldly up-right beside the hero.
    let r_upper_arm = skel.add_bone(
        BoneDef::new("r_upper_arm", Some(chest), 72.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(46.0, 62.0)).with_rotation(2.34)),
    );
    let r_forearm = skel.add_bone(
        BoneDef::new("r_forearm", Some(r_upper_arm), 68.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(72.0, 0.0)).with_rotation(1.88)),
    );

    // 5-bone flowing side hair lock SpringBoneChain.
    let mut hair_bones = Vec::with_capacity(5);
    let hair_0 = skel.add_bone(
        BoneDef::new("hair_0", Some(head), 32.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(66.0, -50.0)).with_rotation(-2.14)),
    );
    hair_bones.push(hair_0);
    let mut prev_h = hair_0;
    for i in 1..5 {
        let seg = skel.add_bone(
            BoneDef::new(format!("hair_{i}"), Some(prev_h), 30.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(31.0, 0.0)).with_rotation(-0.08)),
        );
        hair_bones.push(seg);
        prev_h = seg;
    }

    // 6-bone streaming crimson scarf SpringBoneChain whipping leftward & upward in the ki surge.
    let mut scarf_bones = Vec::with_capacity(6);
    let scarf_0 = skel.add_bone(
        BoneDef::new("scarf_0", Some(neck), 54.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(10.0, -40.0)).with_rotation(-1.74)),
    );
    scarf_bones.push(scarf_0);
    let mut prev_s = scarf_0;
    for i in 1..6 {
        let seg = skel.add_bone(
            BoneDef::new(format!("scarf_{i}"), Some(prev_s), 54.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(54.0, 0.0)).with_rotation(0.03)),
        );
        scarf_bones.push(seg);
        prev_s = seg;
    }

    let scarf_mesh = DeformMesh::ribbon_strip(
        &scarf_bones,
        &skel,
        &[24.0, 28.0, 26.0, 22.0, 15.0, 5.0],
        &[p.scarf_root, p.scarf_mid, p.scarf_tip],
        4,
    );
    let scarf_cel = MeshCel::new(scarf_mesh)
        .with_outline(p.ink_bold)
        .with_z_order(-4);

    let hair_mesh = DeformMesh::ribbon_strip(
        &hair_bones,
        &skel,
        &[13.5, 12.5, 10.0, 7.0, 2.2],
        &[
            p.hair_base,
            Color::rgb(0.11, 0.14, 0.30),
            Color::rgb(0.20, 0.38, 0.56),
        ],
        4,
    );
    let hair_cel = MeshCel::new(hair_mesh)
        .with_outline(p.ink_fine)
        .with_z_order(5);

    // Poses: coiled breath -> fierce ki awakening surge.
    let pose_0 = skel.rest_pose();
    let mut pose_charge = skel.rest_pose();
    pose_charge.set_rotation(chest, 0.04);
    pose_charge.set_rotation(head, 0.06);
    pose_charge.set_rotation(r_upper_arm, 2.46);
    pose_charge.set_rotation(r_forearm, 2.02);

    let mut pose_surge = skel.rest_pose();
    pose_surge.set_rotation(spine, -FRAC_PI_2 - 0.03);
    pose_surge.set_rotation(chest, 0.03);
    pose_surge.set_rotation(neck, -0.02);
    pose_surge.set_rotation(head, -0.05);
    pose_surge.set_rotation(r_upper_arm, 2.28);
    pose_surge.set_rotation(r_forearm, 1.90);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnTwos)
        .with_key(0.0, pose_0, Curve::EASE_IN_OUT_CUBIC)
        .with_key(9.0, pose_charge, Curve::ANIME_SNAP)
        .with_key(15.0, pose_surge.clone(), Curve::EASE_OUT_EXPO)
        .with_key(23.0, pose_surge, Curve::Linear);

    // Strong rising + sweeping ki wind billowing the crimson scarf & hair lock.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-1800.0, -520.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(8.0, Vec2::new(-2850.0, -1180.0), Curve::ANIME_SNAP)
        .with_key(15.0, Vec2::new(-3800.0, -1520.0), Curve::EASE_OUT_EXPO)
        .with_key(23.0, Vec2::new(-3300.0, -1100.0), Curve::Linear);

    // Live talking & glaring FaceAttachment synced to "Limit break... OVERDRIVE!".
    let lip_sync = LipSyncTrack::from_subtitle(subtitle, FrameRate::FPS_24, Cadence::OnTwos);
    let blinks = BlinkTrack::new(60, 0xA572_B11A)
        .with_eye_override(7, 8, EyeState::HalfBlink)
        .with_eye_override(8, 10, EyeState::Closed)
        .with_eye_override(10, 11, EyeState::HalfBlink)
        .with_eye_override(11, 24, EyeState::Glare)
        .with_brow_key(0, BrowMood::Neutral)
        .with_brow_key(11, BrowMood::Fierce);

    let face = FaceAttachment::new(head, AnimeFaceRig::new(portrait_face_style(0.90)))
        .with_offset(Transform2d::from_position(Vec2::new(52.0, 0.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(lip_sync)
        .with_blinks(blinks)
        .with_z_order(3)
        .with_global_frame_sync(true);

    let upright_head = Transform2d::from_position(Vec2::new(52.0, 0.0))
        .with_rotation(FRAC_PI_2)
        .with_scale(Vec2::new(0.88, 0.88));
    let upright_chest = Transform2d::from_position(Vec2::new(36.0, 0.0))
        .with_rotation(FRAC_PI_2)
        .with_scale(Vec2::new(0.90, 0.90));
    let upright_neck = Transform2d::from_position(Vec2::new(12.0, 0.0))
        .with_rotation(FRAC_PI_2)
        .with_scale(Vec2::new(0.88, 0.88));

    RigLayer::new("sora_awakening", skel)
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(0)
        .with_poses(poses)
        .with_spring_chain(SpringBoneChain::new(
            "hair_lock",
            hair_bones,
            SpringBoneConfig::hair()
                .with_stiffness(24.0)
                .with_damping(0.14)
                .with_max_angle_rad(0.85),
        ))
        .with_spring_chain(SpringBoneChain::new(
            "crimson_scarf",
            scarf_bones,
            SpringBoneConfig::scarf()
                .with_stiffness(10.5)
                .with_damping(0.10)
                .with_max_angle_rad(1.12)
                .with_inertia(1.22),
        ))
        .with_wind(wind)
        .with_slot(
            RigSlot::new("back_hair", head, build_portrait_back_hair_cel(&p))
                .with_offset(upright_head)
                .with_z_order(-8),
        )
        .with_slot(
            RigSlot::new("shoulders", chest, build_portrait_shoulders_cel(&p))
                .with_offset(upright_chest)
                .with_z_order(-5),
        )
        .with_mesh(scarf_cel)
        .with_slot(
            RigSlot::new("neck_col", neck, build_portrait_neck_cel(&p))
                .with_offset(upright_neck)
                .with_z_order(-2),
        )
        .with_slot(
            RigSlot::new("head_sculpt", head, build_portrait_head_cel(&p))
                .with_offset(upright_head)
                .with_z_order(0),
        )
        .with_face(face)
        .with_mesh(hair_cel)
        .with_slot(
            RigSlot::new("front_hair", head, build_portrait_front_hair_cel(&p))
                .with_offset(upright_head)
                .with_z_order(6),
        )
        .with_slot(
            RigSlot::new("scarf_collar", neck, build_portrait_collar_cel(&p))
                .with_offset(upright_neck)
                .with_z_order(8),
        )
        .with_slot(
            RigSlot::new(
                "r_upper_arm",
                r_upper_arm,
                build_limb_cel(72.0, 15.0, 12.0, p.suit_base, p.ink_fine),
            )
            .with_z_order(9),
        )
        .with_slot(
            RigSlot::new(
                "r_forearm",
                r_forearm,
                build_forearm_cel(68.0, p.armor_base, p.skin_base, p.ink_fine),
            )
            .with_z_order(10),
        )
        .with_slot(
            RigSlot::new(
                "astral_katana",
                r_forearm,
                build_astral_katana_cel(&p, 1.32),
            )
            .with_offset(Transform2d::from_position(Vec2::new(66.0, 0.0)).with_rotation(-3.12))
            .with_z_order(11),
        )
}

// ============================================================================
// Shot 2 — "Manga Freeze-Cut" (Global frames 24..42, 18 frames)
// ============================================================================

fn build_shot2_manga_freeze_cut() -> Shot {
    let rig = build_shot2_closeup_draw_rig();
    let focal = [0.54, 0.44];

    // Luminous blade-draw glint sweeping across the foreground.
    let blade_smear = SmearArc {
        center: Vec2::new(595.0, 485.0),
        inner_radius: 140.0,
        outer_radius: 265.0,
        start_angle: -2.42,
        end_angle: -0.58,
        bands: vec![
            Color::rgba(0.10, 0.72, 1.0, 0.56),
            Color::rgba(0.54, 0.96, 1.0, 0.84),
            Color::rgba(1.0, 1.0, 1.0, 0.96),
        ],
        ink_edges: Some(InkOutline::new(Color::rgba(0.03, 0.04, 0.10, 0.92), 2.4)),
        segments: 24,
    };
    let smear_opacity = KeyTrack::new()
        .with_key(2.0, 0.0, Curve::ANIME_SNAP)
        .with_key(7.0, 0.88, Curve::Linear)
        .with_key(12.0, 0.95, Curve::EASE_OUT_EXPO)
        .with_key(17.5, 0.55, Curve::Linear);

    // GPU Post-FX: Printed 45° manga screen-tone halftone dots in shadows & midtones
    // while bright cyan eye/blade highlights stay razor-clean and bloom!
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::MANGA_SCREENTONE
                .with_focal_point(focal)
                .with_halftone(0.72, 5.5)
                .with_bloom(0.68, 0.50)
                .with_vignette(0.32)
                .with_grain(0.07),
            Curve::ANIME_SNAP,
        )
        .with_key(
            8.0,
            AnimePostParams::MANGA_SCREENTONE
                .with_focal_point(focal)
                .with_halftone(0.78, 5.5)
                .with_bloom(0.66, 0.58)
                .with_vignette(0.34)
                .with_grain(0.075),
            Curve::Linear,
        )
        .with_key(
            17.0,
            AnimePostParams::MANGA_SCREENTONE
                .with_focal_point(focal)
                .with_halftone(0.80, 5.5)
                .with_bloom(0.62, 0.72)
                .with_vignette(0.38)
                .with_grain(0.08),
            Curve::Linear,
        );

    // GPU VFX: Crisp framing speedlines accentuating the dutch-angle freeze-cut.
    let vfx_track = AnimeVfxTrack::new()
        .with_key(
            0.0,
            AnimeVfxParams::NONE.with_center(focal).with_speedlines(
                0.30,
                72.0,
                0.40,
                [1.0, 0.90, 0.74, 0.72],
            ),
            Curve::ANIME_SNAP,
        )
        .with_key(
            8.0,
            AnimeVfxParams::NONE.with_center(focal).with_speedlines(
                0.42,
                76.0,
                0.36,
                [1.0, 0.92, 0.80, 0.80],
            ),
            Curve::Linear,
        )
        .with_key(
            17.0,
            AnimeVfxParams::NONE.with_center(focal).with_speedlines(
                0.56,
                82.0,
                0.32,
                [0.92, 0.98, 1.0, 0.86],
            ),
            Curve::Linear,
        );

    let whip_in = ShotTransition::WhipPan {
        angle_rad: -0.15,
        duration_frames: 3,
        streak_rgba: [0.06, 0.16, 0.32, 0.92],
    };
    let slash_out = ShotTransition::SlashCut {
        angle_rad: -0.32,
        duration_frames: 3,
        glow_rgba: [0.24, 0.96, 1.0, 1.0],
        slash_width: 15.0,
    };

    Shot::new("Manga Freeze-Cut", 18)
        .with_background(Color::rgb(0.34, 0.07, 0.14))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(632.0, 356.0))
                .with_zoom(1.28)
                .with_roll(-0.11),
            to: CameraPose::at(Vec2::new(654.0, 340.0))
                .with_zoom(1.48)
                .with_roll(-0.11),
            ease_power: 1.8,
        })
        .with_shake(TraumaShake::subtle_rumble(0xA572_0002).to_impulse(5.0, 0.48, CUTSCENE_FPS))
        .with_layer(build_crimson_gold_manga_backdrop())
        .with_layer(build_manga_skyline_accent_layer())
        .with_rig_layer(rig)
        .with_smear(
            SmearClip::new(2.0, 18.0, blade_smear)
                .with_opacity(smear_opacity)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_vfx(vfx_track)
        .with_post_fx(post_track)
        .with_transition_in(whip_in)
        .with_transition_out(slash_out)
}

fn build_shot2_closeup_draw_rig() -> RigLayer {
    let p = palette();
    let mut skel = Skeleton2d::new();

    // Intense close-up bust centered slightly right of frame while katana sweeps left-to-right.
    let spine =
        skel.add_bone(BoneDef::new("spine", None, 72.0).with_rest(
            BoneLocal::from_translation(Vec2::new(660.0, 560.0)).with_rotation(-FRAC_PI_2),
        ));
    let chest = skel.add_bone(
        BoneDef::new("chest", Some(spine), 74.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(72.0, 0.0)).with_rotation(-0.04)),
    );
    let neck = skel.add_bone(
        BoneDef::new("neck", Some(chest), 28.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(74.0, 0.0)).with_rotation(0.02)),
    );
    let head = skel.add_bone(
        BoneDef::new("head", Some(neck), 120.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(28.0, 0.0)).with_rotation(-0.04)),
    );

    // 2-bone IK blade-drawing right arm sweeping across the close-up frame.
    let r_upper_arm = skel.add_bone(
        BoneDef::new("r_upper_arm", Some(chest), 92.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(36.0, 74.0)).with_rotation(2.25)),
    );
    let r_forearm = skel.add_bone(
        BoneDef::new("r_forearm", Some(r_upper_arm), 94.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(92.0, 0.0)).with_rotation(0.95)),
    );

    // 6-bone crimson scarf whipping across left side of close-up.
    let mut scarf_bones = Vec::with_capacity(6);
    let scarf_0 = skel.add_bone(
        BoneDef::new("scarf_0", Some(neck), 56.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(10.0, -48.0)).with_rotation(-1.72)),
    );
    scarf_bones.push(scarf_0);
    let mut prev_s = scarf_0;
    for i in 1..6 {
        let seg = skel.add_bone(
            BoneDef::new(format!("scarf_{i}"), Some(prev_s), 56.0)
                .with_rest(BoneLocal::from_translation(Vec2::new(56.0, 0.0)).with_rotation(0.02)),
        );
        scarf_bones.push(seg);
        prev_s = seg;
    }

    let scarf_mesh = DeformMesh::ribbon_strip(
        &scarf_bones,
        &skel,
        &[28.0, 32.0, 28.0, 24.0, 17.0, 6.0],
        &[p.scarf_root, p.scarf_mid, p.scarf_tip],
        4,
    );
    let scarf_cel = MeshCel::new(scarf_mesh)
        .with_outline(p.ink_bold)
        .with_z_order(-4);

    let pose_0 = skel.rest_pose();
    let mut pose_draw = skel.rest_pose();
    pose_draw.set_rotation(chest, -0.07);
    pose_draw.set_rotation(head, 0.04);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnTwos)
        .with_key(0.0, pose_0, Curve::ANIME_SNAP)
        .with_key(7.0, pose_draw.clone(), Curve::EASE_OUT_EXPO)
        .with_key(17.0, pose_draw, Curve::Linear);

    // IK hand sweeps from lower-left across the close-up drawing the blazing katana!
    let hand_target = KeyTrack::new()
        .with_key(0.0, Vec2::new(515.0, 488.0), Curve::ANIME_SNAP)
        .with_key(8.0, Vec2::new(572.0, 444.0), Curve::Linear)
        .with_key(16.0, Vec2::new(626.0, 412.0), Curve::EASE_OUT_EXPO);

    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-2900.0, -560.0), Curve::ANIME_SNAP)
        .with_key(9.0, Vec2::new(-3900.0, -980.0), Curve::EASE_OUT_EXPO)
        .with_key(17.0, Vec2::new(-3400.0, -640.0), Curve::Linear);

    let mut draw_lips = LipSyncTrack::new().with_cadence(Cadence::OnTwos);
    draw_lips.push(24, Viseme::Gritted);
    draw_lips.push(30, Viseme::WideA);
    draw_lips.push(36, Viseme::Gritted);

    let blinks = BlinkTrack::new(0, 0xA572_B22B)
        .with_eye_override(24, 42, EyeState::Glare)
        .with_brow_key(24, BrowMood::Fierce);

    let face = FaceAttachment::new(head, AnimeFaceRig::new(portrait_face_style(1.04)))
        .with_offset(Transform2d::from_position(Vec2::new(58.0, 0.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(draw_lips)
        .with_blinks(blinks)
        .with_z_order(3)
        .with_global_frame_sync(true);

    let upright_head = Transform2d::from_position(Vec2::new(58.0, 0.0)).with_rotation(FRAC_PI_2);
    let upright_chest = Transform2d::from_position(Vec2::new(40.0, 0.0)).with_rotation(FRAC_PI_2);
    let upright_neck = Transform2d::from_position(Vec2::new(14.0, 0.0)).with_rotation(FRAC_PI_2);

    RigLayer::new("sora_manga_draw", skel)
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(0)
        .with_poses(poses)
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(r_upper_arm, r_forearm, hand_target)
                .with_bend(BendDirection::Clockwise),
        )
        .with_spring_chain(SpringBoneChain::new(
            "crimson_scarf_cu",
            scarf_bones,
            SpringBoneConfig::scarf()
                .with_stiffness(10.0)
                .with_damping(0.10)
                .with_max_angle_rad(1.12)
                .with_inertia(1.25),
        ))
        .with_wind(wind)
        .with_slot(
            RigSlot::new("back_hair", head, build_portrait_back_hair_cel(&p))
                .with_offset(upright_head)
                .with_z_order(-8),
        )
        .with_slot(
            RigSlot::new("shoulders", chest, build_portrait_shoulders_cel(&p))
                .with_offset(upright_chest)
                .with_z_order(-5),
        )
        .with_mesh(scarf_cel)
        .with_slot(
            RigSlot::new("neck_col", neck, build_portrait_neck_cel(&p))
                .with_offset(upright_neck)
                .with_z_order(-2),
        )
        .with_slot(
            RigSlot::new("head_sculpt", head, build_portrait_head_cel(&p))
                .with_offset(upright_head)
                .with_z_order(0),
        )
        .with_face(face)
        .with_slot(
            RigSlot::new("front_hair", head, build_portrait_front_hair_cel(&p))
                .with_offset(upright_head)
                .with_z_order(6),
        )
        .with_slot(
            RigSlot::new("scarf_collar", neck, build_portrait_collar_cel(&p))
                .with_offset(upright_neck)
                .with_z_order(8),
        )
        .with_slot(
            RigSlot::new(
                "r_upper_arm",
                r_upper_arm,
                build_limb_cel(92.0, 17.0, 13.5, p.suit_base, p.ink_bold),
            )
            .with_z_order(9),
        )
        .with_slot(
            RigSlot::new(
                "r_forearm",
                r_forearm,
                build_forearm_cel(94.0, p.armor_base, p.skin_base, p.ink_bold),
            )
            .with_z_order(10),
        )
        .with_slot(
            RigSlot::new(
                "drawn_astral_katana",
                r_forearm,
                build_astral_katana_cel(&p, 1.85),
            )
            .with_offset(Transform2d::from_position(Vec2::new(90.0, 0.0)).with_rotation(2.05))
            .with_z_order(12),
        )
}

// ============================================================================
// Shot 3 — "Astral Beam & Shockwave Impact" (Global frames 42..72, 30 frames)
// ============================================================================

fn build_shot3_beam_and_shockwave() -> Shot {
    let rig = build_shot3_action_rig();
    let focal = [0.54, 0.48];

    // Sweeping luminous cyan-white & magenta curved SlashRibbons backing the beam ignition.
    let primary_slash = SlashRibbon {
        center: Vec2::new(660.0, 400.0),
        radius_x: 560.0,
        radius_y: 230.0,
        rotation: -0.30,
        start_angle: -2.72,
        end_angle: -0.20,
        max_width: 112.0,
        core_color: Color::WHITE,
        edge_color: Color::rgb(0.14, 0.94, 1.0),
        segments: 46,
    };
    let secondary_slash = SlashRibbon {
        center: Vec2::new(652.0, 392.0),
        radius_x: 495.0,
        radius_y: 185.0,
        rotation: -0.25,
        start_angle: -2.66,
        end_angle: -0.25,
        max_width: 52.0,
        core_color: Color::rgb(1.0, 0.92, 0.98),
        edge_color: Color::rgb(1.0, 0.18, 0.56),
        segments: 38,
    };

    let crimson_smear = SmearArc {
        center: Vec2::new(620.0, 415.0),
        inner_radius: 150.0,
        outer_radius: 440.0,
        start_angle: -2.68,
        end_angle: -0.34,
        bands: vec![
            Color::rgba(0.48, 0.04, 0.24, 0.46),
            Color::rgba(0.94, 0.14, 0.44, 0.72),
            Color::rgba(0.24, 0.94, 1.0, 0.86),
        ],
        ink_edges: Some(InkOutline::new(Color::rgba(0.03, 0.02, 0.08, 0.92), 2.8)),
        segments: 32,
    };
    let smear_opacity = KeyTrack::new()
        .with_key(0.0, 0.20, Curve::ANIME_SNAP)
        .with_key(3.5, 0.92, Curve::Linear)
        .with_key(9.5, 0.84, Curve::EASE_OUT_EXPO)
        .with_key(15.0, 0.0, Curve::Linear);

    // GPU VFX timeline across raw shot-local frames 0..30 (global 42..72):
    // - Local 0..7  (global 42..49): Blazing diagonal ENERGY_BEAM + radial speedlines
    // - Local 8..9  (global 50..51): Impact punch burst (paired with HitStop + GPU impact_invert)
    // - Local 10..23 (global 52..65): Expanding SHOCKWAVE_BURST ring (0.12 -> 0.36 -> 0.68 -> 0.95)
    let vfx_track = AnimeVfxTrack::new()
        .with_key(
            0.0,
            AnimeVfxParams::ENERGY_BEAM
                .with_center(focal)
                .with_beam(0.95, -0.30, 0.038, [0.42, 0.96, 1.0, 1.0])
                .with_speedlines(0.60, 74.0, 0.24, [1.0, 0.92, 0.98, 0.84]),
            Curve::ANIME_SNAP,
        )
        .with_key(
            4.0,
            AnimeVfxParams::ENERGY_BEAM
                .with_center(focal)
                .with_beam(1.42, -0.30, 0.054, [0.38, 0.96, 1.0, 1.0])
                .with_speedlines(0.76, 78.0, 0.22, [1.0, 0.92, 0.98, 0.88])
                .with_aura(0.42, 0.24, [0.92, 0.99, 1.0, 0.95], [0.14, 0.72, 1.0, 0.86]),
            Curve::Linear,
        )
        .with_key(
            7.0,
            AnimeVfxParams::ENERGY_BEAM
                .with_center(focal)
                .with_beam(1.50, -0.30, 0.060, [0.44, 0.98, 1.0, 1.0])
                .with_speedlines(0.84, 82.0, 0.20, [1.0, 0.96, 1.0, 0.92]),
            Curve::Hold,
        )
        .with_key(
            8.0,
            AnimeVfxParams::ENERGY_BEAM
                .with_center(focal)
                .with_beam(1.38, -0.30, 0.065, [0.65, 0.99, 1.0, 1.0])
                .with_ring(0.95, 0.10, 0.065)
                .with_speedlines(0.92, 92.0, 0.18, [1.0, 1.0, 1.0, 0.95]),
            Curve::Hold,
        )
        .with_key(
            9.0,
            AnimeVfxParams::ENERGY_BEAM
                .with_center(focal)
                .with_beam(1.32, -0.30, 0.062, [0.65, 0.99, 1.0, 1.0])
                .with_ring(1.08, 0.11, 0.07)
                .with_speedlines(0.92, 92.0, 0.18, [1.0, 1.0, 1.0, 0.95]),
            Curve::Hold,
        )
        .with_key(
            10.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(1.42, 0.12, 0.085)
                .with_beam(0.75, -0.30, 0.032, [0.45, 0.96, 1.0, 0.90])
                .with_speedlines(0.84, 86.0, 0.22, [1.0, 0.98, 1.0, 0.92]),
            Curve::Linear,
        )
        .with_key(
            13.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(1.38, 0.36, 0.095)
                .with_beam(0.28, -0.30, 0.022, [0.45, 0.96, 1.0, 0.82])
                .with_aura(0.50, 0.22, [1.0, 0.96, 0.92, 1.0], [1.0, 0.22, 0.56, 0.95])
                .with_speedlines(0.76, 84.0, 0.26, [1.0, 0.96, 1.0, 0.90]),
            Curve::Linear,
        )
        .with_key(
            18.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(0.92, 0.68, 0.11)
                .with_aura(0.26, 0.20, [0.86, 0.98, 1.0, 0.88], [0.18, 0.72, 1.0, 0.78])
                .with_speedlines(0.42, 72.0, 0.42, [0.84, 0.96, 1.0, 0.74]),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            23.0,
            AnimeVfxParams::SHOCKWAVE_BURST
                .with_center(focal)
                .with_ring(0.24, 0.95, 0.12)
                .with_speedlines(0.14, 60.0, 0.58, [0.80, 0.95, 1.0, 0.50]),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(28.0, AnimeVfxParams::NONE.with_center(focal), Curve::Linear);

    // GPU Post-FX synchronized to the exact same local frame beats:
    // - Local 4  (global 46): SAKUGA_ACTION radial blur (0.48) + chromatic (0.55) + bloom (1.05)
    // - Local 8..9 (global 50..51): GPU impact_invert (0.92) high-contrast manga ink punch
    // - Local 10..23 (global 52..65): IMPACT_SHOCKWAVE UV refraction ring (0.12 -> 0.36 -> 0.68 -> 0.95)
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.34)
                .with_chromatic(0.36)
                .with_bloom(0.56, 0.85)
                .with_vignette(0.34)
                .with_grain(0.075),
            Curve::ANIME_SNAP,
        )
        .with_key(
            4.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.48)
                .with_chromatic(0.55)
                .with_bloom(0.52, 1.05)
                .with_vignette(0.36)
                .with_grain(0.08),
            Curve::Linear,
        )
        .with_key(
            7.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.52)
                .with_chromatic(0.60)
                .with_bloom(0.50, 1.12)
                .with_vignette(0.38)
                .with_grain(0.085),
            Curve::Hold,
        )
        .with_key(
            8.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.55)
                .with_chromatic(0.35)
                .with_bloom(0.55, 0.95)
                .with_impact_invert(0.92)
                .with_vignette(0.42)
                .with_grain(0.10),
            Curve::Hold,
        )
        .with_key(
            9.0,
            AnimePostParams::SAKUGA_ACTION
                .with_focal_point(focal)
                .with_radial_blur(0.55)
                .with_chromatic(0.35)
                .with_bloom(0.55, 0.95)
                .with_impact_invert(0.92)
                .with_vignette(0.42)
                .with_grain(0.10),
            Curve::Hold,
        )
        .with_key(
            10.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_shockwave(0.12, 0.10, 0.92)
                .with_chromatic(0.85)
                .with_radial_blur(0.58)
                .with_bloom(0.48, 1.22)
                .with_vignette(0.40)
                .with_grain(0.09),
            Curve::Linear,
        )
        .with_key(
            13.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_shockwave(0.36, 0.115, 0.92)
                .with_chromatic(0.85)
                .with_radial_blur(0.58)
                .with_bloom(0.48, 1.18)
                .with_vignette(0.38)
                .with_grain(0.09),
            Curve::Linear,
        )
        .with_key(
            18.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_shockwave(0.68, 0.125, 0.68)
                .with_chromatic(0.48)
                .with_radial_blur(0.30)
                .with_bloom(0.54, 1.02)
                .with_vignette(0.34)
                .with_grain(0.07),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            23.0,
            AnimePostParams::IMPACT_SHOCKWAVE
                .with_focal_point(focal)
                .with_shockwave(0.95, 0.13, 0.22)
                .with_chromatic(0.16)
                .with_radial_blur(0.10)
                .with_bloom(0.58, 0.80)
                .with_vignette(0.30)
                .with_grain(0.06),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            28.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point(focal)
                .with_bloom(0.56, 0.88)
                .with_vignette(0.28)
                .with_grain(0.055),
            Curve::Linear,
        );

    let slash_in = ShotTransition::SlashCut {
        angle_rad: -0.32,
        duration_frames: 3,
        glow_rgba: [0.24, 0.96, 1.0, 1.0],
        slash_width: 15.0,
    };

    Shot::new("Astral Beam & Shockwave Impact", 30)
        .with_background(Color::rgb(0.022, 0.018, 0.075))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(614.0, 366.0))
                .with_zoom(1.12)
                .with_roll(0.06),
            to: CameraPose::at(Vec2::new(656.0, 352.0))
                .with_zoom(0.98)
                .with_roll(-0.02),
            ease_power: 1.9,
        })
        // 2-frame HitStop at raw local frames 8..10 (global frames 50..51) + heavy TraumaShake!
        .with_hit_stop(HitStop::new(8, 2).with_micro_jitter(8.5))
        .with_shake(TraumaShake::heavy_impact(0xA572_0050).to_impulse(8.0, 1.0, CUTSCENE_FPS))
        .with_shake(TraumaShake::subtle_rumble(0xA572_0052).to_impulse(11.0, 0.72, CUTSCENE_FPS))
        .with_layer(build_cyber_night_sky_layer(
            Vec2::new(835.0, 198.0),
            92.0,
            true,
        ))
        .with_layer(build_cyber_skyline_layer(true))
        .with_layer(build_neon_torii_mid_layer(
            Vec2::new(715.0, 444.0),
            1.04,
            true,
        ))
        .with_rig_layer(rig)
        .with_smear(
            SmearClip::new(0.0, 15.5, crimson_smear)
                .with_opacity(smear_opacity)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_slash(
            SlashClip::new(0.2, 13.0, primary_slash)
                .with_fade_tail_ratio(0.40)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_slash(
            SlashClip::new(1.0, 12.0, secondary_slash)
                .with_fade_tail_ratio(0.45)
                .with_depth(ParallaxDepth::STAGE),
        )
        .with_layer(build_astral_embers_layer(
            "fg_sparks_shot3",
            30.0,
            Vec2::new(-180.0, 90.0),
            Vec2::new(340.0, -180.0),
            0xA572_E003,
            34,
        ))
        .with_vfx(vfx_track)
        .with_post_fx(post_track)
        .with_transition_in(slash_in)
        .with_transition_out(ShotTransition::flash_white(4))
}

fn build_shot3_action_rig() -> RigLayer {
    let p = palette();
    let root_rest = Vec2::new(395.0, 444.0);
    let (skel, bones) = build_fullbody_skeleton(root_rest);

    // Dynamic full-body lunging poses across effective frames (0..28 with 2-frame HitStop at 8..10).
    let mut pose_launch = skel.rest_pose();
    pose_launch.set_translation(bones.pelvis, Vec2::new(320.0, 452.0));
    pose_launch.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.36);
    pose_launch.set_rotation(bones.spine, 0.14);
    pose_launch.set_rotation(bones.chest, 0.10);
    pose_launch.set_rotation(bones.head, -0.42);

    let mut pose_cleave = skel.rest_pose();
    pose_cleave.set_translation(bones.pelvis, Vec2::new(432.0, 412.0));
    pose_cleave.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.44);
    pose_cleave.set_rotation(bones.spine, 0.12);
    pose_cleave.set_rotation(bones.chest, 0.10);
    pose_cleave.set_rotation(bones.head, -0.48);

    let mut pose_brace = skel.rest_pose();
    pose_brace.set_translation(bones.pelvis, Vec2::new(408.0, 442.0));
    pose_brace.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.24);
    pose_brace.set_rotation(bones.spine, 0.08);
    pose_brace.set_rotation(bones.chest, 0.06);
    pose_brace.set_rotation(bones.head, -0.26);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, pose_launch, Curve::ANIME_SNAP)
        .with_key(4.0, pose_cleave.clone(), Curve::Linear)
        .with_key(10.0, pose_cleave, Curve::EASE_OUT_EXPO)
        .with_key(20.0, pose_brace.clone(), Curve::Linear)
        .with_key(28.0, pose_brace, Curve::Linear);

    let l_foot = KeyTrack::new()
        .with_key(0.0, Vec2::new(242.0, 560.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(326.0, 512.0), Curve::Linear)
        .with_key(10.0, Vec2::new(338.0, 524.0), Curve::EASE_OUT_EXPO)
        .with_key(20.0, Vec2::new(330.0, 560.0), Curve::Linear);

    let r_foot = KeyTrack::new()
        .with_key(0.0, Vec2::new(394.0, 560.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(506.0, 498.0), Curve::Linear)
        .with_key(10.0, Vec2::new(520.0, 514.0), Curve::EASE_OUT_EXPO)
        .with_key(20.0, Vec2::new(468.0, 560.0), Curve::Linear);

    let l_hand = KeyTrack::new()
        .with_key(0.0, Vec2::new(260.0, 404.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(358.0, 372.0), Curve::Linear)
        .with_key(20.0, Vec2::new(352.0, 406.0), Curve::EASE_OUT_EXPO);

    // Weapon hand punches directly toward the beam focal point ([690, 345])!
    let r_hand = KeyTrack::new()
        .with_key(0.0, Vec2::new(435.0, 390.0), Curve::ANIME_SNAP)
        .with_key(4.0, Vec2::new(568.0, 344.0), Curve::Linear)
        .with_key(10.0, Vec2::new(580.0, 338.0), Curve::EASE_OUT_EXPO)
        .with_key(20.0, Vec2::new(512.0, 386.0), Curve::Linear);

    // Dynamic shear-smear LatticeTrack accentuating the explosive beam lunge.
    let bounds = Rect {
        x: 240.0,
        y: 230.0,
        w: 440.0,
        h: 340.0,
    };
    let lattice_track = LatticeTrack::new()
        .with_key(0.0, Lattice2d::new(bounds, 3, 3), Curve::ANIME_SNAP)
        .with_key(
            4.0,
            Lattice2d::shear_smear(bounds, 0.16, 0.72),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(14.0, Lattice2d::new(bounds, 3, 3), Curve::Linear);

    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-3200.0, -680.0), Curve::ANIME_SNAP)
        .with_key(8.0, Vec2::new(-4600.0, -1100.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(-3800.0, -520.0), Curve::Linear)
        .with_key(28.0, Vec2::new(-2000.0, -240.0), Curve::Linear);

    let mut action_lips = LipSyncTrack::new().with_cadence(Cadence::OnTwos);
    action_lips.push(42, Viseme::WideA);
    action_lips.push(52, Viseme::Gritted);

    let blinks = BlinkTrack::new(0, 0xA572_B33C)
        .with_eye_override(42, 72, EyeState::Glare)
        .with_brow_key(42, BrowMood::Fierce);

    let face = FaceAttachment::new(bones.head, AnimeFaceRig::new(fullbody_face_style()))
        .with_offset(Transform2d::from_position(Vec2::new(26.0, 4.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(action_lips)
        .with_blinks(blinks)
        .with_z_order(4)
        .with_global_frame_sync(true);

    let rig = RigLayer::new("sora_beam_lunge", skel.clone())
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
        .with_spring_chain(SpringBoneChain::new(
            "scarf_action",
            bones.scarf.clone(),
            SpringBoneConfig::scarf()
                .with_stiffness(9.5)
                .with_damping(0.09)
                .with_max_angle_rad(1.25)
                .with_inertia(1.38),
        ))
        .with_spring_chain(SpringBoneChain::new(
            "cape_action",
            bones.cape.clone(),
            SpringBoneConfig::cape()
                .with_stiffness(9.0)
                .with_damping(0.13)
                .with_max_angle_rad(1.20)
                .with_inertia(1.28),
        ))
        .with_wind(wind)
        .with_lattice(lattice_track)
        .with_face(face);

    attach_fullbody_slots_and_meshes(rig, &skel, &bones, &p, root_rest, 1.35, -0.20)
}

// ============================================================================
// Shot 4 — "Radiant Aftermath" (Global frames 72..96, 24 frames)
// ============================================================================

fn build_shot4_radiant_aftermath() -> Shot {
    let rig = build_shot4_aftermath_rig();

    // Soft cinema halation bloom over the moonlit cyber-shrine & TitleCard.
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point([0.50, 0.50])
                .with_bloom(0.56, 0.92)
                .with_vignette(0.28)
                .with_grain(0.055),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            12.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point([0.50, 0.50])
                .with_bloom(0.62, 0.68)
                .with_vignette(0.30)
                .with_grain(0.055),
            Curve::Linear,
        )
        .with_key(
            23.0,
            AnimePostParams::CINEMA_BLOOM
                .with_focal_point([0.50, 0.50])
                .with_bloom(0.64, 0.62)
                .with_vignette(0.32)
                .with_grain(0.05),
            Curve::Linear,
        );

    // Gentle residual astral ki gently dissipating around the victorious hero.
    let vfx_track = AnimeVfxTrack::new()
        .with_key(
            0.0,
            AnimeVfxParams::NONE.with_center([0.27, 0.56]).with_aura(
                0.38,
                0.22,
                [0.86, 0.98, 1.0, 0.90],
                [0.14, 0.72, 1.0, 0.78],
            ),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(
            12.0,
            AnimeVfxParams::NONE.with_center([0.27, 0.56]).with_aura(
                0.14,
                0.18,
                [0.86, 0.98, 1.0, 0.70],
                [0.14, 0.72, 1.0, 0.55],
            ),
            Curve::Linear,
        )
        .with_key(
            21.0,
            AnimeVfxParams::NONE.with_center([0.27, 0.56]),
            Curve::Linear,
        );

    Shot::new("Radiant Aftermath", 24)
        .with_background(Color::rgb(0.018, 0.024, 0.082))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(632.0, 360.0)).with_zoom(1.12),
            to: CameraPose::at(Vec2::new(640.0, 354.0)).with_zoom(0.96),
            ease_power: 1.6,
        })
        .with_layer(build_cyber_night_sky_layer(
            Vec2::new(925.0, 178.0),
            84.0,
            false,
        ))
        .with_layer(build_cyber_skyline_layer(false))
        .with_layer(build_neon_torii_mid_layer(
            Vec2::new(775.0, 444.0),
            0.96,
            true,
        ))
        .with_rig_layer(rig)
        .with_layer(build_astral_embers_layer(
            "fg_embers_aftermath",
            24.0,
            Vec2::new(80.0, 120.0),
            Vec2::new(-110.0, -140.0),
            0xA572_E004,
            24,
        ))
        .with_vfx(vfx_track)
        .with_post_fx(post_track)
        .with_transition_in(ShotTransition::flash_white(4))
        .with_transition_out(ShotTransition::fade_black(4))
}

fn build_shot4_aftermath_rig() -> RigLayer {
    let p = palette();
    let root_rest = Vec2::new(340.0, 446.0);
    let (skel, bones) = build_fullbody_skeleton(root_rest);

    let mut pose_calm = skel.rest_pose();
    pose_calm.set_translation(bones.pelvis, Vec2::new(340.0, 448.0));
    pose_calm.set_rotation(bones.pelvis, -FRAC_PI_2 + 0.04);
    pose_calm.set_rotation(bones.spine, 0.02);
    pose_calm.set_rotation(bones.chest, 0.02);
    pose_calm.set_rotation(bones.head, -0.06);

    let mut pose_breathe = pose_calm.clone();
    pose_breathe.set_translation(bones.pelvis, Vec2::new(340.0, 444.0));
    pose_breathe.set_rotation(bones.head, -0.02);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnTwos)
        .with_key(0.0, pose_calm.clone(), Curve::EASE_IN_OUT_CUBIC)
        .with_key(12.0, pose_breathe, Curve::EASE_IN_OUT_CUBIC)
        .with_key(23.0, pose_calm, Curve::Linear);

    let l_foot = KeyTrack::new().with_key(0.0, Vec2::new(294.0, 560.0), Curve::Linear);
    let r_foot = KeyTrack::new().with_key(0.0, Vec2::new(386.0, 560.0), Curve::Linear);
    let l_hand = KeyTrack::new().with_key(0.0, Vec2::new(298.0, 412.0), Curve::Linear);
    let r_hand = KeyTrack::new()
        .with_key(0.0, Vec2::new(408.0, 424.0), Curve::EASE_OUT_EXPO)
        .with_key(14.0, Vec2::new(402.0, 434.0), Curve::Linear);

    // Gentle night breeze letting the crimson scarf & cape settle gracefully.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-2200.0, -340.0), Curve::EASE_OUT_EXPO)
        .with_key(10.0, Vec2::new(-1150.0, -140.0), Curve::EASE_IN_OUT_CUBIC)
        .with_key(23.0, Vec2::new(-1380.0, -180.0), Curve::Linear);

    let blinks = BlinkTrack::new(48, 0xA572_B44D).with_brow_key(72, BrowMood::Neutral);

    let face = FaceAttachment::new(bones.head, AnimeFaceRig::new(fullbody_face_style()))
        .with_offset(Transform2d::from_position(Vec2::new(26.0, 4.0)).with_rotation(FRAC_PI_2))
        .with_blinks(blinks)
        .with_z_order(4)
        .with_global_frame_sync(true);

    let rig = RigLayer::new("sora_aftermath", skel.clone())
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
        .with_spring_chain(SpringBoneChain::new(
            "scarf_settle",
            bones.scarf.clone(),
            SpringBoneConfig::scarf()
                .with_stiffness(12.0)
                .with_damping(0.14)
                .with_max_angle_rad(1.05)
                .with_inertia(1.05),
        ))
        .with_spring_chain(SpringBoneChain::new(
            "cape_settle",
            bones.cape.clone(),
            SpringBoneConfig::cape()
                .with_stiffness(11.0)
                .with_damping(0.18)
                .with_max_angle_rad(1.0)
                .with_inertia(1.0),
        ))
        .with_wind(wind)
        .with_face(face);

    attach_fullbody_slots_and_meshes(rig, &skel, &bones, &p, root_rest, 1.05, 0.56)
}

// ============================================================================
// Shared Full-Body Skeleton & Cel Artwork Builders
// ============================================================================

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

    let l_thigh = skel
        .add_bone(BoneDef::new("l_thigh", Some(pelvis), 66.0).with_rest(
            BoneLocal::from_translation(Vec2::new(4.0, -12.0)).with_rotation(PI - 0.16),
        ));
    let l_shin = skel.add_bone(
        BoneDef::new("l_shin", Some(l_thigh), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(66.0, 0.0)).with_rotation(0.24)),
    );

    let r_thigh = skel.add_bone(
        BoneDef::new("r_thigh", Some(pelvis), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(4.0, 12.0)).with_rotation(PI + 0.14)),
    );
    let r_shin = skel.add_bone(
        BoneDef::new("r_shin", Some(r_thigh), 66.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(66.0, 0.0)).with_rotation(0.20)),
    );

    let l_upper_arm = skel.add_bone(
        BoneDef::new("l_upper_arm", Some(chest), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(30.0, -15.0)).with_rotation(-2.15)),
    );
    let l_forearm = skel.add_bone(
        BoneDef::new("l_forearm", Some(l_upper_arm), 46.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 0.0)).with_rotation(-0.35)),
    );

    let r_upper_arm = skel.add_bone(
        BoneDef::new("r_upper_arm", Some(chest), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(30.0, 15.0)).with_rotation(1.75)),
    );
    let r_forearm = skel.add_bone(
        BoneDef::new("r_forearm", Some(r_upper_arm), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0)).with_rotation(-0.32)),
    );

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
    rig: RigLayer,
    skel: &Skeleton2d,
    bones: &FullBodyBones,
    p: &AstralPalette,
    root_pos: Vec2,
    katana_scale: f32,
    katana_angle: f32,
) -> RigLayer {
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

    rig.with_mesh(cape_cel)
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
                build_forearm_cel(46.0, p.armor_shadow, p.skin_shadow, p.ink_fine),
            )
            .with_z_order(-4),
        )
        .with_mesh(tunic_cel)
        .with_slot(
            RigSlot::new("pelvis_obi", bones.pelvis, build_pelvis_obi_cel(p))
                .with_offset(
                    Transform2d::from_position(Vec2::new(10.0, 0.0)).with_rotation(FRAC_PI_2),
                )
                .with_z_order(-1),
        )
        .with_slot(
            RigSlot::new(
                "r_thigh",
                bones.r_thigh,
                build_limb_cel(66.0, 14.5, 11.0, p.suit_base, p.ink_bold),
            )
            .with_z_order(0),
        )
        .with_slot(
            RigSlot::new(
                "r_shin",
                bones.r_shin,
                build_shin_cel(66.0, p.suit_base, p.armor_base, p.ink_bold),
            )
            .with_z_order(1),
        )
        .with_slot(
            RigSlot::new("chest_armor", bones.chest, build_fullbody_chest_cel(p))
                .with_offset(upright_chest)
                .with_z_order(2),
        )
        .with_slot(
            RigSlot::new("head_sculpt", bones.head, build_fullbody_head_cel(p))
                .with_offset(upright_head)
                .with_z_order(3),
        )
        .with_slot(
            RigSlot::new("head_hair", bones.head, build_fullbody_hair_cel(p))
                .with_offset(upright_head)
                .with_z_order(5),
        )
        .with_slot(
            RigSlot::new(
                "r_upper_arm",
                bones.r_upper_arm,
                build_limb_cel(50.0, 11.0, 9.0, p.suit_base, p.ink_bold),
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
        )
        .with_slot(
            RigSlot::new(
                "astral_katana",
                bones.r_forearm,
                build_astral_katana_cel(p, katana_scale),
            )
            .with_offset(
                Transform2d::from_position(Vec2::new(46.0, 0.0)).with_rotation(katana_angle),
            )
            .with_z_order(8),
        )
}

fn portrait_face_style(scale: f32) -> AnimeFaceStyle {
    AnimeFaceStyle {
        eye_color: Color::rgb(0.18, 0.80, 1.0),
        iris_highlight: Color::WHITE,
        sclera_color: Color::rgb(0.98, 0.99, 1.0),
        skin_shadow: Color::rgba(0.76, 0.58, 0.68, 0.64),
        mouth_interior: Color::rgb(0.38, 0.08, 0.18),
        tongue_color: Color::rgb(0.90, 0.42, 0.48),
        teeth_color: Color::WHITE,
        ink: InkOutline::new(Color::rgb(0.04, 0.035, 0.10), 2.5 * scale),
        eye_spacing: 62.0 * scale,
        eye_size: Vec2::new(29.0 * scale, 31.0 * scale),
        mouth_offset: Vec2::new(0.0, 44.0 * scale),
        mouth_scale: 1.15 * scale,
    }
}

fn fullbody_face_style() -> AnimeFaceStyle {
    AnimeFaceStyle {
        eye_color: Color::rgb(0.18, 0.82, 1.0),
        iris_highlight: Color::WHITE,
        sclera_color: Color::rgb(0.98, 0.99, 1.0),
        skin_shadow: Color::rgba(0.76, 0.58, 0.68, 0.62),
        mouth_interior: Color::rgb(0.38, 0.08, 0.18),
        tongue_color: Color::rgb(0.88, 0.40, 0.46),
        teeth_color: Color::WHITE,
        ink: InkOutline::new(Color::rgb(0.04, 0.035, 0.10), 1.6),
        eye_spacing: 21.0,
        eye_size: Vec2::new(9.5, 10.5),
        mouth_offset: Vec2::new(0.0, 15.0),
        mouth_scale: 0.68,
    }
}

fn build_portrait_back_hair_cel(p: &AstralPalette) -> CelFrame {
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
            .with_rim_highlight(rim, Color::rgba(0.28, 0.94, 1.0, 0.85))
            .with_outline(p.ink_bold),
    );
    cel
}

fn build_portrait_shoulders_cel(p: &AstralPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let torso = Path::polygon(&[
        [-195.0, 175.0],
        [-168.0, 48.0],
        [-112.0, 6.0],
        [-52.0, -14.0],
        [54.0, -14.0],
        [118.0, 8.0],
        [174.0, 52.0],
        [202.0, 175.0],
    ]);
    let shadow = Path::polygon(&[
        [-205.0, 178.0],
        [-176.0, 44.0],
        [-45.0, -10.0],
        [-8.0, 178.0],
    ]);
    let right_rim = Path::polygon(&[
        [52.0, -16.0],
        [122.0, 4.0],
        [182.0, 50.0],
        [205.0, 170.0],
        [186.0, 170.0],
        [162.0, 58.0],
        [110.0, 18.0],
        [44.0, -4.0],
    ]);
    cel.push_shape(
        CelShape::new(torso)
            .with_fill(p.suit_base)
            .with_cel_shadow(shadow, p.suit_shadow)
            .with_rim_highlight(right_rim, Color::rgba(0.26, 0.96, 1.0, 0.88))
            .with_outline(p.ink_bold),
    );

    // Metallic cyber-shinobi pauldrons with glowing cyan circuit trim.
    for side in [-1.0_f32, 1.0_f32] {
        let pauldron = Path::polygon(&[
            [side * 76.0, -2.0],
            [side * 138.0, 14.0],
            [side * 168.0, 58.0],
            [side * 108.0, 54.0],
            [side * 66.0, 26.0],
        ]);
        let circuit = Path::polygon(&[
            [side * 78.0, 0.0],
            [side * 136.0, 16.0],
            [side * 164.0, 56.0],
            [side * 150.0, 56.0],
            [side * 126.0, 24.0],
            [side * 74.0, 10.0],
        ]);
        cel.push_shape(
            CelShape::new(pauldron)
                .with_fill(p.armor_base)
                .with_rim_highlight(circuit, p.neon_cyan)
                .with_outline(p.ink_fine),
        );
    }

    // Center lapel + glowing astral core emblem.
    let lapel = Path::polygon(&[
        [-42.0, 0.0],
        [0.0, 86.0],
        [42.0, 0.0],
        [24.0, 160.0],
        [-24.0, 160.0],
    ]);
    cel.push_shape(
        CelShape::new(lapel)
            .with_fill(p.suit_shadow)
            .with_outline(p.ink_fine),
    );
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [0.0, 68.0],
            [14.0, 86.0],
            [0.0, 104.0],
            [-14.0, 86.0],
        ]))
        .with_fill(Color::WHITE)
        .with_outline(InkOutline::new(p.neon_cyan, 2.4)),
    );
    cel
}

fn build_portrait_neck_cel(p: &AstralPalette) -> CelFrame {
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

fn build_portrait_head_cel(p: &AstralPalette) -> CelFrame {
    let mut cel = CelFrame::new();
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

    let mut face = Path::builder();
    face.move_to([-68.0, -44.0])
        .line_to([68.0, -44.0])
        .cubic_to([70.0, 6.0], [64.0, 38.0], [42.0, 58.0])
        .cubic_to([22.0, 74.0], [8.0, 80.0], [0.0, 82.0])
        .cubic_to([-8.0, 80.0], [-22.0, 74.0], [-42.0, 58.0])
        .cubic_to([-64.0, 38.0], [-70.0, 6.0], [-68.0, -44.0])
        .close();

    let cheek_shadow = Path::polygon(&[
        [-74.0, -50.0],
        [-34.0, -50.0],
        [-42.0, 34.0],
        [4.0, 78.0],
        [0.0, 88.0],
        [-74.0, 60.0],
    ]);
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
            .with_rim_highlight(cheek_rim, Color::rgba(0.84, 0.98, 1.0, 0.72))
            .with_outline(p.ink_bold),
    );

    let mut nose = Path::builder();
    nose.move_to([2.0, 14.0])
        .line_to([-3.0, 24.0])
        .line_to([4.0, 26.0]);
    cel.push_shape(CelShape::new(nose.build()).with_outline(p.ink_fine));
    cel
}

fn build_portrait_front_hair_cel(p: &AstralPalette) -> CelFrame {
    let mut cel = CelFrame::new();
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
            .with_rim_highlight(crown_rim, p.neon_cyan)
            .with_outline(p.ink_bold),
    );

    let sheen = Path::polygon(&[
        [-36.0, -76.0],
        [0.0, -86.0],
        [38.0, -74.0],
        [28.0, -64.0],
        [0.0, -74.0],
        [-26.0, -65.0],
    ]);
    cel.push_shape(CelShape::new(sheen).with_fill(Color::rgba(0.45, 0.90, 1.0, 0.48)));
    cel
}

fn build_portrait_collar_cel(p: &AstralPalette) -> CelFrame {
    let mut cel = CelFrame::new();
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
    cel.push_shape(CelShape::new(Path::line([-42.0, 6.0], [38.0, 14.0])).with_outline(p.ink_fine));
    cel.push_shape(CelShape::new(Path::line([-26.0, 22.0], [44.0, 24.0])).with_outline(p.ink_fine));
    cel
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
            .with_rim_highlight(rim, Color::rgba(0.28, 0.92, 1.0, 0.46))
            .with_outline(outline),
    );
    cel
}

fn build_shin_cel(len: f32, leg_fill: Color, greave_fill: Color, outline: InkOutline) -> CelFrame {
    let mut cel = CelFrame::new();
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
    let foot = Path::polygon(&[
        [len - 6.0, -8.0],
        [len + 6.0, -20.0],
        [len + 10.0, -6.0],
        [len + 7.0, 9.0],
        [len - 5.0, 8.0],
    ]);
    cel.push_shape(
        CelShape::new(foot)
            .with_fill(Color::rgb(0.06, 0.08, 0.14))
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
        [-2.0, -9.0],
        [len * 0.82, -7.0],
        [len * 0.82, 7.0],
        [-2.0, 9.0],
    ]);
    let trim = Path::polygon(&[
        [len * 0.62, -7.4],
        [len * 0.82, -7.0],
        [len * 0.82, 7.0],
        [len * 0.62, 7.4],
    ]);
    cel.push_shape(
        CelShape::new(bracer)
            .with_fill(bracer_fill)
            .with_rim_highlight(trim, Color::rgba(0.24, 0.96, 1.0, 0.78))
            .with_outline(outline),
    );
    cel.push_shape(
        CelShape::new(Path::ellipse([len - 1.0, 0.0], [8.0, 7.2]))
            .with_fill(hand_fill)
            .with_outline(outline),
    );
    cel
}

fn build_pelvis_obi_cel(p: &AstralPalette) -> CelFrame {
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

fn build_fullbody_chest_cel(p: &AstralPalette) -> CelFrame {
    let mut cel = CelFrame::new();
    let vest = Path::polygon(&[[-26.0, -18.0], [26.0, -18.0], [22.0, 26.0], [-22.0, 26.0]]);
    let rim = Path::polygon(&[[14.0, -18.0], [28.0, -18.0], [24.0, 26.0], [14.0, 24.0]]);
    cel.push_shape(
        CelShape::new(vest)
            .with_fill(p.armor_base)
            .with_rim_highlight(rim, p.neon_cyan)
            .with_outline(p.ink_bold),
    );
    let collar = Path::polygon(&[[-22.0, -24.0], [22.0, -24.0], [20.0, -11.0], [-20.0, -11.0]]);
    cel.push_shape(
        CelShape::new(collar)
            .with_fill(p.scarf_mid)
            .with_outline(p.ink_fine),
    );
    cel
}

fn build_fullbody_head_cel(p: &AstralPalette) -> CelFrame {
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

fn build_fullbody_hair_cel(p: &AstralPalette) -> CelFrame {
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
            .with_rim_highlight(rim, p.neon_cyan)
            .with_outline(p.ink_bold),
    );
    cel
}

/// High-luminance glowing astral katana engineered to catch `CINEMA_BLOOM` and `SAKUGA_ACTION` bloom.
fn build_astral_katana_cel(p: &AstralPalette, s: f32) -> CelFrame {
    let mut cel = CelFrame::new();

    // Wide electric-cyan plasma aura enveloping the blade.
    let aura = Path::polygon(&[
        [10.0 * s, -12.0 * s],
        [176.0 * s, -16.0 * s],
        [198.0 * s, -4.0 * s],
        [168.0 * s, 9.0 * s],
        [10.0 * s, 9.0 * s],
    ]);
    cel.push_shape(CelShape::new(aura).with_gradient(CelPaint::linear(
        Vec2::new(10.0 * s, 0.0),
        Vec2::new(198.0 * s, -4.0 * s),
        vec![
            GradientStop::new(0.0, Color::rgba(0.14, 0.88, 1.0, 0.64)),
            GradientStop::new(0.65, Color::rgba(0.45, 0.98, 1.0, 0.92)),
            GradientStop::new(1.0, Color::rgba(0.95, 1.0, 1.0, 0.98)),
        ],
    )));

    // Incandescent white-hot curved blade edge.
    let mut blade = Path::builder();
    blade
        .move_to([10.0 * s, -4.8 * s])
        .quad_to([102.0 * s, -9.2 * s], [186.0 * s, -3.5 * s])
        .line_to([166.0 * s, 3.6 * s])
        .quad_to([96.0 * s, 1.6 * s], [10.0 * s, 4.0 * s])
        .close();
    cel.push_shape(
        CelShape::new(blade.build())
            .with_gradient(CelPaint::linear(
                Vec2::new(10.0 * s, -6.5 * s),
                Vec2::new(10.0 * s, 4.5 * s),
                vec![
                    GradientStop::new(0.0, Color::WHITE),
                    GradientStop::new(0.55, Color::rgb(0.86, 0.99, 1.0)),
                    GradientStop::new(1.0, Color::rgb(0.28, 0.72, 0.96)),
                ],
            ))
            .with_outline(p.ink_fine),
    );

    // Tsuka hilt wrap & glowing gold-cyan tsuba guard.
    let hilt = Path::polygon(&[
        [-36.0 * s, -4.5 * s],
        [8.0 * s, -4.5 * s],
        [8.0 * s, 4.5 * s],
        [-36.0 * s, 4.5 * s],
    ]);
    cel.push_shape(
        CelShape::new(hilt)
            .with_fill(Color::rgb(0.08, 0.07, 0.16))
            .with_outline(p.ink_fine),
    );
    let tsuba = Path::polygon(&[
        [6.0 * s, -13.0 * s],
        [13.5 * s, -13.0 * s],
        [13.5 * s, 13.0 * s],
        [6.0 * s, 13.0 * s],
    ]);
    cel.push_shape(
        CelShape::new(tsuba)
            .with_fill(p.gold_accent)
            .with_outline(p.ink_fine),
    );
    cel
}

// ============================================================================
// Cyberpunk-Shrine Parallax Environments & Atmospheric Layers
// ============================================================================

/// Deep midnight cyberpunk-shrine sky with starfield, astral aurora, and glowing moon.
fn build_cyber_night_sky_layer(
    moon_center: Vec2,
    moon_r: f32,
    battle_climax: bool,
) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let sky_rect = Rect {
        x: -260.0,
        y: -180.0,
        w: STAGE_W + 520.0,
        h: STAGE_H + 360.0,
    };

    let horizon_r = if battle_climax { 0.42 } else { 0.14 };
    let horizon_b = if battle_climax { 0.36 } else { 0.38 };
    cel.push_shape(
        CelShape::new(rect_path(sky_rect)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 20.0),
            Vec2::new(STAGE_W * 0.5, 650.0),
            vec![
                GradientStop::new(0.0, Color::rgb(0.015, 0.020, 0.075)),
                GradientStop::new(0.36, Color::rgb(0.055, 0.045, 0.18)),
                GradientStop::new(0.70, Color::rgb(0.08 + horizon_r * 0.5, 0.12, 0.30)),
                GradientStop::new(1.0, Color::rgb(horizon_r, 0.24, horizon_b)),
            ],
        )),
    );

    // Deterministic high-altitude starlight glints.
    const STAR_SEED: u64 = 0xA572_57A2;
    for i in 0..48u64 {
        let sx = lerp(-60.0, STAGE_W + 60.0, hash_unit(STAR_SEED, i * 3));
        let sy = lerp(55.0, 315.0, hash_unit(STAR_SEED, i * 3 + 1));
        if (Vec2::new(sx, sy) - moon_center).length() < moon_r * 1.45 {
            continue;
        }
        let sz = lerp(1.4, 3.0, hash_unit(STAR_SEED, i * 3 + 2));
        let alpha = lerp(0.35, 0.92, hash_unit(STAR_SEED ^ 0x5A5A, i));
        let tint = if i.is_multiple_of(5) {
            Color::rgba(1.0, 0.52, 0.78, alpha)
        } else {
            Color::rgba(0.78, 0.96, 1.0, alpha)
        };
        cel.push_shape(
            CelShape::new(star_glint_path(Vec2::new(sx, sy), sz * 2.2, sz * 0.52)).with_fill(tint),
        );
    }

    // Wide luminous cyan-violet atmospheric moon halo (catches CINEMA_BLOOM beautifully).
    let halo_r = moon_r * 3.2;
    cel.push_shape(
        CelShape::new(Path::ellipse(moon_center.to_array(), [halo_r, halo_r])).with_gradient(
            CelPaint::radial(
                moon_center,
                halo_r,
                vec![
                    GradientStop::new(0.0, Color::rgba(0.86, 0.98, 1.0, 0.62)),
                    GradientStop::new(0.38, Color::rgba(0.28, 0.78, 1.0, 0.26)),
                    GradientStop::new(0.72, Color::rgba(0.42, 0.18, 0.68, 0.10)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );

    // Radiant full astral moon disc with bright core.
    cel.push_shape(
        CelShape::new(Path::ellipse(moon_center.to_array(), [moon_r, moon_r])).with_gradient(
            CelPaint::radial(
                moon_center + Vec2::new(-moon_r * 0.22, -moon_r * 0.18),
                moon_r * 1.25,
                vec![
                    GradientStop::new(0.0, Color::WHITE),
                    GradientStop::new(0.62, Color::rgb(0.88, 0.97, 1.0)),
                    GradientStop::new(1.0, Color::rgb(0.54, 0.80, 0.96)),
                ],
            ),
        ),
    );

    LayerAnimation::new("sky_cyber_shrine")
        .with_depth(ParallaxDepth::SKY)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-40)
}

/// Distant neon cyberpunk megacity skyline silhouette with glowing cyan/magenta towers.
fn build_cyber_skyline_layer(battle_climax: bool) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let ink = InkOutline::new(Color::rgb(0.02, 0.025, 0.07), 1.6);

    // Tower descriptors: (x, width, height, accent_is_magenta).
    const TOWERS: &[(f32, f32, f32, bool)] = &[
        (-120.0, 110.0, 290.0, false),
        (5.0, 88.0, 340.0, true),
        (106.0, 126.0, 255.0, false),
        (246.0, 74.0, 380.0, false),
        (334.0, 112.0, 295.0, true),
        (465.0, 96.0, 240.0, false),
        (735.0, 102.0, 255.0, true),
        (850.0, 86.0, 365.0, false),
        (952.0, 124.0, 310.0, false),
        (1090.0, 92.0, 395.0, true),
        (1196.0, 130.0, 285.0, false),
    ];

    let base_y = 540.0;
    let body_fill = if battle_climax {
        Color::rgb(0.055, 0.045, 0.13)
    } else {
        Color::rgb(0.040, 0.055, 0.135)
    };

    for (idx, &(x, w, h, magenta)) in TOWERS.iter().enumerate() {
        let top_y = base_y - h;
        let rect = Rect {
            x,
            y: top_y,
            w,
            h: h + 120.0,
        };
        let accent = if magenta {
            Color::rgb(1.0, 0.24, 0.62)
        } else {
            Color::rgb(0.24, 0.96, 1.0)
        };
        cel.push_shape(
            CelShape::new(rect_path(rect))
                .with_fill(body_fill)
                .with_outline(ink),
        );

        // Glowing neon vertical edge beacon strip along skyscraper silhouette.
        let strip_x = if idx.is_multiple_of(2) {
            x + 7.0
        } else {
            x + w - 12.0
        };
        let strip = Rect {
            x: strip_x,
            y: top_y + 12.0,
            w: 4.5,
            h: h * 0.72,
        };
        cel.push_shape(CelShape::new(rect_path(strip)).with_fill(accent));

        // Bright rooftop horizontal neon crown bar (triggers soft GPU bloom!).
        let crown = Rect {
            x: x + 6.0,
            y: top_y + 5.0,
            w: w - 12.0,
            h: 4.0,
        };
        cel.push_shape(CelShape::new(rect_path(crown)).with_fill(Color::rgb(0.92, 0.99, 1.0)));

        // Crisp illuminated window bands across tower facade.
        let rows = (h / 28.0) as u64;
        for r in 1..rows.min(11) {
            if hash_unit(0xC17A_0001 + idx as u64, r) > 0.42 {
                let wy = top_y + 18.0 + (r as f32) * 24.0;
                let win = Rect {
                    x: x + 16.0,
                    y: wy,
                    w: (w - 32.0).max(10.0),
                    h: 5.5,
                };
                let win_col = if r.is_multiple_of(3) {
                    Color::rgba(1.0, 0.84, 0.44, 0.72)
                } else {
                    Color::rgba(0.36, 0.92, 1.0, 0.56)
                };
                cel.push_shape(CelShape::new(rect_path(win)).with_fill(win_col));
            }
        }
    }

    // Horizon neon fog glow separating skyline from shrine terrace.
    let fog = Rect {
        x: -260.0,
        y: 410.0,
        w: STAGE_W + 520.0,
        h: 220.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(fog)).with_gradient(CelPaint::linear(
            Vec2::new(STAGE_W * 0.5, 410.0),
            Vec2::new(STAGE_W * 0.5, 620.0),
            vec![
                GradientStop::new(0.0, Color::TRANSPARENT),
                GradientStop::new(0.55, Color::rgba(0.14, 0.62, 0.92, 0.28)),
                GradientStop::new(1.0, Color::rgba(0.06, 0.08, 0.18, 0.72)),
            ],
        )),
    );

    LayerAnimation::new("far_bg_cyber_skyline")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-30)
}

/// Glowing neon cyber-torii gate and reflective stone shrine terrace on `ParallaxDepth::MID_BG`.
fn build_neon_torii_mid_layer(center: Vec2, scale: f32, include_terrace: bool) -> LayerAnimation {
    let mut cel = CelFrame::new();
    let ink = InkOutline::new(Color::rgb(0.03, 0.025, 0.08), 2.6);
    let torii_dark = Color::rgb(0.16, 0.045, 0.12);
    let neon_crimson = Color::rgb(1.0, 0.20, 0.42);
    let neon_cyan = Color::rgb(0.32, 0.97, 1.0);

    let cx = center.x;
    let base_y = center.y + 115.0 * scale;
    let top_y = center.y - 215.0 * scale;
    let pillar_dx = 172.0 * scale;
    let pillar_w = 26.0 * scale;

    // Two towering lacquered pillars with electric neon vertical trim strips.
    for side in [-1.0_f32, 1.0_f32] {
        let px = cx + side * pillar_dx;
        let pillar = Path::polygon(&[
            [px - pillar_w * 0.55, base_y],
            [px - pillar_w * 0.42, top_y + 20.0 * scale],
            [px + pillar_w * 0.42, top_y + 20.0 * scale],
            [px + pillar_w * 0.55, base_y],
        ]);
        cel.push_shape(
            CelShape::new(pillar)
                .with_fill(torii_dark)
                .with_outline(ink),
        );

        let neon_strip = Rect {
            x: px - 3.5 * scale,
            y: top_y + 30.0 * scale,
            w: 7.0 * scale,
            h: base_y - (top_y + 38.0 * scale),
        };
        cel.push_shape(CelShape::new(rect_path(neon_strip)).with_fill(neon_crimson));
    }

    // Lower tie-beam (nuki) with glowing cyan underside bar.
    let nuki_y = top_y + 72.0 * scale;
    let nuki = Rect {
        x: cx - 230.0 * scale,
        y: nuki_y,
        w: 460.0 * scale,
        h: 22.0 * scale,
    };
    cel.push_shape(
        CelShape::new(rect_path(nuki))
            .with_fill(torii_dark)
            .with_outline(ink),
    );
    cel.push_shape(
        CelShape::new(rect_path(Rect {
            x: cx - 222.0 * scale,
            y: nuki_y + 14.0 * scale,
            w: 444.0 * scale,
            h: 5.5 * scale,
        }))
        .with_fill(neon_cyan),
    );

    // Sweeping curved upper lintel (kasagi) with glowing white-crimson ridge.
    let kasagi = Path::polygon(&[
        [cx - 275.0 * scale, top_y - 10.0 * scale],
        [cx - 190.0 * scale, top_y + 10.0 * scale],
        [cx + 190.0 * scale, top_y + 10.0 * scale],
        [cx + 275.0 * scale, top_y - 10.0 * scale],
        [cx + 258.0 * scale, top_y + 36.0 * scale],
        [cx - 258.0 * scale, top_y + 36.0 * scale],
    ]);
    cel.push_shape(
        CelShape::new(kasagi)
            .with_fill(torii_dark)
            .with_outline(ink),
    );

    let kasagi_glow = Path::polygon(&[
        [cx - 266.0 * scale, top_y - 4.0 * scale],
        [cx - 188.0 * scale, top_y + 14.0 * scale],
        [cx + 188.0 * scale, top_y + 14.0 * scale],
        [cx + 266.0 * scale, top_y - 4.0 * scale],
        [cx + 262.0 * scale, top_y + 6.0 * scale],
        [cx + 188.0 * scale, top_y + 22.0 * scale],
        [cx - 188.0 * scale, top_y + 22.0 * scale],
        [cx - 262.0 * scale, top_y + 6.0 * scale],
    ]);
    cel.push_shape(CelShape::new(kasagi_glow).with_fill(Color::rgb(1.0, 0.36, 0.56)));

    // Central luminous cyber-shrine nameplate plaque (gakuzuka).
    let plaque = Rect {
        x: cx - 22.0 * scale,
        y: top_y + 28.0 * scale,
        w: 44.0 * scale,
        h: 54.0 * scale,
    };
    cel.push_shape(
        CelShape::new(rect_path(plaque))
            .with_fill(Color::rgb(0.06, 0.08, 0.16))
            .with_outline(InkOutline::new(neon_cyan, 2.5)),
    );
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [cx, top_y + 38.0 * scale],
            [cx + 12.0 * scale, top_y + 55.0 * scale],
            [cx, top_y + 72.0 * scale],
            [cx - 12.0 * scale, top_y + 55.0 * scale],
        ]))
        .with_fill(Color::WHITE),
    );

    // Reflective rain-slick shrine stone terrace with glowing cyan rune inlays.
    if include_terrace {
        let terrace = Rect {
            x: -260.0,
            y: 542.0,
            w: STAGE_W + 520.0,
            h: 240.0,
        };
        cel.push_shape(
            CelShape::new(rect_path(terrace))
                .with_gradient(CelPaint::linear(
                    Vec2::new(STAGE_W * 0.5, 542.0),
                    Vec2::new(STAGE_W * 0.5, 740.0),
                    vec![
                        GradientStop::new(0.0, Color::rgb(0.08, 0.11, 0.24)),
                        GradientStop::new(0.35, Color::rgb(0.05, 0.06, 0.14)),
                        GradientStop::new(1.0, Color::rgb(0.02, 0.025, 0.06)),
                    ],
                ))
                .with_outline(ink),
        );
        // Glowing terrace edge curb & perspective circuit lines.
        cel.push_shape(
            CelShape::new(rect_path(Rect {
                x: -260.0,
                y: 542.0,
                w: STAGE_W + 520.0,
                h: 4.5,
            }))
            .with_fill(Color::rgba(0.34, 0.96, 1.0, 0.85)),
        );
        // Glowing astral rune ellipse on the shrine floor right beneath the focal center.
        cel.push_shape(
            CelShape::new(Path::ellipse([cx, 588.0], [210.0 * scale, 28.0 * scale]))
                .with_outline(InkOutline::new(Color::rgba(0.28, 0.96, 1.0, 0.72), 2.4)),
        );
    }

    LayerAnimation::new("mid_bg_neon_torii")
        .with_depth(ParallaxDepth::MID_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-20)
}

/// Stylized crimson-gold backlit manga backdrop for Shot 2 so `MANGA_SCREENTONE`
/// 45° halftone dots pop crisply across rich midtones while highlights stay clean!
fn build_crimson_gold_manga_backdrop() -> LayerAnimation {
    let mut cel = CelFrame::new();
    let sky_rect = Rect {
        x: -260.0,
        y: -180.0,
        w: STAGE_W + 520.0,
        h: STAGE_H + 360.0,
    };
    cel.push_shape(
        CelShape::new(rect_path(sky_rect)).with_gradient(CelPaint::radial(
            Vec2::new(720.0, 310.0),
            840.0,
            vec![
                GradientStop::new(0.0, Color::rgb(0.95, 0.68, 0.30)),
                GradientStop::new(0.38, Color::rgb(0.78, 0.26, 0.22)),
                GradientStop::new(0.75, Color::rgb(0.46, 0.09, 0.18)),
                GradientStop::new(1.0, Color::rgb(0.16, 0.04, 0.12)),
            ],
        )),
    );

    // Graphic slanted golden-crimson manga light shafts radiating behind the hero.
    for i in 0..8usize {
        let angle = -0.75 + (i as f32) * 0.24;
        let dx = angle.cos() * 980.0;
        let dy = angle.sin() * 980.0;
        let nx = -angle.sin() * 34.0;
        let ny = angle.cos() * 34.0;
        let origin = Vec2::new(700.0, 340.0);
        let beam = Path::polygon(&[
            [origin.x - nx * 0.25, origin.y - ny * 0.25],
            [origin.x + dx - nx, origin.y + dy - ny],
            [origin.x + dx + nx, origin.y + dy + ny],
            [origin.x + nx * 0.25, origin.y + ny * 0.25],
        ]);
        let col = if i.is_multiple_of(2) {
            Color::rgba(0.98, 0.72, 0.34, 0.24)
        } else {
            Color::rgba(0.62, 0.12, 0.20, 0.28)
        };
        cel.push_shape(CelShape::new(beam).with_fill(col));
    }

    LayerAnimation::new("sky_manga_crimson_gold")
        .with_depth(ParallaxDepth::SKY)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-40)
}

/// Dramatic slanted graphic ink silhouette accents behind Shot 2's close-up.
fn build_manga_skyline_accent_layer() -> LayerAnimation {
    let mut cel = CelFrame::new();
    let ink_block = Color::rgb(0.14, 0.04, 0.10);
    let rim = Color::rgb(0.96, 0.62, 0.28);
    let outline = InkOutline::new(Color::rgb(0.03, 0.02, 0.05), 2.4);

    let left_ridge = Path::polygon(&[
        [-220.0, 760.0],
        [-220.0, 220.0],
        [180.0, 320.0],
        [240.0, 480.0],
        [320.0, 760.0],
    ]);
    let right_ridge = Path::polygon(&[
        [980.0, 760.0],
        [1060.0, 290.0],
        [1480.0, 180.0],
        [1480.0, 760.0],
    ]);
    cel.push_shape(
        CelShape::new(left_ridge)
            .with_fill(ink_block)
            .with_rim_highlight(
                Path::polygon(&[
                    [165.0, 316.0],
                    [192.0, 322.0],
                    [250.0, 480.0],
                    [230.0, 484.0],
                ]),
                rim,
            )
            .with_outline(outline),
    );
    cel.push_shape(
        CelShape::new(right_ridge)
            .with_fill(ink_block)
            .with_rim_highlight(
                Path::polygon(&[
                    [1054.0, 288.0],
                    [1074.0, 284.0],
                    [1002.0, 760.0],
                    [980.0, 760.0],
                ]),
                rim,
            )
            .with_outline(outline),
    );

    LayerAnimation::new("far_bg_manga_ridges")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-30)
}

/// Foreground luminous cyan, magenta, and gold astral embers drifting in parallax.
fn build_astral_embers_layer(
    name: &str,
    duration_frames: f64,
    start_offset: Vec2,
    end_offset: Vec2,
    seed: u64,
    count: u64,
) -> LayerAnimation {
    let mut cel = CelFrame::new();
    for i in 0..count {
        let px = lerp(-80.0, STAGE_W + 80.0, hash_unit(seed, i * 4));
        let py = lerp(60.0, STAGE_H - 40.0, hash_unit(seed, i * 4 + 1));
        let radius = lerp(2.2, 6.2, hash_unit(seed, i * 4 + 2));
        let kind = i % 3;
        let fill = match kind {
            0 => Color::rgba(0.32, 0.98, 1.0, 0.88),
            1 => Color::rgba(1.0, 0.34, 0.62, 0.82),
            _ => Color::rgba(1.0, 0.90, 0.52, 0.86),
        };
        cel.push_shape(
            CelShape::new(star_glint_path(
                Vec2::new(px, py),
                radius * 2.2,
                radius * 0.55,
            ))
            .with_fill(fill),
        );
    }

    let xform = KeyTrack::new()
        .with_key(0.0, Transform2d::from_position(start_offset), Curve::Linear)
        .with_key(
            duration_frames,
            Transform2d::from_position(end_offset),
            Curve::Linear,
        );

    LayerAnimation::new(name)
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(xform)
        .with_z_order(20)
}

// ============================================================================
// Geometry Utilities
// ============================================================================

fn rect_path(rect: Rect) -> Path {
    Path::polygon(&[
        [rect.x, rect.y],
        [rect.x + rect.w, rect.y],
        [rect.x + rect.w, rect.y + rect.h],
        [rect.x, rect.y + rect.h],
    ])
}

fn star_glint_path(center: Vec2, outer_r: f32, inner_r: f32) -> Path {
    let mut pts = [[0.0_f32; 2]; 8];
    for (i, pt) in pts.iter_mut().enumerate() {
        let angle = (i as f32) * (TAU / 8.0);
        let r = if i.is_multiple_of(2) {
            outer_r
        } else {
            inner_r
        };
        *pt = [center.x + angle.cos() * r, center.y + angle.sin() * r];
    }
    Path::polygon(&pts)
}
