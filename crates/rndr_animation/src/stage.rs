//! `rndr_core` component, plugin, and `rndr_paint::CanvasRegistry` integration for cutscenes.
//!
//! Spawn a cutscene into a world with [`AnimationStage::spawn`] (or attach
//! [`AnimationStage::new`] to your own [`rndr_core::SurfaceSlot`] entity) and
//! register [`AnimationPlugin`] on your [`rndr_core::App`]. Each frame,
//! [`AnimationPlugin`] advances active players deterministically in
//! [`rndr_core::Schedule::Update`] and synchronizes lightweight snapshots with
//! [`StagePainter`] instances in [`rndr_paint::CanvasRegistry`] during
//! [`rndr_core::Schedule::PostUpdate`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rndr_core::{
    frame_wake, motion, App, Component, Entity, Layout, Plugin, Rect, Schedule, Size, SurfaceSlot,
    Time, Viewport, World,
};
use rndr_paint::{Canvas, CanvasPainter, CanvasRegistry};

use crate::cue::FiredCue;
use crate::director::{Cutscene, CutscenePlayer};
use crate::fx_params::{AnimePostParams, AnimeVfxParams};

/// Starting slot id for [`AnimationStage::spawn`] (`"ANIM"` in ASCII + counter).
const FIRST_STAGE_SLOT: u64 = 0x414E_494D_0000_0001;

/// Deterministic XOR domain tag deriving a stage's procedural VFX [`rndr_core::EffectSlot`] id (`"VFX\0"`).
const VFX_SLOT_TAG: u64 = 0x5646_5800_0000_0000;

/// Deterministic XOR domain tag deriving a stage's post-FX [`rndr_core::EffectSlot`] id (`"POST"`).
const POST_SLOT_TAG: u64 = 0x504F_5354_0000_0000;

/// Process-wide monotonic slot allocator avoiding collisions with user slots.
static NEXT_STAGE_SLOT: AtomicU64 = AtomicU64::new(FIRST_STAGE_SLOT);

/// Lightweight latest-frame state shared between [`AnimationStage`] and [`StagePainter`].
#[derive(Clone, Debug)]
struct StageSnapshot {
    player: CutscenePlayer,
    reduced_motion: bool,
}

fn lock_snapshot(shared: &Arc<Mutex<StageSnapshot>>) -> MutexGuard<'_, StageSnapshot> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Entity component hosting a live [`CutscenePlayer`] mounted into a [`SurfaceSlot`].
///
/// Use [`AnimationStage::spawn`] for a full-bleed stage entity, or construct
/// with [`AnimationStage::new`] on a custom laid-out entity carrying a matching
/// [`SurfaceSlot`]. Add [`AnimationPlugin`] to step playback and manage
/// [`CanvasRegistry`] registration automatically.
pub struct AnimationStage {
    slot: u64,
    player: CutscenePlayer,
    pending_cues: Vec<FiredCue>,
    reduced_motion_override: Option<bool>,
    last_post_fx: AnimePostParams,
    last_vfx: AnimeVfxParams,
    shared: Arc<Mutex<StageSnapshot>>,
}

impl Component for AnimationStage {}

impl AnimationStage {
    /// Allocate a unique [`SurfaceSlot`] id and spawn a fill-sized stage entity
    /// playing `cutscene`.
    pub fn spawn(world: &mut World, cutscene: Arc<Cutscene>) -> Entity {
        let slot = NEXT_STAGE_SLOT.fetch_add(1, Ordering::Relaxed);
        let fill = Layout {
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        };
        world.spawn((fill, SurfaceSlot { id: slot }, Self::new(slot, cutscene)))
    }

    /// Construct an [`AnimationStage`] bound to caller-chosen `slot` id.
    ///
    /// Pair this component with [`SurfaceSlot { id: slot }`] on the same entity
    /// (or any entity laying out the target rectangle).
    pub fn new(slot: u64, cutscene: Arc<Cutscene>) -> Self {
        let player = CutscenePlayer::new(cutscene);
        let (last_post_fx, last_vfx) = match player.sample(false) {
            Some(sample) => (sample.post_fx, sample.vfx),
            None => (AnimePostParams::CLEAN, AnimeVfxParams::NONE),
        };
        let shared = Arc::new(Mutex::new(StageSnapshot {
            player: player.clone(),
            reduced_motion: false,
        }));
        Self {
            slot,
            player,
            pending_cues: Vec::new(),
            reduced_motion_override: None,
            last_post_fx,
            last_vfx,
            shared,
        }
    }

    /// The [`SurfaceSlot::id`] this stage paints into.
    #[inline]
    pub fn slot(&self) -> u64 {
        self.slot
    }

    /// Latest sampled [`AnimePostParams`] for this stage's active frame.
    #[inline]
    pub fn post_fx(&self) -> AnimePostParams {
        self.last_post_fx
    }

    /// Latest sampled [`AnimeVfxParams`] for this stage's active frame.
    #[inline]
    pub fn vfx(&self) -> AnimeVfxParams {
        self.last_vfx
    }

    /// Deterministic [`rndr_core::EffectSlot::id`] derived from [`Self::slot`]
    /// for this stage's procedural GPU VFX overlay pass.
    #[inline]
    pub fn vfx_effect_slot_id(&self) -> u64 {
        self.slot ^ VFX_SLOT_TAG
    }

    /// Deterministic [`rndr_core::EffectSlot::id`] derived from [`Self::slot`]
    /// for this stage's full-frame GPU post-processing pass.
    #[inline]
    pub fn post_effect_slot_id(&self) -> u64 {
        self.slot ^ POST_SLOT_TAG
    }

    /// Immediately refresh cached [`Self::post_fx`] and [`Self::vfx`] values
    /// from [`CutscenePlayer::sample`] with `reduced_motion`.
    ///
    /// Handy right after [`CutscenePlayer::seek_frame`] in headless keyframe
    /// exports or paused scrubbing before the next [`AnimationPlugin`] tick.
    pub fn sync_fx_params(&mut self, reduced_motion: bool) {
        match self.player.sample(reduced_motion) {
            Some(sample) => {
                self.last_post_fx = sample.post_fx;
                self.last_vfx = sample.vfx;
            }
            None => {
                self.last_post_fx = AnimePostParams::CLEAN;
                self.last_vfx = AnimeVfxParams::NONE;
            }
        }
    }

    /// Borrow the underlying [`CutscenePlayer`].
    #[inline]
    pub fn player(&self) -> &CutscenePlayer {
        &self.player
    }

    /// Mutably borrow the underlying [`CutscenePlayer`] (for seek/play/pause/rate).
    #[inline]
    pub fn player_mut(&mut self) -> &mut CutscenePlayer {
        &mut self.player
    }

    /// Drain all [`FiredCue`]s emitted since the previous [`Self::take_cues`] call.
    pub fn take_cues(&mut self) -> Vec<FiredCue> {
        std::mem::take(&mut self.pending_cues)
    }

    /// Override reduced-motion handling for this stage (`None` follows
    /// [`rndr_core::SystemAppearance`] and [`rndr_core::motion::MotionSettings`]).
    #[inline]
    pub fn set_reduced_motion_override(&mut self, override_flag: Option<bool>) {
        self.reduced_motion_override = override_flag;
    }

    /// Active per-stage reduced-motion override, if any.
    #[inline]
    pub fn reduced_motion_override(&self) -> Option<bool> {
        self.reduced_motion_override
    }

    /// Create a [`StagePainter`] reading this stage's latest synchronized snapshot.
    ///
    /// [`AnimationPlugin`] installs painters automatically; this helper is useful
    /// when wiring [`CanvasRegistry`] manually.
    pub fn painter(&self, entity: Option<Entity>) -> StagePainter {
        StagePainter {
            entity,
            slot: self.slot,
            shared: Arc::clone(&self.shared),
        }
    }

    fn sync_snapshot(&self, global_reduced_motion: bool) {
        let mut guard = lock_snapshot(&self.shared);
        guard.player = self.player.clone();
        guard.reduced_motion = self
            .reduced_motion_override
            .unwrap_or(global_reduced_motion);
    }
}

/// [`CanvasPainter`] that renders a synchronized [`AnimationStage`] snapshot into
/// its laid-out [`SurfaceSlot`] rectangle.
pub struct StagePainter {
    entity: Option<Entity>,
    slot: u64,
    shared: Arc<Mutex<StageSnapshot>>,
}

impl StagePainter {
    fn resolve_rect(&self, world: &World) -> Option<Rect> {
        if let Some(entity) = self.entity {
            if let Some(rect) = world.get::<Rect>(entity).copied() {
                if rect.w > 0.0 && rect.h > 0.0 {
                    return Some(rect);
                }
            }
        }

        for entity in world.entities_with::<SurfaceSlot>() {
            if world
                .get::<SurfaceSlot>(entity)
                .is_some_and(|s| s.id == self.slot)
            {
                if let Some(rect) = world.get::<Rect>(entity).copied() {
                    if rect.w > 0.0 && rect.h > 0.0 {
                        return Some(rect);
                    }
                }
            }
        }

        world.resource::<Viewport>().and_then(|vp| {
            (vp.width > 0.0 && vp.height > 0.0).then_some(Rect {
                x: 0.0,
                y: 0.0,
                w: vp.width,
                h: vp.height,
            })
        })
    }
}

impl CanvasPainter for StagePainter {
    fn paint(&self, world: &World, canvas: &mut Canvas) {
        let Some(rect) = self.resolve_rect(world) else {
            return;
        };
        let (player, reduced_motion) = {
            let guard = lock_snapshot(&self.shared);
            (guard.player.clone(), guard.reduced_motion)
        };
        player.paint(world, canvas, rect, reduced_motion);
    }
}

/// Plugin that steps [`AnimationStage`] players in [`Schedule::Update`] and
/// mounts/retires [`StagePainter`]s in [`CanvasRegistry`] during
/// [`Schedule::PostUpdate`].
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn build(self, app: &mut App) {
        app.add_system(Schedule::Update, step_animation_stages);
        app.add_system(Schedule::PostUpdate, sync_animation_painters);
    }
}

/// Tracks `(entity, slot)` pairs currently mounted in [`CanvasRegistry`] by
/// [`AnimationPlugin`] so despawned stages are retired cleanly.
#[derive(Default)]
struct MountedStages(Vec<(Entity, u64)>);

fn step_animation_stages(world: &mut World) {
    let dt_secs = world.resource::<Time>().map_or(0.0, |time| {
        if time.frame <= 1 {
            0.0
        } else {
            time.delta.as_secs_f64()
        }
    });
    let global_reduced = motion::reduced_motion(world);

    let entities = world.entities_with::<AnimationStage>();
    let mut any_playing = false;

    for entity in entities {
        if let Some(stage) = world.get_mut::<AnimationStage>(entity) {
            if stage.player.is_playing() {
                let fired = stage.player.step(dt_secs);
                stage.pending_cues.extend(fired);
            }
            if stage.player.is_playing() {
                any_playing = true;
            }
            let effective_reduced = stage.reduced_motion_override.unwrap_or(global_reduced);
            stage.sync_fx_params(effective_reduced);
            stage.sync_snapshot(global_reduced);
        }
    }

    if any_playing {
        frame_wake(world).wake();
    }
}

fn sync_animation_painters(world: &mut World) {
    let global_reduced = motion::reduced_motion(world);

    let live: Vec<(Entity, u64, Arc<Mutex<StageSnapshot>>)> = world
        .entities_with::<AnimationStage>()
        .into_iter()
        .filter_map(|entity| {
            let stage = world.get_mut::<AnimationStage>(entity)?;
            let effective_reduced = stage.reduced_motion_override.unwrap_or(global_reduced);
            stage.sync_fx_params(effective_reduced);
            stage.sync_snapshot(global_reduced);
            Some((entity, stage.slot(), Arc::clone(&stage.shared)))
        })
        .collect();

    if world.resource::<CanvasRegistry>().is_none() {
        world.insert_resource(CanvasRegistry::new());
    }

    let mut mounted = world
        .resource_mut::<MountedStages>()
        .map(|m| std::mem::take(&mut m.0))
        .unwrap_or_default();

    if let Some(registry) = world.resource_mut::<CanvasRegistry>() {
        // Retire painters whose AnimationStage entity was despawned or changed slots.
        mounted.retain(|&(entity, slot)| {
            let still_live = live.iter().any(|&(e, s, _)| e == entity && s == slot);
            if !still_live {
                registry.remove(slot);
            }
            still_live
        });

        // Mount painters for newly spawned stages (or if externally removed).
        for (entity, slot, shared) in live {
            let tracked = mounted.iter().any(|&(e, s)| e == entity && s == slot);
            if !tracked || registry.get(slot).is_none() {
                registry.insert(
                    slot,
                    StagePainter {
                        entity: Some(entity),
                        slot,
                        shared,
                    },
                );
                if !tracked {
                    mounted.push((entity, slot));
                }
            }
        }
    }

    world.insert_resource(MountedStages(mounted));
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rndr_core::{
        motion::MotionSettings, publish_system_appearance, Color, Sim, SystemAppearance, Viewport,
    };
    use rndr_paint::{frame, Op, Path};

    use super::*;
    use crate::camera::CameraMotion;
    use crate::camera::CameraPose;
    use crate::cel::{CelFrame, CelShape, ImpactFrame, ImpactPolarity, InkOutline};
    use crate::cue::{AudioChannel, AudioCue, EventCue, SubtitleCue};
    use crate::director::{Cutscene, ImpactClip, LayerAnimation, PlaybackState, Shot};
    use crate::math::Vec2;
    use crate::timing::FrameRate;

    fn sample_cutscene() -> Arc<Cutscene> {
        let cel = CelFrame::new().with_shape(
            CelShape::new(Path::ellipse([640.0, 360.0], [80.0, 80.0]))
                .with_fill(Color::rgb(0.95, 0.35, 0.25))
                .with_outline(InkOutline::new(Color::BLACK, 3.0)),
        );
        let shot0 = Shot::new("opening", 6)
            .with_background(Color::rgb(0.06, 0.08, 0.14))
            .with_camera(CameraMotion::Dolly {
                from: CameraPose::at(Vec2::new(600.0, 360.0)),
                to: CameraPose::at(Vec2::new(680.0, 360.0)),
                ease_power: 1.0,
            })
            .with_layer(LayerAnimation::new("hero").with_cels(vec![cel]))
            .with_impact(ImpactClip::new(
                2,
                2,
                ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(640.0, 360.0)),
            ));
        let shot1 = Shot::new("finisher", 6).with_background(Color::rgb(0.14, 0.04, 0.06));

        Arc::new(
            Cutscene::new("stage_test")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(shot0)
                .add_shot(shot1)
                .add_audio(AudioCue::new("intro_bgm", AudioChannel::Bgm, 0))
                .add_event(EventCue::new("impact_hit", 2))
                .add_subtitle(SubtitleCue::new("Strike!", 0, 12).with_speaker("Aoi")),
        )
    }

    fn assert_balanced_draws(draws: &[rndr_paint::Placed]) {
        let mut transform_depth = 0i32;
        let mut layer_depth = 0i32;
        for placed in draws {
            match placed.op {
                Op::PushTransform(_) => transform_depth += 1,
                Op::PopTransform => {
                    transform_depth -= 1;
                    assert!(transform_depth >= 0, "unmatched PopTransform");
                }
                Op::PushLayer(_) => layer_depth += 1,
                Op::PopLayer => {
                    layer_depth -= 1;
                    assert!(layer_depth >= 0, "unmatched PopLayer");
                }
                _ => {}
            }
        }
        assert_eq!(transform_depth, 0);
        assert_eq!(layer_depth, 0);
    }

    #[test]
    fn headless_stage_paints_advances_emits_cues_and_cleans_up_on_despawn() {
        let mut sim = Sim::new();
        sim.world().insert_resource(Viewport::new(1280.0, 720.0));
        sim.app.add_plugin(AnimationPlugin);

        let entity = AnimationStage::spawn(sim.world(), sample_cutscene());
        let slot = sim
            .world()
            .get::<AnimationStage>(entity)
            .expect("stage component")
            .slot();

        // Frame 0 renders at t = 0.0, emits frame-0 cues, and paints non-empty Scene ops.
        let f0 = frame(&mut sim.app);
        assert!(
            !f0.draws.is_empty(),
            "expected non-empty Scene draw ops on frame 0"
        );
        assert_balanced_draws(&f0.draws);
        assert!(
            sim.world()
                .resource::<CanvasRegistry>()
                .and_then(|r| r.get(slot))
                .is_some(),
            "expected StagePainter mounted in CanvasRegistry"
        );

        let stage0 = sim.world().get_mut::<AnimationStage>(entity).unwrap();
        assert!((stage0.player().elapsed_secs() - 0.0).abs() < 1.0e-12);
        let cues0 = stage0.take_cues();
        assert!(cues0
            .iter()
            .any(|c| matches!(c, FiredCue::ShotChanged { shot_index: 0, .. })));
        assert!(cues0
            .iter()
            .any(|c| matches!(c, FiredCue::Audio(a) if a.id == "intro_bgm")));
        assert!(cues0
            .iter()
            .any(|c| matches!(c, FiredCue::SubtitleStarted(s) if s.text == "Strike!")));
        assert!(stage0.take_cues().is_empty(), "take_cues must drain queue");

        // Advance 2 frames at 24 fps -> crosses frame 2 ("impact_hit").
        sim.advance(Duration::from_secs_f64(2.0 / 24.0));
        let f2 = frame(&mut sim.app);
        assert!(!f2.draws.is_empty());
        assert_balanced_draws(&f2.draws);

        let stage2 = sim.world().get_mut::<AnimationStage>(entity).unwrap();
        assert!((stage2.player().global_frame() - 2.0).abs() < 1.0e-6);
        let cues2 = stage2.take_cues();
        assert!(cues2
            .iter()
            .any(|c| matches!(c, FiredCue::Event(e) if e.name == "impact_hit")));

        // Advance 4 more frames (total 6 frames) -> transitions to shot 1 ("finisher").
        sim.advance(Duration::from_secs_f64(4.0 / 24.0));
        let _f6 = frame(&mut sim.app);
        let stage6 = sim.world().get_mut::<AnimationStage>(entity).unwrap();
        let cues6 = stage6.take_cues();
        assert!(cues6.iter().any(|c| matches!(
            c,
            FiredCue::ShotChanged {
                shot_index: 1,
                shot_name
            } if shot_name == "finisher"
        )));

        // Advance past the end (12 frames total) -> LoopMode::Once finishes.
        sim.advance(Duration::from_secs_f64(6.0 / 24.0));
        let _f12 = frame(&mut sim.app);
        assert_eq!(
            sim.world()
                .get::<AnimationStage>(entity)
                .unwrap()
                .player()
                .state(),
            PlaybackState::Finished
        );

        // Despawn stage entity -> next frame cleans up CanvasRegistry automatically.
        rndr_core::despawn(sim.world(), entity);
        let f_after = frame(&mut sim.app);
        assert!(f_after.draws.is_empty());
        assert!(
            sim.world()
                .resource::<CanvasRegistry>()
                .and_then(|r| r.get(slot))
                .is_none(),
            "expected despawned AnimationStage painter to be removed from CanvasRegistry"
        );
    }

    #[test]
    fn stage_respects_reduced_motion_and_per_stage_override() {
        let mut sim = Sim::new();
        sim.world().insert_resource(Viewport::new(1280.0, 720.0));
        sim.app.add_plugin(AnimationPlugin);
        let entity = AnimationStage::spawn(sim.world(), sample_cutscene());

        // Advance to frame 2 where ImpactClip fires (normal emits many starburst spikes;
        // reduced_motion softens to calm halo + ring).
        let _ = frame(&mut sim.app);
        sim.advance(Duration::from_secs_f64(2.0 / 24.0));
        let normal_frame = frame(&mut sim.app);
        let normal_paths = normal_frame
            .draws
            .iter()
            .filter(|p| matches!(p.op, Op::Path(_)))
            .count();

        // Turn on SystemAppearance::reduced_motion -> impact strobe softens dramatically.
        publish_system_appearance(
            sim.world(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
        let reduced_frame = frame(&mut sim.app);
        let reduced_paths = reduced_frame
            .draws
            .iter()
            .filter(|p| matches!(p.op, Op::Path(_)))
            .count();
        assert!(
            normal_paths > reduced_paths + 10,
            "expected reduced_motion to soften impact burst (normal={normal_paths}, reduced={reduced_paths})"
        );

        // Per-stage override can explicitly force full motion even when MotionSettings is set.
        sim.world().insert_resource(MotionSettings {
            reduced_motion: true,
            ..MotionSettings::default()
        });
        sim.world()
            .get_mut::<AnimationStage>(entity)
            .unwrap()
            .set_reduced_motion_override(Some(false));
        let override_frame = frame(&mut sim.app);
        let override_paths = override_frame
            .draws
            .iter()
            .filter(|p| matches!(p.op, Op::Path(_)))
            .count();
        assert_eq!(override_paths, normal_paths);
    }

    #[test]
    fn stage_tracks_gpu_fx_params_and_derives_distinct_effect_slot_ids() {
        use crate::fx_params::{AnimePostTrack, AnimeVfxTrack};
        use crate::timing::Curve;

        let post_track = AnimePostTrack::new()
            .with_key(0.0, AnimePostParams::CINEMA_BLOOM, Curve::Linear)
            .with_key(4.0, AnimePostParams::IMPACT_SHOCKWAVE, Curve::Linear);
        let vfx_track = AnimeVfxTrack::new()
            .with_key(0.0, AnimeVfxParams::KI_CHARGE, Curve::Linear)
            .with_key(4.0, AnimeVfxParams::SHOCKWAVE_BURST, Curve::Linear);

        let cutscene = Arc::new(
            Cutscene::new("fx_stage")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(
                    Shot::new("s0", 8)
                        .with_post_fx(post_track)
                        .with_vfx(vfx_track),
                ),
        );

        let mut stage = AnimationStage::new(42, Arc::clone(&cutscene));
        // Frame 0 FX params are populated immediately on construction.
        assert!(
            (stage.post_fx().bloom_intensity - AnimePostParams::CINEMA_BLOOM.bloom_intensity).abs()
                < 1e-5
        );
        assert!(
            (stage.vfx().aura_intensity - AnimeVfxParams::KI_CHARGE.aura_intensity).abs() < 1e-5
        );

        // Derived effect slot IDs are deterministic and distinct from stage slot and each other.
        let vfx_id = stage.vfx_effect_slot_id();
        let post_id = stage.post_effect_slot_id();
        assert_ne!(vfx_id, stage.slot());
        assert_ne!(post_id, stage.slot());
        assert_ne!(vfx_id, post_id);
        assert_eq!(vfx_id, 42 ^ 0x5646_5800_0000_0000);
        assert_eq!(post_id, 42 ^ 0x504F_5354_0000_0000);

        // Explicit seek + sync_fx_params updates immediately without running a frame.
        stage.player_mut().seek_frame(4.0);
        stage.sync_fx_params(false);
        assert!(
            (stage.post_fx().shockwave_strength
                - AnimePostParams::IMPACT_SHOCKWAVE.shockwave_strength)
                .abs()
                < 1e-4
        );
        assert!(
            (stage.vfx().ring_intensity - AnimeVfxParams::SHOCKWAVE_BURST.ring_intensity).abs()
                < 1e-4
        );

        // Reduced motion sync calms shockwave and zeroes vfx phase.
        stage.sync_fx_params(true);
        assert_eq!(stage.post_fx().shockwave_strength, 0.0);
        assert_eq!(stage.vfx().phase, 0.0);

        // Running AnimationPlugin keeps stage FX synced across frames.
        let mut sim = Sim::new();
        sim.world().insert_resource(Viewport::new(1280.0, 720.0));
        sim.app.add_plugin(AnimationPlugin);
        let entity = AnimationStage::spawn(sim.world(), cutscene);

        let _ = frame(&mut sim.app);
        sim.advance(Duration::from_secs_f64(4.0 / 24.0));
        let _ = frame(&mut sim.app);

        let live_stage = sim.world().get::<AnimationStage>(entity).unwrap();
        assert!(
            (live_stage.post_fx().shockwave_strength
                - AnimePostParams::IMPACT_SHOCKWAVE.shockwave_strength)
                .abs()
                < 1e-4
        );
        assert!(
            (live_stage.vfx().ring_intensity - AnimeVfxParams::SHOCKWAVE_BURST.ring_intensity)
                .abs()
                < 1e-4
        );
    }
}
