//! Interactive anime cutscene studio UI for [`rndr_animation`].
//!
//! Provides a pro-grade, dark-studio authoring & preview workspace inspired by
//! Toon Boom, After Effects, and Blender VSE — 100% headless-testable and
//! renderable either to a live native desktop window or an offscreen PNG
//! snapshot (`--snap`).
//!
//! # Architecture
//!
//! - [`timeline`] — [`TimelineState`], [`TimelineHit`], and [`TimelinePainter`]
//!   drawing a 4-track vector X-sheet (Shots & Cadence, Hit-Stop & Sakuga FX,
//!   Subtitles & Dialogue, Audio & Event Cues) beneath an SMPTE `24fps` ruler
//!   directly onto [`rndr_paint::Canvas`].
//! - [`studio`] — [`StudioState`], [`StudioCommand`], [`PostFxPreset`],
//!   [`StudioEntities`], [`StudioPlugin`], [`StudioApp`], [`spawn_studio`], and
//!   [`build_demo_cutscene`].

#![deny(missing_docs)]

pub mod studio;
mod style;
pub mod timeline;

pub use studio::{
    build_demo_cutscene, spawn_studio, PostFxPreset, StudioApp, StudioCommand, StudioEntities,
    StudioPlugin, StudioPreset, StudioState,
};
pub use timeline::{
    format_smpte, TimelineHit, TimelinePainter, TimelineState, DEFAULT_HEADER_WIDTH,
    DEFAULT_RULER_HEIGHT,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rndr_animation::{AnimationStage, AnimePostParams, LoopMode};
    use rndr_core::{
        Input, KeyEvent, Modifiers, NamedKey, Platform, Pointer, PointerButton, Rect, Sim,
        Viewport, World,
    };
    use rndr_paint::{frame, Canvas, Op, Placed};

    use super::*;

    fn assert_balanced_ops(ops: &[Op]) {
        let mut transform_depth = 0i32;
        let mut layer_depth = 0i32;
        for op in ops {
            match op {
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
        assert_eq!(transform_depth, 0, "unbalanced PushTransform/PopTransform");
        assert_eq!(layer_depth, 0, "unbalanced PushLayer/PopLayer");
    }

    fn assert_balanced_placed(draws: &[Placed]) {
        let ops: Vec<Op> = draws.iter().map(|p| p.op.clone()).collect();
        assert_balanced_ops(&ops);
    }

    #[test]
    fn studio_commands_cover_all_state_transitions() {
        let cutscene = Arc::new(build_demo_cutscene());
        assert_eq!(cutscene.total_frames(), 72);
        assert_eq!(cutscene.shots.len(), 3);

        let mut state = StudioState::new(Arc::clone(&cutscene));
        assert!(state.playing);
        assert!(state.looping);
        assert_eq!(state.selected_shot, 0);
        assert_eq!(state.current_frame, 0.0);

        // TogglePlay -> pauses, TogglePlay -> plays.
        state.apply(StudioCommand::TogglePlay);
        assert!(!state.playing);
        state.apply(StudioCommand::TogglePlay);
        assert!(state.playing);

        // Pause / Play explicit commands.
        state.apply(StudioCommand::Pause);
        assert!(!state.playing);
        state.apply(StudioCommand::Play);
        assert!(state.playing);

        // StepFrame forward pauses and clamps at max_frame (71.0).
        state.apply(StudioCommand::StepFrame(5));
        assert!(!state.playing);
        assert_eq!(state.current_frame, 5.0);
        state.apply(StudioCommand::StepFrame(-20));
        assert_eq!(state.current_frame, 0.0);
        state.apply(StudioCommand::StepFrame(500));
        assert_eq!(state.current_frame, 71.0);
        assert_eq!(state.selected_shot, 2);

        // SeekFrame clamps out-of-range and NaN safely.
        state.apply(StudioCommand::SeekFrame(38.0));
        assert_eq!(state.current_frame, 38.0);
        assert_eq!(state.selected_shot, 1);
        state.apply(StudioCommand::SeekFrame(f64::NAN));
        assert_eq!(state.current_frame, 0.0);
        state.apply(StudioCommand::SeekFrame(999.0));
        assert_eq!(state.current_frame, 71.0);

        // SelectShot jumps cleanly and ignores out-of-bounds indices.
        state.apply(StudioCommand::SelectShot(1));
        assert_eq!(state.selected_shot, 1);
        assert_eq!(state.current_frame, 22.0);
        state.apply(StudioCommand::SelectShot(2));
        assert_eq!(state.selected_shot, 2);
        assert_eq!(state.current_frame, 48.0);
        state.apply(StudioCommand::SelectShot(99));
        assert_eq!(state.selected_shot, 2);

        // Restart jumps back to 0 and resumes playing.
        state.apply(StudioCommand::Restart);
        assert!(state.playing);
        assert_eq!(state.current_frame, 0.0);
        assert_eq!(state.selected_shot, 0);

        // CycleSpeed steps through all 5 rates and wraps back to 1.0.
        let expected_rates = [1.5, 2.0, 0.25, 0.5, 1.0];
        for expected in expected_rates {
            state.apply(StudioCommand::CycleSpeed);
            assert!((state.playback_rate - expected).abs() < 1.0e-6);
        }

        // ToggleLoop switches LoopMode on effective cutscene.
        state.apply(StudioCommand::ToggleLoop);
        assert!(!state.looping);
        assert_eq!(state.cutscene.loop_mode, LoopMode::Once);
        state.apply(StudioCommand::ToggleLoop);
        assert!(state.looping);
        assert_eq!(state.cutscene.loop_mode, LoopMode::Loop);

        // ToggleOnionSkin patches all RigLayers reversibly.
        assert!(!state.onion_skin);
        state.apply(StudioCommand::ToggleOnionSkin);
        assert!(state.onion_skin);
        assert!(state
            .cutscene
            .shots
            .iter()
            .all(|s| s.rig_layers.iter().all(|r| r.onion_skin.is_some())));
        state.apply(StudioCommand::ToggleOnionSkin);
        assert!(!state.onion_skin);
        assert!(state
            .cutscene
            .shots
            .iter()
            .all(|s| s.rig_layers.iter().all(|r| r.onion_skin.is_none())));

        // ToggleSkeletonDebug patches all RigLayers reversibly.
        assert!(!state.skeleton_debug);
        state.apply(StudioCommand::ToggleSkeletonDebug);
        assert!(state.skeleton_debug);
        assert!(state
            .cutscene
            .shots
            .iter()
            .all(|s| s.rig_layers.iter().all(|r| r.debug_skeleton.is_some())));
        state.apply(StudioCommand::ToggleSkeletonDebug);
        assert!(!state.skeleton_debug);

        // ToggleReducedMotion flips state flag.
        assert!(!state.reduced_motion);
        state.apply(StudioCommand::ToggleReducedMotion);
        assert!(state.reduced_motion);

        // SelectPostFxPreset overrides shot post_fx and restores AuthorTrack cleanly.
        state.apply(StudioCommand::SelectPostFxPreset(
            PostFxPreset::MangaScreentone,
        ));
        assert_eq!(state.post_fx_preset, PostFxPreset::MangaScreentone);
        assert!(
            (state.cutscene.shots[0]
                .post_fx
                .sample(0.0)
                .halftone_strength
                - AnimePostParams::MANGA_SCREENTONE.halftone_strength)
                .abs()
                < 1.0e-5
        );
        state.apply(StudioCommand::SelectPostFxPreset(PostFxPreset::AuthorTrack));
        assert_eq!(state.post_fx_preset, PostFxPreset::AuthorTrack);
        assert_eq!(
            state.cutscene.shots[0]
                .post_fx
                .sample(0.0)
                .halftone_strength,
            0.0
        );

        // Export triggers increment counters and update status.
        state.apply(StudioCommand::RequestExportKeyframes);
        state.apply(StudioCommand::RequestExportMp4);
        assert_eq!(state.export_keyframes_requests, 1);
        assert_eq!(state.export_mp4_requests, 1);
    }

    #[test]
    fn timeline_scrub_math_and_hit_testing() {
        let cutscene = Arc::new(build_demo_cutscene());
        let state = TimelineState::new(cutscene)
            .with_current_frame(38.0)
            .with_selected_shot(1);
        let rect = Rect {
            x: 0.0,
            y: 600.0,
            w: 1128.0,
            h: 200.0,
        };

        // Round-trip frame_to_x -> frame_at_x across interior frames.
        for f in [0.0, 12.0, 24.0, 38.0, 60.0, 71.0] {
            let x = state.frame_to_x(rect, f);
            let recovered = state.frame_at_x(rect, x);
            assert!(
                (recovered - f).abs() < 0.05,
                "expected frame {f} to round-trip (got {recovered})"
            );
        }

        // Clamping beyond left/right bounds and NaN safety.
        assert_eq!(state.frame_at_x(rect, -50.0), 0.0);
        assert_eq!(state.frame_at_x(rect, 5000.0), 71.0);
        assert_eq!(state.frame_at_x(rect, f32::NAN), 0.0);

        // Header gutter hits return TimelineHit::None and shot_at_point == None.
        assert_eq!(state.hit_test(rect, [40.0, 650.0]), TimelineHit::None);
        assert_eq!(state.shot_at_point(rect, [40.0, 650.0]), None);

        // Ruler hit at frame 38.
        let x38 = state.frame_to_x(rect, 38.0);
        match state.hit_test(rect, [x38, rect.y + 10.0]) {
            TimelineHit::Ruler { frame } => assert!((frame - 38.0).abs() < 0.1),
            other => panic!("expected Ruler hit, got {other:?}"),
        }

        // Shot lane hit at frame 38 resolves Shot 1 ("Sakuga Lunge").
        assert_eq!(state.shot_at_point(rect, [x38, rect.y + 42.0]), Some(1));
        match state.hit_test(rect, [x38, rect.y + 42.0]) {
            TimelineHit::Shot { shot_index, frame } => {
                assert_eq!(shot_index, 1);
                assert!((frame - 38.0).abs() < 0.1);
            }
            other => panic!("expected Shot hit, got {other:?}"),
        }

        // Subtitle lane hit at frame 38 detects active subtitle cue #1.
        match state.hit_test(rect, [x38, rect.y + 135.0]) {
            TimelineHit::SubtitleTrack { cue_index, .. } => assert_eq!(cue_index, Some(1)),
            other => panic!("expected SubtitleTrack hit, got {other:?}"),
        }

        // SMPTE timecode formatting at 24fps.
        assert_eq!(format_smpte(0.0, 24.0), "00:00:00");
        assert_eq!(format_smpte(24.0, 24.0), "00:01:00");
        assert_eq!(format_smpte(38.0, 24.0), "00:01:14");
    }

    #[test]
    fn timeline_painter_emits_balanced_canvas_ops() {
        let world = World::new();
        let cutscene = Arc::new(build_demo_cutscene());
        let state = TimelineState::new(cutscene)
            .with_current_frame(38.0)
            .with_selected_shot(1)
            .with_hover_frame(Some(42.0));

        let mut canvas = Canvas::new();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 190.0,
        };
        TimelinePainter::paint_timeline(&world, &mut canvas, rect, &state);

        let scene = canvas.into_scene();
        assert!(!scene.commands.is_empty());
        assert!(
            scene.commands.iter().any(|op| matches!(op, Op::Path(_))),
            "expected timeline vector paths"
        );
        assert!(
            scene.commands.iter().any(|op| matches!(op, Op::Glyphs(_))),
            "expected timeline ruler & track labels"
        );
        assert_balanced_ops(&scene.commands);
    }

    #[test]
    fn headless_studio_sim_paints_scrubs_and_handles_keyboard_shortcuts() {
        let mut sim = Sim::new();
        sim.world().insert_resource(Viewport::new(1440.0, 900.0));
        sim.app.add_plugin(StudioPlugin);
        let entities = spawn_studio(sim.world(), Arc::new(build_demo_cutscene()));

        // Frame 0: layout + paint produce non-empty UI quads and balanced canvas draws.
        let f0 = frame(&mut sim.app);
        assert!(!f0.quads.is_empty(), "expected non-empty studio UI quads");
        assert!(
            !f0.draws.is_empty(),
            "expected non-empty stage & timeline canvas draws"
        );
        assert_balanced_placed(&f0.draws);

        let stage_rect = sim
            .world()
            .get::<Rect>(entities.stage_viewport)
            .copied()
            .expect("stage viewport rect");
        let timeline_rect = sim
            .world()
            .get::<Rect>(entities.timeline_slot)
            .copied()
            .expect("timeline slot rect");
        assert!(stage_rect.w > 400.0 && stage_rect.h > 250.0);
        assert!(timeline_rect.w > 800.0 && timeline_rect.h > 100.0);

        // 1. Live pointer scrub on the timeline updates BOTH StudioState and AnimationStage!
        let scrub_x = {
            let state = sim.world().resource::<StudioState>().unwrap();
            state.timeline_state().frame_to_x(timeline_rect, 38.0)
        };
        let mut scrub_input = Input::default();
        scrub_input.set_pointer(Pointer {
            position: [scrub_x, timeline_rect.y + 40.0],
            pressed: true,
            down: false,
            released: true,
            button: PointerButton::Left,
            press_at: Some([scrub_x, timeline_rect.y + 40.0]),
            ..Pointer::default()
        });
        sim.world().insert_resource(scrub_input);
        let f_scrub = frame(&mut sim.app);
        assert!(!f_scrub.draws.is_empty());
        assert_balanced_placed(&f_scrub.draws);

        let stage_frame = sim
            .world()
            .get::<AnimationStage>(entities.stage_viewport)
            .unwrap()
            .player()
            .global_frame();
        assert!(
            (stage_frame - 38.0).abs() < 0.2,
            "expected live stage to scrub to ~38.0, got {stage_frame}"
        );
        assert_eq!(
            sim.world().resource::<StudioState>().unwrap().selected_shot,
            1
        );

        // 2. Keyboard Space toggles Play -> Pause deterministically.
        assert!(sim.world().resource::<StudioState>().unwrap().playing);
        let mut space_input = Input::default();
        space_input.push_key(
            KeyEvent::named(NamedKey::Space, Modifiers::new()),
            Platform::X11,
        );
        sim.world().insert_resource(space_input);
        let _ = frame(&mut sim.app);
        assert!(!sim.world().resource::<StudioState>().unwrap().playing);
        assert!(!sim
            .world()
            .get::<AnimationStage>(entities.stage_viewport)
            .unwrap()
            .player()
            .is_playing());

        // 3. Keyboard Right steps +1 frame deterministically (38 -> 39).
        let before_step = sim
            .world()
            .resource::<StudioState>()
            .unwrap()
            .current_frame
            .round();
        let mut right_input = Input::default();
        right_input.push_key(
            KeyEvent::named(NamedKey::ArrowRight, Modifiers::new()),
            Platform::X11,
        );
        sim.world().insert_resource(right_input);
        let _ = frame(&mut sim.app);
        let after_step = sim
            .world()
            .get::<AnimationStage>(entities.stage_viewport)
            .unwrap()
            .player()
            .global_frame();
        assert!(
            (after_step - (before_step + 1.0)).abs() < 1.0e-5,
            "expected ArrowRight to step from {before_step} to {}, got {after_step}",
            before_step + 1.0
        );

        // 4. Keyboard 'o' and 'k' enable onion-skin and skeleton-debug live on stage!
        let mut overlay_input = Input::default();
        overlay_input.push_key(KeyEvent::character('o', Modifiers::new()), Platform::X11);
        overlay_input.push_key(KeyEvent::character('k', Modifiers::new()), Platform::X11);
        sim.world().insert_resource(overlay_input);
        let f_overlay = frame(&mut sim.app);
        assert_balanced_placed(&f_overlay.draws);
        let state = sim.world().resource::<StudioState>().unwrap();
        assert!(state.onion_skin);
        assert!(state.skeleton_debug);
        let stage_cutscene = sim
            .world()
            .get::<AnimationStage>(entities.stage_viewport)
            .unwrap()
            .player()
            .cutscene();
        assert!(stage_cutscene.shots[1].rig_layers[0].onion_skin.is_some());
        assert!(stage_cutscene.shots[1].rig_layers[0]
            .debug_skeleton
            .is_some());

        // 5. Clicking the Halftone Post-FX preset pill updates AnimationStage::post_fx().
        let halftone_btn = entities
            .preset_buttons
            .iter()
            .find_map(|&(preset, e)| (preset == PostFxPreset::MangaScreentone).then_some(e))
            .expect("halftone preset button");
        let btn_rect = sim.world().get::<Rect>(halftone_btn).copied().unwrap();
        let click_pos = [btn_rect.x + btn_rect.w * 0.5, btn_rect.y + btn_rect.h * 0.5];
        let mut click_input = Input::default();
        click_input.set_pointer(Pointer {
            position: click_pos,
            pressed: true,
            down: false,
            released: true,
            button: PointerButton::Left,
            press_at: Some(click_pos),
            ..Pointer::default()
        });
        sim.world().insert_resource(click_input);
        let _ = frame(&mut sim.app);
        assert_eq!(
            sim.world()
                .resource::<StudioState>()
                .unwrap()
                .post_fx_preset,
            PostFxPreset::MangaScreentone
        );
        let live_halftone = sim
            .world()
            .get::<AnimationStage>(entities.stage_viewport)
            .unwrap()
            .post_fx()
            .halftone_strength;
        assert!(
            (live_halftone - AnimePostParams::MANGA_SCREENTONE.halftone_strength).abs() < 1.0e-5
        );
    }
}
