//! Custom WGSL anime GPU post-processing and procedural VFX passes (`gpu` feature).
//!
//! Built on [`rndr_render::GpuEffect`] and [`rndr_core::EffectSlot`] so every
//! shader composites cleanly in paint order inside live windows and headless
//! [`rndr_render::Exporter`] / [`rndr_render::sequence::FrameSequence`] renders.

pub mod cel3d;
pub mod post;
pub mod vfx;

use std::collections::{HashMap, HashSet};

use rndr_core::{
    despawn, motion, set_parent, Absolute, App, EffectSlot, Entity, IgnorePointer, Layout, Plugin,
    Schedule, Size, World,
};
use rndr_render::GpuEffects;

use crate::fx_params::{AnimePostParams, AnimeVfxParams};
use crate::stage::AnimationStage;

pub use cel3d::{
    pack_cel3d_uniforms, AnimeCel3dEffect, AnimeCel3dHandle, ANIME_CEL3D_WGSL, CEL3D_UNIFORM_BYTES,
    CEL3D_UNIFORM_FLOATS,
};
pub use post::{
    pack_post_uniforms, AnimePostEffect, AnimePostHandle, ANIME_POST_WGSL, POST_UNIFORM_BYTES,
    POST_UNIFORM_FLOATS,
};
pub use vfx::{
    pack_vfx_uniforms, AnimeVfxEffect, AnimeVfxHandle, ANIME_VFX_WGSL, VFX_UNIFORM_BYTES,
    VFX_UNIFORM_FLOATS,
};

/// Plugin that automatically mounts [`AnimeVfxEffect`] and [`AnimePostEffect`]
/// GPU overlay slots onto every live [`AnimationStage`] entity.
///
/// Runs in [`Schedule::PostUpdate`] (after [`crate::AnimationPlugin`] steps
/// players and before layout & paint):
/// 1. Synchronizes each stage's `post_fx` and `vfx` parameters using the
///    resolved reduced-motion setting so paused or seeked frames stay accurate.
/// 2. Mounts two full-bleed [`Absolute`] child [`EffectSlot`] entities under
///    each stage in paint order: procedural VFX first (`backdrop = false`),
///    then full-frame post-processing (`backdrop = true`).
/// 3. Pushes each frame's sampled parameters into the live [`AnimeVfxHandle`]
///    and [`AnimePostHandle`], updates [`EffectSlot::animated`] so desktop
///    runners stay awake only while active GPU FX are playing, and retires
///    despawned stages cleanly from [`GpuEffects`].
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimationGpuPlugin;

impl Plugin for AnimationGpuPlugin {
    fn build(self, app: &mut App) {
        app.add_system(Schedule::PostUpdate, sync_animation_gpu_effects);
    }
}

/// Per-stage mounted GPU child entities, effect slot IDs, and live param handles.
struct MountedPair {
    vfx_entity: Entity,
    post_entity: Entity,
    vfx_slot: u64,
    post_slot: u64,
    vfx_handle: AnimeVfxHandle,
    post_handle: AnimePostHandle,
}

/// Private world resource tracking GPU effect slot pairs mounted by [`AnimationGpuPlugin`].
#[derive(Default)]
struct MountedGpuStages {
    stages: HashMap<Entity, MountedPair>,
}

struct LiveStageFx {
    entity: Entity,
    vfx_slot: u64,
    post_slot: u64,
    vfx_params: AnimeVfxParams,
    post_params: AnimePostParams,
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

fn retire_pair(world: &mut World, pair: MountedPair) {
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        effects.remove(pair.vfx_slot);
        effects.remove(pair.post_slot);
    }
    if world.is_alive(pair.vfx_entity) {
        despawn(world, pair.vfx_entity);
    }
    if world.is_alive(pair.post_entity) {
        despawn(world, pair.post_entity);
    }
}

fn sync_animation_gpu_effects(world: &mut World) {
    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }

    let global_reduced = motion::reduced_motion(world);
    let stage_entities = world.entities_with::<AnimationStage>();
    let mut live_stages = Vec::with_capacity(stage_entities.len());
    let mut live_ids = HashSet::with_capacity(stage_entities.len());

    for stage_entity in stage_entities {
        let Some(stage) = world.get_mut::<AnimationStage>(stage_entity) else {
            continue;
        };
        let reduced_motion = stage.reduced_motion_override().unwrap_or(global_reduced);
        stage.sync_fx_params(reduced_motion);

        live_ids.insert(stage_entity);
        live_stages.push(LiveStageFx {
            entity: stage_entity,
            vfx_slot: stage.vfx_effect_slot_id(),
            post_slot: stage.post_effect_slot_id(),
            vfx_params: stage.vfx(),
            post_params: stage.post_fx(),
            is_playing: stage.player().is_playing(),
        });
    }

    let mut mounted = world
        .resource_mut::<MountedGpuStages>()
        .map(|m| std::mem::take(&mut m.stages))
        .unwrap_or_default();

    // Retire despawned stages (removing their GPU effects and child slot entities).
    let stale_entities: Vec<Entity> = mounted
        .keys()
        .copied()
        .filter(|entity| !live_ids.contains(entity))
        .collect();
    for stale_entity in stale_entities {
        if let Some(pair) = mounted.remove(&stale_entity) {
            retire_pair(world, pair);
        }
    }

    // Mount new stages and synchronize live parameters + wake flags every frame.
    for live in live_stages {
        let needs_remount = mounted.get(&live.entity).is_some_and(|pair| {
            pair.vfx_slot != live.vfx_slot
                || pair.post_slot != live.post_slot
                || !world.is_alive(pair.vfx_entity)
                || !world.is_alive(pair.post_entity)
        });
        if needs_remount {
            if let Some(old_pair) = mounted.remove(&live.entity) {
                retire_pair(world, old_pair);
            }
        }

        let pair = mounted.entry(live.entity).or_insert_with(|| {
            let vfx_handle = AnimeVfxHandle::new(live.vfx_params);
            let post_handle = AnimePostHandle::new(live.post_params);

            // Child 1: procedural anime VFX overlay (no backdrop copy).
            let vfx_entity = world.spawn((
                fill_layout(),
                Absolute::fill(0.0),
                IgnorePointer,
                EffectSlot::new(live.vfx_slot),
            ));
            set_parent(world, vfx_entity, live.entity);

            // Child 2: full-frame anime post-processing (reads canvas + VFX backdrop).
            let post_entity = world.spawn((
                fill_layout(),
                Absolute::fill(0.0),
                IgnorePointer,
                EffectSlot::new(live.post_slot).with_backdrop(),
            ));
            set_parent(world, post_entity, live.entity);

            if let Some(effects) = world.resource_mut::<GpuEffects>() {
                effects.insert(live.vfx_slot, AnimeVfxEffect::new(vfx_handle.clone()));
                effects.insert(live.post_slot, AnimePostEffect::new(post_handle.clone()));
            }

            MountedPair {
                vfx_entity,
                post_entity,
                vfx_slot: live.vfx_slot,
                post_slot: live.post_slot,
                vfx_handle,
                post_handle,
            }
        });

        // Re-register effects if GpuEffects was externally cleared/replaced.
        if let Some(effects) = world.resource_mut::<GpuEffects>() {
            if !effects.contains(pair.vfx_slot) {
                effects.insert(pair.vfx_slot, AnimeVfxEffect::new(pair.vfx_handle.clone()));
            }
            if !effects.contains(pair.post_slot) {
                effects.insert(
                    pair.post_slot,
                    AnimePostEffect::new(pair.post_handle.clone()),
                );
            }
        }

        pair.vfx_handle.set(live.vfx_params);
        pair.post_handle.set(live.post_params);

        let vfx_animated = live.is_playing && live.vfx_params.is_active();
        if let Some(slot) = world.get_mut::<EffectSlot>(pair.vfx_entity) {
            slot.animated = vfx_animated;
        }
        let post_animated = live.is_playing && live.post_params.is_active();
        if let Some(slot) = world.get_mut::<EffectSlot>(pair.post_entity) {
            slot.animated = post_animated;
        }
    }

    world.insert_resource(MountedGpuStages { stages: mounted });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rndr_core::{
        children_of, publish_system_appearance, Color, Rect, Sim, SystemAppearance, Viewport,
    };
    use rndr_paint::{frame, Op};

    use super::*;
    use crate::director::{Cutscene, Shot};
    use crate::fx_params::{AnimePostTrack, AnimeVfxTrack};
    use crate::stage::AnimationPlugin;
    use crate::timing::{Curve, FrameRate};

    fn gpu_fx_cutscene() -> Arc<Cutscene> {
        let post_track = AnimePostTrack::new()
            .with_key(0.0, AnimePostParams::CINEMA_BLOOM, Curve::Linear)
            .with_key(4.0, AnimePostParams::IMPACT_SHOCKWAVE, Curve::Linear);
        let vfx_track = AnimeVfxTrack::new()
            .with_key(0.0, AnimeVfxParams::NONE, Curve::Linear)
            .with_key(4.0, AnimeVfxParams::SHOCKWAVE_BURST, Curve::Linear);

        Arc::new(
            Cutscene::new("gpu_plugin_test")
                .with_frame_rate(FrameRate::FPS_24)
                .add_shot(
                    Shot::new("action", 12)
                        .with_background(Color::rgb(0.08, 0.10, 0.16))
                        .with_post_fx(post_track)
                        .with_vfx(vfx_track),
                ),
        )
    }

    #[test]
    fn gpu_plugin_mounts_slots_syncs_params_toggles_animated_and_cleans_up() {
        let mut sim = Sim::new();
        sim.world().insert_resource(Viewport::new(1280.0, 720.0));
        sim.app.add_plugin(AnimationPlugin);
        sim.app.add_plugin(AnimationGpuPlugin);

        let stage_entity = AnimationStage::spawn(sim.world(), gpu_fx_cutscene());
        let (vfx_slot, post_slot) = {
            let stage = sim.world().get::<AnimationStage>(stage_entity).unwrap();
            (stage.vfx_effect_slot_id(), stage.post_effect_slot_id())
        };

        // Frame 0: mounts vfx + post children in order, registers GpuEffects, and emits EffectSlot ops.
        let f0 = frame(&mut sim.app);
        let children = children_of(sim.world(), stage_entity);
        assert_eq!(children.len(), 2);
        let vfx_entity = children[0];
        let post_entity = children[1];

        let vfx_comp = sim.world().get::<EffectSlot>(vfx_entity).copied().unwrap();
        let post_comp = sim.world().get::<EffectSlot>(post_entity).copied().unwrap();
        assert_eq!(vfx_comp.id, vfx_slot);
        assert!(!vfx_comp.backdrop);
        assert!(
            !vfx_comp.animated,
            "vfx is NONE on frame 0 so animated must be false"
        );
        assert_eq!(post_comp.id, post_slot);
        assert!(post_comp.backdrop);
        assert!(
            post_comp.animated,
            "post_fx is active and playing on frame 0 so animated must be true"
        );

        // Both child overlays lay out full-bleed to the stage rect.
        let expected_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        assert_eq!(
            sim.world().get::<Rect>(vfx_entity).copied(),
            Some(expected_rect)
        );
        assert_eq!(
            sim.world().get::<Rect>(post_entity).copied(),
            Some(expected_rect)
        );

        // GpuEffects contains both registered passes.
        {
            let effects = sim.world().resource::<GpuEffects>().expect("GpuEffects");
            assert!(effects.contains(vfx_slot));
            assert!(effects.contains(post_slot));
        }

        // Paint order: canvas draws first, then vfx EffectSlot, then post EffectSlot with backdrop.
        let vfx_draw_idx = f0
            .draws
            .iter()
            .position(|p| matches!(p.op, Op::EffectSlot(op) if op.id == vfx_slot && !op.backdrop))
            .expect("vfx EffectSlotOp");
        let post_draw_idx = f0
            .draws
            .iter()
            .position(|p| matches!(p.op, Op::EffectSlot(op) if op.id == post_slot && op.backdrop))
            .expect("post EffectSlotOp");
        assert!(vfx_draw_idx > 0, "canvas draws must precede VFX slot");
        assert!(
            vfx_draw_idx < post_draw_idx,
            "VFX slot must precede post-FX slot"
        );

        // Advance 4 frames -> both VFX and post-FX are active and animated while playing.
        sim.advance(Duration::from_secs_f64(4.0 / 24.0));
        let _ = frame(&mut sim.app);
        assert!(sim.world().get::<EffectSlot>(vfx_entity).unwrap().animated);
        assert!(sim.world().get::<EffectSlot>(post_entity).unwrap().animated);
        {
            let mounted = sim.world().resource::<MountedGpuStages>().unwrap();
            let pair = mounted.stages.get(&stage_entity).unwrap();
            assert!(
                (pair.post_handle.get().shockwave_strength
                    - AnimePostParams::IMPACT_SHOCKWAVE.shockwave_strength)
                    .abs()
                    < 1e-4
            );
            assert!(
                (pair.vfx_handle.get().ring_intensity
                    - AnimeVfxParams::SHOCKWAVE_BURST.ring_intensity)
                    .abs()
                    < 1e-4
            );
        }

        // Pausing turns off EffectSlot::animated on both slots while seeking still refreshes handles.
        {
            let stage = sim.world().get_mut::<AnimationStage>(stage_entity).unwrap();
            stage.player_mut().pause();
            stage.player_mut().seek_frame(2.0);
        }
        let _ = frame(&mut sim.app);
        assert!(!sim.world().get::<EffectSlot>(vfx_entity).unwrap().animated);
        assert!(!sim.world().get::<EffectSlot>(post_entity).unwrap().animated);
        {
            let mounted = sim.world().resource::<MountedGpuStages>().unwrap();
            let pair = mounted.stages.get(&stage_entity).unwrap();
            assert!((pair.vfx_handle.get().ring_intensity - 0.60).abs() < 1e-4);
            assert!((pair.post_handle.get().shockwave_strength - 0.425).abs() < 1e-4);
        }

        // Reduced motion propagates into the live GPU handles.
        publish_system_appearance(
            sim.world(),
            SystemAppearance {
                reduced_motion: true,
                ..SystemAppearance::default()
            },
        );
        let _ = frame(&mut sim.app);
        {
            let mounted = sim.world().resource::<MountedGpuStages>().unwrap();
            let pair = mounted.stages.get(&stage_entity).unwrap();
            assert_eq!(pair.post_handle.get().shockwave_strength, 0.0);
            assert_eq!(pair.vfx_handle.get().phase, 0.0);
        }

        // Despawning the stage cleans up GpuEffects and ensures child slot entities are dead.
        despawn(sim.world(), stage_entity);
        let after = frame(&mut sim.app);
        assert!(
            !after
                .draws
                .iter()
                .any(|p| matches!(p.op, Op::EffectSlot(_))),
            "no EffectSlot draws should remain after stage despawn"
        );
        assert!(!sim.world().is_alive(vfx_entity));
        assert!(!sim.world().is_alive(post_entity));
        let effects = sim.world().resource::<GpuEffects>().unwrap();
        assert!(!effects.contains(vfx_slot));
        assert!(!effects.contains(post_slot));
    }
}
