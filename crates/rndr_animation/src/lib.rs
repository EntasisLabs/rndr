//! High-fidelity 2D/2.5D anime and cutscene animation engine for `rndr`.
//!
//! `rndr_animation` models frame-accurate exposure sheets (1s/2s/3s),
//! hit-stops, time-remapping, multi-plane parallax cameras with deterministic
//! trauma shake, cel layers with sakuga smear/slash/speedline/impact-frame FX,
//! subtitle/audio/event cues, and shot transitions.
//!
//! The default build is 100% headless and deterministic: it projects directly
//! onto [`rndr_paint::Canvas`] and integrates with [`rndr_core::App`] /
//! [`rndr_paint::CanvasRegistry`] without requiring a window or GPU.
//!
//! # Quick Start
//!
//! ```
//! use std::sync::Arc;
//! use rndr_core::{Color, Sim};
//! use rndr_paint::Path;
//! use rndr_animation::{
//!     AnimationPlugin, AnimationStage, Cadence, CelFrame, CelShape, Cutscene,
//!     FrameRate, InkOutline, LayerAnimation, ParallaxDepth, Shot, XSheet,
//! };
//!
//! let mut sheet = XSheet::new();
//! sheet.push_cel(0, 2);
//! let cel = CelFrame::new().with_shape(
//!     CelShape::new(Path::ellipse([640.0, 360.0], [80.0, 80.0]))
//!         .with_fill(Color::rgb(0.95, 0.25, 0.35))
//!         .with_outline(InkOutline::new(Color::BLACK, 3.0)),
//! );
//! let layer = LayerAnimation::new("hero")
//!     .with_depth(ParallaxDepth::STAGE)
//!     .with_cadence(Cadence::OnTwos)
//!     .with_cels(vec![cel])
//!     .with_sheet(sheet);
//! let cutscene = Arc::new(
//!     Cutscene::new("intro")
//!         .with_frame_rate(FrameRate::FPS_24)
//!         .add_shot(Shot::new("opening", 24).with_layer(layer)),
//! );
//!
//! let mut sim = Sim::new();
//! sim.app.add_plugin(AnimationPlugin);
//! let entity = AnimationStage::spawn(sim.world(), cutscene);
//! let painted = rndr_paint::frame(&mut sim.app);
//! assert!(!painted.draws.is_empty());
//! assert!(sim.world().get::<AnimationStage>(entity).is_some());
//! ```

#![deny(missing_docs)]

pub mod camera;
pub mod cel;
pub mod cue;
pub mod deform;
pub mod director;
#[cfg(feature = "export")]
pub mod export;
pub mod fx_params;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod lipsync;
pub mod math;
pub mod onion;
#[cfg(feature = "scene3d")]
pub mod performance3d;
pub mod rig;
#[cfg(feature = "scene3d")]
pub mod scene3d;
pub mod skeleton;
pub mod stage;
mod style;
pub mod timing;

#[cfg(feature = "export")]
pub use export::{
    export_keyframes, export_mp4, export_png_sequence, render_frame_rgba, CutsceneExportConfig,
    CutsceneExportError, ExportReport,
};
pub use fx_params::{
    AnimePostKey, AnimePostParams, AnimePostTrack, AnimeVfxKey, AnimeVfxParams, AnimeVfxTrack,
    Cel3dKey, Cel3dParams, Cel3dTrack,
};
#[cfg(feature = "gpu")]
pub use gpu::{
    AnimationGpuPlugin, AnimeCel3dEffect, AnimeCel3dHandle, AnimePostEffect, AnimePostHandle,
    AnimeVfxEffect, AnimeVfxHandle,
};
#[cfg(feature = "scene3d")]
pub use performance3d::{
    event_expression, event_gaze, event_gesture, event_hand_ik, parse_performance_event,
    ActiveGesture3d, ActorPerformanceBinding, ActorPerformanceSample, CutsceneBridge3d,
    ExpressionPreset, GazeConfig, GazePose, GazeSolver, GazeTarget, MorphStandard,
    PerformanceDirective, VisemeMorphMap, EVENT_PERF_EXPRESSION, EVENT_PERF_GAZE,
    EVENT_PERF_GESTURE, EVENT_PERF_HAND_IK,
};
#[cfg(feature = "scene3d")]
pub use scene3d::{
    apply_performance_samples_to_scene, AnimationScene3dPlugin, Character3dActor,
    Character3dSource, CharacterCue, HybridStage3d, HybridStageEntities, Shot3dBackdrop,
};
pub use skeleton::{
    apply_additive_pose, blend_poses, lerp_angle, wrap_angle, BoneDef, BoneId, BoneLocal,
    BoneWorld, Pose2d, Skeleton2d,
};

pub use camera::{
    combine_shakes, CameraMotion, CameraPose, CameraSample, FitMode, Letterbox, ParallaxDepth,
    ShakeImpulse, ShakeOffset, StageCamera, TraumaShake, MIN_CAMERA_ZOOM,
};
pub use cel::{
    paint_afterimages, AfterimageConfig, CelFrame, CelPaint, CelShape, ImpactFrame, ImpactPolarity,
    InkOutline, SlashRibbon, SmearArc, SpeedLineStyle, SpeedLines,
};
pub use cue::{
    color_from_rgba, paint_subtitle, rgba_from_color, AudioChannel, AudioCue, AudioTrack, EventCue,
    EventTrack, FiredCue, ShotTransition, SubtitleCue, SubtitleEmphasis, SubtitleTrack,
};
pub use deform::{BoneWeight, DeformMesh, Lattice2d, MeshCel, OutlineLoop, SkinVertex};
pub use director::{
    AnimatedFabrikChain, AnimatedTwoBoneIk, Cutscene, CutscenePlayer, FaceAttachment, FrameSample,
    ImpactClip, LatticeKey, LatticeTrack, LayerAnimation, PlaybackState, RigLayer, Shot,
    ShotLocation, SlashClip, SmearClip, SpeedLineClip,
};
pub use lipsync::{
    AnimeFaceRig, AnimeFaceStyle, BlinkTrack, BrowKey, BrowMood, EyeOverride, EyeState,
    FacialExpression, LipSyncKey, LipSyncTrack, Viseme,
};
pub use math::{
    clamp01, hash_signed, hash_unit, lerp, lerp_color, scale_alpha, smooth_noise_1d, Transform2d,
    Vec2,
};
pub use onion::{
    onion_samples, paint_cel_onion_skin, paint_skeleton_debug, OnionSample, OnionSkinConfig,
    PoseEntry, PoseLibrary, SkeletonDebugStyle,
};
pub use rig::{
    paint_rig_slots, BendDirection, FabrikChain, PoseKeyframe, PoseTrack, RigSlot, SpringBoneChain,
    SpringBoneConfig, SpringBoneState, TwoBoneIk,
};
pub use stage::{AnimationPlugin, AnimationStage, StagePainter};
pub use timing::{
    apply_hit_stops, Cadence, Curve, ExposureEntry, FrameRate, HitStop, HitStopSample, Interpolate,
    KeyTrack, Keyframe, LoopMode, TimeRemap, TimeRemapSegment, XSheet,
};
