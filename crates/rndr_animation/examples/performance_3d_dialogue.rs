//! "SHRINE DIALOGUE — 3D PERFORMANCE" — 2-shot, 48-frame (2.0s @ 24fps) 1280x720
//! 3D performance animation showcase driven by a single [`rndr_animation::Cutscene`] timeline.
//!
//! Demonstrates end-to-end 3D character performance without duplicating timelines:
//! - Startup mocap pipeline verification: parses an embedded ASCII `.bvh` clip via
//!   [`BvhMotion::parse`], retargets onto Aoi's [`SkeletonDescriptor::from_model`] via
//!   [`retarget_bvh`], layers an upper-body wave gesture with [`LayeredPoseMixer`] and
//!   [`BoneMask::for_region`] (`BoneRegion::RightArm`), and solves stair foot-planting
//!   plus hand reach via [`LimbIkSolver::solve_pose`].
//! - Single 48-frame [`Cutscene`] (`FrameRate::FPS_24`, `Letterbox::CINEMASCOPE`) driving
//!   both 2D subtitles/cues and live 3D actor performance via [`Shot3dBackdrop::with_actor_performance`]:
//!   - **Shot 0 (frames 0..24) — "Aoi's Greeting & Camera Gaze":** Close-up [`Sequencer`]
//!     framing Aoi under [`Cel3dParams::SOFT_THEATRICAL`]. Aoi's [`SubtitleCue`] drives real 3D
//!     viseme morphs (`"Mouth open"`, `"Smile"`, `"Pucker"`) while [`event_gaze`] and
//!     [`event_expression`] transition her from smiling toward Kuro (`WorldPoint([1.2, 1.65, 0.0])`)
//!     into a surprised direct-to-camera eye-lock (`GazeTarget::Camera`) with an active
//!     `RightArm` `"Wave"` gesture cue.
//!   - **Shot 1 (frames 24..48) — "Kuro's Reply & Two-Shot":** [`Sequencer`] opens on a
//!     dramatic close-up of Kuro replying with `ExpressionPreset::Determined` and lip-sync
//!     morphs, then pulls back smoothly to a heroic wide two-shot of both actors on the
//!     golden-dusk shrine courtyard under [`Cel3dParams::GUILTY_ANIME`].
//!
//! # CLI Modes
//!
//! - Live interactive 1280x720 window (`Space` play/pause, `R` reset):
//!   `cargo run -p rndr_animation --features scene3d,export --example performance_3d_dialogue`
//! - Export 4 crisp 1280x720 showcase keyframes into `<DIR>`:
//!   `cargo run -p rndr_animation --features scene3d,export --example performance_3d_dialogue -- --keyframes <DIR>`

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use rndr_animation::gpu::AnimationGpuPlugin;
use rndr_animation::{
    event_expression, event_gaze, event_gesture, event_hand_ik, hash_unit, lerp,
    ActorPerformanceBinding, AnimationPlugin, AnimationScene3dPlugin, AnimationStage,
    AnimePostParams, AnimePostTrack, AudioChannel, AudioCue, BlinkTrack, Cadence, Cel3dParams,
    Cel3dTrack, CelFrame, CelPaint, CelShape, Character3dActor, CharacterCue, Curve, Cutscene,
    ExpressionPreset, EyeState, FrameRate, GazeConfig, GazeTarget, HybridStage3d,
    HybridStageEntities, KeyTrack, LayerAnimation, Letterbox, LoopMode, ParallaxDepth, Shot,
    Shot3dBackdrop, ShotTransition, SubtitleCue, SubtitleEmphasis, Transform2d, Vec2,
    VisemeMorphMap,
};
use rndr_character::{Build, Cut, Finish, Garment, Hair, Person, Style};
use rndr_core::{
    frame_wake, App, Color, GradientStop, Input, KeyCode, LogicalKey, LogicalSize, NamedKey,
    Schedule, WindowConfig, World,
};
use rndr_motion::glam::{Mat4, Quat, Vec3};
use rndr_motion::{
    retarget_bvh, BoneMask, BoneRegion, BvhMotion, CameraRail, CameraShot, CameraTarget, Ease,
    Edit, Floor, Fog, FootIkTarget, HandIkTarget, IkPostPassConfig, LayerBlendMode,
    LayeredPoseMixer, Light, LimbIkSolver, LimbIkTargets, LocalLight, Look, Model, Object,
    OrbitCamera, PoseLayer, Project, Property, RetargetConfig, Sequencer, Shape,
    SkeletonDescriptor, Sky, SkyKind,
};
use rndr_paint::{frame_with_snapshot_frame, Path};
use rndr_render::sequence::CaptureApp;
use rndr_render::{encode_png, run, Exporter};

const STAGE_W: f32 = 1280.0;
const STAGE_H: f32 = 720.0;
const CAPTURE_W: u32 = 1280;
const CAPTURE_H: u32 = 720;
const CAPTURE_SCALE: f32 = 1.0;
const CUTSCENE_FPS: f64 = 24.0;

const SHOT0_FRAMES: u64 = 24;
const SHOT1_FRAMES: u64 = 24;

// World placement of Aoi and Kuro on the golden-dusk shrine courtyard.
const AOI_POS: [f32; 3] = [-0.95, 0.0, 0.0];
const AOI_YAW: f32 = 0.24; // ~14 deg toward Kuro & mostly facing +Z camera
const KURO_POS: [f32; 3] = [1.20, 0.0, 0.0];
const KURO_YAW: f32 = -0.32; // ~-18 deg toward Aoi & mostly facing +Z camera

/// Compact ASCII BVH mocap snippet (19 humanoid joints, 4 frames @ 24fps) representing a
/// subtle courtyard idle shift + right-arm greeting lift for startup retarget/IK verification.
const SHRINE_GREETING_BVH: &str = "\
HIERARCHY
ROOT Hips
{
  OFFSET 0.0 0.96 0.0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT Spine
  {
    OFFSET 0.0 0.14 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT Spine1
    {
      OFFSET 0.0 0.16 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT Neck
      {
        OFFSET 0.0 0.20 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT Head
        {
          OFFSET 0.0 0.11 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          End Site
          {
            OFFSET 0.0 0.16 0.0
          }
        }
      }
      JOINT LeftShoulder
      {
        OFFSET 0.08 0.16 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT LeftArm
        {
          OFFSET 0.10 0.0 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          JOINT LeftForeArm
          {
            OFFSET 0.26 0.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT LeftHand
            {
              OFFSET 0.24 0.0 0.0
              CHANNELS 3 Zrotation Xrotation Yrotation
              End Site
              {
                OFFSET 0.09 0.0 0.0
              }
            }
          }
        }
      }
      JOINT RightShoulder
      {
        OFFSET -0.08 0.16 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT RightArm
        {
          OFFSET -0.10 0.0 0.0
          CHANNELS 3 Zrotation Xrotation Yrotation
          JOINT RightForeArm
          {
            OFFSET -0.26 0.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT RightHand
            {
              OFFSET -0.24 0.0 0.0
              CHANNELS 3 Zrotation Xrotation Yrotation
              End Site
              {
                OFFSET -0.09 0.0 0.0
              }
            }
          }
        }
      }
    }
  }
  JOINT LeftUpLeg
  {
    OFFSET 0.10 -0.04 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT LeftLeg
    {
      OFFSET 0.0 -0.44 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT LeftFoot
      {
        OFFSET 0.0 -0.42 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        End Site
        {
          OFFSET 0.0 -0.06 0.12
        }
      }
    }
  }
  JOINT RightUpLeg
  {
    OFFSET -0.10 -0.04 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    JOINT RightLeg
    {
      OFFSET 0.0 -0.44 0.0
      CHANNELS 3 Zrotation Xrotation Yrotation
      JOINT RightFoot
      {
        OFFSET 0.0 -0.42 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        End Site
        {
          OFFSET 0.0 -0.06 0.12
        }
      }
    }
  }
}
MOTION
Frames: 4
Frame Time: 0.041667
0.00 0.96 0.00 0 0 0  0 2 0  0 2 1  0 0 4  0 2 6  0 0 0  -58 0 0  0 0 -8  0 0 0  0 0 0  58 0 0  0 0 8  0 0 0  0 2 0  0 -4 0  0 2 0  0 -2 0  0 4 0  0 -2 0
0.01 0.96 0.00 0 0 1  0 3 1  0 2 2  0 1 6  0 3 9  0 0 0  -56 0 0  0 0 -10  0 0 0  0 0 0  48 -8 6  0 18 14  0 0 0  0 2 0  0 -4 0  0 2 0  0 -2 0  0 4 0  0 -2 0
0.01 0.97 0.01 0 0 2  0 2 2  0 3 3  0 1 8  0 3 10  0 0 0  -55 0 0  0 0 -10  0 0 0  0 0 0  38 -14 10  0 32 18  0 0 0  0 1 0  0 -2 0  0 1 0  0 -1 0  0 2 0  0 -1 0
0.00 0.96 0.00 0 0 1  0 2 1  0 2 1  0 0 5  0 2 6  0 0 0  -58 0 0  0 0 -8  0 0 0  0 0 0  50 -6 4  0 16 12  0 0 0  0 2 0  0 -4 0  0 2 0  0 -2 0  0 4 0  0 -2 0
";

enum RunMode {
    Live,
    Keyframes(PathBuf),
}

struct LiveShowcaseState {
    entities: HybridStageEntities,
}

fn main() {
    let mode = match parse_args() {
        Ok(Some(mode)) => mode,
        Ok(None) => return,
        Err(msg) => {
            eprintln!("error: {msg}");
            print_usage();
            std::process::exit(2);
        }
    };

    let result = match mode {
        RunMode::Live => {
            run_live();
            Ok(())
        }
        RunMode::Keyframes(dir) => run_keyframes(&dir),
    };

    if let Err(err) = result {
        eprintln!("performance_3d_dialogue failed: {err}");
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "\
SHRINE DIALOGUE — 3D PERFORMANCE — rndr_animation 3D performance showcase

USAGE:
    performance_3d_dialogue [OPTIONS]

OPTIONS:
    --keyframes <DIR>   Export 4 showcase PNGs (1280x720) into <DIR>
    -h, --help          Show this help message

Interactive live window controls (no args):
    Space               Play / pause playback
    R                   Reset cutscene to frame 0"
    );
}

fn parse_args() -> Result<Option<RunMode>, String> {
    let mut args = std::env::args().skip(1);
    let mut keyframes_dir: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            "--keyframes" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--keyframes requires a directory path".to_string())?;
                keyframes_dir = Some(PathBuf::from(value));
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    Ok(Some(match keyframes_dir {
        Some(dir) => RunMode::Keyframes(dir),
        None => RunMode::Live,
    }))
}

// ============================================================================
// Startup Mocap Retarget + Masked Gesture + Limb IK Verification
// ============================================================================

/// Runs a real startup verification of the `rndr_motion::performance` stack on Aoi's
/// compiled 3D skeleton: `.bvh` parse -> `retarget_bvh` -> `LayeredPoseMixer` with a
/// `BoneRegion::RightArm` wave mask -> `LimbIkSolver::solve_pose` stair foot-planting +
/// lantern hand reach, printing a concise 1-line telemetry confirmation.
fn verify_mocap_ik_pipeline(aoi_model: &Model) -> Result<(), String> {
    let bvh = BvhMotion::parse(SHRINE_GREETING_BVH)
        .map_err(|e| format!("embedded BVH parse failed: {e}"))?;
    let skeleton = SkeletonDescriptor::from_model(aoi_model);
    let retargeted = retarget_bvh(
        "shrine_greeting",
        &bvh,
        &skeleton,
        &RetargetConfig::default(),
    )
    .map_err(|e| format!("retarget_bvh failed: {e}"))?;

    let base_pose = retargeted.sample(2.0 / 24.0, true);
    let right_arm_mask = BoneMask::for_region(&skeleton, BoneRegion::RightArm);
    let right_arm_bones = right_arm_mask.weights.iter().filter(|&&w| w > 0.5).count();

    // Author an expressive upper-body right-arm wave gesture layer.
    let mut wave_pose = base_pose.clone();
    if let Some(arm_idx) = skeleton.find_bone("RightArm") {
        wave_pose[arm_idx].rotation =
            (Quat::from_rotation_z(0.95) * Quat::from_rotation_x(-0.45)).normalize();
    }
    if let Some(forearm_idx) = skeleton.find_bone("RightForeArm") {
        wave_pose[forearm_idx].rotation =
            (Quat::from_rotation_z(0.65) * Quat::from_rotation_y(0.35)).normalize();
    }

    let wave_layer = PoseLayer {
        name: "Wave".into(),
        pose: wave_pose,
        mask: right_arm_mask,
        weight: 0.9,
        mode: LayerBlendMode::Override,
        reference_pose: None,
    };
    let mut mixed_pose = LayeredPoseMixer::evaluate(&base_pose, &[wave_layer]);

    // Compute realistic reachable courtyard stair foot-planting + hand-reach targets.
    let world_mats = skeleton.world_transforms(&mixed_pose, Mat4::IDENTITY);
    let left_ankle = skeleton
        .find_bone("LeftFoot")
        .map_or(Vec3::new(0.10, 0.08, 0.0), |i| {
            world_mats[i].w_axis.truncate()
        });
    let right_ankle = skeleton
        .find_bone("RightFoot")
        .map_or(Vec3::new(-0.10, 0.08, 0.0), |i| {
            world_mats[i].w_axis.truncate()
        });
    let right_hand = skeleton
        .find_bone("RightHand")
        .map_or(Vec3::new(-0.32, 1.38, 0.24), |i| {
            world_mats[i].w_axis.truncate()
        });

    let targets = LimbIkTargets {
        left_foot: Some(FootIkTarget {
            world_position: Vec3::new(left_ankle.x, 0.0, left_ankle.z),
            surface_normal: Vec3::Y,
            weight: 1.0,
            ankle_height: left_ankle.y.max(0.06),
        }),
        right_foot: Some(FootIkTarget {
            world_position: Vec3::new(right_ankle.x, 0.14, right_ankle.z + 0.06),
            surface_normal: Vec3::Y,
            weight: 1.0,
            ankle_height: right_ankle.y.max(0.06),
        }),
        left_hand: None,
        right_hand: Some(HandIkTarget {
            world_position: right_hand + Vec3::new(0.04, 0.08, 0.12),
            pole_hint: Vec3::new(-0.25, -0.35, -0.90),
            desired_rotation: None,
            weight: 0.85,
        }),
    };

    let report = LimbIkSolver::solve_pose(
        &skeleton,
        &mut mixed_pose,
        Mat4::IDENTITY,
        &targets,
        &IkPostPassConfig::default(),
    );

    println!(
        "[perf3d] BVH retarget={}/{} bones ({}f@{:.0}fps) | RightArm wave mask={} bones | IK err: L-foot={:.1}mm R-step={:.1}mm R-hand={:.1}mm pelvis_y={:+.1}mm",
        retargeted.mapped_bones,
        skeleton.bone_count(),
        bvh.frame_count(),
        bvh.fps(),
        right_arm_bones,
        report.left_foot_error * 1000.0,
        report.right_foot_error * 1000.0,
        report.right_hand_error * 1000.0,
        report.pelvis_offset_y * 1000.0,
    );
    Ok(())
}

// ============================================================================
// Live Interactive Window Mode
// ============================================================================

fn run_live() {
    let mut app = App::new();
    app.world_mut().insert_resource(WindowConfig {
        title: "SHRINE DIALOGUE — 3D PERFORMANCE".into(),
        size: LogicalSize::new(STAGE_W, STAGE_H),
        ..WindowConfig::default()
    });
    app.add_plugin(AnimationPlugin);
    app.add_plugin(AnimationGpuPlugin);
    app.add_plugin(AnimationScene3dPlugin);
    app.add_system(Schedule::Startup, spawn_live_showcase);
    app.add_system(Schedule::Update, handle_live_controls);
    run(app);
}

fn spawn_live_showcase(world: &mut World) {
    let cutscene = Arc::new(build_cutscene(LoopMode::Loop));
    let backdrops = build_shot_backdrops()
        .expect("failed to compile procedural 3D characters and golden-dusk shrine courtyard");
    let entities = HybridStage3d::spawn(world, cutscene, backdrops);
    world.insert_resource(LiveShowcaseState { entities });
    eprintln!("SHRINE DIALOGUE live controls: [Space] play/pause | [R] reset to frame 0");
}

fn handle_live_controls(world: &mut World) {
    let mut toggle_play = false;
    let mut reset = false;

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
            }
        }
    }

    if !toggle_play && !reset {
        return;
    }

    let Some(entities) = world
        .resource::<LiveShowcaseState>()
        .map(|state| state.entities)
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
            stage.sync_fx_params(false);
            eprintln!("playback: reset to frame 0");
        }
    }

    frame_wake(world);
}

// ============================================================================
// Headless Keyframe Renderer
// ============================================================================

fn setup_headless_hybrid(
    cutscene: Arc<Cutscene>,
    backdrops: BTreeMap<usize, Shot3dBackdrop>,
) -> Result<(CaptureApp, HybridStageEntities), Box<dyn std::error::Error>> {
    let mut capture = CaptureApp::new(CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)?;
    capture.app.add_plugin(AnimationPlugin);
    capture.app.add_plugin(AnimationGpuPlugin);
    capture.app.add_plugin(AnimationScene3dPlugin);
    let entities = HybridStage3d::spawn(capture.app.world_mut(), cutscene, backdrops);
    Ok((capture, entities))
}

fn render_sought_frame(
    capture: &mut CaptureApp,
    entities: HybridStageEntities,
    exporter: &mut Exporter,
    frame: f64,
) -> Result<rndr_render::RgbaImage, Box<dyn std::error::Error>> {
    if let Some(stage) = capture
        .app
        .world_mut()
        .get_mut::<AnimationStage>(entities.stage2d)
    {
        stage.player_mut().pause();
        stage.player_mut().seek_frame(frame);
        stage.sync_fx_params(false);
    }
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, CAPTURE_W, CAPTURE_H, CAPTURE_SCALE)
    });
    Ok(rendered?)
}

fn run_keyframes(out_dir: &FsPath) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;
    let cutscene = Arc::new(build_cutscene(LoopMode::Once));
    let backdrops = build_shot_backdrops()?;

    let (mut capture, entities) = setup_headless_hybrid(cutscene, backdrops)?;
    let mut exporter = Exporter::new()?;

    let plan: &[(&str, f64)] = &[
        ("01_perf_aoi_viseme_f0006.png", 6.0),
        ("02_perf_aoi_gaze_camera_f0018.png", 18.0),
        ("03_perf_kuro_determined_f0030.png", 30.0),
        ("04_perf_dual_cel_wide_f0044.png", 44.0),
    ];

    for &(filename, frame) in plan {
        let image = render_sought_frame(&mut capture, entities, &mut exporter, frame)?;
        let png = encode_png(&image)?;
        let target = out_dir.join(filename);
        fs::write(&target, png)?;

        let summary = capture
            .app
            .world()
            .get::<HybridStage3d>(entities.root)
            .map(|h| {
                h.last_performance_samples()
                    .iter()
                    .map(|s| {
                        format!(
                            "{}:viseme={:?},expr={:?},head_yaw={:+.1}deg,mouth={:.2}",
                            s.actor_name,
                            s.active_viseme,
                            s.expression,
                            s.gaze.head_yaw.to_degrees(),
                            s.morph_weights.get("Mouth open").copied().unwrap_or(0.0),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();

        println!("wrote {} (f={frame:02.0}: {summary})", target.display());
    }

    println!(
        "rendered {} 3D performance keyframes ({CAPTURE_W}x{CAPTURE_H})",
        plan.len()
    );
    Ok(())
}

// ============================================================================
// Procedural 3D Characters (rndr_character::Person, Style::Simple)
// ============================================================================

/// Aoi: spiky cyan hair, open navy jacket over crisp white tee, bright cyan eyes,
/// unobstructed forehead & eyebrows so facial morphs read clearly in close-up.
fn build_aoi_person() -> Person {
    Person {
        build: Build {
            man: 0.45,
            age: 21.0,
            muscle: 0.62,
            weight: 0.40,
            tall: 1.76,
            ideal: 0.88,
            ..Build::default()
        },
        style: Style::Simple,
        skin: Finish::new(0.95, 0.82, 0.74, 0.0, 0.52),
        eyes: Color::rgb(0.14, 0.88, 1.0),
        hair: Some(Hair::Spiky),
        hair_color: Finish::new(0.12, 0.70, 0.98, 0.0, 0.34),
        clothes: vec![
            Garment::new(Cut::Tee, Finish::cloth(0.93, 0.95, 0.98)),
            Garment::new(Cut::Jacket, Finish::leather(0.14, 0.24, 0.50)),
            Garment::new(Cut::Trousers, Finish::cloth(0.16, 0.20, 0.34)),
            Garment::new(Cut::Belt, Finish::leather(0.88, 0.22, 0.24)),
            Garment::new(Cut::Boots, Finish::leather(0.14, 0.15, 0.22)),
        ],
        ..Person::default()
    }
}

/// Kuro: swept silver hair, crimson tailored blazer over charcoal turtleneck,
/// piercing ruby-red eyes, steel belt, and dark boots.
fn build_kuro_person() -> Person {
    Person {
        build: Build {
            man: 1.0,
            age: 26.0,
            muscle: 0.84,
            weight: 0.52,
            tall: 1.86,
            ideal: 0.84,
            ..Build::default()
        },
        style: Style::Simple,
        skin: Finish::new(0.92, 0.79, 0.72, 0.0, 0.52),
        eyes: Color::rgb(0.96, 0.20, 0.30),
        hair: Some(Hair::Swept),
        hair_color: Finish::new(0.88, 0.92, 0.98, 0.0, 0.32),
        clothes: vec![
            Garment::new(Cut::Turtleneck, Finish::cloth(0.16, 0.15, 0.21)),
            Garment::new(Cut::Blazer, Finish::cloth(0.68, 0.14, 0.22)),
            Garment::new(Cut::Trousers, Finish::cloth(0.16, 0.16, 0.22)),
            Garment::new(Cut::Belt, Finish::leather(0.78, 0.82, 0.88)),
            Garment::new(Cut::Boots, Finish::leather(0.13, 0.12, 0.17)),
        ],
        ..Person::default()
    }
}

/// Inspects a compiled model's `Head` bone rest-pose Y coordinate so close-up cameras and
/// gaze pivots align precisely with the actor's face.
fn model_head_height(model: &Model, fallback_y: f32) -> f32 {
    let skel = SkeletonDescriptor::from_model(model);
    let rest = skel.rest_world_positions();
    skel.find_bone("Head")
        .and_then(|idx| rest.get(idx))
        .map_or(fallback_y, |p| p.y + 0.05)
}

fn forward_from_yaw(yaw_rad: f32) -> [f32; 3] {
    [yaw_rad.sin(), 0.0, yaw_rad.cos()]
}

// ============================================================================
// Golden-Dusk Shrine Courtyard 3D Set & Per-Shot Backdrops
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

/// Adds a traditional stone shrine lantern (*tōrō*) with pedestal, shaft, warm glowing
/// paper firebox, and stepped capstone.
fn add_shrine_lantern(
    project: &mut Project,
    prefix: &str,
    x: f32,
    base_y: f32,
    z: f32,
    stone_look: Look,
    lantern_glow: Look,
) -> Result<(), String> {
    let stone_mid = Color::rgb(0.42, 0.39, 0.37);
    let stone_dark = Color::rgb(0.28, 0.26, 0.25);

    add_box(
        project,
        &format!("{prefix}Base"),
        stone_dark,
        Vec3::new(x, base_y + 0.14, z),
        Vec3::new(0.54, 0.28, 0.54),
        Some(stone_look),
    )?;
    add_cylinder(
        project,
        &format!("{prefix}Shaft"),
        stone_mid,
        Vec3::new(x, base_y + 0.72, z),
        Vec3::new(0.24, 0.92, 0.24),
        Some(stone_look),
    )?;
    add_box(
        project,
        &format!("{prefix}Shelf"),
        stone_dark,
        Vec3::new(x, base_y + 1.24, z),
        Vec3::new(0.46, 0.14, 0.46),
        Some(stone_look),
    )?;
    add_box(
        project,
        &format!("{prefix}Glow"),
        Color::rgb(0.98, 0.70, 0.26),
        Vec3::new(x, base_y + 1.48, z),
        Vec3::new(0.32, 0.34, 0.32),
        Some(lantern_glow),
    )?;
    add_box(
        project,
        &format!("{prefix}Roof"),
        stone_dark,
        Vec3::new(x, base_y + 1.74, z),
        Vec3::new(0.62, 0.18, 0.62),
        Some(stone_look),
    )?;
    add_box(
        project,
        &format!("{prefix}Finial"),
        stone_mid,
        Vec3::new(x, base_y + 1.90, z),
        Vec3::new(0.16, 0.16, 0.16),
        Some(stone_look),
    )?;
    Ok(())
}

/// Builds the warmly lit golden-dusk shrine courtyard set with stone plinth/steps,
/// glowing shrine lanterns, vermilion Torii gate, warm key + flattering face fills,
/// and cool dusk rim lighting so 3D facial morphs and gaze read cleanly.
fn build_shrine_courtyard_project(last_frame: u32) -> Result<Project, String> {
    let mut project = Project::default();
    project
        .edit(Edit::SetFps(24))
        .map_err(|e| format!("SetFps failed: {e}"))?;
    project
        .edit(Edit::SetLastFrame(last_frame))
        .map_err(|e| format!("SetLastFrame failed: {e}"))?;

    // Golden-dusk sky: twilight indigo zenith melting into warm apricot-amber horizon.
    let sky = Sky {
        kind: SkyKind::Sunset,
        top: Color::rgb(0.18, 0.26, 0.48),
        horizon: Color::rgb(0.98, 0.68, 0.40),
        ground: Color::rgb(0.30, 0.24, 0.22),
        fog: 0.12,
    };
    project
        .edit(Edit::SetSky(Some(sky)))
        .map_err(|e| format!("SetSky failed: {e}"))?;

    // Light golden dusk haze separating distant sanctuary silhouettes from foreground actors.
    project
        .edit(Edit::SetFog(Some(Fog {
            density: 0.007,
            height_falloff: 0.26,
            base_height: 0.0,
            inscattering: 0.42,
            color: Some(Color::rgb(0.92, 0.66, 0.44)),
            shafts: 0.0,
        })))
        .map_err(|e| format!("SetFog failed: {e}"))?;

    // Flattering warm directional key from front-3/4 high + balanced ambient so
    // facial cel-shading bands, mouth openings, brow shapes, and irises read crisply
    // without blowing out highlights on skin or silver hair.
    let key_light = Light {
        color: Color::rgb(1.0, 0.90, 0.76),
        intensity: 1.28,
        ambient: 0.42,
        softness: 0.032,
        ..Light::default()
    }
    .at_angles([-36.0, 28.0]);
    project
        .edit(Edit::SetLight(key_light))
        .map_err(|e| format!("SetLight failed: {e}"))?;

    // Balanced warm facial fills, cool twilight rim light behind both actors, and amber lantern glow.
    project
        .edit(Edit::SetLights(vec![
            LocalLight::point(
                Vec3::new(-1.05, 1.78, 2.25),
                Color::rgb(1.0, 0.89, 0.76),
                1.35,
                8.0,
            ),
            LocalLight::point(
                Vec3::new(1.25, 1.84, 2.25),
                Color::rgb(1.0, 0.88, 0.76),
                1.35,
                8.0,
            ),
            LocalLight::point(
                Vec3::new(0.10, 2.55, -2.05),
                Color::rgb(0.42, 0.78, 1.0),
                3.6,
                10.5,
            ),
            LocalLight::point(
                Vec3::new(-2.65, 1.65, -1.55),
                Color::rgb(1.0, 0.68, 0.24),
                2.2,
                7.0,
            ),
            LocalLight::point(
                Vec3::new(2.85, 1.65, -1.55),
                Color::rgb(1.0, 0.68, 0.24),
                2.2,
                7.0,
            ),
        ]))
        .map_err(|e| format!("SetLights failed: {e}"))?;

    let stone_look = Look {
        shine: 0.14,
        metallic: 0.04,
        roughness: Some(0.72),
        ..Look::default()
    };
    let lacquer_look = Look {
        shine: 0.48,
        metallic: 0.08,
        roughness: Some(0.32),
        clearcoat: 0.40,
        ..Look::default()
    };
    let wood_look = Look {
        shine: 0.18,
        metallic: 0.02,
        roughness: Some(0.64),
        ..Look::default()
    };
    let lantern_glow = Look {
        glow: 0.72,
        shine: 0.30,
        ..Look::default()
    };
    let gold_look = Look {
        glow: 0.28,
        shine: 0.72,
        metallic: 0.75,
        roughness: Some(0.26),
        ..Look::default()
    };

    // Main courtyard stone terrace & stepped dais right beneath y = 0.
    add_box(
        &mut project,
        "CourtyardDeck",
        Color::rgb(0.46, 0.42, 0.38),
        Vec3::new(0.10, -0.10, -0.40),
        Vec3::new(11.4, 0.18, 8.6),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "CenterPlinth",
        Color::rgb(0.54, 0.49, 0.44),
        Vec3::new(0.10, -0.02, 0.0),
        Vec3::new(4.8, 0.04, 2.8),
        Some(stone_look),
    )?;

    // Broad stone shrine steps ascending behind the actors toward the Torii gate.
    add_box(
        &mut project,
        "ShrineStep1",
        Color::rgb(0.50, 0.45, 0.40),
        Vec3::new(0.10, 0.08, -1.85),
        Vec3::new(5.8, 0.16, 0.90),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "ShrineStep2",
        Color::rgb(0.47, 0.42, 0.38),
        Vec3::new(0.10, 0.21, -2.55),
        Vec3::new(5.8, 0.26, 0.90),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "ShrineUpperLanding",
        Color::rgb(0.43, 0.39, 0.36),
        Vec3::new(0.10, 0.30, -4.40),
        Vec3::new(9.4, 0.34, 3.4),
        Some(stone_look),
    )?;

    // Low carved stone courtyard boundary walls flanking the stairs.
    add_box(
        &mut project,
        "BalustradeLeft",
        Color::rgb(0.38, 0.35, 0.34),
        Vec3::new(-3.85, 0.44, -2.65),
        Vec3::new(2.2, 0.88, 0.36),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "BalustradeRight",
        Color::rgb(0.38, 0.35, 0.34),
        Vec3::new(4.05, 0.44, -2.65),
        Vec3::new(2.2, 0.88, 0.36),
        Some(stone_look),
    )?;

    // Glowing stone shrine lanterns flanking the courtyard & upper approach.
    add_shrine_lantern(
        &mut project,
        "LanternFrontLeft",
        -2.65,
        0.0,
        -1.55,
        stone_look,
        lantern_glow,
    )?;
    add_shrine_lantern(
        &mut project,
        "LanternFrontRight",
        2.85,
        0.0,
        -1.55,
        stone_look,
        lantern_glow,
    )?;
    add_shrine_lantern(
        &mut project,
        "LanternRearLeft",
        -3.25,
        0.44,
        -4.25,
        stone_look,
        lantern_glow,
    )?;
    add_shrine_lantern(
        &mut project,
        "LanternRearRight",
        3.45,
        0.44,
        -4.25,
        stone_look,
        lantern_glow,
    )?;

    // Vermilion shrine Torii gate proportioned to crown both actors cleanly in the wide two-shot.
    let vermilion = Color::rgb(0.76, 0.16, 0.13);
    let charcoal = Color::rgb(0.16, 0.15, 0.18);
    add_cylinder(
        &mut project,
        "ToriiPillarLeft",
        vermilion,
        Vec3::new(-1.85, 1.80, -3.25),
        Vec3::new(0.28, 2.85, 0.28),
        Some(lacquer_look),
    )?;
    add_cylinder(
        &mut project,
        "ToriiPillarRight",
        vermilion,
        Vec3::new(2.05, 1.80, -3.25),
        Vec3::new(0.28, 2.85, 0.28),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ToriiBaseLeft",
        charcoal,
        Vec3::new(-1.85, 0.58, -3.25),
        Vec3::new(0.48, 0.44, 0.48),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "ToriiBaseRight",
        charcoal,
        Vec3::new(2.05, 0.58, -3.25),
        Vec3::new(0.48, 0.44, 0.48),
        Some(stone_look),
    )?;
    add_box(
        &mut project,
        "ToriiNuki",
        vermilion,
        Vec3::new(0.10, 2.66, -3.25),
        Vec3::new(4.95, 0.18, 0.22),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ToriiKasagi",
        charcoal,
        Vec3::new(0.10, 3.16, -3.25),
        Vec3::new(5.85, 0.24, 0.42),
        Some(lacquer_look),
    )?;
    add_box(
        &mut project,
        "ToriiGoldPlaque",
        Color::rgb(0.94, 0.74, 0.26),
        Vec3::new(0.10, 2.90, -3.15),
        Vec3::new(0.46, 0.40, 0.10),
        Some(gold_look),
    )?;

    // Distant low shrine cedar hall & sweeping dark-slate eaves set deep behind the Torii so
    // the warm golden-dusk sunset sky frames the actors' silhouettes cleanly without white glare.
    add_box(
        &mut project,
        "SanctuaryBody",
        Color::rgb(0.24, 0.18, 0.17),
        Vec3::new(0.10, 1.15, -9.8),
        Vec3::new(8.6, 2.0, 2.6),
        Some(wood_look),
    )?;
    add_box(
        &mut project,
        "SanctuaryRoof",
        Color::rgb(0.15, 0.16, 0.23),
        Vec3::new(0.10, 2.38, -9.7),
        Vec3::new(10.6, 0.46, 3.6),
        Some(stone_look),
    )?;
    // Subtle warm amber inner-sanctuary doorways split by dark cedar pillars (no bright glare).
    let soft_amber = Look {
        glow: 0.22,
        shine: 0.15,
        ..Look::default()
    };
    for &dx in &[-1.15_f32, 0.10, 1.35] {
        add_box(
            &mut project,
            if dx < 0.0 {
                "SanctuaryDoorLeft"
            } else if dx > 0.5 {
                "SanctuaryDoorRight"
            } else {
                "SanctuaryDoorCenter"
            },
            Color::rgb(0.68, 0.44, 0.22),
            Vec3::new(dx, 1.10, -8.46),
            Vec3::new(0.76, 1.25, 0.06),
            Some(soft_amber),
        )?;
    }

    Ok(project)
}

/// Shared responsive gaze configuration so Aoi's 3D head and eyes visibly complete their
/// camera-lock turn within 4 frames after frame 14's `event_gaze(Camera)`.
fn dialogue_gaze_config() -> GazeConfig {
    GazeConfig {
        head_weight: 0.58,
        spine_weight: 0.22,
        head_speed: 13.5,
        spine_speed: 7.5,
        eye_speed: 26.0,
        ..GazeConfig::default()
    }
}

fn build_aoi_binding(head_y: f32) -> ActorPerformanceBinding {
    // Organic blink schedule with explicit open windows across hero keyframes (6, 18, 44)
    // so expressions and gaze direction always read cleanly.
    let blink = BlinkTrack::new(48, 0xA010_D1A1)
        .with_eye_override(4, 10, EyeState::Open)
        .with_eye_override(17, 23, EyeState::Open)
        .with_eye_override(41, 48, EyeState::Open);

    ActorPerformanceBinding::new("Aoi")
        .with_morph_map(VisemeMorphMap::rndr_character())
        .with_blink_track(blink)
        .with_gaze_config(dialogue_gaze_config())
        .with_default_expression(ExpressionPreset::Happy)
        .with_default_gaze(GazeTarget::WorldPoint([1.2, 1.65, 0.0]))
        .with_head_world_pos([AOI_POS[0], head_y, AOI_POS[2]])
        .with_forward_dir(forward_from_yaw(AOI_YAW))
        .with_lip_sync_cadence(Cadence::OnTwos)
        .with_coarticulation(0.28)
}

fn build_kuro_binding(head_y: f32) -> ActorPerformanceBinding {
    let blink = BlinkTrack::new(52, 0xC020_D1A2)
        .with_eye_override(26, 36, EyeState::Open)
        .with_eye_override(41, 48, EyeState::Open);

    ActorPerformanceBinding::new("Kuro")
        .with_morph_map(VisemeMorphMap::rndr_character())
        .with_blink_track(blink)
        .with_gaze_config(dialogue_gaze_config())
        .with_default_expression(ExpressionPreset::Determined)
        .with_default_gaze(GazeTarget::WorldPoint([AOI_POS[0], 1.58, AOI_POS[2]]))
        .with_head_world_pos([KURO_POS[0], head_y, KURO_POS[2]])
        .with_forward_dir(forward_from_yaw(KURO_YAW))
        .with_lip_sync_cadence(Cadence::OnTwos)
        .with_coarticulation(0.28)
}

fn build_shot_backdrops() -> Result<BTreeMap<usize, Shot3dBackdrop>, String> {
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

    // Run real BVH retarget + masked RightArm wave + stair/hand LimbIkSolver verification.
    verify_mocap_ik_pipeline(&aoi_model)?;

    let aoi_head_y = model_head_height(&aoi_model, 1.58);
    let kuro_head_y = model_head_height(&kuro_model, 1.66);

    let mut backdrops = BTreeMap::new();
    backdrops.insert(
        0,
        build_shot0_backdrop(
            Arc::clone(&aoi_model),
            Arc::clone(&kuro_model),
            aoi_head_y,
            kuro_head_y,
        )?,
    );
    backdrops.insert(
        1,
        build_shot1_backdrop(aoi_model, kuro_model, aoi_head_y, kuro_head_y)?,
    );
    Ok(backdrops)
}

/// Shot 0 (frames 0..24) — "Aoi's Greeting & Camera Gaze":
/// Close-up `Sequencer` framing Aoi's face & upper torso LARGE and sharp (~1.25m distance)
/// under `Cel3dParams::SOFT_THEATRICAL`.
fn build_shot0_backdrop(
    aoi_model: Arc<Model>,
    kuro_model: Arc<Model>,
    aoi_head_y: f32,
    kuro_head_y: f32,
) -> Result<Shot3dBackdrop, String> {
    let mut project = build_shrine_courtyard_project(SHOT0_FRAMES as u32 + 4)?;

    Character3dActor::from_model("Aoi", aoi_model)
        .at(AOI_POS)
        .with_yaw(AOI_YAW)
        .with_cues([CharacterCue::new("Idle", 0, true)])
        .spawn_into(&mut project)?;

    Character3dActor::from_model("Kuro", kuro_model)
        .at(KURO_POS)
        .with_yaw(KURO_YAW)
        .with_cues([CharacterCue::new("Idle", 0, true)])
        .spawn_into(&mut project)?;

    let duration_secs = SHOT0_FRAMES as f32 / CUTSCENE_FPS as f32;
    let face_target = Vec3::new(AOI_POS[0], aoi_head_y - 0.03, AOI_POS[2]);

    // Gentle close-up rail (~1.24m from Aoi's face): begins slightly right-of-axis so Aoi's
    // look toward Kuro reads in a crisp 3/4 view (f0006), then drifts subtly left as she snaps
    // head & eyes straight onto the camera lens with wide surprised eyes (f0018).
    let mut sequencer = Sequencer::new(duration_secs);
    sequencer.add_shot(CameraShot {
        name: "aoi_closeup_greeting".into(),
        start: 0.0,
        end: duration_secs,
        rail: CameraRail::new(
            vec![
                Vec3::new(AOI_POS[0] + 0.36, aoi_head_y + 0.02, 1.19),
                Vec3::new(AOI_POS[0] + 0.12, aoi_head_y + 0.01, 1.24),
                Vec3::new(AOI_POS[0] - 0.14, aoi_head_y + 0.01, 1.24),
            ],
            false,
        ),
        target: CameraTarget::Fixed(face_target),
        fov_start_deg: 31.0,
        fov_end_deg: 29.0,
        focus_distance: None,
        ease: Ease::Smooth,
    });

    let fallback_cam = OrbitCamera::looking(
        Vec3::new(AOI_POS[0] + 0.12, aoi_head_y + 0.01, 1.24),
        face_target,
    );

    Ok(Shot3dBackdrop::from_project(&project, fallback_cam)
        .with_sequencer(sequencer)
        .with_character_cadence(Cadence::OnTwos)
        .with_camera_cadence(Cadence::OnOnes)
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::SOFT_THEATRICAL))
        .with_floor(Floor::Plain)
        .with_actor_performance(build_aoi_binding(aoi_head_y))
        .with_actor_performance(build_kuro_binding(kuro_head_y)))
}

/// Shot 1 (frames 24..48) — "Kuro's Reply & Two-Shot":
/// Dramatic close-up of Kuro (global frames 24..38) followed by a smooth pullback to a
/// heroic wide two-shot of both actors on the shrine steps (global frames 38..48) under
/// `Cel3dParams::GUILTY_ANIME`.
fn build_shot1_backdrop(
    aoi_model: Arc<Model>,
    kuro_model: Arc<Model>,
    aoi_head_y: f32,
    kuro_head_y: f32,
) -> Result<Shot3dBackdrop, String> {
    let mut project = build_shrine_courtyard_project(SHOT1_FRAMES as u32 + 4)?;

    Character3dActor::from_model("Aoi", aoi_model)
        .at(AOI_POS)
        .with_yaw(AOI_YAW)
        .with_cues([CharacterCue::new("Idle", 0, true)])
        .spawn_into(&mut project)?;

    Character3dActor::from_model("Kuro", kuro_model)
        .at(KURO_POS)
        .with_yaw(KURO_YAW)
        .with_cues([CharacterCue::new("Idle", 0, true)])
        .spawn_into(&mut project)?;

    let duration_secs = SHOT1_FRAMES as f32 / CUTSCENE_FPS as f32;
    let split_secs = 14.0 / CUTSCENE_FPS as f32; // global frame 38
    let kuro_face_target = Vec3::new(KURO_POS[0], kuro_head_y - 0.03, KURO_POS[2]);
    let plaza_center = Vec3::new(0.12, 1.32, -0.35);

    let mut sequencer = Sequencer::new(duration_secs);
    // Global frames 24..38: tight dramatic close-up of Kuro replying directly to camera.
    sequencer.add_shot(CameraShot {
        name: "kuro_closeup_reply".into(),
        start: 0.0,
        end: split_secs,
        rail: CameraRail::new(
            vec![
                Vec3::new(KURO_POS[0] - 0.24, kuro_head_y + 0.02, 1.24),
                Vec3::new(KURO_POS[0] - 0.14, kuro_head_y + 0.01, 1.22),
            ],
            false,
        ),
        target: CameraTarget::Fixed(kuro_face_target),
        fov_start_deg: 31.0,
        fov_end_deg: 29.5,
        focus_distance: None,
        ease: Ease::Smooth,
    });
    // Global frames 38..48: smooth heroic pullback revealing both actors, stone steps,
    // glowing lanterns, and the full vermilion Torii gate under golden-dusk skies.
    sequencer.add_shot(CameraShot {
        name: "shrine_heroic_two_shot".into(),
        start: split_secs,
        end: duration_secs,
        rail: CameraRail::new(
            vec![
                Vec3::new(0.45, 1.34, 3.25),
                Vec3::new(0.12, 1.26, 5.10),
                Vec3::new(0.08, 1.26, 5.55),
            ],
            false,
        ),
        target: CameraTarget::Fixed(plaza_center),
        fov_start_deg: 38.0,
        fov_end_deg: 43.0,
        focus_distance: None,
        ease: Ease::Smooth,
    });

    let fallback_cam = OrbitCamera::looking(Vec3::new(0.12, 1.26, 5.10), plaza_center);

    Ok(Shot3dBackdrop::from_project(&project, fallback_cam)
        .with_sequencer(sequencer)
        .with_character_cadence(Cadence::OnTwos)
        .with_camera_cadence(Cadence::OnOnes)
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME))
        .with_floor(Floor::Plain)
        .with_actor_performance(build_aoi_binding(aoi_head_y))
        .with_actor_performance(build_kuro_binding(kuro_head_y)))
}

// ============================================================================
// Single Cutscene Timeline (48 frames @ 24fps, 2 Shots, CinemaScope)
// ============================================================================

fn build_cutscene(loop_mode: LoopMode) -> Cutscene {
    let aoi_sub = SubtitleCue::new("Aaaah—welcome back to the shrine!", 2, 22)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Normal)
        .with_reveal_frames(4);

    // Ends at frame 45 so frame 44's wide two-shot still displays the synchronized line cleanly.
    let kuro_sub = SubtitleCue::new("The gate opens at midnight.", 26, 45)
        .with_speaker("Kuro")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(4);

    Cutscene::new("SHRINE DIALOGUE — 3D PERFORMANCE")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(STAGE_W, STAGE_H))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(loop_mode)
        .add_shot(build_shot0_aoi_greeting())
        .add_shot(build_shot1_kuro_reply())
        .add_subtitle(aoi_sub)
        .add_subtitle(kuro_sub)
        // Synchronized audio cues on the single Cutscene timeline
        .add_audio(AudioCue::new("shrine_dusk_wind", AudioChannel::Ambience, 0).with_volume(0.45))
        .add_audio(AudioCue::new("aoi_greeting_vo", AudioChannel::Voice, 2).with_volume(0.95))
        .add_audio(AudioCue::new("kuro_reply_vo", AudioChannel::Voice, 26).with_volume(0.95))
        .add_audio(AudioCue::new("shrine_bell_chime", AudioChannel::Sfx, 38).with_volume(0.75))
        // Single EventTrack driving 3D gaze, expressions, gestures, and hand IK
        .add_event(event_gaze(
            0,
            "Aoi",
            GazeTarget::WorldPoint([1.2, 1.65, 0.0]),
        ))
        .add_event(event_expression(0, "Aoi", ExpressionPreset::Happy, 0.8))
        .add_event(event_gaze(14, "Aoi", GazeTarget::Camera))
        .add_event(event_expression(
            14,
            "Aoi",
            ExpressionPreset::Surprised,
            0.95,
        ))
        .add_event(event_gesture(14, "Aoi", "Wave", "RightArm", 0.9, 10))
        .add_event(event_gaze(24, "Kuro", GazeTarget::Camera))
        .add_event(event_expression(
            24,
            "Kuro",
            ExpressionPreset::Determined,
            0.9,
        ))
        .add_event(event_gaze(
            38,
            "Aoi",
            GazeTarget::WorldPoint([1.2, 1.65, 0.0]),
        ))
        .add_event(event_expression(38, "Aoi", ExpressionPreset::Happy, 0.85))
        .add_event(event_hand_ik(
            38,
            "Kuro",
            true,
            Some([0.92, 1.32, 0.34]),
            0.75,
        ))
}

fn build_shot0_aoi_greeting() -> Shot {
    let post_track = AnimePostTrack::new().with_key(
        0.0,
        AnimePostParams::CINEMA_BLOOM
            .with_bloom(0.84, 0.20)
            .with_vignette(0.16)
            .with_grain(0.024),
        Curve::Linear,
    );

    Shot::new("Aoi's Greeting & Camera Gaze", SHOT0_FRAMES)
        .with_background(Color::TRANSPARENT)
        .with_layer(build_dusk_motes_layer(
            "shot0_dusk_motes",
            SHOT0_FRAMES as f64,
            0xD05C_0001,
            14,
        ))
        .with_post_fx(post_track)
        .with_transition_in(ShotTransition::fade_black(2))
}

fn build_shot1_kuro_reply() -> Shot {
    let post_track = AnimePostTrack::new()
        .with_key(
            0.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.84, 0.22)
                .with_vignette(0.18)
                .with_grain(0.028),
            Curve::EASE_IN_OUT_CUBIC,
        )
        .with_key(
            23.0,
            AnimePostParams::CINEMA_BLOOM
                .with_bloom(0.80, 0.28)
                .with_vignette(0.22)
                .with_grain(0.032),
            Curve::Linear,
        );

    Shot::new("Kuro's Reply & Two-Shot", SHOT1_FRAMES)
        .with_background(Color::TRANSPARENT)
        .with_layer(build_dusk_motes_layer(
            "shot1_dusk_motes",
            SHOT1_FRAMES as f64,
            0xD05C_0002,
            18,
        ))
        .with_post_fx(post_track)
}

/// Sparse warm golden-dusk drifting lantern embers framing the edges of the stage
/// (keeping the central face region completely clear).
fn build_dusk_motes_layer(name: &str, duration: f64, seed: u64, count: u32) -> LayerAnimation {
    let mut cel = CelFrame::new();
    for i in 0..count {
        let k = u64::from(i) * 5;
        // Bias motes toward left & right margins so close-up faces stay spotless.
        let side = if i % 2 == 0 {
            lerp(36.0, 340.0, hash_unit(seed, k))
        } else {
            lerp(STAGE_W - 340.0, STAGE_W - 36.0, hash_unit(seed, k))
        };
        let y = lerp(110.0, STAGE_H - 120.0, hash_unit(seed, k + 1));
        let r = lerp(1.6, 3.4, hash_unit(seed, k + 2));
        let alpha = lerp(0.24, 0.58, hash_unit(seed, k + 3));
        let warm = hash_unit(seed, k + 4) > 0.3;

        let color = if warm {
            Color::rgba(1.0, 0.80, 0.38, alpha)
        } else {
            Color::rgba(0.98, 0.62, 0.42, alpha)
        };

        let glow = CelPaint::radial(
            Vec2::new(side, y),
            r * 2.4,
            vec![
                GradientStop::new(0.0, Color::rgba(1.0, 0.98, 0.90, alpha)),
                GradientStop::new(0.40, color),
                GradientStop::new(1.0, color.with_alpha(0.0)),
            ],
        );
        cel.push_shape(CelShape::new(Path::ellipse([side, y], [r * 2.4, r * 2.4])).with_fill(glow));
    }

    let drift = KeyTrack::new()
        .with_key(
            0.0,
            Transform2d::from_position(Vec2::new(0.0, 18.0)),
            Curve::Linear,
        )
        .with_key(
            duration,
            Transform2d::from_position(Vec2::new(-14.0, -34.0)),
            Curve::Linear,
        );

    LayerAnimation::new(name)
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_transform_track(drift)
        .with_z_order(10)
}
