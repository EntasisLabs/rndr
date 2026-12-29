//! Interactive anime cutscene studio state, commands, layout, plugin, and demo
//! cutscene builder.
//!
//! Spawns a dark-studio native workspace inspired by Toon Boom / After Effects
//! / Blender VSE:
//!
//! - **Top Header Bar (`44px`)** — studio brand badge, cutscene title, live
//!   `24fps` timecode pill, active shot badge, and status pill.
//! - **Center Split Area** — framed live [`AnimationStage`] viewport (~76%) +
//!   right Inspector panel (`284px`) with shot telemetry, animator overlays
//!   (**Onion Skin**, **Skeleton IK**, **Reduced Motion**, **Loop**), live GPU
//!   **Post-FX Look** switcher, recent [`FiredCue`] monitor, and export triggers.
//! - **Bottom Transport + Timeline Dock (`228px`)** — transport buttons,
//!   playback speed selector, shot quick-jump pills, and the interactive
//!   multi-track [`TimelinePainter`].

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[cfg(feature = "gpu")]
use rndr_animation::AnimationGpuPlugin;
use rndr_animation::{
    hash_unit, AnimatedTwoBoneIk, AnimationPlugin, AnimationStage, AnimeFaceRig, AnimeFaceStyle,
    AnimePostParams, AnimePostTrack, AnimeVfxParams, AnimeVfxTrack, AudioChannel, AudioCue,
    BendDirection, BlinkTrack, BoneDef, BoneId, BoneLocal, BrowMood, Cadence, CameraMotion,
    CameraPose, CelFrame, CelPaint, CelShape, Curve, Cutscene, DeformMesh, EventCue, EyeState,
    FaceAttachment, FiredCue, FrameRate, HitStop, ImpactClip, ImpactFrame, ImpactPolarity,
    InkOutline, KeyTrack, LayerAnimation, Letterbox, LipSyncTrack, LoopMode, MeshCel,
    OnionSkinConfig, ParallaxDepth, Pose2d, PoseTrack, RigLayer, RigSlot, ShakeImpulse, Shot,
    ShotTransition, Skeleton2d, SkeletonDebugStyle, SlashClip, SlashRibbon, SmearArc, SmearClip,
    SpeedLineClip, SpeedLines, SpringBoneChain, SpringBoneConfig, SubtitleCue, SubtitleEmphasis,
    Transform2d, Vec2,
};
use rndr_core::{
    frame_wake, set_parent, Align, App, Axis, Border, Color, Component, Entity, FontStyle,
    GradientStop, Input, Items, Justify, Key, KeyCode, Label, LabelBox, Layout, LogicalKey,
    LogicalSize, NamedKey, OwnsDrag, Padding, Plugin, PointerButton, Radius, Rect, Schedule, Size,
    SurfaceSlot, TextAlign, TextOverflow, TextStyle, WindowConfig, World, FONT_WEIGHT_BOLD,
    FONT_WEIGHT_REGULAR,
};
use rndr_paint::{CanvasRegistry, Path};

use crate::style::{demo, studio as theme};
use crate::timeline::{format_smpte, TimelinePainter, TimelineState};

/// Starting `SurfaceSlot::id` for studio stage viewports (`"STST"` + counter).
const STAGE_SLOT_BASE: u64 = 0x5354_5354_0000_0001;

/// Starting `SurfaceSlot::id` for studio timeline canvases (`"STTL"` + counter).
const TIMELINE_SLOT_BASE: u64 = 0x5354_544C_0000_0001;

static NEXT_STAGE_SLOT: AtomicU64 = AtomicU64::new(STAGE_SLOT_BASE);
static NEXT_TIMELINE_SLOT: AtomicU64 = AtomicU64::new(TIMELINE_SLOT_BASE);

/// Maximum number of recent formatted [`FiredCue`] lines retained in the inspector.
const MAX_RECENT_CUES: usize = 5;

/// Live GPU post-processing look override selectable from the studio inspector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PostFxPreset {
    /// Follow each shot's authored [`AnimePostTrack`] keyframes without override.
    #[default]
    AuthorTrack,
    /// Force neutral pass-through ([`AnimePostParams::CLEAN`]).
    Clean,
    /// Theatrical anime halation bloom, vignette, and cel grain.
    CinemaBloom,
    /// High-energy sakuga zoom blur, chromatic split, and intense bloom.
    SakugaAction,
    /// Explosive impact shockwave ring distortion with strong radial blur.
    ImpactShockwave,
    /// Stylized 45-degree manga halftone screen-tone shading.
    MangaScreentone,
}

/// Alias for [`PostFxPreset`] used for studio look selection.
pub type StudioPreset = PostFxPreset;

impl PostFxPreset {
    /// All six studio post-FX presets in inspector display order.
    pub const ALL: [Self; 6] = [
        Self::AuthorTrack,
        Self::Clean,
        Self::CinemaBloom,
        Self::SakugaAction,
        Self::ImpactShockwave,
        Self::MangaScreentone,
    ];

    /// Descriptive display label for this preset.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::AuthorTrack => "Author Track",
            Self::Clean => "Clean",
            Self::CinemaBloom => "Cinema Bloom",
            Self::SakugaAction => "Sakuga Action",
            Self::ImpactShockwave => "Shockwave",
            Self::MangaScreentone => "Halftone",
        }
    }

    /// Compact button label fitting inside inspector preset pills.
    #[inline]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::AuthorTrack => "TRACK",
            Self::Clean => "CLEAN",
            Self::CinemaBloom => "CINEMA",
            Self::SakugaAction => "SAKUGA",
            Self::ImpactShockwave => "SHOCKWAVE",
            Self::MangaScreentone => "HALFTONE",
        }
    }

    /// Override [`AnimePostParams`] forced onto every shot, or `None` when
    /// [`Self::AuthorTrack`] is active.
    #[inline]
    pub const fn override_params(self) -> Option<AnimePostParams> {
        match self {
            Self::AuthorTrack => None,
            Self::Clean => Some(AnimePostParams::CLEAN),
            Self::CinemaBloom => Some(AnimePostParams::CINEMA_BLOOM),
            Self::SakugaAction => Some(AnimePostParams::SAKUGA_ACTION),
            Self::ImpactShockwave => Some(AnimePostParams::IMPACT_SHOCKWAVE),
            Self::MangaScreentone => Some(AnimePostParams::MANGA_SCREENTONE),
        }
    }

    /// Return the next preset in cyclic order.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::AuthorTrack => Self::Clean,
            Self::Clean => Self::CinemaBloom,
            Self::CinemaBloom => Self::SakugaAction,
            Self::SakugaAction => Self::ImpactShockwave,
            Self::ImpactShockwave => Self::MangaScreentone,
            Self::MangaScreentone => Self::AuthorTrack,
        }
    }

    /// Parse a CLI or config slug (`"track"`, `"clean"`, `"cinema"`, `"sakuga"`,
    /// `"shockwave"`, `"halftone"`).
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "track" | "author" | "author_track" => Some(Self::AuthorTrack),
            "clean" | "off" => Some(Self::Clean),
            "cinema" | "bloom" | "cinema_bloom" => Some(Self::CinemaBloom),
            "sakuga" | "action" | "sakuga_action" => Some(Self::SakugaAction),
            "shockwave" | "impact" | "impact_shockwave" => Some(Self::ImpactShockwave),
            "halftone" | "manga" | "screentone" | "manga_screentone" => Some(Self::MangaScreentone),
            _ => None,
        }
    }
}

/// Deterministic studio command processed by [`StudioState::apply`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StudioCommand {
    /// Toggle between playing and paused transport states.
    TogglePlay,
    /// Pause timeline playback at the current frame.
    Pause,
    /// Resume timeline playback (restarting from frame `0` if at the end of a non-looping cutscene).
    Play,
    /// Jump back to frame `0` and resume playback.
    Restart,
    /// Pause playback and step forward or backward by `delta` whole frames.
    StepFrame(i64),
    /// Seek directly to continuous global frame `frame` (clamped to valid bounds).
    SeekFrame(f64),
    /// Jump directly to the starting frame of shot `shot_index`.
    SelectShot(usize),
    /// Cycle [`StudioState::playback_rate`] through [`StudioState::PLAYBACK_RATES`].
    CycleSpeed,
    /// Toggle continuous timeline looping (`LoopMode::Loop` vs `LoopMode::Once`).
    ToggleLoop,
    /// Toggle animator onion-skin ghost overlays across all rig layers.
    ToggleOnionSkin,
    /// Toggle skeletal bone, joint, and IK target debug overlays across all rig layers.
    ToggleSkeletonDebug,
    /// Toggle reduced-motion accessibility mode on the studio stage.
    ToggleReducedMotion,
    /// Select the live [`PostFxPreset`] look override.
    SelectPostFxPreset(PostFxPreset),
    /// Record a request to export storyboard keyframe PNGs.
    RequestExportKeyframes,
    /// Record a request to export an H.264 MP4 movie.
    RequestExportMp4,
}

/// Authoritative world resource holding interactive cutscene studio state.
#[derive(Clone, Debug)]
pub struct StudioState {
    /// Active effective cutscene (with studio onion-skin, skeleton debug, loop,
    /// and post-FX preset overrides applied).
    pub cutscene: Arc<Cutscene>,
    /// Original unmodified authored cutscene preserved so overrides stay reversible.
    pub base_cutscene: Arc<Cutscene>,
    /// Whether timeline playback is currently running.
    pub playing: bool,
    /// Whether playback wraps continuously at the end of the cutscene.
    pub looping: bool,
    /// Current playback speed multiplier (`0.25x`..`2.0x`).
    pub playback_rate: f64,
    /// Current continuous global timeline frame.
    pub current_frame: f64,
    /// Zero-based index of the currently active/selected shot.
    pub selected_shot: usize,
    /// Whether animator onion-skinning ghosts are enabled on rig layers.
    pub onion_skin: bool,
    /// Whether skeleton bone/joint/IK debug overlays are enabled on rig layers.
    pub skeleton_debug: bool,
    /// Whether reduced-motion accessibility mode is forced on the stage.
    pub reduced_motion: bool,
    /// Active GPU post-FX preset override (`AuthorTrack` follows authored keys).
    pub post_fx_preset: PostFxPreset,
    /// Whether the pointer is currently dragging the timeline playhead.
    pub scrubbing: bool,
    /// Optional timeline frame currently hovered by the pointer.
    pub hover_frame: Option<f64>,
    /// Short status banner text displayed in the top header pill.
    pub status_line: String,
    /// Queue of pending [`StudioCommand`]s drained every `Schedule::Update`.
    pub pending_commands: Vec<StudioCommand>,
    /// Most recent formatted [`FiredCue`] log lines displayed in the inspector.
    pub recent_cues: Vec<String>,
    /// Count of keyframe export requests triggered during this session.
    pub export_keyframes_requests: u64,
    /// Count of MP4 export requests triggered during this session.
    pub export_mp4_requests: u64,
    cutscene_dirty: bool,
    seek_dirty: bool,
    transport_dirty: bool,
    reduced_motion_dirty: bool,
}

impl StudioState {
    /// Ordered playback rate presets cycled by [`StudioCommand::CycleSpeed`].
    pub const PLAYBACK_RATES: [f64; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];

    /// Construct studio state for `cutscene` starting at frame `0.0`.
    pub fn new(cutscene: Arc<Cutscene>) -> Self {
        let looping = cutscene.loop_mode == LoopMode::Loop;
        let onion_skin = cutscene
            .shots
            .iter()
            .any(|s| s.rig_layers.iter().any(|r| r.onion_skin.is_some()));
        let skeleton_debug = cutscene
            .shots
            .iter()
            .any(|s| s.rig_layers.iter().any(|r| r.debug_skeleton.is_some()));

        let mut state = Self {
            cutscene: Arc::clone(&cutscene),
            base_cutscene: cutscene,
            playing: true,
            looping,
            playback_rate: 1.0,
            current_frame: 0.0,
            selected_shot: 0,
            onion_skin,
            skeleton_debug,
            reduced_motion: false,
            post_fx_preset: PostFxPreset::AuthorTrack,
            scrubbing: false,
            hover_frame: None,
            status_line: "READY · PLAYING".to_string(),
            pending_commands: Vec::new(),
            recent_cues: Vec::new(),
            export_keyframes_requests: 0,
            export_mp4_requests: 0,
            cutscene_dirty: false,
            seek_dirty: false,
            transport_dirty: true,
            reduced_motion_dirty: true,
        };
        state.rebuild_effective_cutscene();
        state.cutscene_dirty = false;
        state
    }

    /// Enqueue `cmd` to be executed on the next `Schedule::Update` pass.
    pub fn push_command(&mut self, cmd: StudioCommand) {
        self.pending_commands.push(cmd);
    }

    /// Maximum valid global frame coordinate (`total_frames - 1`, or `0.0` when empty).
    #[inline]
    pub fn max_frame(&self) -> f64 {
        self.cutscene.total_frames().saturating_sub(1) as f64
    }

    /// Return the global starting frame of `shot_index`, if in bounds.
    pub fn shot_start_frame(&self, shot_index: usize) -> Option<u64> {
        if shot_index >= self.cutscene.shots.len() {
            return None;
        }
        let mut cursor = 0u64;
        for shot in &self.cutscene.shots[..shot_index] {
            cursor = cursor.saturating_add(shot.duration_frames.max(1));
        }
        Some(cursor)
    }

    /// Build a [`TimelineState`] snapshot mirroring this studio state.
    pub fn timeline_state(&self) -> TimelineState {
        TimelineState::new(Arc::clone(&self.cutscene))
            .with_current_frame(self.current_frame)
            .with_selected_shot(self.selected_shot)
            .with_hover_frame(self.hover_frame)
    }

    /// Format the live header timecode readout (frame, total, seconds, SMPTE).
    pub fn timecode_display(&self) -> String {
        let total = self.cutscene.total_frames().max(1);
        let cur = self.current_frame.round().max(0.0) as u64;
        let fps = self.cutscene.frame_rate.fps();
        let secs = self.current_frame / fps.max(1.0);
        let smpte = format_smpte(self.current_frame, fps);
        format!("F {cur:04} / {total:04}  ·  {secs:05.2}s  ·  {smpte}")
    }

    /// Append newly emitted [`FiredCue`]s into [`Self::recent_cues`].
    pub fn record_cues(&mut self, cues: &[FiredCue]) {
        for cue in cues {
            let line = match cue {
                FiredCue::Audio(a) => format!("AUD [{:?}] {}", a.channel, a.id),
                FiredCue::Event(e) => format!("EVT {}", e.name),
                FiredCue::SubtitleStarted(s) => {
                    let who = s.speaker.as_deref().unwrap_or("SUB");
                    format!("SUB {who}: {}", truncate_chars(&s.text, 22))
                }
                FiredCue::ShotChanged {
                    shot_index,
                    shot_name,
                } => format!("CUT S{} {}", shot_index + 1, shot_name),
            };
            self.recent_cues.push(line);
        }
        if self.recent_cues.len() > MAX_RECENT_CUES {
            let excess = self.recent_cues.len() - MAX_RECENT_CUES;
            self.recent_cues.drain(..excess);
        }
    }

    /// Deterministic state reducer applying one [`StudioCommand`].
    pub fn apply(&mut self, cmd: StudioCommand) {
        let max_f = self.max_frame();
        match cmd {
            StudioCommand::TogglePlay => {
                if self.playing {
                    self.apply(StudioCommand::Pause);
                } else {
                    self.apply(StudioCommand::Play);
                }
            }
            StudioCommand::Pause => {
                self.playing = false;
                self.transport_dirty = true;
                self.status_line = format!("PAUSED @ F{:02}", self.current_frame.round() as u64);
            }
            StudioCommand::Play => {
                if !self.looping && self.current_frame >= max_f && max_f > 0.0 {
                    self.current_frame = 0.0;
                    self.selected_shot = 0;
                    self.seek_dirty = true;
                }
                self.playing = true;
                self.transport_dirty = true;
                self.status_line = format!("PLAYING {:.2}x", self.playback_rate);
            }
            StudioCommand::Restart => {
                self.current_frame = 0.0;
                self.selected_shot = 0;
                self.playing = true;
                self.seek_dirty = true;
                self.transport_dirty = true;
                self.recent_cues.clear();
                self.status_line = "RESTARTED @ F00".to_string();
            }
            StudioCommand::StepFrame(delta) => {
                self.playing = false;
                let base = self.current_frame.round();
                let next = (base + delta as f64).clamp(0.0, max_f);
                self.current_frame = next;
                self.sync_selected_shot_from_frame();
                self.seek_dirty = true;
                self.transport_dirty = true;
                self.status_line = format!("STEP @ F{:02}", next.round() as u64);
            }
            StudioCommand::SeekFrame(frame) => {
                let clamped = if frame.is_finite() {
                    frame.clamp(0.0, max_f)
                } else {
                    0.0
                };
                self.current_frame = clamped;
                self.sync_selected_shot_from_frame();
                self.seek_dirty = true;
                self.status_line = format!("SCRUB @ F{:02}", clamped.round() as u64);
            }
            StudioCommand::SelectShot(shot_index) => {
                if let Some(start) = self.shot_start_frame(shot_index) {
                    self.selected_shot = shot_index;
                    self.current_frame = (start as f64).min(max_f);
                    self.seek_dirty = true;
                    let name = &self.cutscene.shots[shot_index].name;
                    self.status_line = format!("SHOT {} · {name}", shot_index + 1);
                }
            }
            StudioCommand::CycleSpeed => {
                let idx = Self::PLAYBACK_RATES
                    .iter()
                    .position(|&r| (r - self.playback_rate).abs() < 1.0e-3)
                    .unwrap_or(2);
                let next_rate = Self::PLAYBACK_RATES[(idx + 1) % Self::PLAYBACK_RATES.len()];
                self.playback_rate = next_rate;
                self.transport_dirty = true;
                self.status_line = format!("SPEED {next_rate:.2}x");
            }
            StudioCommand::ToggleLoop => {
                self.looping = !self.looping;
                self.rebuild_effective_cutscene();
                self.status_line = if self.looping {
                    "LOOP: ON".to_string()
                } else {
                    "LOOP: ONCE".to_string()
                };
            }
            StudioCommand::ToggleOnionSkin => {
                self.onion_skin = !self.onion_skin;
                self.rebuild_effective_cutscene();
                self.status_line = if self.onion_skin {
                    "ONION SKIN: ON".to_string()
                } else {
                    "ONION SKIN: OFF".to_string()
                };
            }
            StudioCommand::ToggleSkeletonDebug => {
                self.skeleton_debug = !self.skeleton_debug;
                self.rebuild_effective_cutscene();
                self.status_line = if self.skeleton_debug {
                    "SKELETON IK: ON".to_string()
                } else {
                    "SKELETON IK: OFF".to_string()
                };
            }
            StudioCommand::ToggleReducedMotion => {
                self.reduced_motion = !self.reduced_motion;
                self.reduced_motion_dirty = true;
                self.status_line = if self.reduced_motion {
                    "REDUCED MOTION: ON".to_string()
                } else {
                    "REDUCED MOTION: OFF".to_string()
                };
            }
            StudioCommand::SelectPostFxPreset(preset) => {
                self.post_fx_preset = preset;
                self.rebuild_effective_cutscene();
                self.status_line = format!("FX LOOK: {}", preset.label());
            }
            StudioCommand::RequestExportKeyframes => {
                self.export_keyframes_requests = self.export_keyframes_requests.saturating_add(1);
                self.status_line = "EXPORT QUEUED · KEYFRAMES PNG".to_string();
            }
            StudioCommand::RequestExportMp4 => {
                self.export_mp4_requests = self.export_mp4_requests.saturating_add(1);
                self.status_line = "EXPORT QUEUED · H.264 MP4".to_string();
            }
        }
    }

    fn sync_selected_shot_from_frame(&mut self) {
        if let Some(loc) = self.cutscene.locate_shot(self.current_frame) {
            self.selected_shot = loc.shot_index;
        }
    }

    fn rebuild_effective_cutscene(&mut self) {
        let mut rebuilt = (*self.base_cutscene).clone();
        rebuilt.loop_mode = if self.looping {
            LoopMode::Loop
        } else {
            LoopMode::Once
        };

        let onion_cfg = self.onion_skin.then(|| {
            OnionSkinConfig::default()
                .with_range(3, 2)
                .with_frame_step(2)
        });
        let skel_cfg = self.skeleton_debug.then(SkeletonDebugStyle::default);
        let post_override = self.post_fx_preset.override_params();

        for shot in &mut rebuilt.shots {
            for rig in &mut shot.rig_layers {
                rig.onion_skin = onion_cfg;
                rig.debug_skeleton = skel_cfg;
            }
            if let Some(params) = post_override {
                shot.post_fx = AnimePostTrack::constant(params);
            }
        }

        self.cutscene = Arc::new(rebuilt);
        self.cutscene_dirty = true;
    }
}

/// Entity handles for every interactive control and live readout spawned by
/// [`spawn_studio`].
#[derive(Clone, Debug)]
pub struct StudioEntities {
    /// Root full-viewport studio container entity.
    pub root: Entity,
    /// Center viewport entity hosting [`AnimationStage`] and its [`SurfaceSlot`].
    pub stage_viewport: Entity,
    /// Bottom timeline entity hosting the [`TimelinePainter`] [`SurfaceSlot`].
    pub timeline_slot: Entity,
    /// Allocated [`SurfaceSlot::id`] for [`Self::stage_viewport`].
    pub stage_slot_id: u64,
    /// Allocated [`SurfaceSlot::id`] for [`Self::timeline_slot`].
    pub timeline_slot_id: u64,
    /// Live header timecode readout entity.
    pub timecode_label: Entity,
    /// Live header active-shot badge entity.
    pub shot_badge_label: Entity,
    /// Live header status pill entity.
    pub status_label: Entity,
    /// Restart transport button (`|<<`).
    pub btn_restart: Entity,
    /// Step-back transport button (`<`).
    pub btn_prev_frame: Entity,
    /// Play/Pause transport button.
    pub btn_play_pause: Entity,
    /// Step-forward transport button (`>`).
    pub btn_next_frame: Entity,
    /// Playback speed cycle button.
    pub btn_speed: Entity,
    /// Transport loop toggle button.
    pub btn_loop: Entity,
    /// Quick-jump buttons for each shot in the cutscene.
    pub shot_buttons: Vec<Entity>,
    /// Inspector toggle button for onion-skinning.
    pub toggle_onion: Entity,
    /// Inspector toggle button for skeleton IK debug visualization.
    pub toggle_skeleton: Entity,
    /// Inspector toggle button for reduced-motion accessibility mode.
    pub toggle_reduced_motion: Entity,
    /// Inspector toggle button for timeline looping.
    pub toggle_loop: Entity,
    /// Inspector Post-FX look preset selector buttons.
    pub preset_buttons: Vec<(PostFxPreset, Entity)>,
    /// Inspector keyframes export trigger button.
    pub btn_export_keyframes: Entity,
    /// Inspector MP4 export trigger button.
    pub btn_export_mp4: Entity,
    /// Inspector shot metadata label.
    pub info_shot: Entity,
    /// Inspector camera telemetry label.
    pub info_camera: Entity,
    /// Inspector hit-stop & cadence badge label.
    pub info_hitstop: Entity,
    /// Inspector active subtitle label.
    pub info_subtitle: Entity,
    /// Inspector active GPU post-FX / VFX summary label.
    pub info_fx: Entity,
    /// Inspector fired cues log label.
    pub info_cues: Entity,
}

/// Private clickable control marker mapping an entity rect hit to a [`StudioCommand`].
#[derive(Clone, Copy, Debug)]
struct StudioButton(StudioCommand);

impl Component for StudioButton {}

/// Marker resource ensuring [`StudioPlugin`] installs idempotently.
#[derive(Clone, Copy, Debug, Default)]
struct StudioPluginInstalled;

/// Plugin wiring keyboard shortcuts, pointer timeline scrubbing, button click
/// dispatch, live [`AnimationStage`] synchronization, and UI telemetry updates.
///
/// Automatically installs [`AnimationPlugin`] (and [`AnimationGpuPlugin`] when
/// the `gpu` feature is enabled).
#[derive(Clone, Copy, Debug, Default)]
pub struct StudioPlugin;

impl Plugin for StudioPlugin {
    fn build(self, app: &mut App) {
        if app.world().resource::<StudioPluginInstalled>().is_some() {
            return;
        }
        app.world_mut().insert_resource(StudioPluginInstalled);

        app.add_system(Schedule::Input, studio_input_system);
        app.add_system(Schedule::Update, studio_apply_commands_system);
        app.add_plugin(AnimationPlugin);
        #[cfg(feature = "gpu")]
        app.add_plugin(AnimationGpuPlugin);
        app.add_system(Schedule::PostUpdate, studio_sync_ui_system);
    }
}

/// High-level studio host pairing a configured [`App`] with its spawned
/// [`StudioEntities`].
pub struct StudioApp {
    /// Configured `rndr_core::App` ready for headless stepping or `rndr_render::run`.
    pub app: App,
    /// Handles to the spawned studio UI and stage entities.
    pub entities: StudioEntities,
}

impl StudioApp {
    /// Create a new interactive studio hosting `cutscene` with a `1440×900`
    /// default [`WindowConfig`].
    pub fn new(cutscene: Arc<Cutscene>) -> Self {
        let mut app = App::new();
        app.world_mut().insert_resource(WindowConfig {
            title: format!("RNDR Animation Studio — {}", cutscene.name),
            size: LogicalSize::new(1440.0, 900.0),
            min_size: Some(LogicalSize::new(960.0, 640.0)),
            ..WindowConfig::default()
        });
        app.add_plugin(StudioPlugin);
        let entities = spawn_studio(app.world_mut(), cutscene);
        Self { app, entities }
    }

    /// Create a studio pre-loaded with the built-in multi-shot anime showcase
    /// from [`build_demo_cutscene`].
    pub fn demo() -> Self {
        Self::new(Arc::new(build_demo_cutscene()))
    }

    /// Seek to an initial `frame` before the first render.
    pub fn with_initial_frame(mut self, frame: f64) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            state.apply(StudioCommand::SeekFrame(frame));
        }
        self
    }

    /// Start paused (`true`) or playing (`false`).
    pub fn with_paused(mut self, paused: bool) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            state.apply(if paused {
                StudioCommand::Pause
            } else {
                StudioCommand::Play
            });
        }
        self
    }

    /// Enable or disable animator onion-skinning ghosts initially.
    pub fn with_onion_skin(mut self, enabled: bool) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            if state.onion_skin != enabled {
                state.apply(StudioCommand::ToggleOnionSkin);
            }
        }
        self
    }

    /// Enable or disable skeletal debug visualization initially.
    pub fn with_skeleton_debug(mut self, enabled: bool) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            if state.skeleton_debug != enabled {
                state.apply(StudioCommand::ToggleSkeletonDebug);
            }
        }
        self
    }

    /// Enable or disable reduced-motion accessibility mode initially.
    pub fn with_reduced_motion(mut self, enabled: bool) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            if state.reduced_motion != enabled {
                state.apply(StudioCommand::ToggleReducedMotion);
            }
        }
        self
    }

    /// Select an initial [`PostFxPreset`] look override.
    pub fn with_post_fx_preset(mut self, preset: PostFxPreset) -> Self {
        if let Some(state) = self.app.world_mut().resource_mut::<StudioState>() {
            state.apply(StudioCommand::SelectPostFxPreset(preset));
        }
        self
    }

    /// Consume this builder and return the configured [`App`] for `rndr_render::run`.
    pub fn into_app(self) -> App {
        self.app
    }
}

/// Spawn the complete dark-studio UI hierarchy, stage viewport, timeline
/// painter, [`StudioState`], and [`StudioEntities`] into `world`.
pub fn spawn_studio(world: &mut World, cutscene: Arc<Cutscene>) -> StudioEntities {
    let stage_slot_id = NEXT_STAGE_SLOT.fetch_add(1, Ordering::Relaxed);
    let timeline_slot_id = NEXT_TIMELINE_SLOT.fetch_add(1, Ordering::Relaxed);

    let studio_state = StudioState::new(cutscene);
    let effective_cutscene = Arc::clone(&studio_state.cutscene);
    let initial_timeline = studio_state.timeline_state();

    // Root container filling the entire viewport.
    let root = world.spawn((
        Layout {
            axis: Axis::Column,
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        },
        theme::BG_APP,
    ));

    // =========================================================================
    // 1. TOP HEADER BAR (44px)
    // =========================================================================
    let header = spawn_child(
        world,
        root,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_LG,
                width: Size::Fill,
                height: Size::Px(44.0),
                ..Layout::row()
            },
            Padding::symmetric(0.0, 14.0),
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: 1.0,
            },
        ),
    );

    // Header Left: Brand pill + Title + Cutscene name.
    let header_left = spawn_child(
        world,
        header,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_MD,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ),
    );
    spawn_pill_label(
        world,
        header_left,
        "RNDR",
        theme::CRIMSON,
        theme::TEXT_PRIMARY,
        theme::CRIMSON,
        10.5,
        FONT_WEIGHT_BOLD,
        8.0,
        4.0,
    );
    spawn_text(
        world,
        header_left,
        "ANIMATION STUDIO",
        theme::TEXT_PRIMARY,
        12.5,
        FONT_WEIGHT_BOLD,
    );
    spawn_text(
        world,
        header_left,
        "·",
        theme::TEXT_MUTED,
        12.0,
        FONT_WEIGHT_REGULAR,
    );
    spawn_text(
        world,
        header_left,
        &effective_cutscene.name,
        theme::TEXT_SECONDARY,
        12.0,
        FONT_WEIGHT_REGULAR,
    );

    // Header Center: Live 24fps timecode pill + active shot badge.
    let header_center = spawn_child(
        world,
        header,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_MD,
                ..Layout::row()
            },
            Align {
                justify: Justify::Center,
                items: Items::Center,
            },
        ),
    );
    let timecode_label = spawn_pill_label(
        world,
        header_center,
        &studio_state.timecode_display(),
        theme::BG_STAGE_MATTE,
        theme::CYAN,
        theme::BORDER_STRONG,
        11.5,
        FONT_WEIGHT_BOLD,
        12.0,
        5.0,
    );
    let initial_shot_badge = format_shot_badge(&effective_cutscene, 0);
    let shot_badge_label = spawn_pill_label(
        world,
        header_center,
        &initial_shot_badge,
        theme::VIOLET_BG,
        theme::TEXT_PRIMARY,
        theme::VIOLET,
        11.0,
        FONT_WEIGHT_BOLD,
        10.0,
        5.0,
    );

    // Header Right: Status pill.
    let status_label = spawn_pill_label(
        world,
        header,
        &studio_state.status_line,
        theme::EMERALD_BG,
        theme::EMERALD,
        theme::EMERALD,
        10.5,
        FONT_WEIGHT_BOLD,
        10.0,
        5.0,
    );

    // =========================================================================
    // 2. CENTER SPLIT AREA (Live Cutscene Viewport + Right Inspector Panel)
    // =========================================================================
    let center = spawn_child(
        world,
        root,
        (Layout {
            axis: Axis::Row,
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::row()
        },),
    );

    // Center Left: Framed matte stage hosting AnimationStage.
    let viewport_wrap = spawn_child(
        world,
        center,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(10.0),
            theme::BG_APP,
        ),
    );
    let stage_frame = spawn_child(
        world,
        viewport_wrap,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(3.0),
            theme::BG_STAGE_MATTE,
            Border {
                color: theme::BORDER_STRONG,
                width: 1.0,
            },
            Radius(theme::RADIUS_LG),
        ),
    );
    let stage_viewport = spawn_child(
        world,
        stage_frame,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            SurfaceSlot { id: stage_slot_id },
            AnimationStage::new(stage_slot_id, Arc::clone(&effective_cutscene)),
        ),
    );

    // Center Right: 284px Inspector Panel.
    let inspector = spawn_child(
        world,
        center,
        (
            Layout {
                axis: Axis::Column,
                gap: theme::GAP_MD,
                width: Size::Px(284.0),
                height: Size::Fill,
                min_height: 0.0,
                ..Layout::column()
            },
            Padding::all(12.0),
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: 1.0,
            },
        ),
    );

    // Section 1: Shot Telemetry.
    spawn_section_heading(world, inspector, "SHOT TELEMETRY");
    let telemetry_card = spawn_card(world, inspector, theme::GAP_TIGHT);
    let info_shot = spawn_wrapped_text(
        world,
        telemetry_card,
        "Shot 1 · 22f · Local 00.0",
        theme::TEXT_PRIMARY,
        11.0,
        FONT_WEIGHT_BOLD,
    );
    let info_camera = spawn_wrapped_text(
        world,
        telemetry_card,
        "Cam Dolly · Zoom 1.00x · Roll 0.0°",
        theme::TEXT_SECONDARY,
        10.5,
        FONT_WEIGHT_REGULAR,
    );
    let info_hitstop = spawn_pill_label(
        world,
        telemetry_card,
        "FLOW: LIVE · 24FPS",
        theme::BG_CONTROL,
        theme::EMERALD,
        theme::BORDER_SUBTLE,
        10.0,
        FONT_WEIGHT_BOLD,
        8.0,
        3.0,
    );
    let info_subtitle = spawn_wrapped_text(
        world,
        telemetry_card,
        "Sub: (none)",
        theme::TEXT_SECONDARY,
        10.5,
        FONT_WEIGHT_REGULAR,
    );

    // Section 2: Animator Overlays (2x2 toggle pills).
    spawn_section_heading(world, inspector, "ANIMATOR OVERLAYS");
    let overlay_row_1 = spawn_fill_row(world, inspector, theme::GAP_SM);
    let toggle_onion = spawn_button(
        world,
        overlay_row_1,
        "ONION SKIN [O]",
        StudioCommand::ToggleOnionSkin,
        true,
    );
    let toggle_skeleton = spawn_button(
        world,
        overlay_row_1,
        "SKELETON IK [K]",
        StudioCommand::ToggleSkeletonDebug,
        true,
    );
    let overlay_row_2 = spawn_fill_row(world, inspector, theme::GAP_SM);
    let toggle_reduced_motion = spawn_button(
        world,
        overlay_row_2,
        "REDUCE MOT [M]",
        StudioCommand::ToggleReducedMotion,
        true,
    );
    let toggle_loop = spawn_button(
        world,
        overlay_row_2,
        "LOOP PLAY [L]",
        StudioCommand::ToggleLoop,
        true,
    );

    // Section 3: GPU Post-FX Look selector (3x2 grid).
    spawn_section_heading(world, inspector, "GPU POST-FX LOOK");
    let mut preset_buttons = Vec::with_capacity(PostFxPreset::ALL.len());
    for pair in PostFxPreset::ALL.chunks(2) {
        let row = spawn_fill_row(world, inspector, theme::GAP_SM);
        for &preset in pair {
            let btn = spawn_button(
                world,
                row,
                preset.short_label(),
                StudioCommand::SelectPostFxPreset(preset),
                true,
            );
            preset_buttons.push((preset, btn));
        }
    }
    let info_fx = spawn_wrapped_text(
        world,
        inspector,
        "Bloom 0.00 · Blur 0.00 · Halftone 0.00",
        theme::TEXT_MUTED,
        10.0,
        FONT_WEIGHT_REGULAR,
    );

    // Section 4: Fired Cue Monitor.
    spawn_section_heading(world, inspector, "CUE MONITOR");
    let cue_card = spawn_card(world, inspector, theme::GAP_XS);
    let info_cues = spawn_wrapped_text(
        world,
        cue_card,
        "Scrub or press Space to inspect fired cues.",
        theme::TEXT_SECONDARY,
        10.0,
        FONT_WEIGHT_REGULAR,
    );

    // Section 5: Export Triggers.
    spawn_section_heading(world, inspector, "EXPORT");
    let export_row = spawn_fill_row(world, inspector, theme::GAP_SM);
    let btn_export_keyframes = spawn_button(
        world,
        export_row,
        "KEYFRAMES PNG",
        StudioCommand::RequestExportKeyframes,
        true,
    );
    let btn_export_mp4 = spawn_button(
        world,
        export_row,
        "EXPORT MP4",
        StudioCommand::RequestExportMp4,
        true,
    );

    // =========================================================================
    // 3. BOTTOM TRANSPORT + MULTI-TRACK TIMELINE DOCK (228px)
    // =========================================================================
    let dock = spawn_child(
        world,
        root,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Px(228.0),
                ..Layout::column()
            },
            theme::BG_PANEL,
            Border {
                color: theme::BORDER_SUBTLE,
                width: 1.0,
            },
        ),
    );

    // Transport Toolbar (38px).
    let transport = spawn_child(
        world,
        dock,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_MD,
                width: Size::Fill,
                height: Size::Px(38.0),
                ..Layout::row()
            },
            Padding::symmetric(0.0, 12.0),
            Align {
                justify: Justify::SpaceBetween,
                items: Items::Center,
            },
            theme::BG_SURFACE,
            Border {
                color: theme::BORDER_SUBTLE,
                width: 1.0,
            },
        ),
    );

    let transport_left = spawn_child(
        world,
        transport,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_SM,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ),
    );
    let btn_restart = spawn_button(world, transport_left, "|<<", StudioCommand::Restart, false);
    let btn_prev_frame = spawn_button(
        world,
        transport_left,
        "< -1F",
        StudioCommand::StepFrame(-1),
        false,
    );
    let btn_play_pause = spawn_button(
        world,
        transport_left,
        "PAUSE",
        StudioCommand::TogglePlay,
        false,
    );
    let btn_next_frame = spawn_button(
        world,
        transport_left,
        "+1F >",
        StudioCommand::StepFrame(1),
        false,
    );
    let btn_speed = spawn_button(
        world,
        transport_left,
        "1.00x",
        StudioCommand::CycleSpeed,
        false,
    );
    let btn_loop = spawn_button(
        world,
        transport_left,
        "LOOP",
        StudioCommand::ToggleLoop,
        false,
    );

    // Shot Quick-Jump Tabs on the right of the transport toolbar.
    let shot_tabs = spawn_child(
        world,
        transport,
        (
            Layout {
                axis: Axis::Row,
                gap: theme::GAP_TIGHT,
                ..Layout::row()
            },
            Align {
                justify: Justify::End,
                items: Items::Center,
            },
        ),
    );
    let mut shot_buttons = Vec::with_capacity(effective_cutscene.shots.len());
    for (idx, shot) in effective_cutscene.shots.iter().enumerate() {
        let short_name = truncate_chars(&shot.name, 14);
        let label = format!("S{} · {short_name}", idx + 1);
        let btn = spawn_button(
            world,
            shot_tabs,
            &label,
            StudioCommand::SelectShot(idx),
            false,
        );
        shot_buttons.push(btn);
    }

    // Full-width Interactive Multi-Track Timeline SurfaceSlot.
    let timeline_slot = spawn_child(
        world,
        dock,
        (
            Layout {
                axis: Axis::Column,
                width: Size::Fill,
                height: Size::Fill,
                min_width: 0.0,
                min_height: 0.0,
                ..Layout::column()
            },
            SurfaceSlot {
                id: timeline_slot_id,
            },
            OwnsDrag,
        ),
    );

    // Mount the linked TimelinePainter in CanvasRegistry.
    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }
    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        registry.insert(
            timeline_slot_id,
            TimelinePainter::linked(timeline_slot_id, Some(timeline_slot), initial_timeline),
        );
    }

    let entities = StudioEntities {
        root,
        stage_viewport,
        timeline_slot,
        stage_slot_id,
        timeline_slot_id,
        timecode_label,
        shot_badge_label,
        status_label,
        btn_restart,
        btn_prev_frame,
        btn_play_pause,
        btn_next_frame,
        btn_speed,
        btn_loop,
        shot_buttons,
        toggle_onion,
        toggle_skeleton,
        toggle_reduced_motion,
        toggle_loop,
        preset_buttons,
        btn_export_keyframes,
        btn_export_mp4,
        info_shot,
        info_camera,
        info_hitstop,
        info_subtitle,
        info_fx,
        info_cues,
    };

    world.insert_resource(studio_state);
    world.insert_resource(entities.clone());
    entities
}

// =============================================================================
// SYSTEMS (Input -> Update -> PostUpdate)
// =============================================================================

fn studio_input_system(world: &mut World) {
    let Some(entities) = world.resource::<StudioEntities>().cloned() else {
        return;
    };
    let Some(input) = world.resource::<Input>().cloned() else {
        return;
    };

    let timeline_rect = world.get::<Rect>(entities.timeline_slot).copied();
    let (shot_count, selected_shot, current_preset, was_scrubbing, timeline_state) = {
        let Some(state) = world.resource::<StudioState>() else {
            return;
        };
        (
            state.cutscene.shots.len(),
            state.selected_shot,
            state.post_fx_preset,
            state.scrubbing,
            state.timeline_state(),
        )
    };

    let mut commands = Vec::new();
    let mut next_scrubbing = was_scrubbing;
    let mut next_hover = None;

    // 1. Keyboard shortcuts.
    if !input.keys.is_empty() {
        for ev in &input.keys {
            if ev.released || ev.synthetic || ev.modifiers.ctrl || ev.modifiers.super_key {
                continue;
            }
            let shift = ev.modifiers.shift || input.shift;
            if let Some(cmd) = map_key_event(
                ev.logical,
                ev.code,
                shift,
                selected_shot,
                shot_count,
                current_preset,
            ) {
                commands.push(cmd);
            }
        }
    } else if let Some(legacy) = input.key {
        match legacy {
            Key::Left => {
                if input.shift {
                    commands.push(StudioCommand::SelectShot(selected_shot.saturating_sub(1)));
                } else {
                    commands.push(StudioCommand::StepFrame(-1));
                }
            }
            Key::Right => {
                if input.shift && shot_count > 0 {
                    commands.push(StudioCommand::SelectShot(
                        (selected_shot + 1).min(shot_count - 1),
                    ));
                } else {
                    commands.push(StudioCommand::StepFrame(1));
                }
            }
            _ => {}
        }
    }

    // 2. Pointer hover, timeline scrub drag, and control clicks.
    let [px, py] = input.pointer.position;
    if let Some(trect) = timeline_rect {
        if trect.contains(px, py) {
            let hit = timeline_state.hit_test(trect, [px, py]);
            next_hover = hit.frame();
        }
    }

    if input.pointer.pressed && input.pointer.button == PointerButton::Left {
        if let Some(trect) = timeline_rect {
            if trect.contains(px, py) {
                let hit = timeline_state.hit_test(trect, [px, py]);
                if let Some(frame) = hit.frame() {
                    next_scrubbing = true;
                    commands.push(StudioCommand::SeekFrame(frame));
                }
            }
        }

        if !next_scrubbing {
            // Check clickable studio buttons in spawn order (last matching wins).
            let mut matched_cmd = None;
            for entity in world.entities_with::<StudioButton>() {
                if world
                    .get::<Rect>(entity)
                    .is_some_and(|r| r.contains(px, py))
                {
                    if let Some(btn) = world.get::<StudioButton>(entity) {
                        matched_cmd = Some(btn.0);
                    }
                }
            }
            if let Some(cmd) = matched_cmd {
                commands.push(cmd);
            }
        }
    } else if next_scrubbing && input.pointer.down {
        if let Some(trect) = timeline_rect {
            let frame = timeline_state.frame_at_x(trect, px);
            commands.push(StudioCommand::SeekFrame(frame));
        }
    }

    if input.pointer.released || !input.pointer.down {
        next_scrubbing = false;
    }

    if let Some(state) = world.resource_mut::<StudioState>() {
        state.scrubbing = next_scrubbing;
        state.hover_frame = next_hover;
        if !commands.is_empty() {
            state.pending_commands.extend(commands);
            frame_wake(world).wake();
        }
    }
}

fn map_key_event(
    logical: LogicalKey,
    code: Option<KeyCode>,
    shift: bool,
    selected_shot: usize,
    shot_count: usize,
    current_preset: PostFxPreset,
) -> Option<StudioCommand> {
    if matches!(logical, LogicalKey::Named(NamedKey::Space))
        || matches!(logical, LogicalKey::Character(' '))
        || code == Some(KeyCode::Space)
    {
        return Some(StudioCommand::TogglePlay);
    }

    if matches!(logical, LogicalKey::Named(NamedKey::ArrowLeft)) || code == Some(KeyCode::ArrowLeft)
    {
        return if shift {
            Some(StudioCommand::SelectShot(selected_shot.saturating_sub(1)))
        } else {
            Some(StudioCommand::StepFrame(-1))
        };
    }

    if matches!(logical, LogicalKey::Named(NamedKey::ArrowRight))
        || code == Some(KeyCode::ArrowRight)
    {
        return if shift && shot_count > 0 {
            Some(StudioCommand::SelectShot(
                (selected_shot + 1).min(shot_count - 1),
            ))
        } else {
            Some(StudioCommand::StepFrame(1))
        };
    }

    let ch = match logical {
        LogicalKey::Character(c) => Some(c.to_ascii_lowercase()),
        _ => match code {
            Some(KeyCode::Letter(c)) => Some(c.to_ascii_lowercase()),
            Some(KeyCode::Digit(d)) => char::from_digit(u32::from(d), 10),
            _ => None,
        },
    }?;

    match ch {
        'o' => Some(StudioCommand::ToggleOnionSkin),
        'k' => Some(StudioCommand::ToggleSkeletonDebug),
        'r' => Some(StudioCommand::Restart),
        'l' => Some(StudioCommand::ToggleLoop),
        'm' => Some(StudioCommand::ToggleReducedMotion),
        'p' => Some(StudioCommand::SelectPostFxPreset(current_preset.next())),
        '1'..='9' => {
            let idx = (ch as usize) - ('1' as usize);
            (idx < shot_count).then_some(StudioCommand::SelectShot(idx))
        }
        _ => None,
    }
}

fn studio_apply_commands_system(world: &mut World) {
    let Some(entities) = world.resource::<StudioEntities>().cloned() else {
        return;
    };

    let (
        cutscene_dirty,
        seek_dirty,
        transport_dirty,
        reduced_motion_dirty,
        cutscene,
        current_frame,
        playing,
        playback_rate,
        reduced_motion,
    ) = {
        let Some(state) = world.resource_mut::<StudioState>() else {
            return;
        };
        let cmds = std::mem::take(&mut state.pending_commands);
        for cmd in cmds {
            state.apply(cmd);
        }
        let result = (
            state.cutscene_dirty,
            state.seek_dirty,
            state.transport_dirty,
            state.reduced_motion_dirty,
            Arc::clone(&state.cutscene),
            state.current_frame,
            state.playing,
            state.playback_rate,
            state.reduced_motion,
        );
        state.cutscene_dirty = false;
        state.seek_dirty = false;
        state.transport_dirty = false;
        state.reduced_motion_dirty = false;
        result
    };

    if cutscene_dirty {
        let mut fresh = AnimationStage::new(entities.stage_slot_id, cutscene);
        fresh.set_reduced_motion_override(Some(reduced_motion));
        fresh.player_mut().set_playback_rate(playback_rate);
        fresh.player_mut().seek_frame(current_frame);
        if playing {
            fresh.player_mut().play();
        } else {
            fresh.player_mut().pause();
        }
        fresh.sync_fx_params(reduced_motion);

        // Immediately refresh CanvasRegistry so StagePainter points to the new snapshot Arc.
        let painter = fresh.painter(Some(entities.stage_viewport));
        world.insert(entities.stage_viewport, fresh);
        if world.resource::<CanvasRegistry>().is_none() {
            world.insert_resource(CanvasRegistry::new());
        }
        if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
            registry.insert(entities.stage_slot_id, painter);
        }
        return;
    }

    if let Some(stage) = world.get_mut::<AnimationStage>(entities.stage_viewport) {
        if reduced_motion_dirty {
            stage.set_reduced_motion_override(Some(reduced_motion));
        }
        if seek_dirty {
            stage.player_mut().seek_frame(current_frame);
        }
        if transport_dirty {
            stage.player_mut().set_playback_rate(playback_rate);
            if playing {
                stage.player_mut().play();
            } else {
                stage.player_mut().pause();
            }
        }
        if reduced_motion_dirty || seek_dirty || transport_dirty {
            stage.sync_fx_params(reduced_motion);
        }
    }
}

fn studio_sync_ui_system(world: &mut World) {
    let Some(entities) = world.resource::<StudioEntities>().cloned() else {
        return;
    };

    // 1. Read authoritative post-step state back from AnimationStage.
    let (stage_frame, stage_playing, stage_cues, reduced_motion) = {
        let reduced = world
            .resource::<StudioState>()
            .is_some_and(|s| s.reduced_motion);
        let Some(stage) = world.get_mut::<AnimationStage>(entities.stage_viewport) else {
            return;
        };
        let frame = stage.player().global_frame();
        let playing = stage.player().is_playing();
        let cues = stage.take_cues();
        (frame, playing, cues, reduced)
    };

    let sample = world
        .get::<AnimationStage>(entities.stage_viewport)
        .and_then(|stage| stage.player().sample(reduced_motion));

    let snapshot = {
        let Some(state) = world.resource_mut::<StudioState>() else {
            return;
        };
        state.current_frame = stage_frame.clamp(0.0, state.max_frame());
        state.playing = stage_playing;
        if let Some(ref s) = sample {
            state.selected_shot = s.shot_index;
        }
        if !stage_cues.is_empty() {
            state.record_cues(&stage_cues);
        }
        state.clone()
    };

    // 2. Refresh Header pills.
    set_label_text(world, entities.timecode_label, snapshot.timecode_display());
    set_label_text(
        world,
        entities.shot_badge_label,
        format_shot_badge(&snapshot.cutscene, snapshot.selected_shot),
    );
    set_label_text(world, entities.status_label, snapshot.status_line.clone());

    // 3. Refresh Transport buttons.
    if snapshot.playing {
        set_button_style(
            world,
            entities.btn_play_pause,
            "PAUSE",
            theme::CRIMSON,
            theme::TEXT_PRIMARY,
            theme::CRIMSON,
        );
    } else {
        set_button_style(
            world,
            entities.btn_play_pause,
            "PLAY",
            theme::EMERALD_BG,
            theme::EMERALD,
            theme::EMERALD,
        );
    }
    set_label_text(
        world,
        entities.btn_speed,
        format!("{:.2}x", snapshot.playback_rate),
    );
    style_toggle(
        world,
        entities.btn_loop,
        snapshot.looping,
        theme::CYAN_BG,
        theme::CYAN,
    );

    // 4. Refresh Shot quick-jump buttons.
    for (idx, &btn) in entities.shot_buttons.iter().enumerate() {
        let active = idx == snapshot.selected_shot;
        style_toggle(world, btn, active, theme::VIOLET_BG, theme::VIOLET);
    }

    // 5. Refresh Inspector toggles & Post-FX preset pills.
    style_toggle(
        world,
        entities.toggle_onion,
        snapshot.onion_skin,
        theme::CYAN_BG,
        theme::CYAN,
    );
    style_toggle(
        world,
        entities.toggle_skeleton,
        snapshot.skeleton_debug,
        theme::AMBER_BG,
        theme::AMBER,
    );
    style_toggle(
        world,
        entities.toggle_reduced_motion,
        snapshot.reduced_motion,
        theme::EMERALD_BG,
        theme::EMERALD,
    );
    style_toggle(
        world,
        entities.toggle_loop,
        snapshot.looping,
        theme::CYAN_BG,
        theme::CYAN,
    );

    for &(preset, btn) in &entities.preset_buttons {
        let active = preset == snapshot.post_fx_preset;
        style_toggle(world, btn, active, theme::VIOLET_BG, theme::VIOLET);
    }

    // 6. Refresh Inspector live metadata.
    if let Some(s) = sample {
        let shot = &snapshot.cutscene.shots[s.shot_index];
        set_label_text(
            world,
            entities.info_shot,
            format!(
                "S{} {} · {}f · Local {:04.1}",
                s.shot_index + 1,
                shot.name,
                shot.duration_frames,
                s.shot_local_frame
            ),
        );
        let cam_kind = match shot.camera {
            CameraMotion::Static(_) => "Static",
            CameraMotion::Dolly { .. } => "Dolly",
            CameraMotion::WhipPan { .. } => "WhipPan",
            CameraMotion::Track { .. } => "Track",
        };
        let roll_deg = s.camera_pose.roll.to_degrees();
        set_label_text(
            world,
            entities.info_camera,
            format!(
                "Cam {cam_kind} · Z {:.2}x · Roll {roll_deg:+.1}°",
                s.camera_pose.zoom
            ),
        );

        if s.hit_stop_active {
            set_button_style(
                world,
                entities.info_hitstop,
                "HIT-STOP FREEZE ACTIVE",
                theme::AMBER_BG,
                theme::AMBER,
                theme::AMBER,
            );
        } else {
            let fps = snapshot.cutscene.frame_rate.fps().round() as u32;
            set_button_style(
                world,
                entities.info_hitstop,
                &format!("FLOW: LIVE · {fps}FPS"),
                theme::BG_CONTROL,
                theme::EMERALD,
                theme::BORDER_SUBTLE,
            );
        }

        let sub_text = match s.active_subtitle {
            Some(ref cue) => {
                let who = cue.speaker.as_deref().unwrap_or("Caption");
                format!("{who}: \"{}\"", truncate_chars(&cue.text, 34))
            }
            None => "Sub: (no active line)".to_string(),
        };
        set_label_text(world, entities.info_subtitle, sub_text);

        set_label_text(
            world,
            entities.info_fx,
            format!(
                "Bloom {:.2} · Blur {:.2} · Tone {:.2} · Aura {:.2}",
                s.post_fx.bloom_intensity,
                s.post_fx.radial_blur_strength,
                s.post_fx.halftone_strength,
                s.vfx.aura_intensity,
            ),
        );
    }

    let cue_summary = if !snapshot.recent_cues.is_empty() {
        snapshot.recent_cues.join("\n")
    } else {
        summarize_nearby_cues(&snapshot.cutscene, snapshot.current_frame)
    };
    set_label_text(world, entities.info_cues, cue_summary);
}

// =============================================================================
// UI BUILDER HELPERS
// =============================================================================

fn spawn_child(world: &mut World, parent: Entity, bundle: impl rndr_core::Bundle) -> Entity {
    let entity = world.spawn(bundle);
    set_parent(world, entity, parent);
    entity
}

fn studio_text_style(size: f32, weight: u16, align: TextAlign) -> TextStyle {
    TextStyle {
        family: "Inter".into(),
        size,
        weight,
        style: FontStyle::Normal,
        align,
        line_height: Some(1.25),
        ..TextStyle::default()
    }
}

fn spawn_text(
    world: &mut World,
    parent: Entity,
    text: &str,
    color: Color,
    size: f32,
    weight: u16,
) -> Entity {
    let entity = world.spawn((
        Layout::row(),
        Label::new(text).with_color(color),
        LabelBox::CONTENT,
        studio_text_style(size, weight, TextAlign::Start),
    ));
    set_parent(world, entity, parent);
    entity
}

fn spawn_wrapped_text(
    world: &mut World,
    parent: Entity,
    text: &str,
    color: Color,
    size: f32,
    weight: u16,
) -> Entity {
    let entity = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Hug,
            min_width: 0.0,
            ..Layout::column()
        },
        Label::new(text)
            .with_color(color)
            .overflow(TextOverflow::Wrap),
        LabelBox::CONTENT,
        studio_text_style(size, weight, TextAlign::Start),
    ));
    set_parent(world, entity, parent);
    entity
}

fn spawn_section_heading(world: &mut World, parent: Entity, title: &str) -> Entity {
    spawn_text(
        world,
        parent,
        title,
        theme::TEXT_MUTED,
        9.5,
        FONT_WEIGHT_BOLD,
    )
}

fn spawn_card(world: &mut World, parent: Entity, gap: f32) -> Entity {
    spawn_child(
        world,
        parent,
        (
            Layout {
                axis: Axis::Column,
                gap,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::column()
            },
            Padding::all(8.0),
            theme::BG_SURFACE,
            Border {
                color: theme::BORDER_SUBTLE,
                width: 1.0,
            },
            Radius(theme::RADIUS_MD),
        ),
    )
}

fn spawn_fill_row(world: &mut World, parent: Entity, gap: f32) -> Entity {
    spawn_child(
        world,
        parent,
        (
            Layout {
                axis: Axis::Row,
                gap,
                width: Size::Fill,
                height: Size::Hug,
                ..Layout::row()
            },
            Align {
                justify: Justify::Start,
                items: Items::Center,
            },
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_pill_label(
    world: &mut World,
    parent: Entity,
    text: &str,
    bg: Color,
    fg: Color,
    border: Color,
    size: f32,
    weight: u16,
    inset_x: f32,
    inset_y: f32,
) -> Entity {
    let entity = world.spawn((
        Layout::row(),
        bg,
        Border {
            color: border,
            width: 1.0,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text).with_color(fg),
        LabelBox {
            inset_x,
            inset_y,
            min_height: 0.0,
        },
    ));
    world.insert(entity, studio_text_style(size, weight, TextAlign::Center));
    set_parent(world, entity, parent);
    entity
}

fn spawn_button(
    world: &mut World,
    parent: Entity,
    text: &str,
    command: StudioCommand,
    fill_width: bool,
) -> Entity {
    let layout = Layout {
        width: if fill_width { Size::Fill } else { Size::Hug },
        height: Size::Px(26.0),
        min_width: 0.0,
        ..Layout::row()
    };
    let entity = world.spawn((
        layout,
        theme::BG_CONTROL,
        Border {
            color: theme::BORDER_SUBTLE,
            width: 1.0,
        },
        Radius(theme::RADIUS_SM),
        Label::new(text)
            .with_color(theme::TEXT_PRIMARY)
            .overflow(TextOverflow::Ellipsis),
        LabelBox {
            inset_x: 8.0,
            inset_y: 5.0,
            min_height: 0.0,
        },
    ));
    world.insert(
        entity,
        studio_text_style(10.0, FONT_WEIGHT_BOLD, TextAlign::Center),
    );
    world.insert(entity, StudioButton(command));
    set_parent(world, entity, parent);
    entity
}

fn set_label_text(world: &mut World, entity: Entity, text: String) {
    if let Some(label) = world.get_mut::<Label>(entity) {
        if label.text != text {
            label.text = text;
        }
    }
}

fn set_button_style(
    world: &mut World,
    entity: Entity,
    text: &str,
    bg: Color,
    fg: Color,
    border: Color,
) {
    if let Some(label) = world.get_mut::<Label>(entity) {
        if label.text != text {
            label.text = text.to_string();
        }
        label.color = Some(fg);
    }
    world.insert(entity, bg);
    world.insert(
        entity,
        Border {
            color: border,
            width: 1.0,
        },
    );
}

fn style_toggle(world: &mut World, entity: Entity, active: bool, active_bg: Color, accent: Color) {
    let (bg, fg, border) = if active {
        (active_bg, accent, accent)
    } else {
        (
            theme::BG_CONTROL,
            theme::TEXT_SECONDARY,
            theme::BORDER_SUBTLE,
        )
    };
    if let Some(label) = world.get_mut::<Label>(entity) {
        label.color = Some(fg);
    }
    world.insert(entity, bg);
    world.insert(
        entity,
        Border {
            color: border,
            width: 1.0,
        },
    );
}

fn format_shot_badge(cutscene: &Cutscene, shot_index: usize) -> String {
    let count = cutscene.shots.len().max(1);
    let name = cutscene
        .shots
        .get(shot_index)
        .map(|s| s.name.as_str())
        .unwrap_or("Empty");
    format!("SHOT {}/{count} · {}", shot_index + 1, name.to_uppercase())
}

fn summarize_nearby_cues(cutscene: &Cutscene, current_frame: f64) -> String {
    let f = current_frame.round().max(0.0) as u64;
    let mut lines = Vec::new();
    for a in cutscene.audio.cues() {
        if a.trigger_frame <= f {
            lines.push(format!(
                "F{:02} AUD [{:?}] {}",
                a.trigger_frame, a.channel, a.id
            ));
        }
    }
    for e in cutscene.events.cues() {
        if e.trigger_frame <= f {
            lines.push(format!("F{:02} EVT {}", e.trigger_frame, e.name));
        }
    }
    if lines.is_empty() {
        return "No cues triggered yet at this frame.".to_string();
    }
    lines.sort();
    if lines.len() > 4 {
        let start = lines.len() - 4;
        lines[start..].join("\n")
    } else {
        lines.join("\n")
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars <= 2 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

// =============================================================================
// BUILT-IN MULTI-SHOT ANIME DEMO CUTSCENE ("ASTRAL ECLIPSE")
// =============================================================================

/// Build a rich 3-shot, 72-frame (`3.0s @ 24fps`) anime studio demo cutscene
/// showcasing parallax moonlit skylines, an articulated hero rig with 2-bone IK
/// katana arm, Verlet spring-bone crimson scarf, lip-synced anime face, sakuga
/// slash/smear/speedlines, hit-stop freeze, impact flash, GPU post-FX/VFX
/// tracks, subtitles, and audio/event cues.
///
/// Global frame `38` lands mid-lunge in Shot 2 (`"Sakuga Lunge"`, local frame
/// `16`) with active slash ribbon, smear arc, speedlines, dialogue lip-sync,
/// billowing spring scarf, and dramatic IK pose.
pub fn build_demo_cutscene() -> Cutscene {
    let sub1 = SubtitleCue::new("The midnight shrine is waking up...", 2, 20)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Normal)
        .with_reveal_frames(10);
    let sub2 = SubtitleCue::new("Sever the astral eclipse!", 26, 46)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Dramatic)
        .with_reveal_frames(6);
    let sub3 = SubtitleCue::new("ASTRAL ECLIPSE", 54, 71)
        .with_speaker("RNDR ANIMATION STUDIO")
        .with_emphasis(SubtitleEmphasis::TitleCard);

    let mut lip_sync = LipSyncTrack::from_subtitle(&sub1, FrameRate::FPS_24, Cadence::OnTwos);
    for key in LipSyncTrack::from_subtitle(&sub2, FrameRate::FPS_24, Cadence::OnTwos).keys() {
        lip_sync.push(key.frame, key.viseme);
    }

    // -------------------------------------------------------------------------
    // Shot 1: "Moonlit Approach" (frames 0..22, 22f)
    // -------------------------------------------------------------------------
    let shot1_rig = build_hero_rig(
        HeroShotMode::Approach,
        lip_sync.clone(),
        BlinkTrack::new(48, 0xA01_0001)
            .with_brow_key(0, BrowMood::Neutral)
            .with_brow_key(14, BrowMood::Fierce),
    );
    let shot1 = Shot::new("Moonlit Approach", 22)
        .with_background(demo::SHOT1_BG)
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(620.0, 360.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(650.0, 345.0)).with_zoom(1.12),
            ease_power: 2.0,
        })
        .with_layer(build_moonlit_sky_layer(false))
        .with_layer(build_far_shrine_layer())
        .with_layer(build_mid_skyline_layer())
        .with_rig_layer(shot1_rig)
        .with_layer(build_foreground_embers_layer(0))
        .with_transition_in(ShotTransition::fade_black(6))
        .with_transition_out(ShotTransition::WhipPan {
            angle_rad: -0.18,
            duration_frames: 6,
            streak_rgba: [0.30, 0.85, 1.0, 0.92],
        })
        .with_post_fx(
            AnimePostTrack::new()
                .with_key(0.0, AnimePostParams::CINEMA_BLOOM, Curve::Linear)
                .with_key(
                    21.0,
                    AnimePostParams::CINEMA_BLOOM.with_bloom(0.60, 0.72),
                    Curve::Linear,
                ),
        )
        .with_vfx(
            AnimeVfxTrack::new()
                .with_key(0.0, AnimeVfxParams::NONE, Curve::Linear)
                .with_key(
                    10.0,
                    AnimeVfxParams::KI_CHARGE.with_center([0.48, 0.56]),
                    Curve::EASE_OUT_EXPO,
                ),
        );

    // -------------------------------------------------------------------------
    // Shot 2: "Sakuga Lunge" (frames 22..48, 26f) — Frame 38 = Local 16!
    // -------------------------------------------------------------------------
    let shot2_rig = build_hero_rig(
        HeroShotMode::Lunge,
        lip_sync.clone(),
        BlinkTrack::new(96, 0xA01_0002)
            .with_eye_override(22, 48, EyeState::Glare)
            .with_brow_key(22, BrowMood::Fierce),
    );
    let mut speed_lines = SpeedLines::radial(Vec2::new(710.0, 330.0), 210.0, 820.0);
    speed_lines.count = 52;
    speed_lines.color = demo::SPEEDLINE_PRIMARY;
    speed_lines.accent_color = Some(demo::SPEEDLINE_ACCENT);
    speed_lines.opacity = 0.78;

    let slash = SlashRibbon {
        center: Vec2::new(670.0, 330.0),
        radius_x: 270.0,
        radius_y: 165.0,
        rotation: -0.26,
        start_angle: -2.25,
        end_angle: 0.78,
        max_width: 68.0,
        core_color: demo::SLASH_CORE,
        edge_color: demo::SLASH_EDGE,
        segments: 28,
    };

    let smear = SmearArc {
        center: Vec2::new(655.0, 338.0),
        inner_radius: demo::SMEAR_INNER_RADIUS,
        outer_radius: demo::SMEAR_OUTER_RADIUS,
        start_angle: -1.75,
        end_angle: 0.35,
        bands: demo::SMEAR_BANDS.to_vec(),
        ink_edges: Some(InkOutline::new(demo::SMEAR_INK, 2.5)),
        segments: 18,
    };

    let shot2 = Shot::new("Sakuga Lunge", 26)
        .with_background(demo::SHOT2_BG)
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(610.0, 355.0))
                .with_zoom(1.08)
                .with_roll(-0.04),
            to: CameraPose::at(Vec2::new(695.0, 335.0))
                .with_zoom(1.22)
                .with_roll(-0.09),
            ease_power: 2.0,
        })
        .with_layer(build_moonlit_sky_layer(true))
        .with_layer(build_far_shrine_layer())
        .with_layer(build_mid_skyline_layer())
        .with_rig_layer(shot2_rig)
        .with_smear(SmearClip::new(11.0, 19.0, smear))
        .with_slash(SlashClip::new(10.0, 22.0, slash))
        .with_speed_lines(SpeedLineClip::new(8.0, 25.0, speed_lines))
        .with_hit_stop(HitStop::new(18, 3).with_micro_jitter(4.5))
        .with_shake(ShakeImpulse::new(18.0, 0.85))
        .with_impact(ImpactClip::new(
            19,
            2,
            ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(720.0, 325.0)),
        ))
        .with_transition_in(ShotTransition::WhipPan {
            angle_rad: -0.18,
            duration_frames: 4,
            streak_rgba: [0.30, 0.85, 1.0, 0.88],
        })
        .with_transition_out(ShotTransition::SlashCut {
            angle_rad: -0.42,
            duration_frames: 6,
            glow_rgba: [0.22, 0.86, 1.0, 0.96],
            slash_width: 11.0,
        })
        .with_post_fx(
            AnimePostTrack::new()
                .with_key(0.0, AnimePostParams::CINEMA_BLOOM, Curve::Linear)
                .with_key(12.0, AnimePostParams::SAKUGA_ACTION, Curve::ANIME_SNAP)
                .with_key(
                    19.0,
                    AnimePostParams::IMPACT_SHOCKWAVE,
                    Curve::EASE_OUT_EXPO,
                ),
        )
        .with_vfx(
            AnimeVfxTrack::new()
                .with_key(
                    0.0,
                    AnimeVfxParams::KI_CHARGE.with_center([0.52, 0.50]),
                    Curve::Linear,
                )
                .with_key(
                    12.0,
                    AnimeVfxParams::ENERGY_BEAM.with_center([0.56, 0.46]),
                    Curve::ANIME_SNAP,
                )
                .with_key(
                    19.0,
                    AnimeVfxParams::SHOCKWAVE_BURST.with_center([0.58, 0.46]),
                    Curve::EASE_OUT_EXPO,
                ),
        );

    // -------------------------------------------------------------------------
    // Shot 3: "Eclipse Aftermath" (frames 48..72, 24f)
    // -------------------------------------------------------------------------
    let shot3_rig = build_hero_rig(
        HeroShotMode::Aftermath,
        lip_sync,
        BlinkTrack::new(36, 0xA01_0003).with_brow_key(48, BrowMood::Smirk),
    );
    let shot3 = Shot::new("Eclipse Aftermath", 24)
        .with_background(demo::SHOT3_BG)
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(660.0, 345.0)).with_zoom(1.16),
            to: CameraPose::at(Vec2::new(640.0, 360.0)).with_zoom(1.0),
            ease_power: 2.0,
        })
        .with_layer(build_moonlit_sky_layer(false))
        .with_layer(build_far_shrine_layer())
        .with_layer(build_mid_skyline_layer())
        .with_rig_layer(shot3_rig)
        .with_layer(build_foreground_embers_layer(48))
        .with_transition_in(ShotTransition::flash_white(6))
        .with_transition_out(ShotTransition::fade_black(6))
        .with_post_fx(AnimePostTrack::constant(AnimePostParams::CINEMA_BLOOM));

    Cutscene::new("Astral Eclipse — Studio Demo")
        .with_frame_rate(FrameRate::FPS_24)
        .with_stage_size(Vec2::new(1280.0, 720.0))
        .with_letterbox(Letterbox::CINEMASCOPE)
        .with_loop_mode(LoopMode::Loop)
        .add_shot(shot1)
        .add_shot(shot2)
        .add_shot(shot3)
        .add_subtitle(sub1)
        .add_subtitle(sub2)
        .add_subtitle(sub3)
        .add_audio(AudioCue::new("night_shrine_bgm", AudioChannel::Bgm, 0))
        .add_audio(AudioCue::new("aoi_line_01", AudioChannel::Voice, 4))
        .add_audio(AudioCue::new("whip_pan_whoosh", AudioChannel::Sfx, 22))
        .add_audio(AudioCue::new("aoi_shout_02", AudioChannel::Voice, 26))
        .add_audio(AudioCue::new("katana_slash", AudioChannel::Sfx, 33))
        .add_audio(AudioCue::new("impact_boom", AudioChannel::Sfx, 40))
        .add_audio(AudioCue::new("aftermath_chime", AudioChannel::Ambience, 48))
        .add_event(EventCue::new("shot_lunge_begin", 22))
        .add_event(EventCue::new("slash_apex", 38).with_payload("sakuga_peak"))
        .add_event(EventCue::new("hit_stop_freeze", 40))
        .add_event(EventCue::new("flash_resolve", 48))
}

#[derive(Clone, Copy)]
enum HeroShotMode {
    Approach,
    Lunge,
    Aftermath,
}

fn build_moonlit_sky_layer(crimson_mood: bool) -> LayerAnimation {
    let sky_top = if crimson_mood {
        demo::SKY_CRIMSON_TOP
    } else {
        demo::SKY_NIGHT_TOP
    };
    let sky_bot = if crimson_mood {
        demo::SKY_CRIMSON_BOTTOM
    } else {
        demo::SKY_NIGHT_BOTTOM
    };
    let moon_color = if crimson_mood {
        demo::MOON_CRIMSON
    } else {
        demo::MOON_NIGHT
    };
    let halo_color = if crimson_mood {
        demo::MOON_HALO_CRIMSON
    } else {
        demo::MOON_HALO_NIGHT
    };

    let mut cel = CelFrame::new().with_shape(
        CelShape::new(Path::polygon(&[
            [0.0, 0.0],
            [1280.0, 0.0],
            [1280.0, 720.0],
            [0.0, 720.0],
        ]))
        .with_gradient(CelPaint::linear(
            Vec2::new(640.0, 0.0),
            Vec2::new(640.0, 720.0),
            vec![
                GradientStop::new(0.0, sky_top),
                GradientStop::new(1.0, sky_bot),
            ],
        )),
    );

    // Moon radial glow halo.
    cel.push_shape(
        CelShape::new(Path::ellipse([960.0, 200.0], [230.0, 230.0])).with_gradient(
            CelPaint::radial(
                Vec2::new(960.0, 200.0),
                230.0,
                vec![
                    GradientStop::new(0.0, halo_color),
                    GradientStop::new(0.55, halo_color.with_alpha(0.12)),
                    GradientStop::new(1.0, Color::TRANSPARENT),
                ],
            ),
        ),
    );
    // Crisp anime full moon disc.
    cel.push_shape(
        CelShape::new(Path::ellipse([960.0, 200.0], [92.0, 92.0]))
            .with_fill(moon_color)
            .with_outline(InkOutline::new(demo::MOON_OUTLINE, 2.0)),
    );

    // Deterministic starfield.
    for i in 0..34u64 {
        let sx = 60.0 + hash_unit(0x57A8_0001, i * 3) * 1160.0;
        let sy = 40.0 + hash_unit(0x57A8_0001, i * 3 + 1) * 320.0;
        let r = 1.4 + hash_unit(0x57A8_0001, i * 3 + 2) * 2.2;
        cel.push_shape(CelShape::new(Path::ellipse([sx, sy], [r, r])).with_fill(demo::STAR_FILL));
    }

    LayerAnimation::new("sky_moon")
        .with_depth(ParallaxDepth::SKY)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-30)
}

fn build_far_shrine_layer() -> LayerAnimation {
    let mut cel = CelFrame::new();
    // Distant mountain range silhouette.
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [-120.0, 720.0],
            [-120.0, 490.0],
            [180.0, 370.0],
            [420.0, 460.0],
            [680.0, 340.0],
            [940.0, 440.0],
            [1180.0, 360.0],
            [1400.0, 470.0],
            [1400.0, 720.0],
        ]))
        .with_fill(demo::MOUNTAIN_FILL)
        .with_outline(InkOutline::new(demo::MOUNTAIN_OUTLINE, 2.0)),
    );

    // Iconic silhouette torii gate on the ridge.
    let torii_color = demo::TORII_FILL;
    let torii_ink = InkOutline::new(demo::TORII_INK, 2.0);
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [860.0, 298.0],
            [1055.0, 298.0],
            [1044.0, 316.0],
            [871.0, 316.0],
        ]))
        .with_fill(torii_color)
        .with_outline(torii_ink),
    );
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [886.0, 332.0],
            [1029.0, 332.0],
            [1029.0, 344.0],
            [886.0, 344.0],
        ]))
        .with_fill(torii_color)
        .with_outline(torii_ink),
    );
    for px in [904.0_f32, 998.0_f32] {
        cel.push_shape(
            CelShape::new(Path::polygon(&[
                [px, 314.0],
                [px + 14.0, 314.0],
                [px + 16.0, 445.0],
                [px - 2.0, 445.0],
            ]))
            .with_fill(torii_color)
            .with_outline(torii_ink),
        );
    }

    LayerAnimation::new("far_shrine")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-20)
}

fn build_mid_skyline_layer() -> LayerAnimation {
    let mut cel = CelFrame::new();
    let buildings: [(f32, f32, f32); 9] = [
        (-80.0, 170.0, 450.0),
        (100.0, 140.0, 410.0),
        (255.0, 120.0, 480.0),
        (395.0, 150.0, 430.0),
        (560.0, 110.0, 505.0),
        (705.0, 165.0, 445.0),
        (895.0, 130.0, 490.0),
        (1045.0, 155.0, 425.0),
        (1210.0, 160.0, 465.0),
    ];

    for (idx, (bx, bw, top_y)) in buildings.into_iter().enumerate() {
        cel.push_shape(
            CelShape::new(Path::polygon(&[
                [bx, top_y],
                [bx + bw, top_y],
                [bx + bw, 720.0],
                [bx, 720.0],
            ]))
            .with_fill(demo::BUILDING_FILL)
            .with_outline(InkOutline::new(demo::BUILDING_OUTLINE, 2.0)),
        );
        // Glowing cyberpunk rooftop window accents.
        let glow = if idx.is_multiple_of(2) {
            demo::WINDOW_GLOW_CYAN
        } else {
            demo::WINDOW_GLOW_AMBER
        };
        cel.push_shape(
            CelShape::new(Path::polygon(&[
                [bx + 14.0, top_y + 18.0],
                [bx + bw - 14.0, top_y + 18.0],
                [bx + bw - 14.0, top_y + 24.0],
                [bx + 14.0, top_y + 24.0],
            ]))
            .with_fill(glow),
        );
    }

    // Rooftop battle platform floor.
    cel.push_shape(
        CelShape::new(Path::polygon(&[
            [-120.0, 565.0],
            [1400.0, 565.0],
            [1400.0, 740.0],
            [-120.0, 740.0],
        ]))
        .with_fill(demo::ROOFTOP_FILL)
        .with_outline(InkOutline::new(demo::ROOFTOP_OUTLINE, 3.0)),
    );

    LayerAnimation::new("mid_skyline")
        .with_depth(ParallaxDepth::MID_BG)
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![cel])
        .with_z_order(-10)
}

fn build_foreground_embers_layer(seed_offset: u64) -> LayerAnimation {
    let mut cels = Vec::with_capacity(4);
    for step in 0..4u64 {
        let mut cel = CelFrame::new();
        for i in 0..14u64 {
            let k = seed_offset + i * 7;
            let x = (hash_unit(0xE1BE_0001, k) * 1280.0 + step as f32 * 26.0) % 1280.0;
            let y = 120.0 + hash_unit(0xE1BE_0001, k + 1) * 480.0 - step as f32 * 14.0;
            let r = 2.5 + hash_unit(0xE1BE_0001, k + 2) * 4.0;
            let color = if i.is_multiple_of(3) {
                demo::EMBER_CRIMSON
            } else {
                demo::EMBER_CYAN
            };
            cel.push_shape(CelShape::new(Path::ellipse([x, y], [r * 1.4, r])).with_fill(color));
        }
        cels.push(cel);
    }

    LayerAnimation::new("fg_embers")
        .with_depth(ParallaxDepth::FOREGROUND)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Loop)
        .with_cels(cels)
        .with_z_order(25)
}

fn build_hero_rig(mode: HeroShotMode, lip_sync: LipSyncTrack, blinks: BlinkTrack) -> RigLayer {
    let mut skel = Skeleton2d::new();
    let root = skel.add_bone(
        BoneDef::new("root", None, 40.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(0.0, 0.0)).with_rotation(-FRAC_PI_2)),
    );
    let torso = skel.add_bone(
        BoneDef::new("torso", Some(root), 92.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(28.0, 0.0))),
    );
    let head = skel.add_bone(
        BoneDef::new("head", Some(torso), 62.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(92.0, 0.0))),
    );

    // Right katana arm (driven by AnimatedTwoBoneIk).
    let upper_arm = skel.add_bone(
        BoneDef::new("upper_arm", Some(torso), 68.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(78.0, 18.0)).with_rotation(0.75)),
    );
    let forearm = skel.add_bone(
        BoneDef::new("forearm", Some(upper_arm), 64.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(68.0, 0.0)).with_rotation(0.45)),
    );

    // Back arm for dynamic anime silhouette balance.
    let back_arm = skel.add_bone(
        BoneDef::new("back_arm", Some(torso), 74.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(78.0, -16.0)).with_rotation(-2.1)),
    );

    // Grounded legs.
    let front_leg = skel.add_bone(
        BoneDef::new("front_leg", Some(root), 108.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(8.0, 14.0)).with_rotation(2.75)),
    );
    let back_leg = skel.add_bone(
        BoneDef::new("back_leg", Some(root), 108.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(8.0, -14.0)).with_rotation(-2.65)),
    );

    // 4-bone Verlet spring-bone flowing crimson scarf attached to the neck.
    let scarf0 = skel.add_bone(
        BoneDef::new("scarf_0", Some(torso), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(84.0, -12.0)).with_rotation(-2.55)),
    );
    let scarf1 = skel.add_bone(
        BoneDef::new("scarf_1", Some(scarf0), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 0.0)).with_rotation(0.12)),
    );
    let scarf2 = skel.add_bone(
        BoneDef::new("scarf_2", Some(scarf1), 46.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 0.0)).with_rotation(0.14)),
    );
    let scarf3 = skel.add_bone(
        BoneDef::new("scarf_3", Some(scarf2), 42.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(46.0, 0.0)).with_rotation(0.10)),
    );

    let scarf_bones = vec![scarf0, scarf1, scarf2, scarf3];
    let scarf_mesh = DeformMesh::ribbon_strip(
        &scarf_bones,
        &skel,
        &[16.0, 14.0, 11.0, 7.0, 3.0],
        &demo::SCARF_BANDS,
        3,
    );
    let scarf_cel = MeshCel::new(scarf_mesh)
        .with_outline(InkOutline::new(demo::SCARF_INK, 2.5))
        .with_z_order(-4);

    let ink = InkOutline::new(demo::HERO_INK, 3.0);

    // Rigid cutout cel slots attached to skeleton bones.
    let leg_cel = CelFrame::new().with_shape(
        CelShape::new(Path::polygon(&[
            [0.0, -13.0],
            [106.0, -9.0],
            [112.0, 8.0],
            [0.0, 13.0],
        ]))
        .with_fill(demo::HERO_LEG_FILL)
        .with_outline(ink),
    );
    let torso_cel = CelFrame::new()
        .with_shape(
            CelShape::new(Path::polygon(&[
                [-12.0, -24.0],
                [92.0, -30.0],
                [92.0, 30.0],
                [-12.0, 24.0],
            ]))
            .with_fill(demo::HERO_TORSO_FILL)
            .with_cel_shadow(
                Path::polygon(&[[-12.0, -24.0], [92.0, -30.0], [92.0, 2.0], [-12.0, 6.0]]),
                demo::HERO_TORSO_SHADOW,
            )
            .with_rim_highlight(
                Path::polygon(&[[-10.0, 18.0], [90.0, 22.0], [90.0, 30.0], [-10.0, 24.0]]),
                demo::HERO_TORSO_RIM,
            )
            .with_outline(ink),
        )
        .with_shape(
            // Crimson sash belt.
            CelShape::new(Path::polygon(&[
                [0.0, -25.0],
                [22.0, -26.0],
                [22.0, 26.0],
                [0.0, 25.0],
            ]))
            .with_fill(demo::HERO_SASH_FILL)
            .with_outline(ink),
        );

    let arm_cel = CelFrame::new().with_shape(
        CelShape::new(Path::polygon(&[
            [-4.0, -11.0],
            [68.0, -8.0],
            [68.0, 8.0],
            [-4.0, 11.0],
        ]))
        .with_fill(demo::HERO_ARM_FILL)
        .with_outline(ink),
    );

    // Forearm + glowing astral katana blade.
    let katana_cel = CelFrame::new()
        .with_shape(
            CelShape::new(Path::polygon(&[
                [-4.0, -9.0],
                [64.0, -7.0],
                [64.0, 7.0],
                [-4.0, 9.0],
            ]))
            .with_fill(demo::HERO_FOREARM_FILL)
            .with_outline(ink),
        )
        .with_shape(
            // Katana guard (tsuba).
            CelShape::new(Path::polygon(&[
                [60.0, -16.0],
                [68.0, -16.0],
                [68.0, 16.0],
                [60.0, 16.0],
            ]))
            .with_fill(demo::KATANA_GUARD_FILL)
            .with_outline(ink),
        )
        .with_shape(
            // Luminous cyan-white katana blade.
            CelShape::new(Path::polygon(&[
                [68.0, -6.0],
                [248.0, -2.5],
                [264.0, 3.0],
                [68.0, 6.0],
            ]))
            .with_gradient(CelPaint::linear(
                Vec2::new(68.0, 0.0),
                Vec2::new(264.0, 0.0),
                vec![
                    GradientStop::new(0.0, demo::KATANA_BLADE_BASE),
                    GradientStop::new(0.55, demo::KATANA_BLADE_MID),
                    GradientStop::new(1.0, demo::KATANA_BLADE_TIP),
                ],
            ))
            .with_outline(InkOutline::new(demo::KATANA_BLADE_OUTLINE, 2.2)),
        );

    // Stylized anime head + dark spiky hair crown.
    let head_cel = CelFrame::new()
        .with_shape(
            CelShape::new(Path::ellipse([28.0, 0.0], [34.0, 32.0]))
                .with_fill(demo::HERO_SKIN_FILL)
                .with_outline(ink),
        )
        .with_shape(
            CelShape::new(Path::polygon(&[
                [18.0, -34.0],
                [62.0, -30.0],
                [76.0, -12.0],
                [64.0, 14.0],
                [74.0, 26.0],
                [46.0, 36.0],
                [10.0, 32.0],
                [38.0, 18.0],
                [46.0, -2.0],
                [34.0, -22.0],
            ]))
            .with_fill(demo::HERO_HAIR_FILL)
            .with_rim_highlight(
                Path::polygon(&[[44.0, -26.0], [62.0, -22.0], [58.0, 16.0], [46.0, 12.0]]),
                demo::HERO_HAIR_RIM,
            )
            .with_outline(ink),
        );

    let face_style = AnimeFaceStyle {
        eye_color: demo::HERO_EYE_COLOR,
        iris_highlight: demo::HERO_IRIS_HIGHLIGHT,
        eye_spacing: 24.0,
        eye_size: Vec2::new(11.0, 13.0),
        mouth_offset: Vec2::new(0.0, 16.0),
        mouth_scale: 0.62,
        ..AnimeFaceStyle::default()
    };
    let face = FaceAttachment::new(head, AnimeFaceRig::new(face_style))
        .with_offset(Transform2d::from_position(Vec2::new(26.0, 6.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(lip_sync)
        .with_blinks(blinks)
        .with_z_order(12);

    // Poses, IK targets, stage transform, and wind tuned per shot.
    let (poses, ik_track, xform_track, wind_track) = match mode {
        HeroShotMode::Approach => {
            let p0 = skel.rest_pose();
            let mut p1 = skel.rest_pose();
            set_rot(&mut p1, torso, 0.08);
            set_rot(&mut p1, head, -0.05);
            set_rot(&mut p1, back_arm, -2.35);

            let poses = PoseTrack::new()
                .with_cadence(Cadence::OnTwos)
                .with_key(0.0, p0.clone(), Curve::EASE_IN_OUT_CUBIC)
                .with_key(11.0, p1, Curve::EASE_IN_OUT_CUBIC)
                .with_key(21.0, p0, Curve::Linear);
            let ik = KeyTrack::new()
                .with_key(0.0, Vec2::new(98.0, -78.0), Curve::EASE_IN_OUT_CUBIC)
                .with_key(21.0, Vec2::new(116.0, -108.0), Curve::Linear);
            let xform = KeyTrack::new()
                .with_key(
                    0.0,
                    Transform2d::from_position(Vec2::new(500.0, 468.0)),
                    Curve::EASE_IN_OUT_CUBIC,
                )
                .with_key(
                    21.0,
                    Transform2d::from_position(Vec2::new(565.0, 462.0)),
                    Curve::Linear,
                );
            let wind = KeyTrack::new()
                .with_key(0.0, Vec2::new(-380.0, -30.0), Curve::Linear)
                .with_key(21.0, Vec2::new(-640.0, -80.0), Curve::Linear);
            (poses, ik, xform, wind)
        }
        HeroShotMode::Lunge => {
            let mut crouch = skel.rest_pose();
            set_rot(&mut crouch, root, -FRAC_PI_2 + 0.24);
            set_rot(&mut crouch, torso, 0.22);
            set_rot(&mut crouch, head, -0.26);
            set_rot(&mut crouch, front_leg, 2.35);
            set_rot(&mut crouch, back_leg, -2.25);

            let mut strike = skel.rest_pose();
            set_rot(&mut strike, root, -FRAC_PI_2 + 0.36);
            set_rot(&mut strike, torso, 0.28);
            set_rot(&mut strike, head, -0.34);
            set_rot(&mut strike, back_arm, -2.75);
            set_rot(&mut strike, front_leg, 2.18);
            set_rot(&mut strike, back_leg, -2.05);

            let mut follow = skel.rest_pose();
            set_rot(&mut follow, root, -FRAC_PI_2 + 0.16);
            set_rot(&mut follow, torso, 0.12);
            set_rot(&mut follow, head, -0.14);

            let poses = PoseTrack::new()
                .with_cadence(Cadence::OnTwos)
                .with_key(0.0, crouch, Curve::ANTICIPATION)
                .with_key(12.0, strike.clone(), Curve::ANIME_SNAP)
                .with_key(18.0, strike, Curve::OVERSHOOT)
                .with_key(25.0, follow, Curve::Linear);

            let ik = KeyTrack::new()
                .with_key(0.0, Vec2::new(40.0, -150.0), Curve::ANTICIPATION)
                .with_key(10.0, Vec2::new(128.0, -142.0), Curve::ANIME_SNAP)
                .with_key(16.0, Vec2::new(146.0, -76.0), Curve::EASE_OUT_EXPO)
                .with_key(25.0, Vec2::new(122.0, -48.0), Curve::Linear);

            let xform = KeyTrack::new()
                .with_key(
                    0.0,
                    Transform2d::from_position(Vec2::new(440.0, 475.0)),
                    Curve::ANTICIPATION,
                )
                .with_key(
                    12.0,
                    Transform2d::from_position(Vec2::new(560.0, 445.0)),
                    Curve::ANIME_SNAP,
                )
                .with_key(
                    16.0,
                    Transform2d::from_position(Vec2::new(628.0, 434.0)),
                    Curve::EASE_OUT_EXPO,
                )
                .with_key(
                    25.0,
                    Transform2d::from_position(Vec2::new(685.0, 458.0)),
                    Curve::Linear,
                );

            let wind = KeyTrack::new()
                .with_key(0.0, Vec2::new(-520.0, -40.0), Curve::Linear)
                .with_key(14.0, Vec2::new(-1250.0, -180.0), Curve::ANIME_SNAP)
                .with_key(25.0, Vec2::new(-640.0, -60.0), Curve::Linear);
            (poses, ik, xform, wind)
        }
        HeroShotMode::Aftermath => {
            let mut calm = skel.rest_pose();
            set_rot(&mut calm, torso, -0.04);
            set_rot(&mut calm, head, 0.04);
            set_rot(&mut calm, back_arm, -2.0);
            let mut settle = skel.rest_pose();
            set_rot(&mut settle, torso, 0.02);

            let poses = PoseTrack::new()
                .with_cadence(Cadence::OnThrees)
                .with_key(0.0, calm, Curve::EASE_IN_OUT_CUBIC)
                .with_key(23.0, settle, Curve::Linear);
            let ik = KeyTrack::new()
                .with_key(0.0, Vec2::new(112.0, -42.0), Curve::EASE_IN_OUT_CUBIC)
                .with_key(23.0, Vec2::new(104.0, -56.0), Curve::Linear);
            let xform = KeyTrack::new()
                .with_key(
                    0.0,
                    Transform2d::from_position(Vec2::new(650.0, 466.0)),
                    Curve::EASE_IN_OUT_CUBIC,
                )
                .with_key(
                    23.0,
                    Transform2d::from_position(Vec2::new(640.0, 468.0)),
                    Curve::Linear,
                );
            let wind = KeyTrack::new()
                .with_key(0.0, Vec2::new(-460.0, -50.0), Curve::Linear)
                .with_key(23.0, Vec2::new(-240.0, -20.0), Curve::Linear);
            (poses, ik, xform, wind)
        }
    };

    let mut scarf_cfg = SpringBoneConfig::scarf();
    scarf_cfg.max_angle_rad = PI * 0.48;

    RigLayer::new("aoi_hero_rig", skel)
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(5)
        .with_poses(poses)
        .with_two_bone_ik(
            AnimatedTwoBoneIk::new(upper_arm, forearm, ik_track)
                .with_bend(BendDirection::CounterClockwise),
        )
        .with_spring_chain(SpringBoneChain::new(
            "crimson_scarf",
            scarf_bones,
            scarf_cfg,
        ))
        .with_wind(wind_track)
        .with_mesh(scarf_cel)
        .with_slot(RigSlot::new("back_arm", back_arm, arm_cel.clone()).with_z_order(-6))
        .with_slot(RigSlot::new("back_leg", back_leg, leg_cel.clone()).with_z_order(-3))
        .with_slot(RigSlot::new("front_leg", front_leg, leg_cel).with_z_order(-1))
        .with_slot(RigSlot::new("torso", torso, torso_cel).with_z_order(0))
        .with_slot(RigSlot::new("head", head, head_cel).with_z_order(6))
        .with_slot(RigSlot::new("upper_arm", upper_arm, arm_cel).with_z_order(14))
        .with_slot(RigSlot::new("katana_arm", forearm, katana_cel).with_z_order(16))
        .with_face(face)
        .with_transform_track(xform_track)
}

fn set_rot(pose: &mut Pose2d, bone: BoneId, rotation: f32) {
    if let Some(local) = pose.get_mut(bone) {
        local.rotation = rotation;
    }
}
