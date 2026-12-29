use std::f32::consts::FRAC_PI_4;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use rndr_animation::{
    AfterimageConfig, AnimationPlugin, AnimationStage, AudioChannel, AudioCue, AudioTrack, Cadence,
    CameraMotion, CameraPose, CelFrame, CelShape, Curve, Cutscene, CutscenePlayer, EventCue,
    EventTrack, FiredCue, FitMode, FrameRate, FrameSample, HitStop, ImpactClip, ImpactFrame,
    ImpactPolarity, InkOutline, KeyTrack, LayerAnimation, Letterbox, LoopMode, ParallaxDepth,
    PlaybackState, ShakeImpulse, ShakeOffset, Shot, ShotTransition, SlashClip, SlashRibbon,
    SmearArc, SmearClip, SpeedLineClip, SpeedLines, StageCamera, SubtitleCue, SubtitleEmphasis,
    SubtitleTrack, TimeRemap, TimeRemapSegment, Transform2d, TraumaShake, Vec2, XSheet,
};
use rndr_core::{
    despawn, motion, publish_system_appearance, Color, Rect, Sim, SystemAppearance, Viewport, World,
};
use rndr_paint::{
    frame, Affine, Canvas, CanvasRegistry, ClipShape, FillStyle, Op, Path, PathGradient, Placed,
    SceneLayer, StrokeStyle,
};
use serde::{de::DeserializeOwned, Serialize};

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1280.0,
    h: 720.0,
};

fn make_cel(radius: f32, fill: Color, outline_color: Color) -> CelFrame {
    CelFrame::new().with_shape(
        CelShape::new(Path::ellipse([0.0, 0.0], [radius, radius]))
            .with_fill(fill)
            .with_outline(InkOutline::new(outline_color, 2.5)),
    )
}

fn color_bits(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

fn rect_bits(r: Rect) -> [u32; 4] {
    [r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits()]
}

fn vec2_bits(v: Vec2) -> [u32; 2] {
    [v.x.to_bits(), v.y.to_bits()]
}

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

fn assert_balanced_draws(draws: &[Placed]) {
    let ops: Vec<Op> = draws.iter().map(|placed| placed.op.clone()).collect();
    assert_balanced_ops(&ops);
}

fn assert_frame_sample_bit_exact(a: &FrameSample, b: &FrameSample, step_idx: usize) {
    assert_eq!(
        a.global_frame.to_bits(),
        b.global_frame.to_bits(),
        "step {step_idx}: global_frame mismatch"
    );
    assert_eq!(
        a.global_frame_index, b.global_frame_index,
        "step {step_idx}: global_frame_index mismatch"
    );
    assert_eq!(
        a.shot_index, b.shot_index,
        "step {step_idx}: shot_index mismatch"
    );
    assert_eq!(
        a.shot_name, b.shot_name,
        "step {step_idx}: shot_name mismatch"
    );
    assert_eq!(
        a.shot_local_frame.to_bits(),
        b.shot_local_frame.to_bits(),
        "step {step_idx}: shot_local_frame mismatch"
    );
    assert_eq!(
        a.effective_shot_frame.to_bits(),
        b.effective_shot_frame.to_bits(),
        "step {step_idx}: effective_shot_frame mismatch"
    );
    assert_eq!(
        a.hit_stop_active, b.hit_stop_active,
        "step {step_idx}: hit_stop_active mismatch"
    );
    assert_eq!(
        vec2_bits(a.camera_pose.focus),
        vec2_bits(b.camera_pose.focus),
        "step {step_idx}: camera_pose.focus mismatch"
    );
    assert_eq!(
        a.camera_pose.zoom.to_bits(),
        b.camera_pose.zoom.to_bits(),
        "step {step_idx}: camera_pose.zoom mismatch"
    );
    assert_eq!(
        a.camera_pose.roll.to_bits(),
        b.camera_pose.roll.to_bits(),
        "step {step_idx}: camera_pose.roll mismatch"
    );
    assert_eq!(
        vec2_bits(a.camera_shake.offset),
        vec2_bits(b.camera_shake.offset),
        "step {step_idx}: camera_shake.offset mismatch"
    );
    assert_eq!(
        a.camera_shake.roll.to_bits(),
        b.camera_shake.roll.to_bits(),
        "step {step_idx}: camera_shake.roll mismatch"
    );
    assert_eq!(
        a.camera_shake.active_trauma.to_bits(),
        b.camera_shake.active_trauma.to_bits(),
        "step {step_idx}: camera_shake.active_trauma mismatch"
    );
    assert_eq!(
        a.letterbox.ratio.to_bits(),
        b.letterbox.ratio.to_bits(),
        "step {step_idx}: letterbox.ratio mismatch"
    );
    assert_eq!(
        a.letterbox.bar_color_rgba.map(f32::to_bits),
        b.letterbox.bar_color_rgba.map(f32::to_bits),
        "step {step_idx}: letterbox.bar_color_rgba mismatch"
    );
    assert_eq!(
        a.active_subtitle, b.active_subtitle,
        "step {step_idx}: active_subtitle mismatch"
    );
}

fn assert_fill_style_bit_exact(a: &Option<FillStyle>, b: &Option<FillStyle>, idx: usize) {
    match (a, b) {
        (None, None) => {}
        (Some(fa), Some(fb)) => {
            assert_eq!(
                color_bits(fa.color),
                color_bits(fb.color),
                "op[{idx}] fill color mismatch"
            );
            assert_eq!(fa.rule, fb.rule, "op[{idx}] fill rule mismatch");
            assert_eq!(fa.gradient, fb.gradient, "op[{idx}] fill gradient mismatch");
        }
        _ => panic!("op[{idx}] fill presence mismatch"),
    }
}

fn assert_stroke_style_bit_exact(a: &Option<StrokeStyle>, b: &Option<StrokeStyle>, idx: usize) {
    match (a, b) {
        (None, None) => {}
        (Some(sa), Some(sb)) => {
            assert_eq!(
                color_bits(sa.color),
                color_bits(sb.color),
                "op[{idx}] stroke color mismatch"
            );
            assert_eq!(sa.stroke, sb.stroke, "op[{idx}] stroke style mismatch");
            assert_eq!(
                sa.gradient, sb.gradient,
                "op[{idx}] stroke gradient mismatch"
            );
        }
        _ => panic!("op[{idx}] stroke presence mismatch"),
    }
}

fn assert_layer_bit_exact(a: &SceneLayer, b: &SceneLayer, idx: usize) {
    assert_eq!(
        a.opacity.to_bits(),
        b.opacity.to_bits(),
        "op[{idx}] layer opacity mismatch"
    );
    assert_eq!(
        a.blur.to_bits(),
        b.blur.to_bits(),
        "op[{idx}] layer blur mismatch"
    );
    assert_eq!(
        a.smear.map(f32::to_bits),
        b.smear.map(f32::to_bits),
        "op[{idx}] layer smear mismatch"
    );
    assert_eq!(
        a.transform.m.map(f32::to_bits),
        b.transform.m.map(f32::to_bits),
        "op[{idx}] layer transform mismatch"
    );
    assert_eq!(
        a.effect.is_some(),
        b.effect.is_some(),
        "op[{idx}] layer effect presence mismatch"
    );
    assert_eq!(a.filters, b.filters, "op[{idx}] layer filters mismatch");
    assert_eq!(
        a.projection.map(|p| p.map(f32::to_bits)),
        b.projection.map(|p| p.map(f32::to_bits)),
        "op[{idx}] layer projection mismatch"
    );
    match (&a.clip, &b.clip) {
        (None, None) => {}
        (Some(ClipShape::Scissor(ra)), Some(ClipShape::Scissor(rb))) => {
            assert_eq!(rect_bits(*ra), rect_bits(*rb), "op[{idx}] scissor clip");
        }
        (
            Some(ClipShape::RoundRect {
                rect: ra,
                radius: rada,
            }),
            Some(ClipShape::RoundRect {
                rect: rb,
                radius: radb,
            }),
        ) => {
            assert_eq!(rect_bits(*ra), rect_bits(*rb), "op[{idx}] round_rect clip");
            assert_eq!(
                rada.to_bits(),
                radb.to_bits(),
                "op[{idx}] round_rect radius"
            );
        }
        (Some(ClipShape::Path(pa)), Some(ClipShape::Path(pb))) => {
            assert_eq!(pa, pb, "op[{idx}] path clip mismatch");
        }
        _ => panic!("op[{idx}] clip variant mismatch"),
    }
}

fn assert_ops_bit_exact(a: &[Op], b: &[Op], step_idx: usize) {
    assert_balanced_ops(a);
    assert_balanced_ops(b);
    assert_eq!(
        a.len(),
        b.len(),
        "step {step_idx}: canvas command count mismatch"
    );
    for (idx, (oa, ob)) in a.iter().zip(b.iter()).enumerate() {
        match (oa, ob) {
            (Op::Path(pa), Op::Path(pb)) => {
                assert_eq!(pa.path, pb.path, "step {step_idx} op[{idx}] path mismatch");
                assert_fill_style_bit_exact(&pa.fill, &pb.fill, idx);
                assert_stroke_style_bit_exact(&pa.stroke, &pb.stroke, idx);
            }
            (Op::PushTransform(ta), Op::PushTransform(tb)) => {
                assert_eq!(
                    ta.m.map(f32::to_bits),
                    tb.m.map(f32::to_bits),
                    "step {step_idx} op[{idx}] transform mismatch"
                );
            }
            (Op::PopTransform, Op::PopTransform) | (Op::PopLayer, Op::PopLayer) => {}
            (Op::PushLayer(la), Op::PushLayer(lb)) => {
                assert_layer_bit_exact(la, lb, idx);
            }
            (Op::Triangles(ta), Op::Triangles(tb)) => {
                assert_eq!(
                    ta.points.len(),
                    tb.points.len(),
                    "step {step_idx} op[{idx}] triangles point count"
                );
                for (pt_a, pt_b) in ta.points.iter().zip(tb.points.iter()) {
                    assert_eq!(
                        pt_a.map(f32::to_bits),
                        pt_b.map(f32::to_bits),
                        "step {step_idx} op[{idx}] triangle point"
                    );
                }
                assert_eq!(
                    ta.colors.len(),
                    tb.colors.len(),
                    "step {step_idx} op[{idx}] triangles color count"
                );
                for (ca, cb) in ta.colors.iter().zip(tb.colors.iter()) {
                    assert_eq!(
                        color_bits(*ca),
                        color_bits(*cb),
                        "step {step_idx} op[{idx}] triangle color"
                    );
                }
                assert_eq!(
                    ta.indices, tb.indices,
                    "step {step_idx} op[{idx}] triangle indices"
                );
            }
            (Op::Glyphs(ga), Op::Glyphs(gb)) => {
                assert_eq!(
                    ga.em.to_bits(),
                    gb.em.to_bits(),
                    "step {step_idx} op[{idx}] glyph em"
                );
                assert_eq!(
                    ga.raster_scale.to_bits(),
                    gb.raster_scale.to_bits(),
                    "step {step_idx} op[{idx}] glyph raster_scale"
                );
                assert_eq!(
                    ga.sprites.len(),
                    gb.sprites.len(),
                    "step {step_idx} op[{idx}] glyph sprite count"
                );
                for (sa, sb) in ga.sprites.iter().zip(gb.sprites.iter()) {
                    assert_eq!(sa.x.to_bits(), sb.x.to_bits());
                    assert_eq!(sa.y.to_bits(), sb.y.to_bits());
                    assert_eq!(sa.w.to_bits(), sb.w.to_bits());
                    assert_eq!(sa.h.to_bits(), sb.h.to_bits());
                    assert_eq!(sa.uv.map(f32::to_bits), sb.uv.map(f32::to_bits));
                    assert_eq!(color_bits(sa.color), color_bits(sb.color));
                    assert_eq!(sa.atlas, sb.atlas);
                }
                assert_eq!(
                    ga.source.as_ref().map(|s| s.text.as_str()),
                    gb.source.as_ref().map(|s| s.text.as_str()),
                    "step {step_idx} op[{idx}] glyph text mismatch"
                );
            }
            _ => panic!("step {step_idx} op[{idx}] variant mismatch: {oa:?} vs {ob:?}"),
        }
    }
}

fn build_multi_shot_sakuga_cutscene() -> Arc<Cutscene> {
    let mut sheet = XSheet::new();
    sheet.push_cel(0, 2).push_cel(1, 2).push_cel(2, 2);

    let bg_layer = LayerAnimation::new("distant_ridge")
        .with_depth(ParallaxDepth::FAR_BG)
        .with_cels(vec![make_cel(
            220.0,
            Color::rgb(0.14, 0.17, 0.30),
            Color::rgb(0.06, 0.08, 0.15),
        )])
        .with_z_order(-10);

    let hero_layer = LayerAnimation::new("hero")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Loop)
        .with_cels(vec![
            make_cel(38.0, Color::rgb(0.92, 0.28, 0.30), Color::BLACK),
            make_cel(42.0, Color::rgb(0.96, 0.42, 0.25), Color::BLACK),
            make_cel(46.0, Color::rgb(1.0, 0.60, 0.22), Color::BLACK),
        ])
        .with_sheet(sheet)
        .with_transform_track(
            KeyTrack::new()
                .with_key(
                    0.0,
                    Transform2d::from_position(Vec2::new(360.0, 360.0)),
                    Curve::ANIME_SNAP,
                )
                .with_key(
                    16.0,
                    Transform2d::from_position(Vec2::new(820.0, 340.0)),
                    Curve::Linear,
                ),
        )
        .with_opacity_track(KeyTrack::new().with_key(0.0, 0.9, Curve::Linear).with_key(
            16.0,
            1.0,
            Curve::Linear,
        ))
        .with_afterimage(AfterimageConfig {
            echo_count: 3,
            initial_alpha: 0.45,
            tint: Color::rgba(0.30, 0.82, 1.0, 0.70),
            offset_step: Vec2::new(-16.0, 0.0),
        })
        .with_z_order(10);

    let shot0 = Shot::new("approach", 16)
        .with_background(Color::rgb(0.05, 0.07, 0.14))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(580.0, 360.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(700.0, 350.0)).with_zoom(1.22),
            ease_power: 2.0,
        })
        .with_layer(bg_layer.clone())
        .with_layer(hero_layer.clone())
        .with_speed_lines(SpeedLineClip::new(
            4.0,
            15.0,
            SpeedLines::radial(Vec2::new(640.0, 360.0), 140.0, 700.0),
        ))
        .with_smear(SmearClip::new(
            6.0,
            12.0,
            SmearArc {
                center: Vec2::new(640.0, 360.0),
                inner_radius: 56.0,
                outer_radius: 148.0,
                start_angle: -0.9,
                end_angle: 0.9,
                bands: vec![Color::rgba(0.35, 0.75, 1.0, 0.65), Color::WHITE],
                ink_edges: Some(InkOutline::new(Color::BLACK, 2.0)),
                segments: 10,
            },
        ))
        .with_transition_in(ShotTransition::fade_black(4))
        .with_transition_out(ShotTransition::SlashCut {
            angle_rad: -FRAC_PI_4,
            duration_frames: 4,
            glow_rgba: [0.35, 0.85, 1.0, 1.0],
            slash_width: 10.0,
        });

    let secondary_shake = TraumaShake::heavy_impact(77).to_impulse(8.0, 0.75, 24.0);
    let shot1 = Shot::new("clash", 18)
        .with_background(Color::rgb(0.12, 0.04, 0.07))
        .with_camera(CameraMotion::WhipPan {
            from: CameraPose::at(Vec2::new(540.0, 360.0)).with_zoom(1.15),
            to: CameraPose::at(Vec2::new(740.0, 355.0))
                .with_zoom(1.30)
                .with_roll(-0.06),
            snap_sharpness: 6.0,
        })
        .with_layer(bg_layer)
        .with_layer(hero_layer)
        .with_hit_stop(HitStop::new(5, 4).with_micro_jitter(3.5))
        .with_shake(ShakeImpulse::new(5.0, 0.95))
        .with_shake(secondary_shake)
        .with_slash(SlashClip::new(
            3.0,
            12.0,
            SlashRibbon {
                center: Vec2::new(640.0, 360.0),
                radius_x: 210.0,
                radius_y: 120.0,
                rotation: -0.25,
                start_angle: -1.5,
                end_angle: 1.3,
                max_width: 42.0,
                core_color: Color::WHITE,
                edge_color: Color::rgb(0.25, 0.82, 1.0),
                segments: 12,
            },
        ))
        .with_speed_lines(SpeedLineClip::new(
            0.0,
            16.0,
            SpeedLines::directional(0.15, VIEWPORT),
        ))
        .with_impact(ImpactClip::new(
            5,
            2,
            ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(640.0, 360.0)),
        ))
        .with_transition_in(ShotTransition::flash_white(4))
        .with_transition_out(ShotTransition::iris_black(4));

    Arc::new(
        Cutscene::new("sakuga_determinism_suite")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::CINEMASCOPE)
            .add_shot(shot0)
            .add_shot(shot1)
            .add_audio(AudioCue::new("bgm_theme", AudioChannel::Bgm, 0).with_volume(0.85))
            .add_audio(AudioCue::new("dash_whoosh", AudioChannel::Sfx, 6))
            .add_audio(AudioCue::new("blade_clash", AudioChannel::Sfx, 21).with_pan(0.25))
            .add_event(EventCue::new("scene_start", 0))
            .add_event(EventCue::new("cut_to_clash", 16).with_payload("shot_1"))
            .add_event(EventCue::new("hit_connect", 21))
            .add_subtitle(
                SubtitleCue::new("Closing the distance.", 0, 14)
                    .with_speaker("Aoi")
                    .with_reveal_frames(6),
            )
            .add_subtitle(
                SubtitleCue::new("Now—break through!", 16, 33)
                    .with_speaker("Ren")
                    .with_emphasis(SubtitleEmphasis::Dramatic),
            ),
    )
}

#[test]
fn deterministic_playback_matches_across_independent_runs() {
    let cutscene_a = build_multi_shot_sakuga_cutscene();
    let cutscene_b = build_multi_shot_sakuga_cutscene();
    let total_frames = cutscene_a.total_frames();
    assert_eq!(total_frames, 34);

    let mut player_a = CutscenePlayer::new(cutscene_a);
    let mut player_b = CutscenePlayer::new(cutscene_b);
    let world_a = World::new();
    let world_b = World::new();

    let frame_dt = FrameRate::FPS_24.frame_duration_secs();
    let mut saw_shot_0 = false;
    let mut saw_shot_1 = false;
    let mut saw_hit_stop = false;
    let mut saw_nonzero_shake = false;
    let mut total_cues = 0usize;

    for step_idx in 0..=(total_frames as usize) {
        let dt = if step_idx == 0 { 0.0 } else { frame_dt };
        let cues_a = player_a.step(dt);
        let cues_b = player_b.step(dt);
        assert_eq!(cues_a, cues_b, "step {step_idx}: fired cues diverged");
        total_cues += cues_a.len();

        let sample_a = player_a.sample(false).expect("sample A");
        let sample_b = player_b.sample(false).expect("sample B");
        assert_frame_sample_bit_exact(&sample_a, &sample_b, step_idx);

        if sample_a.shot_index == 0 {
            saw_shot_0 = true;
        }
        if sample_a.shot_index == 1 {
            saw_shot_1 = true;
        }
        if sample_a.hit_stop_active {
            saw_hit_stop = true;
        }
        if !sample_a.camera_shake.is_zero() {
            saw_nonzero_shake = true;
        }

        let mut canvas_a = Canvas::new();
        let mut canvas_b = Canvas::new();
        player_a.paint(&world_a, &mut canvas_a, VIEWPORT, false);
        player_b.paint(&world_b, &mut canvas_b, VIEWPORT, false);

        let ops_a = &canvas_a.scene().commands;
        let ops_b = &canvas_b.scene().commands;
        assert!(!ops_a.is_empty(), "step {step_idx}: expected painted ops");
        assert_ops_bit_exact(ops_a, ops_b, step_idx);
    }

    assert!(saw_shot_0, "expected to visit shot 0");
    assert!(saw_shot_1, "expected to visit shot 1");
    assert!(saw_hit_stop, "expected to observe active hit-stop");
    assert!(saw_nonzero_shake, "expected to observe non-zero shake");
    assert!(total_cues >= 10, "expected full set of emitted cues");
    assert_eq!(player_a.state(), PlaybackState::Finished);
    assert_eq!(player_b.state(), PlaybackState::Finished);
}

fn extract_layer_transform_and_cel(ops: &[Op]) -> (Affine, Path, Color) {
    let mut transform_depth = 0usize;
    let mut plane_affine = None;
    let mut drawn_cel = None;

    for op in ops {
        match op {
            Op::PushTransform(affine) => {
                if transform_depth == 0 && plane_affine.is_none() {
                    plane_affine = Some(*affine);
                }
                transform_depth += 1;
            }
            Op::PopTransform => {
                transform_depth = transform_depth.saturating_sub(1);
            }
            Op::Path(path_op) if transform_depth > 0 && drawn_cel.is_none() => {
                if let Some(fill) = &path_op.fill {
                    drawn_cel = Some((path_op.path.clone(), fill.color));
                }
            }
            _ => {}
        }
    }

    let affine = plane_affine.expect("expected layer camera PushTransform");
    let (path, color) = drawn_cel.expect("expected drawn cel path inside layer transform");
    (affine, path, color)
}

#[test]
fn cadence_on_twos_holds_cel_while_camera_dollies_smoothly_on_ones() {
    let cels = vec![
        make_cel(24.0, Color::rgb(0.95, 0.25, 0.25), Color::BLACK),
        make_cel(42.0, Color::rgb(0.25, 0.90, 0.35), Color::BLACK),
        make_cel(60.0, Color::rgb(0.25, 0.50, 0.95), Color::BLACK),
        make_cel(78.0, Color::rgb(0.95, 0.80, 0.20), Color::BLACK),
    ];
    let sheet = XSheet::from_pattern(&[0, 1, 2, 3], Cadence::OnTwos);
    let layer = LayerAnimation::new("hero_on_twos")
        .with_depth(ParallaxDepth::STAGE)
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::Once)
        .with_cels(cels)
        .with_sheet(sheet);

    let shot = Shot::new("dolly_pass", 8)
        .with_letterbox(Letterbox::NONE)
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(520.0, 360.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(760.0, 360.0)).with_zoom(1.35),
            ease_power: 1.0,
        })
        .with_layer(layer.clone());

    let cutscene = Arc::new(
        Cutscene::new("on_twos_vs_on_ones")
            .with_letterbox(Letterbox::NONE)
            .add_shot(shot),
    );
    let mut player = CutscenePlayer::new(cutscene);
    let world = World::new();

    let mut poses = Vec::with_capacity(8);
    let mut affines = Vec::with_capacity(8);
    let mut cel_paths = Vec::with_capacity(8);
    let mut cel_colors = Vec::with_capacity(8);

    for f in 0..8u64 {
        player.seek_frame(f as f64);
        let sample = player.sample(false).expect("sample");
        assert_eq!(
            layer.sample_cel_index(sample.effective_shot_frame),
            Some((f / 2) as usize)
        );

        let mut canvas = Canvas::new();
        player.paint(&world, &mut canvas, VIEWPORT, false);
        assert_balanced_ops(&canvas.scene().commands);
        let (affine, path, color) = extract_layer_transform_and_cel(&canvas.scene().commands);

        poses.push(sample.camera_pose);
        affines.push(affine);
        cel_paths.push(path);
        cel_colors.push(color);
    }

    // Core anime invariant part 1: cel artwork holds identically across each even/odd pair on 2s,
    // and switches cleanly at every 2-frame boundary.
    for pair in 0..4usize {
        let even = pair * 2;
        let odd = even + 1;
        assert_eq!(
            cel_paths[even], cel_paths[odd],
            "cel path must hold identically on frames {even} and {odd}"
        );
        assert_eq!(
            color_bits(cel_colors[even]),
            color_bits(cel_colors[odd]),
            "cel color must hold identically on frames {even} and {odd}"
        );
        if pair > 0 {
            let prev = even - 1;
            assert_ne!(
                cel_paths[prev], cel_paths[even],
                "cel path must advance between frames {prev} and {even}"
            );
            assert_ne!(
                color_bits(cel_colors[prev]),
                color_bits(cel_colors[even]),
                "cel color must advance between frames {prev} and {even}"
            );
        }
    }

    // Core anime invariant part 2: camera Dolly advances smoothly every single frame on 1s.
    for f in 1..8usize {
        assert!(
            poses[f].focus.x > poses[f - 1].focus.x + 1.0,
            "camera focus.x must advance on frame {f} (prev={}, cur={})",
            poses[f - 1].focus.x,
            poses[f].focus.x
        );
        assert!(
            poses[f].zoom > poses[f - 1].zoom + 1.0e-3,
            "camera zoom must advance on frame {f} (prev={}, cur={})",
            poses[f - 1].zoom,
            poses[f].zoom
        );
        assert_ne!(
            affines[f].m.map(f32::to_bits),
            affines[f - 1].m.map(f32::to_bits),
            "painted camera affine must change every single frame at frame {f}"
        );
    }
}

fn count_filled_paths_with_color(ops: &[Op], target: Color) -> usize {
    let target_bits = color_bits(target);
    ops.iter()
        .filter(|op| {
            matches!(
                op,
                Op::Path(path_op)
                    if path_op
                        .fill
                        .as_ref()
                        .is_some_and(|fill| fill.gradient.is_none() && color_bits(fill.color) == target_bits)
            )
        })
        .count()
}

#[test]
fn hit_stop_freezes_action_without_post_freeze_teleport_while_impact_alternates() {
    let hero_layer = LayerAnimation::new("striker")
        .with_cadence(Cadence::OnOnes)
        .with_cels(vec![make_cel(
            36.0,
            Color::rgb(0.20, 0.55, 0.90),
            Color::rgb(0.10, 0.12, 0.22),
        )])
        .with_transform_track(
            KeyTrack::new()
                .with_key(
                    0.0,
                    Transform2d::from_position(Vec2::new(200.0, 360.0)),
                    Curve::Linear,
                )
                .with_key(
                    16.0,
                    Transform2d::from_position(Vec2::new(1000.0, 360.0)),
                    Curve::Linear,
                ),
        );

    let impact_clip = ImpactClip::new(
        4,
        4,
        ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(640.0, 360.0)),
    )
    .with_polarity_alternate(true);

    let shot = Shot::new("impact_clash", 16)
        .with_background(Color::rgb(0.05, 0.06, 0.10))
        .with_letterbox(Letterbox::NONE)
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(500.0, 360.0)),
            to: CameraPose::at(Vec2::new(800.0, 360.0)),
            ease_power: 1.0,
        })
        .with_layer(hero_layer.clone())
        .with_hit_stop(HitStop::new(4, 4).with_micro_jitter(2.5))
        .with_impact(impact_clip);

    let cutscene = Arc::new(
        Cutscene::new("hit_stop_contract")
            .with_letterbox(Letterbox::NONE)
            .add_shot(shot),
    );
    let mut player = CutscenePlayer::new(cutscene);
    let world = World::new();

    // Pre-freeze frame 3 advances normally.
    player.seek_frame(3.0);
    let s3 = player.sample(false).expect("frame 3");
    assert!(!s3.hit_stop_active);
    assert!((s3.effective_shot_frame - 3.0).abs() < 1.0e-9);
    let pre_step_focus = s3.camera_pose.focus.x;
    let pre_step_layer_x = hero_layer
        .sample_transform(s3.effective_shot_frame)
        .position
        .x;

    // Raw frames 4, 5, 6, 7: action stays frozen at effective frame 4.0 while ImpactClip alternates polarity.
    let mut frozen_focus_x = None;
    let mut frozen_layer_x = None;
    for raw in 4..8u64 {
        player.seek_frame(raw as f64);
        let s = player.sample(false).expect("frozen sample");
        assert!(s.hit_stop_active, "expected hit-stop active at raw={raw}");
        assert!(
            (s.effective_shot_frame - 4.0).abs() < 1.0e-9,
            "expected effective_shot_frame=4.0 at raw={raw}, got {}",
            s.effective_shot_frame
        );

        let cur_focus_x = s.camera_pose.focus.x;
        let cur_layer_x = hero_layer
            .sample_transform(s.effective_shot_frame)
            .position
            .x;
        match frozen_focus_x {
            None => {
                frozen_focus_x = Some(cur_focus_x);
                frozen_layer_x = Some(cur_layer_x);
            }
            Some(expected_focus) => {
                assert_eq!(
                    cur_focus_x.to_bits(),
                    expected_focus.to_bits(),
                    "camera pose must remain frozen at raw={raw}"
                );
                assert_eq!(
                    cur_layer_x.to_bits(),
                    frozen_layer_x.unwrap().to_bits(),
                    "layer transform must remain frozen at raw={raw}"
                );
            }
        }

        // Verify ImpactClip alternates BlackOnWhite / WhiteOnBlack on consecutive raw frames.
        let expected_polarity = if (raw - 4).is_multiple_of(2) {
            ImpactPolarity::BlackOnWhite
        } else {
            ImpactPolarity::WhiteOnBlack
        };
        assert_eq!(
            impact_clip.active_impact(raw).map(|imp| imp.polarity),
            Some(expected_polarity),
            "expected alternating impact polarity at raw={raw}"
        );

        // Verify polarity inversion directly in the painted Canvas display list.
        let mut canvas = Canvas::new();
        player.paint(&world, &mut canvas, VIEWPORT, false);
        let ops = &canvas.scene().commands;
        assert_balanced_ops(ops);
        let white_fills = count_filled_paths_with_color(ops, Color::WHITE);
        let black_fills = count_filled_paths_with_color(ops, Color::BLACK);
        if expected_polarity == ImpactPolarity::BlackOnWhite {
            assert_eq!(white_fills, 1, "raw={raw}: expected white flash backdrop");
            assert_eq!(
                black_fills, 28,
                "raw={raw}: expected 28 black starburst spikes"
            );
        } else {
            assert_eq!(
                black_fills, 1,
                "raw={raw}: expected black inversion backdrop"
            );
            assert_eq!(
                white_fills, 28,
                "raw={raw}: expected 28 white starburst spikes"
            );
        }
    }

    // Raw frame 8: freeze releases continuously at effective frame 4.0 (zero teleport!).
    player.seek_frame(8.0);
    let s8 = player.sample(false).expect("frame 8");
    assert!(!s8.hit_stop_active);
    assert!((s8.effective_shot_frame - 4.0).abs() < 1.0e-9);
    assert_eq!(
        s8.camera_pose.focus.x.to_bits(),
        frozen_focus_x.unwrap().to_bits(),
        "post-freeze release must not teleport camera"
    );
    assert_eq!(
        hero_layer
            .sample_transform(s8.effective_shot_frame)
            .position
            .x
            .to_bits(),
        frozen_layer_x.unwrap().to_bits(),
        "post-freeze release must not teleport layer transform"
    );
    assert!(impact_clip.active_impact(8).is_none());
    let mut canvas8 = Canvas::new();
    player.paint(&world, &mut canvas8, VIEWPORT, false);
    assert_eq!(
        count_filled_paths_with_color(&canvas8.scene().commands, Color::WHITE),
        0
    );
    assert_eq!(
        count_filled_paths_with_color(&canvas8.scene().commands, Color::BLACK),
        0
    );

    // Raw frame 9: advances by exactly 1 action frame (to effective frame 5.0), matching the
    // pre-freeze per-frame velocity rather than skipping ahead by the freeze duration.
    player.seek_frame(9.0);
    let s9 = player.sample(false).expect("frame 9");
    assert!(!s9.hit_stop_active);
    assert!((s9.effective_shot_frame - 5.0).abs() < 1.0e-9);

    let pre_focus_delta = frozen_focus_x.unwrap() - pre_step_focus;
    let post_focus_delta = s9.camera_pose.focus.x - frozen_focus_x.unwrap();
    assert!(
        (post_focus_delta - pre_focus_delta).abs() < 1.0e-3,
        "camera velocity across hit-stop should stay continuous (pre={pre_focus_delta}, post={post_focus_delta})"
    );

    let pre_layer_delta = frozen_layer_x.unwrap() - pre_step_layer_x;
    let post_layer_delta = hero_layer
        .sample_transform(s9.effective_shot_frame)
        .position
        .x
        - frozen_layer_x.unwrap();
    assert!(
        (post_layer_delta - pre_layer_delta).abs() < 1.0e-3,
        "layer velocity across hit-stop should stay continuous (pre={pre_layer_delta}, post={post_layer_delta})"
    );
}

#[test]
fn reduced_motion_tames_shake_and_impact_while_preserving_cutscene_progress() {
    let cel = make_cel(48.0, Color::rgb(0.90, 0.30, 0.25), Color::BLACK);
    let shot0 = Shot::new("opening", 6)
        .with_background(Color::rgb(0.06, 0.08, 0.14))
        .with_layer(LayerAnimation::new("hero").with_cels(vec![cel.clone()]))
        .with_shake(ShakeImpulse::new(1.0, 0.95))
        .with_impact(ImpactClip::new(
            2,
            2,
            ImpactFrame::new(ImpactPolarity::BlackOnWhite, Vec2::new(640.0, 360.0)),
        ))
        .with_speed_lines(SpeedLineClip::new(
            0.0,
            6.0,
            SpeedLines::radial(Vec2::new(640.0, 360.0), 120.0, 620.0),
        ))
        .with_transition_out(ShotTransition::flash_white(4));
    let shot1 = Shot::new("climax", 6)
        .with_background(Color::rgb(0.14, 0.05, 0.08))
        .with_layer(LayerAnimation::new("hero_finisher").with_cels(vec![cel]))
        .with_transition_in(ShotTransition::flash_white(4));

    let cutscene = Arc::new(
        Cutscene::new("reduced_motion_contract")
            .with_frame_rate(FrameRate::FPS_24)
            .add_shot(shot0)
            .add_shot(shot1)
            .add_audio(AudioCue::new("bgm_intro", AudioChannel::Bgm, 0))
            .add_audio(AudioCue::new("impact_boom", AudioChannel::Sfx, 2))
            .add_audio(AudioCue::new("finisher_chord", AudioChannel::Bgm, 6))
            .add_event(EventCue::new("strike_landed", 2))
            .add_event(EventCue::new("epilogue_ready", 9))
            .add_subtitle(SubtitleCue::new("Hold steady!", 0, 6).with_speaker("Aoi"))
            .add_subtitle(
                SubtitleCue::new("Finished.", 6, 12)
                    .with_speaker("Ren")
                    .with_emphasis(SubtitleEmphasis::Dramatic),
            ),
    );

    let mut sim_normal = Sim::new();
    sim_normal
        .world()
        .insert_resource(Viewport::new(1280.0, 720.0));
    sim_normal.app.add_plugin(AnimationPlugin);
    let ent_normal = AnimationStage::spawn(sim_normal.world(), Arc::clone(&cutscene));

    let mut sim_reduced = Sim::new();
    sim_reduced
        .world()
        .insert_resource(Viewport::new(1280.0, 720.0));
    publish_system_appearance(
        sim_reduced.world(),
        SystemAppearance {
            reduced_motion: true,
            ..SystemAppearance::default()
        },
    );
    sim_reduced.app.add_plugin(AnimationPlugin);
    let ent_reduced = AnimationStage::spawn(sim_reduced.world(), Arc::clone(&cutscene));

    let step_dt = Duration::from_secs_f64(FrameRate::FPS_24.frame_duration_secs());
    let mut saw_tamed_shake = false;
    let mut saw_softened_impact = false;
    let mut all_cues_normal = Vec::new();
    let mut all_cues_reduced = Vec::new();

    for step_idx in 0..=12usize {
        if step_idx > 0 {
            sim_normal.advance(step_dt);
            sim_reduced.advance(step_dt);
        }

        let painted_normal = frame(&mut sim_normal.app);
        let painted_reduced = frame(&mut sim_reduced.app);
        assert_balanced_draws(&painted_normal.draws);
        assert_balanced_draws(&painted_reduced.draws);

        let normal_reduced_flag = motion::reduced_motion(sim_normal.app.world());
        let reduced_flag = motion::reduced_motion(sim_reduced.app.world());
        assert!(!normal_reduced_flag);
        assert!(reduced_flag);

        let stage_normal = sim_normal
            .world()
            .get_mut::<AnimationStage>(ent_normal)
            .expect("normal stage");
        let cues_n = stage_normal.take_cues();
        let state_n = stage_normal.player().state();
        let sample_n = stage_normal
            .player()
            .sample(normal_reduced_flag)
            .expect("normal sample");

        let stage_reduced = sim_reduced
            .world()
            .get_mut::<AnimationStage>(ent_reduced)
            .expect("reduced stage");
        let cues_r = stage_reduced.take_cues();
        let state_r = stage_reduced.player().state();
        let sample_r = stage_reduced
            .player()
            .sample(reduced_flag)
            .expect("reduced sample");

        // Shots, subtitles, audio/event cues, and completion progress identically.
        assert_eq!(
            cues_n, cues_r,
            "step {step_idx}: cues must match identically"
        );
        assert_eq!(
            state_n, state_r,
            "step {step_idx}: playback state must match"
        );
        assert_eq!(sample_n.global_frame_index, sample_r.global_frame_index);
        assert_eq!(sample_n.shot_index, sample_r.shot_index);
        assert_eq!(sample_n.shot_name, sample_r.shot_name);
        assert_eq!(sample_n.active_subtitle, sample_r.active_subtitle);

        all_cues_normal.extend(cues_n);
        all_cues_reduced.extend(cues_r);

        // Camera shake is strictly zeroed under reduced_motion while active in normal mode.
        assert_eq!(sample_r.camera_shake, ShakeOffset::ZERO);
        if !sample_n.camera_shake.is_zero() {
            saw_tamed_shake = true;
        }

        // On impact frames (2 and 3), reduced_motion softens starburst spikes to a radial halo + ring.
        if sample_n.shot_index == 0
            && (sample_n.global_frame_index == 2 || sample_n.global_frame_index == 3)
        {
            let normal_paths = painted_normal
                .draws
                .iter()
                .filter(|p| matches!(p.op, Op::Path(_)))
                .count();
            let reduced_paths = painted_reduced
                .draws
                .iter()
                .filter(|p| matches!(p.op, Op::Path(_)))
                .count();
            assert!(
                normal_paths >= reduced_paths + 20,
                "frame {}: expected reduced_motion to soften impact starburst (normal={normal_paths}, reduced={reduced_paths})",
                sample_n.global_frame_index
            );
            let has_radial_halo = painted_reduced.draws.iter().any(|p| {
                matches!(
                    &p.op,
                    Op::Path(path_op)
                        if path_op
                            .fill
                            .as_ref()
                            .and_then(|f| f.gradient.as_ref())
                            .is_some_and(|g| matches!(g.as_ref(), PathGradient::Radial { .. }))
                )
            });
            assert!(
                has_radial_halo,
                "frame {}: expected soft radial halo under reduced_motion",
                sample_n.global_frame_index
            );
            saw_softened_impact = true;
        }
    }

    assert!(saw_tamed_shake, "expected non-zero shake to be tamed");
    assert!(saw_softened_impact, "expected impact frames to be softened");
    assert_eq!(all_cues_normal, all_cues_reduced);
    assert!(all_cues_reduced
        .iter()
        .any(|c| matches!(c, FiredCue::Audio(a) if a.id == "finisher_chord")));
    assert!(all_cues_reduced
        .iter()
        .any(|c| matches!(c, FiredCue::SubtitleStarted(s) if s.text == "Finished.")));
    assert_eq!(
        sim_normal
            .world()
            .get::<AnimationStage>(ent_normal)
            .unwrap()
            .player()
            .state(),
        PlaybackState::Finished
    );
    assert_eq!(
        sim_reduced
            .world()
            .get::<AnimationStage>(ent_reduced)
            .unwrap()
            .player()
            .state(),
        PlaybackState::Finished
    );

    // Verify per-stage reduced_motion_override works in both directions.
    sim_reduced
        .world()
        .get_mut::<AnimationStage>(ent_reduced)
        .unwrap()
        .player_mut()
        .seek_frame(2.0);
    let reduced_at_2 = frame(&mut sim_reduced.app);
    let reduced_paths_2 = reduced_at_2
        .draws
        .iter()
        .filter(|p| matches!(p.op, Op::Path(_)))
        .count();

    sim_reduced
        .world()
        .get_mut::<AnimationStage>(ent_reduced)
        .unwrap()
        .set_reduced_motion_override(Some(false));
    let forced_full_at_2 = frame(&mut sim_reduced.app);
    let forced_full_paths_2 = forced_full_at_2
        .draws
        .iter()
        .filter(|p| matches!(p.op, Op::Path(_)))
        .count();
    assert!(
        forced_full_paths_2 >= reduced_paths_2 + 20,
        "override Some(false) must restore full impact motion (full={forced_full_paths_2}, reduced={reduced_paths_2})"
    );
}

#[test]
fn manual_clock_stage_lifecycle_emits_cues_and_cleans_up_on_despawn() {
    let cutscene_a = Arc::new(
        Cutscene::new("stage_a")
            .with_frame_rate(FrameRate::FPS_24)
            .add_shot(
                Shot::new("act_1", 6).with_layer(LayerAnimation::new("hero_a").with_cels(vec![
                    make_cel(50.0, Color::rgb(0.95, 0.30, 0.30), Color::BLACK),
                ])),
            )
            .add_shot(
                Shot::new("act_2", 6).with_layer(LayerAnimation::new("hero_a2").with_cels(vec![
                    make_cel(60.0, Color::rgb(0.30, 0.85, 0.95), Color::BLACK),
                ])),
            )
            // Intentionally add cues out of chronological order to verify chronological sorting.
            .add_event(EventCue::new("late_marker", 6).with_payload("s2"))
            .add_audio(AudioCue::new("mid_sfx", AudioChannel::Sfx, 3))
            .add_event(EventCue::new("mid_event", 3))
            .add_audio(AudioCue::new("act2_bgm", AudioChannel::Bgm, 6))
            .add_subtitle(SubtitleCue::new("Second beat!", 6, 12))
            .add_audio(AudioCue::new("open_bgm", AudioChannel::Bgm, 0))
            .add_event(EventCue::new("open_event", 0))
            .add_subtitle(SubtitleCue::new("Opening beat.", 0, 6).with_speaker("Kira")),
    );

    let cutscene_b = Arc::new(
        Cutscene::new("stage_b")
            .with_frame_rate(FrameRate::FPS_24)
            .with_loop_mode(LoopMode::Loop)
            .add_shot(Shot::new("ambient_loop", 12).with_layer(
                LayerAnimation::new("bg_orb").with_cels(vec![make_cel(
                    32.0,
                    Color::rgb(0.40, 0.90, 0.50),
                    Color::BLACK,
                )]),
            ))
            .add_audio(AudioCue::new("b_bgm", AudioChannel::Ambience, 0))
            .add_event(EventCue::new("b_pulse", 4)),
    );

    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(1280.0, 720.0));
    sim.app.add_plugin(AnimationPlugin);

    let entity_a = AnimationStage::spawn(sim.world(), cutscene_a);
    let entity_b = AnimationStage::spawn(sim.world(), cutscene_b);

    let slot_a = sim.world().get::<AnimationStage>(entity_a).unwrap().slot();
    let slot_b = sim.world().get::<AnimationStage>(entity_b).unwrap().slot();
    assert_ne!(
        slot_a, slot_b,
        "simultaneous stages must allocate distinct SurfaceSlots"
    );

    // Frame 0 paints at t = 0.0, mounts both painters, and emits frame-0 cues in deterministic order.
    let f0 = frame(&mut sim.app);
    assert!(
        !f0.draws.is_empty(),
        "expected non-empty frame 0 draws at t=0"
    );
    assert_balanced_draws(&f0.draws);
    {
        let registry = sim
            .world()
            .resource::<CanvasRegistry>()
            .expect("CanvasRegistry installed by AnimationPlugin");
        assert!(registry.get(slot_a).is_some(), "stage A painter mounted");
        assert!(registry.get(slot_b).is_some(), "stage B painter mounted");
    }

    let stage_a0 = sim.world().get_mut::<AnimationStage>(entity_a).unwrap();
    assert!(stage_a0.player().elapsed_secs().abs() < 1.0e-12);
    assert!(stage_a0.player().global_frame().abs() < 1.0e-12);
    let cues_a0 = stage_a0.take_cues();
    assert_eq!(cues_a0.len(), 4);
    assert!(matches!(
        &cues_a0[0],
        FiredCue::ShotChanged { shot_index: 0, shot_name } if shot_name == "act_1"
    ));
    assert!(matches!(&cues_a0[1], FiredCue::Audio(a) if a.id == "open_bgm"));
    assert!(matches!(&cues_a0[2], FiredCue::Event(e) if e.name == "open_event"));
    assert!(matches!(&cues_a0[3], FiredCue::SubtitleStarted(s) if s.text == "Opening beat."));
    assert!(
        stage_a0.take_cues().is_empty(),
        "take_cues must drain pending queue"
    );

    let stage_b0 = sim.world().get_mut::<AnimationStage>(entity_b).unwrap();
    assert!(stage_b0.player().elapsed_secs().abs() < 1.0e-12);
    let cues_b0 = stage_b0.take_cues();
    assert_eq!(cues_b0.len(), 2);
    assert!(matches!(
        &cues_b0[0],
        FiredCue::ShotChanged { shot_index: 0, shot_name } if shot_name == "ambient_loop"
    ));
    assert!(matches!(&cues_b0[1], FiredCue::Audio(a) if a.id == "b_bgm"));

    // Step Sim's ManualClock forward by 7 frames at 24 fps -> crosses frames 3, 4, and 6.
    sim.advance(Duration::from_secs_f64(7.0 / 24.0));
    let f7 = frame(&mut sim.app);
    assert!(!f7.draws.is_empty());
    assert_balanced_draws(&f7.draws);

    // Stage A cues must arrive in strict chronological (frame, kind) order:
    // frame 3 Audio -> frame 3 Event -> frame 6 ShotChanged -> frame 6 Audio -> frame 6 Event -> frame 6 SubtitleStarted.
    let cues_a7 = sim
        .world()
        .get_mut::<AnimationStage>(entity_a)
        .unwrap()
        .take_cues();
    assert_eq!(cues_a7.len(), 6);
    assert!(matches!(&cues_a7[0], FiredCue::Audio(a) if a.id == "mid_sfx"));
    assert!(matches!(&cues_a7[1], FiredCue::Event(e) if e.name == "mid_event"));
    assert!(matches!(
        &cues_a7[2],
        FiredCue::ShotChanged { shot_index: 1, shot_name } if shot_name == "act_2"
    ));
    assert!(matches!(&cues_a7[3], FiredCue::Audio(a) if a.id == "act2_bgm"));
    assert!(matches!(&cues_a7[4], FiredCue::Event(e) if e.name == "late_marker"));
    assert!(matches!(&cues_a7[5], FiredCue::SubtitleStarted(s) if s.text == "Second beat!"));

    let cues_b7 = sim
        .world()
        .get_mut::<AnimationStage>(entity_b)
        .unwrap()
        .take_cues();
    assert_eq!(cues_b7.len(), 1);
    assert!(matches!(&cues_b7[0], FiredCue::Event(e) if e.name == "b_pulse"));

    // Despawn only stage A -> removes only slot_a from CanvasRegistry while stage B keeps playing and painting.
    despawn(sim.world(), entity_a);
    sim.advance(Duration::from_secs_f64(1.0 / 24.0));
    let f8 = frame(&mut sim.app);
    assert!(
        !f8.draws.is_empty(),
        "stage B must continue painting after stage A despawns"
    );
    assert_balanced_draws(&f8.draws);
    {
        let registry = sim
            .world()
            .resource::<CanvasRegistry>()
            .expect("CanvasRegistry");
        assert!(
            registry.get(slot_a).is_none(),
            "despawned stage A painter must be removed"
        );
        assert!(
            registry.get(slot_b).is_some(),
            "live stage B painter must remain mounted"
        );
    }
    let stage_b8 = sim.world().get::<AnimationStage>(entity_b).unwrap();
    assert!(
        (stage_b8.player().global_frame() - 8.0).abs() < 1.0e-5,
        "stage B must keep advancing cleanly"
    );

    // Despawn stage B -> registry becomes empty of both stage painters and draws clear out.
    despawn(sim.world(), entity_b);
    let f_empty = frame(&mut sim.app);
    assert!(f_empty.draws.is_empty());
    let registry = sim
        .world()
        .resource::<CanvasRegistry>()
        .expect("CanvasRegistry");
    assert!(
        registry.get(slot_b).is_none(),
        "despawned stage B painter must be removed"
    );
}

fn assert_json_roundtrip<T>(value: &T) -> T
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let json = serde_json::to_string(value).expect("serialize to serde_json");
    let decoded: T = serde_json::from_str(&json).expect("deserialize from serde_json");
    assert_eq!(&decoded, value, "serde_json round-trip mismatch for {json}");
    decoded
}

#[test]
fn serde_roundtrip_timing_camera_and_cue_metadata() {
    // FrameRate
    for rate in [
        FrameRate::FPS_24,
        FrameRate::FPS_23_976,
        FrameRate::FPS_30,
        FrameRate::FPS_60,
        FrameRate::new(12, 1).expect("valid custom rate"),
    ] {
        assert_json_roundtrip(&rate);
    }

    // XSheet
    let mut sheet = XSheet::new();
    sheet
        .push_cel(0, 2)
        .push_blank(1)
        .push_cel(1, 3)
        .push_cel(2, 2);
    let decoded_sheet = assert_json_roundtrip(&sheet);
    assert_eq!(decoded_sheet.total_frames(), 8);
    assert_eq!(decoded_sheet.sample(2, LoopMode::Once), None);
    assert_eq!(decoded_sheet.sample(4, LoopMode::Once), Some(1));

    // HitStop
    let hit_stop = HitStop::new(12, 4).with_micro_jitter(3.25);
    assert_json_roundtrip(&hit_stop);

    // TimeRemap
    let remap = TimeRemap::new()
        .with_segment(TimeRemapSegment::constant(4.0, 10.0, 0.25))
        .with_segment(TimeRemapSegment::ramp(10.0, 18.0, 0.25, 1.5));
    let decoded_remap = assert_json_roundtrip(&remap);
    assert_eq!(
        decoded_remap.remap_frame(14.0).to_bits(),
        remap.remap_frame(14.0).to_bits()
    );

    // Curve
    for curve in [
        Curve::Hold,
        Curve::Linear,
        Curve::ANIME_SNAP,
        Curve::ANTICIPATION,
        Curve::OVERSHOOT,
        Curve::EASE_OUT_EXPO,
        Curve::EASE_IN_EXPO,
        Curve::EASE_IN_OUT_CUBIC,
        Curve::SpringSettle {
            damping: 6.5,
            frequency: 2.25,
        },
    ] {
        let decoded = assert_json_roundtrip(&curve);
        assert_eq!(decoded.eval(0.37).to_bits(), curve.eval(0.37).to_bits());
    }

    // StageCamera
    let camera = StageCamera::new(Vec2::new(1920.0, 1080.0))
        .with_pose(
            CameraPose::at(Vec2::new(910.5, 520.25))
                .with_zoom(1.375)
                .with_roll(-0.125),
        )
        .with_fit(FitMode::Cover);
    assert_json_roundtrip(&camera);

    // ShakeImpulse
    let shake_a = ShakeImpulse::new(10.0, 0.875);
    let shake_b = TraumaShake::heavy_impact(9001).to_impulse(24.0, 0.95, 24.0);
    assert_json_roundtrip(&shake_a);
    assert_json_roundtrip(&shake_b);

    // Letterbox
    for letterbox in [
        Letterbox::NONE,
        Letterbox::CINEMASCOPE,
        Letterbox::DRAMATIC_STRIP,
        Letterbox::new(0.18).with_color(Color::rgba(0.04, 0.02, 0.08, 1.0)),
    ] {
        assert_json_roundtrip(&letterbox);
    }

    // SubtitleTrack
    let mut subtitles = SubtitleTrack::new();
    subtitles.push(
        SubtitleCue::new("Episode 01 — Crimson Horizon", 0, 24)
            .with_speaker("PROLOGUE")
            .with_emphasis(SubtitleEmphasis::TitleCard),
    );
    subtitles.push(
        SubtitleCue::new("刃が閃く！", 24, 48)
            .with_speaker("Aoi")
            .with_emphasis(SubtitleEmphasis::Dramatic)
            .with_reveal_frames(8),
    );
    subtitles
        .push(SubtitleCue::new("...quiet now.", 48, 64).with_emphasis(SubtitleEmphasis::Whisper));
    subtitles.push(SubtitleCue::new("Ready.", 64, 72));
    assert_json_roundtrip(&subtitles);

    // AudioTrack
    let mut audio = AudioTrack::new();
    audio.push(
        AudioCue::new("ost_main", AudioChannel::Bgm, 0)
            .with_volume(0.8)
            .with_pitch(1.0)
            .with_pan(0.0),
    );
    audio.push(
        AudioCue::new("katana_slash", AudioChannel::Sfx, 24)
            .with_volume(1.0)
            .with_pitch(1.125)
            .with_pan(-0.35),
    );
    audio.push(AudioCue::new("aoi_line_01", AudioChannel::Voice, 28).with_pan(0.25));
    audio.push(AudioCue::new("rain_loop", AudioChannel::Ambience, 0).with_volume(0.45));
    assert_json_roundtrip(&audio);

    // EventTrack
    let mut events = EventTrack::new();
    events.push(EventCue::new("title_shown", 0));
    events.push(EventCue::new("camera_cue", 24).with_payload("{\"zoom\":1.5}"));
    assert_json_roundtrip(&events);

    // ShotTransition (all variants)
    for transition in [
        ShotTransition::Cut,
        ShotTransition::fade_black(8),
        ShotTransition::flash_white(6),
        ShotTransition::iris_black(10),
        ShotTransition::WhipPan {
            angle_rad: 0.25,
            duration_frames: 6,
            streak_rgba: [0.2, 0.3, 0.5, 0.9],
        },
        ShotTransition::SlashCut {
            angle_rad: -FRAC_PI_4,
            duration_frames: 8,
            glow_rgba: [0.35, 0.85, 1.0, 1.0],
            slash_width: 12.0,
        },
    ] {
        assert_json_roundtrip(&transition);
    }
}
