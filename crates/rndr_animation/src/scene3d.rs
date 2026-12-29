//! Hybrid 2.5D/3D anime director over [`rndr_motion`] and [`rndr_character`] (`scene3d` feature).
//!
//! Bridges 3D rigged [`rndr_character::Person`] actors and [`rndr_motion::Sequencer`]
//! camera rails with `rndr_animation`'s exposure-sheet cadence, hit-stops, 2D sakuga
//! overlays, and WGSL cel-shading / VFX / post-processing passes:
//!
//! - [`CharacterCue`] and [`Character3dActor`] declaratively place 3D characters into a
//!   [`rndr_motion::Project`] with world position, Y-axis yaw, and timed animation clips.
//! - [`Shot3dBackdrop`] deterministically samples a 3D [`rndr_motion::Document`] on
//!   authentic anime cadence (default [`Cadence::OnTwos`], freezing cleanly during
//!   [`crate::HitStop`] windows) while advancing [`rndr_motion::Sequencer`] 3D cameras
//!   smoothly on [`Cadence::OnOnes`] and interpolating a [`Cel3dTrack`].
//! - [`HybridStage3d::spawn`] builds a single full-bleed compositing stack in exact
//!   hybrid paint order: 3D [`rndr_motion::Viewport`] → [`AnimeCel3dEffect`] cel/ink
//!   pass → 2D [`AnimationStage`] sakuga overlays → [`crate::AnimationGpuPlugin`] VFX
//!   and Post-FX passes on top.
//! - [`AnimationScene3dPlugin`] mounts, synchronizes, and retires the 3D viewport and
//!   cel-3D GPU effects automatically in [`Schedule::PostUpdate`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard};

use rndr_character::Person;
use rndr_core::{
    motion, set_parent, Absolute, App, Component, EffectSlot, Entity, IgnorePointer, Layout,
    Plugin, Schedule, Size, SurfaceSlot, World,
};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Document, Edit, Floor, Fog, Model, ObjectId, OrbitCamera, Project, Property, Scene3d,
    Sequencer, SharedScene, Viewport as MotionViewport, TRACK_DOF_APERTURE, TRACK_EXPOSURE,
    TRACK_FOG_DENSITY, TRACK_LIGHT_INTENSITY, TRACK_SSR_STRENGTH,
};
use rndr_render::GpuEffects;
use serde::{Deserialize, Serialize};

use crate::director::Cutscene;
use crate::fx_params::{Cel3dParams, Cel3dTrack};
use crate::gpu::cel3d::{AnimeCel3dEffect, AnimeCel3dHandle};
use crate::stage::AnimationStage;
use crate::timing::Cadence;

/// Starting slot id for [`HybridStage3d::spawn`] (`"HYB3"` in ASCII + counter),
/// disjoint from [`AnimationStage::spawn`].
const FIRST_HYBRID_SLOT: u64 = 0x4859_4233_0000_0001;

/// Deterministic XOR domain tag deriving a hybrid stage's 3D viewport [`EffectSlot`] id (`"VP3D"`).
const VIEWPORT_3D_SLOT_TAG: u64 = 0x5650_3344_0000_0000;

/// Deterministic XOR domain tag deriving a hybrid stage's cel-3D [`EffectSlot`] id (`"CEL3"`).
const CEL_3D_SLOT_TAG: u64 = 0x4345_4C33_0000_0000;

/// Small epsilon guarding integer frame flooring against nanosecond `Duration` drift.
const FRAME_FLOOR_EPS: f64 = 1.0e-6;

/// Process-wide monotonic slot allocator for hybrid 3D stages.
static NEXT_HYBRID_SLOT: AtomicU64 = AtomicU64::new(FIRST_HYBRID_SLOT);

/// A timed animation clip cue scheduled onto a [`Character3dActor`].
///
/// Built-in [`rndr_character::Person`] models provide clips such as `"Idle"`,
/// `"Walk"`, `"Run"`, `"Jump"`, `"Punch"`, `"Kick"`, `"Spin"`, `"Slash"`,
/// `"Slam"`, `"Block"`, `"Hurt"`, and `"Cheer"`. Clip matching during
/// [`Character3dActor::spawn_into`] is ASCII case-insensitive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterCue {
    /// Name of the animation clip to trigger on the actor's [`Model`].
    pub clip_name: String,
    /// Timeline frame inside the [`Project`] at which the clip begins.
    pub start_frame: u32,
    /// Whether the clip loops until the document's last frame (or next cue).
    pub repeat: bool,
}

impl CharacterCue {
    /// Construct a new animation cue scheduling `clip_name` at `start_frame`.
    pub fn new(clip_name: impl Into<String>, start_frame: u32, repeat: bool) -> Self {
        Self {
            clip_name: clip_name.into(),
            start_frame,
            repeat,
        }
    }
}

/// Backing 3D asset source for a [`Character3dActor`].
#[derive(Clone, Debug)]
pub enum Character3dSource {
    /// Procedural [`Person`] compiled to `.glb` and parsed via [`Model::read`] on spawn.
    Person(Box<Person>),
    /// Pre-parsed shared [`Model`] ready for immediate instancing.
    Model(Arc<Model>),
}

/// Declarative 3D character actor placed into a [`rndr_motion::Project`].
///
/// Encapsulates either a procedural [`rndr_character::Person`] or a pre-loaded
/// `Arc<`[`Model`]`>`, its world-space floor placement, Y-axis facing angle, and
/// ordered [`CharacterCue`] timeline clips.
#[derive(Clone, Debug)]
pub struct Character3dActor {
    /// Display and root-bone name assigned inside the [`Project`].
    pub name: String,
    /// World-space `[x, y, z]` floor placement of the character.
    pub position: [f32; 3],
    /// Rotation around the Y axis in radians (`0.0` faces the model's default `+Z` forward).
    pub yaw_rad: f32,
    /// Ordered animation clip cues applied via [`Edit::Perform`].
    pub cues: Vec<CharacterCue>,
    /// Underlying procedural [`Person`] or shared [`Model`] asset.
    pub source: Character3dSource,
}

impl Character3dActor {
    /// Create a 3D actor backed by a procedural [`rndr_character::Person`].
    pub fn from_person(name: impl Into<String>, person: Person) -> Self {
        Self {
            name: name.into(),
            position: [0.0, 0.0, 0.0],
            yaw_rad: 0.0,
            cues: Vec::new(),
            source: Character3dSource::Person(Box::new(person)),
        }
    }

    /// Create a 3D actor backed by a pre-parsed shared [`rndr_motion::Model`].
    pub fn from_model(name: impl Into<String>, model: Arc<Model>) -> Self {
        Self {
            name: name.into(),
            position: [0.0, 0.0, 0.0],
            yaw_rad: 0.0,
            cues: Vec::new(),
            source: Character3dSource::Model(model),
        }
    }

    /// Builder setting world-space `[x, y, z]` placement.
    #[inline]
    pub const fn at(mut self, position: [f32; 3]) -> Self {
        self.position = position;
        self
    }

    /// Builder setting Y-axis facing angle in radians.
    #[inline]
    pub const fn with_yaw(mut self, yaw_rad: f32) -> Self {
        self.yaw_rad = yaw_rad;
        self
    }

    /// Builder appending a [`CharacterCue`] to this actor's performance timeline.
    pub fn with_cue(mut self, cue: CharacterCue) -> Self {
        self.cues.push(cue);
        self
    }

    /// Builder appending multiple [`CharacterCue`]s in order.
    pub fn with_cues(mut self, cues: impl IntoIterator<Item = CharacterCue>) -> Self {
        self.cues.extend(cues);
        self
    }

    /// Resolve this actor's backing source into a shared [`Model`].
    ///
    /// For [`Character3dSource::Person`], builds the character via
    /// [`Person::to_glb`] and parses it through [`Model::read`].
    pub fn resolve_model(&self) -> Result<Arc<Model>, String> {
        match &self.source {
            Character3dSource::Person(person) => {
                let bytes = person.to_glb()?;
                Model::read(bytes).map(Arc::new)
            }
            Character3dSource::Model(model) => Ok(Arc::clone(model)),
        }
    }

    /// Spawn this actor into `project`, apply non-zero Y-axis yaw, and schedule
    /// every [`CharacterCue`] via [`Edit::Perform`].
    ///
    /// Returns the root bone's [`ObjectId`] on success. Clip names are matched
    /// ASCII case-insensitively against [`Model::clips`]; blank clip names are
    /// skipped silently, while unknown clip names return a descriptive error.
    pub fn spawn_into(&self, project: &mut Project) -> Result<ObjectId, String> {
        let model = self.resolve_model()?;
        let at = Vec3::from_array(self.position);
        let id = project
            .add_model(Arc::clone(&model), self.name.clone(), at)
            .map_err(|err| format!("failed to add 3D actor '{}': {err}", self.name))?;

        if self.yaw_rad.is_finite() && self.yaw_rad.abs() > 1.0e-6 {
            let mut yaw_deg = self.yaw_rad.to_degrees();
            if yaw_deg.abs() > 360.0 {
                yaw_deg = yaw_deg.rem_euclid(360.0);
            }
            project
                .edit(Edit::Set {
                    id,
                    property: Property::Rotation,
                    frame: 0,
                    value: Vec3::Y * yaw_deg,
                })
                .map_err(|err| format!("failed to orient 3D actor '{}': {err}", self.name))?;
        }

        for cue in &self.cues {
            let requested = cue.clip_name.trim();
            if requested.is_empty() {
                continue;
            }
            let clip_index = model
                .clips()
                .iter()
                .position(|clip| clip.name().eq_ignore_ascii_case(requested))
                .ok_or_else(|| {
                    let available: Vec<&str> =
                        model.clips().iter().map(rndr_motion::Clip::name).collect();
                    format!(
                        "3D actor '{}' has no animation clip matching '{}' (available: [{}])",
                        self.name,
                        requested,
                        available.join(", ")
                    )
                })?;

            if cue.start_frame > project.document().last_frame() {
                project
                    .edit(Edit::SetLastFrame(cue.start_frame))
                    .map_err(|err| {
                        format!(
                            "failed to extend timeline to frame {} for 3D actor '{}': {err}",
                            cue.start_frame, self.name
                        )
                    })?;
            }

            project
                .edit(Edit::Perform {
                    id,
                    clip: clip_index,
                    frame: cue.start_frame,
                    repeat: cue.repeat,
                })
                .map_err(|err| {
                    format!(
                        "failed to schedule clip '{}' at frame {} on 3D actor '{}': {err}",
                        requested, cue.start_frame, self.name
                    )
                })?;
        }

        Ok(id)
    }
}

/// Deterministic 3D scene backdrop for one cutscene [`crate::Shot`].
///
/// Combines a shared [`rndr_motion::Document`], an optional [`Sequencer`] driving
/// 3D camera rails and scalar lighting/atmosphere tracks, independent character
/// and camera [`Cadence`] settings, and a keyframed [`Cel3dTrack`] for the
/// GPU toon-banding + Sobel ink-outline pass.
///
/// By default, [`Self::character_cadence`] is [`Cadence::OnTwos`] (stepped
/// Spider-Verse / Guilty Gear 3D-on-2s rhythm that freezes cleanly during
/// [`crate::HitStop`] windows) while [`Self::camera_cadence`] is
/// [`Cadence::OnOnes`] for smooth 3D camera moves.
#[derive(Clone, Debug)]
pub struct Shot3dBackdrop {
    /// Shared animated 3D [`Document`] containing characters, props, lighting, and sky.
    pub document: Arc<Document>,
    /// Optional 3D [`Sequencer`] supplying rail-driven camera moves and scalar tracks.
    pub sequencer: Option<Sequencer>,
    /// Camera used when [`Self::sequencer`] is `None` or has no active shot at the sampled time.
    pub fallback_camera: OrbitCamera,
    /// Cadence applied to 3D character/object frames (defaults to [`Cadence::OnTwos`]).
    pub character_cadence: Cadence,
    /// Cadence applied to 3D sequencer camera evaluation (defaults to [`Cadence::OnOnes`]).
    pub camera_cadence: Cadence,
    /// Keyframed 3D cel/toon shading and ink-outline track (defaults to [`Cel3dParams::GUILTY_ANIME`]).
    pub cel_shading: Cel3dTrack,
    /// Starting frame offset inside [`Self::document`] (default `0.0`).
    pub frame_offset: f32,
    /// Multiplier mapping quantized cutscene frames to document frames (default `1.0`).
    pub time_scale: f32,
    /// Ground floor style rendered in the 3D scene (defaults to [`Floor::Plain`]).
    pub floor: Floor,
}

impl Shot3dBackdrop {
    /// Construct a 3D shot backdrop from a shared [`Document`] and `fallback_camera`.
    ///
    /// Defaults to [`Cadence::OnTwos`] character stepping, [`Cadence::OnOnes`]
    /// camera motion, [`Cel3dParams::GUILTY_ANIME`] shading, `frame_offset = 0.0`,
    /// `time_scale = 1.0`, and [`Floor::Plain`].
    pub fn new(document: Arc<Document>, fallback_camera: OrbitCamera) -> Self {
        Self {
            document,
            sequencer: None,
            fallback_camera,
            character_cadence: Cadence::OnTwos,
            camera_cadence: Cadence::OnOnes,
            cel_shading: Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME),
            frame_offset: 0.0,
            time_scale: 1.0,
            floor: Floor::Plain,
        }
    }

    /// Construct a 3D shot backdrop by snapshotting a [`Project`]'s current [`Document`].
    pub fn from_project(project: &Project, fallback_camera: OrbitCamera) -> Self {
        Self::new(Arc::new(project.document().clone()), fallback_camera)
    }

    /// Attach a 3D [`Sequencer`] for rail-driven camera shots and scalar tracks.
    pub fn with_sequencer(mut self, sequencer: Sequencer) -> Self {
        self.sequencer = Some(sequencer);
        self
    }

    /// Set [`Self::character_cadence`] (for example [`Cadence::OnTwos`] or [`Cadence::OnThrees`]).
    #[inline]
    pub const fn with_character_cadence(mut self, cadence: Cadence) -> Self {
        self.character_cadence = cadence;
        self
    }

    /// Set [`Self::camera_cadence`] (defaults to [`Cadence::OnOnes`] for smooth rails).
    #[inline]
    pub const fn with_camera_cadence(mut self, cadence: Cadence) -> Self {
        self.camera_cadence = cadence;
        self
    }

    /// Set the keyframed [`Cel3dTrack`] controlling 3D toon shading and Sobel ink outlines.
    pub fn with_cel_shading(mut self, cel_shading: Cel3dTrack) -> Self {
        self.cel_shading = cel_shading;
        self
    }

    /// Set [`Self::frame_offset`] inside [`Self::document`].
    #[inline]
    pub const fn with_frame_offset(mut self, frame_offset: f32) -> Self {
        self.frame_offset = frame_offset;
        self
    }

    /// Set [`Self::time_scale`] mapping cutscene frames to document frames.
    #[inline]
    pub const fn with_time_scale(mut self, time_scale: f32) -> Self {
        self.time_scale = time_scale;
        self
    }

    /// Set the [`Floor`] mode rendered beneath 3D actors.
    #[inline]
    pub const fn with_floor(mut self, floor: Floor) -> Self {
        self.floor = floor;
        self
    }

    /// Compute the cadence-quantized 3D [`Document`] frame corresponding to `effective_shot_frame`.
    pub fn quantized_character_frame(&self, effective_shot_frame: f64) -> f32 {
        let eff = if effective_shot_frame.is_finite() {
            effective_shot_frame.max(0.0)
        } else {
            0.0
        };
        let time_scale = if self.time_scale.is_finite() && self.time_scale >= 0.0 {
            self.time_scale
        } else {
            1.0
        };
        let frame_offset = if self.frame_offset.is_finite() {
            self.frame_offset
        } else {
            0.0
        };
        let stepped = self
            .character_cadence
            .quantize((eff + FRAME_FLOOR_EPS).floor() as u64) as f32;
        (stepped * time_scale + frame_offset).max(0.0)
    }

    /// Deterministically evaluate the 3D [`Scene3d`] and [`Cel3dParams`] for one frame.
    ///
    /// - `effective_shot_frame` (after hit-stops and time-remapping) is quantized
    ///   through [`Self::character_cadence`] so 3D characters animate on 2s and
    ///   freeze cleanly during [`crate::HitStop`] windows.
    /// - `raw_shot_frame` drives [`Self::sequencer`] (continuous when
    ///   [`Self::camera_cadence`] is [`Cadence::OnOnes`], quantized otherwise) and
    ///   [`Self::cel_shading`] so camera rails and cel-shading curves stay fluid.
    /// - `fps` converts `raw_shot_frame` into seconds for [`Sequencer::evaluate`].
    pub fn sample(
        &self,
        effective_shot_frame: f64,
        raw_shot_frame: f64,
        fps: f64,
    ) -> (Scene3d, Cel3dParams) {
        let (scene, cel_params, _) =
            self.sample_with_shot_name(effective_shot_frame, raw_shot_frame, fps);
        (scene, cel_params)
    }

    fn sample_with_shot_name(
        &self,
        effective_shot_frame: f64,
        raw_shot_frame: f64,
        fps: f64,
    ) -> (Scene3d, Cel3dParams, Option<String>) {
        let raw = if raw_shot_frame.is_finite() {
            raw_shot_frame.max(0.0)
        } else {
            0.0
        };
        let safe_fps = if fps.is_finite() && fps > 0.0 {
            fps
        } else {
            24.0
        };

        let char_frame = self.quantized_character_frame(effective_shot_frame);
        let mut scene = self.document.scene(char_frame, self.fallback_camera);
        scene.floor = self.floor;

        let cam_frame = match self.camera_cadence {
            Cadence::OnOnes => raw,
            cadence => cadence.quantize((raw + FRAME_FLOOR_EPS).floor() as u64) as f64,
        };
        let cam_secs = (cam_frame / safe_fps) as f32;

        let mut seq_shot_name = None;
        if let Some(ref sequencer) = self.sequencer {
            let seq_sample = sequencer.evaluate(cam_secs);
            seq_shot_name = seq_sample.shot_name;
            if let Some(mut camera) = seq_sample.camera {
                camera.fit = scene.camera.fit;
                scene.camera = camera;
            }
            if let Some(focus_distance) = seq_sample.focus_distance {
                scene.post.dof_focus_distance = focus_distance;
            }
            for (name, value) in &seq_sample.scalars {
                if !value.is_finite() {
                    continue;
                }
                match name.as_str() {
                    TRACK_EXPOSURE => scene.exposure = *value,
                    TRACK_FOG_DENSITY => {
                        scene.fog.get_or_insert_with(Fog::default).density = value.max(0.0);
                    }
                    TRACK_SSR_STRENGTH => scene.ssr_strength = value.clamp(0.0, 1.0),
                    TRACK_DOF_APERTURE => scene.post.dof_aperture = value.max(0.0),
                    TRACK_LIGHT_INTENSITY => scene.light.intensity = value.max(0.0),
                    _ => {}
                }
            }
        }

        let cel_params = self.cel_shading.sample(raw);
        (scene, cel_params, seq_shot_name)
    }
}

/// Entity handles returned by [`HybridStage3d::spawn`].
///
/// Control playback, seeking, and cue draining directly through
/// `world.get_mut::<AnimationStage>(entities.stage2d)`, and despawn the entire
/// hybrid stack with `rndr_core::despawn(world, entities.root)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HybridStageEntities {
    /// Root fill container carrying [`HybridStage3d`].
    pub root: Entity,
    /// First child hosting the 3D [`rndr_motion::Viewport`] [`EffectSlot`].
    pub viewport: Entity,
    /// Second child hosting the [`AnimeCel3dEffect`] backdrop [`EffectSlot`].
    pub cel3d: Entity,
    /// Third child hosting [`AnimationStage`] (2D sakuga overlays + GPU VFX/Post-FX children).
    pub stage2d: Entity,
}

/// Entity component binding per-shot [`Shot3dBackdrop`] scenes to a live
/// 2D [`AnimationStage`] inside a unified hybrid 2.5D/3D anime compositing stack.
///
/// Spawn with [`HybridStage3d::spawn`] and register [`AnimationScene3dPlugin`]
/// alongside [`crate::AnimationPlugin`] (and optionally [`crate::AnimationGpuPlugin`]).
///
/// Author 3D-backed shots with [`rndr_core::Color::TRANSPARENT`] as their 2D
/// [`crate::Shot::background`] so the cel-shaded 3D world shows cleanly beneath
/// 2D slash ribbons, smears, speedlines, letterbox bars, and subtitles.
pub struct HybridStage3d {
    /// Mapping from `0`-based cutscene shot index to its 3D [`Shot3dBackdrop`].
    pub backdrops: BTreeMap<usize, Shot3dBackdrop>,
    /// Child entity carrying the 3D [`rndr_motion::Viewport`] [`EffectSlot`].
    pub viewport_entity: Entity,
    /// Child entity carrying the [`AnimeCel3dEffect`] backdrop [`EffectSlot`].
    pub cel3d_entity: Entity,
    /// Child entity carrying [`AnimationStage`].
    pub stage2d_entity: Entity,
    /// [`EffectSlot::id`] registered for [`rndr_motion::Viewport`] in [`GpuEffects`].
    pub viewport_slot_id: u64,
    /// [`EffectSlot::id`] registered for [`AnimeCel3dEffect`] in [`GpuEffects`].
    pub cel3d_slot_id: u64,
}

impl Component for HybridStage3d {}

impl HybridStage3d {
    /// Spawn a full-bleed hybrid 2.5D/3D anime stage for `cutscene` and per-shot `backdrops`.
    ///
    /// Creates one root container entity carrying [`HybridStage3d`] with three
    /// ordered `Absolute::fill(0.0)` children in exact hybrid compositing order:
    /// 1. `viewport`: 3D [`rndr_motion::Viewport`] [`EffectSlot`]
    /// 2. `cel3d`: [`AnimeCel3dEffect`] backdrop [`EffectSlot`] (stylizes only the 3D pass)
    /// 3. `stage2d`: [`AnimationStage`] [`SurfaceSlot`] (paints crisp 2D sakuga overlays
    ///    and receives [`crate::AnimationGpuPlugin`]'s VFX and Post-FX slots on top)
    pub fn spawn(
        world: &mut World,
        cutscene: Arc<Cutscene>,
        backdrops: BTreeMap<usize, Shot3dBackdrop>,
    ) -> HybridStageEntities {
        let stage_slot = NEXT_HYBRID_SLOT.fetch_add(1, Ordering::Relaxed);
        let viewport_slot_id = stage_slot ^ VIEWPORT_3D_SLOT_TAG;
        let cel3d_slot_id = stage_slot ^ CEL_3D_SLOT_TAG;

        let viewport = world.spawn((
            fill_layout(),
            Absolute::fill(0.0),
            IgnorePointer,
            EffectSlot::new(viewport_slot_id),
        ));

        let cel3d = world.spawn((
            fill_layout(),
            Absolute::fill(0.0),
            IgnorePointer,
            EffectSlot::new(cel3d_slot_id).with_backdrop(),
        ));

        let stage2d = world.spawn((
            fill_layout(),
            Absolute::fill(0.0),
            SurfaceSlot { id: stage_slot },
            AnimationStage::new(stage_slot, cutscene),
        ));

        let root = world.spawn((
            fill_layout(),
            Self {
                backdrops,
                viewport_entity: viewport,
                cel3d_entity: cel3d,
                stage2d_entity: stage2d,
                viewport_slot_id,
                cel3d_slot_id,
            },
        ));

        set_parent(world, viewport, root);
        set_parent(world, cel3d, root);
        set_parent(world, stage2d, root);

        HybridStageEntities {
            root,
            viewport,
            cel3d,
            stage2d,
        }
    }

    /// Look up the [`Shot3dBackdrop`] assigned to `shot_index`, if any.
    #[inline]
    pub fn backdrop(&self, shot_index: usize) -> Option<&Shot3dBackdrop> {
        self.backdrops.get(&shot_index)
    }

    /// Mutably look up the [`Shot3dBackdrop`] assigned to `shot_index`, if any.
    #[inline]
    pub fn backdrop_mut(&mut self, shot_index: usize) -> Option<&mut Shot3dBackdrop> {
        self.backdrops.get_mut(&shot_index)
    }

    /// Insert or replace the [`Shot3dBackdrop`] for `shot_index`.
    pub fn set_backdrop(&mut self, shot_index: usize, backdrop: Shot3dBackdrop) {
        self.backdrops.insert(shot_index, backdrop);
    }
}

/// Plugin that mounts, synchronizes, and retires 3D [`rndr_motion::Viewport`]
/// and [`AnimeCel3dEffect`] GPU passes for every live [`HybridStage3d`] entity.
///
/// Runs in [`Schedule::PostUpdate`] alongside [`crate::AnimationPlugin`] and
/// [`crate::AnimationGpuPlugin`]:
/// 1. Ensures [`GpuEffects`] is present in the [`World`].
/// 2. Mounts a [`rndr_motion::Viewport`] and [`AnimeCel3dEffect`] under each
///    stage's `viewport_slot_id` and `cel3d_slot_id` on first sight (and
///    re-registers them if [`GpuEffects`] was externally cleared).
/// 3. Samples the linked [`AnimationStage`]'s active shot and updates the
///    shared [`Scene3d`] and [`Cel3dParams`] handle (switching to
///    [`Cel3dParams::OFF`] on shots without a 3D backdrop).
/// 4. Removes [`GpuEffects`] entries cleanly whenever a [`HybridStage3d`]
///    entity is despawned.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimationScene3dPlugin;

impl Plugin for AnimationScene3dPlugin {
    fn build(self, app: &mut App) {
        app.add_system(Schedule::PostUpdate, sync_hybrid_scene3d);
    }
}

/// Per-stage mounted 3D GPU handles and cut-tracking state.
struct MountedHybrid3d {
    viewport_slot_id: u64,
    cel3d_slot_id: u64,
    shared_scene: SharedScene,
    cel3d_handle: AnimeCel3dHandle,
    last_shot_index: Option<usize>,
    last_seq_shot_name: Option<String>,
}

/// Private world resource tracking active [`HybridStage3d`] GPU mounts.
#[derive(Default)]
struct MountedHybridStages {
    stages: HashMap<Entity, MountedHybrid3d>,
}

struct LiveHybridSample {
    root_entity: Entity,
    viewport_entity: Entity,
    cel3d_entity: Entity,
    viewport_slot_id: u64,
    cel3d_slot_id: u64,
    scene: Scene3d,
    cel_params: Cel3dParams,
    shot_index: Option<usize>,
    seq_shot_name: Option<String>,
    has_backdrop: bool,
    is_playing: bool,
}

fn fill_layout() -> Layout {
    Layout {
        width: Size::Fill,
        height: Size::Fill,
        min_width: 0.0,
        min_height: 0.0,
        ..Layout::column()
    }
}

fn lock_scene(shared: &SharedScene) -> MutexGuard<'_, Scene3d> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn retire_hybrid(world: &mut World, entry: MountedHybrid3d) {
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        effects.remove(entry.viewport_slot_id);
        effects.remove(entry.cel3d_slot_id);
    }
}

fn sync_hybrid_scene3d(world: &mut World) {
    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }

    let global_reduced = motion::reduced_motion(world);
    let root_entities = world.entities_with::<HybridStage3d>();
    let mut live_ids = HashSet::with_capacity(root_entities.len());
    let mut live_samples = Vec::with_capacity(root_entities.len());

    for root_entity in root_entities {
        let Some(hybrid) = world.get::<HybridStage3d>(root_entity) else {
            continue;
        };
        let viewport_entity = hybrid.viewport_entity;
        let cel3d_entity = hybrid.cel3d_entity;
        let stage2d_entity = hybrid.stage2d_entity;
        let viewport_slot_id = hybrid.viewport_slot_id;
        let cel3d_slot_id = hybrid.cel3d_slot_id;

        let stage_info = world.get::<AnimationStage>(stage2d_entity).map(|stage| {
            let reduced_motion = stage.reduced_motion_override().unwrap_or(global_reduced);
            let is_playing = stage.player().is_playing();
            let fps = stage.player().cutscene().frame_rate.fps();
            let sample = stage.player().sample(reduced_motion);
            (is_playing, fps, sample)
        });

        let (scene, cel_params, shot_index, seq_shot_name, has_backdrop, is_playing) =
            match stage_info {
                Some((is_playing, fps, Some(frame_sample))) => {
                    match hybrid.backdrops.get(&frame_sample.shot_index) {
                        Some(backdrop) => {
                            let (scene, cel_params, seq_shot_name) = backdrop
                                .sample_with_shot_name(
                                    frame_sample.effective_shot_frame,
                                    frame_sample.shot_local_frame,
                                    fps,
                                );
                            (
                                scene,
                                cel_params,
                                Some(frame_sample.shot_index),
                                seq_shot_name,
                                true,
                                is_playing,
                            )
                        }
                        None => (
                            Scene3d::default(),
                            Cel3dParams::OFF,
                            Some(frame_sample.shot_index),
                            None,
                            false,
                            is_playing,
                        ),
                    }
                }
                Some((is_playing, _, None)) => (
                    Scene3d::default(),
                    Cel3dParams::OFF,
                    None,
                    None,
                    false,
                    is_playing,
                ),
                None => (
                    Scene3d::default(),
                    Cel3dParams::OFF,
                    None,
                    None,
                    false,
                    false,
                ),
            };

        live_ids.insert(root_entity);
        live_samples.push(LiveHybridSample {
            root_entity,
            viewport_entity,
            cel3d_entity,
            viewport_slot_id,
            cel3d_slot_id,
            scene,
            cel_params,
            shot_index,
            seq_shot_name,
            has_backdrop,
            is_playing,
        });
    }

    let mut mounted = world
        .resource_mut::<MountedHybridStages>()
        .map(|m| std::mem::take(&mut m.stages))
        .unwrap_or_default();

    // Retire despawned hybrid stages cleanly from GpuEffects.
    let stale_roots: Vec<Entity> = mounted
        .keys()
        .copied()
        .filter(|entity| !live_ids.contains(entity))
        .collect();
    for stale_root in stale_roots {
        if let Some(entry) = mounted.remove(&stale_root) {
            retire_hybrid(world, entry);
        }
    }

    // Mount new hybrid stages and synchronize live Scene3d + Cel3dParams every frame.
    for mut live in live_samples {
        let needs_remount = mounted.get(&live.root_entity).is_some_and(|entry| {
            entry.viewport_slot_id != live.viewport_slot_id
                || entry.cel3d_slot_id != live.cel3d_slot_id
        });
        if needs_remount {
            if let Some(old_entry) = mounted.remove(&live.root_entity) {
                retire_hybrid(world, old_entry);
            }
        }

        let entry = mounted.entry(live.root_entity).or_insert_with(|| {
            let shared_scene = SharedScene::default();
            let cel3d_handle = AnimeCel3dHandle::new(live.cel_params);

            if let Some(effects) = world.resource_mut::<GpuEffects>() {
                effects.insert(
                    live.viewport_slot_id,
                    MotionViewport::new(Arc::clone(&shared_scene)),
                );
                effects.insert(
                    live.cel3d_slot_id,
                    AnimeCel3dEffect::new(cel3d_handle.clone()),
                );
            }

            MountedHybrid3d {
                viewport_slot_id: live.viewport_slot_id,
                cel3d_slot_id: live.cel3d_slot_id,
                shared_scene,
                cel3d_handle,
                last_shot_index: None,
                last_seq_shot_name: None,
            }
        });

        // Re-register GPU effects if GpuEffects was externally cleared/replaced.
        if let Some(effects) = world.resource_mut::<GpuEffects>() {
            if !effects.contains(entry.viewport_slot_id) {
                effects.insert(
                    entry.viewport_slot_id,
                    MotionViewport::new(Arc::clone(&entry.shared_scene)),
                );
            }
            if !effects.contains(entry.cel3d_slot_id) {
                effects.insert(
                    entry.cel3d_slot_id,
                    AnimeCel3dEffect::new(entry.cel3d_handle.clone()),
                );
            }
        }

        let shot_changed = entry.last_shot_index != live.shot_index
            || entry.last_seq_shot_name != live.seq_shot_name;
        if shot_changed && entry.last_shot_index.is_some() {
            live.scene.camera_cut = true;
        }
        entry.last_shot_index = live.shot_index;
        entry.last_seq_shot_name = live.seq_shot_name;

        *lock_scene(&entry.shared_scene) = live.scene;
        entry.cel3d_handle.set(live.cel_params);

        let viewport_animated = live.is_playing && live.has_backdrop;
        if let Some(slot) = world.get_mut::<EffectSlot>(live.viewport_entity) {
            slot.animated = viewport_animated;
        }
        let cel3d_animated = live.is_playing && live.has_backdrop && live.cel_params.is_active();
        if let Some(slot) = world.get_mut::<EffectSlot>(live.cel3d_entity) {
            slot.animated = cel3d_animated;
        }
    }

    world.insert_resource(MountedHybridStages { stages: mounted });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rndr_character::Style;
    use rndr_core::{children_of, despawn, Color, Rect, Sim, Viewport as WindowViewport};
    use rndr_motion::{CameraRail, CameraShot, CameraTarget, Ease, Object, ScalarTrack};
    use rndr_paint::{frame, Op};

    use super::*;
    use crate::director::Shot;
    use crate::gpu::AnimationGpuPlugin;
    use crate::stage::AnimationPlugin;
    use crate::timing::{apply_hit_stops, Curve, FrameRate, HitStop};

    fn moving_cube_project() -> Project {
        let mut project = Project::default();
        let hero = project
            .add(Object::cube("Hero", Color::WHITE))
            .expect("add cube");
        project
            .edit(Edit::Set {
                id: hero,
                property: Property::Position,
                frame: 0,
                value: Vec3::ZERO,
            })
            .expect("set frame 0");
        project
            .edit(Edit::AddKey(hero, Property::Position, 0))
            .expect("key frame 0");
        project
            .edit(Edit::Set {
                id: hero,
                property: Property::Position,
                frame: 20,
                value: Vec3::new(20.0, 0.0, 0.0),
            })
            .expect("set frame 20");
        project
            .edit(Edit::SetEase(hero, Property::Position, 0, Ease::Linear))
            .expect("linear ease");
        project
    }

    fn linear_camera_sequencer() -> Sequencer {
        let mut seq = Sequencer::new(2.0);
        seq.add_shot(CameraShot {
            name: "orbit_pan".to_owned(),
            start: 0.0,
            end: 1.0,
            rail: CameraRail::new(
                vec![Vec3::new(0.0, 2.0, 10.0), Vec3::new(12.0, 2.0, 10.0)],
                false,
            ),
            target: CameraTarget::Fixed(Vec3::ZERO),
            fov_start_deg: 45.0,
            fov_end_deg: 60.0,
            focus_distance: None,
            ease: Ease::Linear,
        });
        let mut exposure = ScalarTrack::new(TRACK_EXPOSURE);
        exposure.add_key(0.0, 0.0, Ease::Linear);
        exposure.add_key(1.0, 1.0, Ease::Linear);
        seq.add_scalar_track(exposure);
        seq
    }

    #[test]
    fn character3d_actor_from_person_spawns_with_yaw_and_clips() {
        let person = Person {
            style: Style::Simple,
            ..Person::default()
        };
        let actor = Character3dActor::from_person("Ren", person)
            .at([1.25, 0.0, -0.5])
            .with_yaw(std::f32::consts::FRAC_PI_2)
            .with_cue(CharacterCue::new("Slash", 0, false))
            .with_cue(CharacterCue::new("idle", 24, true))
            .with_cue(CharacterCue::new("   ", 30, false));

        let mut project = Project::default();
        let id = actor
            .spawn_into(&mut project)
            .expect("Person(Style::Simple) with Slash & Idle cues must spawn");

        let root_obj = project
            .document()
            .object(id)
            .expect("root bone object exists");
        assert_eq!(root_obj.name, "Ren");
        assert_eq!(project.document().blocks(id).len(), 2);

        let scene = project.document().scene(0.0, OrbitCamera::default());
        assert_eq!(scene.skins.len(), 1);

        // Requesting an unknown clip name returns a clear diagnostic error.
        let model = Arc::clone(project.document().model(id).expect("character model"));
        let bad_actor = Character3dActor::from_model("BadActor", model)
            .with_cue(CharacterCue::new("NotARealMove", 0, false));
        let err = bad_actor
            .spawn_into(&mut Project::default())
            .expect_err("unknown clip must fail");
        assert!(err.contains("NotARealMove"), "unexpected error: {err}");
    }

    #[test]
    fn shot3d_backdrop_quantizes_characters_on_twos_advances_camera_on_ones_and_freezes_hitstop() {
        let project = moving_cube_project();
        let cel_track = Cel3dTrack::new()
            .with_key(0.0, Cel3dParams::GUILTY_ANIME, Curve::Linear)
            .with_key(10.0, Cel3dParams::NOIR_MANGA, Curve::Linear);
        let backdrop = Shot3dBackdrop::from_project(&project, OrbitCamera::default())
            .with_sequencer(linear_camera_sequencer())
            .with_cel_shading(cel_track);

        assert_eq!(backdrop.character_cadence, Cadence::OnTwos);
        assert_eq!(backdrop.camera_cadence, Cadence::OnOnes);

        let fps = 24.0;
        let (s0, c0) = backdrop.sample(0.0, 0.0, fps);
        let (s1, c1) = backdrop.sample(1.0, 1.0, fps);
        let (s2, _c2) = backdrop.sample(2.0, 2.0, fps);
        let (s3, _c3) = backdrop.sample(3.0, 3.0, fps);

        // Character holds on 2s: frames 0 & 1 share x=0.0, frames 2 & 3 share x=2.0.
        assert!(s0.cubes[0].position.x.abs() < 1.0e-4);
        assert!(s1.cubes[0].position.x.abs() < 1.0e-4);
        assert!((s2.cubes[0].position.x - 2.0).abs() < 1.0e-4);
        assert!((s3.cubes[0].position.x - 2.0).abs() < 1.0e-4);

        // 3D sequencer camera advances smoothly on every single frame (OnOnes).
        let e0 = s0.camera.eye().x;
        let e1 = s1.camera.eye().x;
        let e2 = s2.camera.eye().x;
        let e3 = s3.camera.eye().x;
        assert!(
            e1 > e0 + 0.1,
            "expected camera advance f0->f1: {e0} -> {e1}"
        );
        assert!(
            e2 > e1 + 0.1,
            "expected camera advance f1->f2: {e1} -> {e2}"
        );
        assert!(
            e3 > e2 + 0.1,
            "expected camera advance f2->f3: {e2} -> {e3}"
        );

        // Sequencer scalar track & Cel3dTrack also interpolate smoothly on raw frames.
        assert!(s1.exposure > s0.exposure);
        assert!(c1.toon_bands < c0.toon_bands);

        // HitStop freezes effective_shot_frame at 4.0 across raw frames 4, 5, 6:
        // character stays locked at x=4.0 while the 3D camera keeps gliding!
        let stops = [HitStop::new(4, 3)];
        let hs4 = apply_hit_stops(4.0, &stops);
        let hs5 = apply_hit_stops(5.0, &stops);
        let hs6 = apply_hit_stops(6.0, &stops);
        assert!(hs4.frozen && hs5.frozen && hs6.frozen);

        let (f4, _) = backdrop.sample(hs4.effective_frame, 4.0, fps);
        let (f5, _) = backdrop.sample(hs5.effective_frame, 5.0, fps);
        let (f6, _) = backdrop.sample(hs6.effective_frame, 6.0, fps);
        assert!((f4.cubes[0].position.x - 4.0).abs() < 1.0e-4);
        assert!((f5.cubes[0].position.x - 4.0).abs() < 1.0e-4);
        assert!((f6.cubes[0].position.x - 4.0).abs() < 1.0e-4);
        assert!(f5.camera.eye().x > f4.camera.eye().x + 0.1);
        assert!(f6.camera.eye().x > f5.camera.eye().x + 0.1);
    }

    #[test]
    fn hybrid_stage_mounts_syncs_and_cleans_up_on_despawn() {
        let mut sim = Sim::new();
        sim.world()
            .insert_resource(WindowViewport::new(1280.0, 720.0));
        sim.app.add_plugin(AnimationPlugin);
        sim.app.add_plugin(AnimationGpuPlugin);
        sim.app.add_plugin(AnimationScene3dPlugin);

        let cutscene = Arc::new(
            Cutscene::new("hybrid_test")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(Shot::new("shot_3d", 6).with_background(Color::TRANSPARENT))
                .add_shot(Shot::new("shot_2d", 6).with_background(Color::rgb(0.08, 0.08, 0.12))),
        );

        let backdrop0 =
            Shot3dBackdrop::from_project(&moving_cube_project(), OrbitCamera::default())
                .with_sequencer(linear_camera_sequencer())
                .with_cel_shading(Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME));

        let mut backdrops = BTreeMap::new();
        backdrops.insert(0, backdrop0);

        let entities = HybridStage3d::spawn(sim.world(), cutscene, backdrops);
        let (viewport_slot_id, cel3d_slot_id) = {
            let hybrid = sim
                .world()
                .get::<HybridStage3d>(entities.root)
                .expect("HybridStage3d component");
            (hybrid.viewport_slot_id, hybrid.cel3d_slot_id)
        };
        let (vfx_slot_id, post_slot_id) = {
            let stage = sim
                .world()
                .get::<AnimationStage>(entities.stage2d)
                .expect("AnimationStage component");
            (stage.vfx_effect_slot_id(), stage.post_effect_slot_id())
        };

        // Children under root are in exact compositing order: viewport -> cel3d -> stage2d.
        assert_eq!(
            children_of(sim.world(), entities.root),
            vec![entities.viewport, entities.cel3d, entities.stage2d]
        );

        // Frame 0: mounts Viewport & AnimeCel3dEffect into GpuEffects and emits ordered EffectSlots.
        let f0 = frame(&mut sim.app);
        {
            let effects = sim.world().resource::<GpuEffects>().expect("GpuEffects");
            assert!(effects.contains(viewport_slot_id));
            assert!(effects.contains(cel3d_slot_id));
            assert!(effects.contains(vfx_slot_id));
            assert!(effects.contains(post_slot_id));
        }

        let expected_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        assert_eq!(
            sim.world().get::<Rect>(entities.viewport).copied(),
            Some(expected_rect)
        );
        assert_eq!(
            sim.world().get::<Rect>(entities.cel3d).copied(),
            Some(expected_rect)
        );
        assert_eq!(
            sim.world().get::<Rect>(entities.stage2d).copied(),
            Some(expected_rect)
        );

        let vp_slot = sim
            .world()
            .get::<EffectSlot>(entities.viewport)
            .copied()
            .expect("viewport EffectSlot");
        let cel_slot = sim
            .world()
            .get::<EffectSlot>(entities.cel3d)
            .copied()
            .expect("cel3d EffectSlot");
        assert!(!vp_slot.backdrop);
        assert!(vp_slot.animated);
        assert!(cel_slot.backdrop);
        assert!(cel_slot.animated);

        // Compositing draw order: 3D viewport -> cel3d backdrop -> 2D stage VFX -> Post-FX.
        let vp_draw_idx = f0
            .draws
            .iter()
            .position(
                |p| matches!(p.op, Op::EffectSlot(op) if op.id == viewport_slot_id && !op.backdrop),
            )
            .expect("viewport EffectSlotOp");
        let cel_draw_idx = f0
            .draws
            .iter()
            .position(
                |p| matches!(p.op, Op::EffectSlot(op) if op.id == cel3d_slot_id && op.backdrop),
            )
            .expect("cel3d EffectSlotOp");
        let vfx_draw_idx = f0
            .draws
            .iter()
            .position(
                |p| matches!(p.op, Op::EffectSlot(op) if op.id == vfx_slot_id && !op.backdrop),
            )
            .expect("vfx EffectSlotOp");
        let post_draw_idx = f0
            .draws
            .iter()
            .position(
                |p| matches!(p.op, Op::EffectSlot(op) if op.id == post_slot_id && op.backdrop),
            )
            .expect("post EffectSlotOp");
        assert!(vp_draw_idx < cel_draw_idx);
        assert!(cel_draw_idx < vfx_draw_idx);
        assert!(vfx_draw_idx < post_draw_idx);

        // Initial SharedScene and Cel3dParams match frame 0 of Shot 0.
        let cam_x_f0 = {
            let mounted = sim
                .world()
                .resource::<MountedHybridStages>()
                .expect("MountedHybridStages");
            let entry = mounted.stages.get(&entities.root).expect("mounted entry");
            assert_eq!(entry.cel3d_handle.get(), Cel3dParams::GUILTY_ANIME);
            let scene = lock_scene(&entry.shared_scene);
            assert!(scene.cubes[0].position.x.abs() < 1.0e-4);
            scene.camera.eye().x
        };

        // Advance 2 frames -> SharedScene steps character to x=2.0 and advances camera.
        sim.advance(Duration::from_secs_f64(2.0 / 24.0));
        let _ = frame(&mut sim.app);
        {
            let mounted = sim
                .world()
                .resource::<MountedHybridStages>()
                .expect("MountedHybridStages");
            let entry = mounted.stages.get(&entities.root).expect("mounted entry");
            let scene = lock_scene(&entry.shared_scene);
            assert!((scene.cubes[0].position.x - 2.0).abs() < 1.0e-4);
            assert!(scene.camera.eye().x > cam_x_f0 + 0.1);
        }

        // Advance 4 more frames into Shot 1 (no 3D backdrop) -> Cel3dParams switches to OFF.
        sim.advance(Duration::from_secs_f64(4.0 / 24.0));
        let _ = frame(&mut sim.app);
        {
            let mounted = sim
                .world()
                .resource::<MountedHybridStages>()
                .expect("MountedHybridStages");
            let entry = mounted.stages.get(&entities.root).expect("mounted entry");
            assert_eq!(entry.cel3d_handle.get(), Cel3dParams::OFF);
            let scene = lock_scene(&entry.shared_scene);
            assert!(scene.cubes.is_empty());
        }
        assert!(
            !sim.world()
                .get::<EffectSlot>(entities.viewport)
                .expect("viewport slot")
                .animated
        );
        assert!(
            !sim.world()
                .get::<EffectSlot>(entities.cel3d)
                .expect("cel3d slot")
                .animated
        );

        // Despawning the root cleans up child entities and removes GpuEffects entries.
        despawn(sim.world(), entities.root);
        let _ = frame(&mut sim.app);
        assert!(!sim.world().is_alive(entities.viewport));
        assert!(!sim.world().is_alive(entities.cel3d));
        assert!(!sim.world().is_alive(entities.stage2d));

        let effects = sim.world().resource::<GpuEffects>().expect("GpuEffects");
        assert!(!effects.contains(viewport_slot_id));
        assert!(!effects.contains(cel3d_slot_id));
        assert!(!effects.contains(vfx_slot_id));
        assert!(!effects.contains(post_slot_id));
    }
}
