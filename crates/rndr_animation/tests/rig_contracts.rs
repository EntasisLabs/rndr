use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_2, PI};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use rndr_animation::{
    onion_samples, wrap_angle, AnimatedFabrikChain, AnimatedTwoBoneIk, AnimationPlugin,
    AnimationStage, AnimeFaceRig, BendDirection, BlinkTrack, BoneDef, BoneLocal, BoneWeight,
    BoneWorld, BrowMood, Cadence, CameraMotion, CameraPose, CelFrame, CelShape, Curve, Cutscene,
    CutscenePlayer, DeformMesh, EyeState, FabrikChain, FaceAttachment, FiredCue, FrameRate,
    FrameSample, InkOutline, KeyTrack, Lattice2d, LatticeTrack, Letterbox, LipSyncTrack, LoopMode,
    MeshCel, OnionSkinConfig, OutlineLoop, ParallaxDepth, PlaybackState, Pose2d, PoseLibrary,
    PoseTrack, RigLayer, RigSlot, Shot, Skeleton2d, SkeletonDebugStyle, SpringBoneChain,
    SpringBoneConfig, SpringBoneState, SubtitleCue, SubtitleEmphasis, Transform2d, TwoBoneIk, Vec2,
    Viseme,
};
use rndr_core::{publish_system_appearance, Color, Rect, Sim, SystemAppearance, Viewport, World};
use rndr_paint::{frame, Canvas, ClipShape, FillStyle, Op, Path, Placed, SceneLayer, StrokeStyle};
use serde::{de::DeserializeOwned, Serialize};

const VIEWPORT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1280.0,
    h: 720.0,
};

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

fn assert_pose_bit_exact(a: &Pose2d, b: &Pose2d, label: &str) {
    assert_eq!(
        a.locals.len(),
        b.locals.len(),
        "{label}: pose bone count mismatch"
    );
    for (idx, (la, lb)) in a.locals.iter().zip(b.locals.iter()).enumerate() {
        assert_eq!(
            vec2_bits(la.translation),
            vec2_bits(lb.translation),
            "{label}: bone {idx} translation mismatch"
        );
        assert_eq!(
            la.rotation.to_bits(),
            lb.rotation.to_bits(),
            "{label}: bone {idx} rotation mismatch"
        );
        assert_eq!(
            vec2_bits(la.scale),
            vec2_bits(lb.scale),
            "{label}: bone {idx} scale mismatch"
        );
    }
}

fn assert_world_bones_bit_exact(a: &[BoneWorld], b: &[BoneWorld], label: &str) {
    assert_eq!(a.len(), b.len(), "{label}: world bone count mismatch");
    for (idx, (wa, wb)) in a.iter().zip(b.iter()).enumerate() {
        assert_eq!(
            wa.affine.m.map(f32::to_bits),
            wb.affine.m.map(f32::to_bits),
            "{label}: bone {idx} affine mismatch"
        );
        assert_eq!(
            vec2_bits(wa.origin),
            vec2_bits(wb.origin),
            "{label}: bone {idx} origin mismatch"
        );
        assert_eq!(
            vec2_bits(wa.tip),
            vec2_bits(wb.tip),
            "{label}: bone {idx} tip mismatch"
        );
        assert_eq!(
            wa.world_rotation.to_bits(),
            wb.world_rotation.to_bits(),
            "{label}: bone {idx} world_rotation mismatch"
        );
    }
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

fn make_capsule_cel(rx: f32, ry: f32, fill: Color) -> CelFrame {
    CelFrame::new().with_shape(
        CelShape::new(Path::ellipse([rx * 0.5, 0.0], [rx, ry]))
            .with_fill(fill)
            .with_outline(InkOutline::new(Color::rgb(0.08, 0.06, 0.12), 2.5)),
    )
}

fn build_full_wave2_rig_cutscene() -> Arc<Cutscene> {
    let mut skeleton = Skeleton2d::new();
    let root =
        skeleton.add_bone(BoneDef::new("torso", None, 60.0).with_rest(
            BoneLocal::from_translation(Vec2::new(560.0, 420.0)).with_rotation(-FRAC_PI_2),
        ));
    let head = skeleton.add_bone(
        BoneDef::new("head", Some(root), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(60.0, 0.0))),
    );
    let upper_arm = skeleton.add_bone(
        BoneDef::new("upper_arm", Some(root), 56.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(48.0, 10.0)).with_rotation(0.4)),
    );
    let forearm = skeleton.add_bone(
        BoneDef::new("forearm", Some(upper_arm), 52.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(56.0, 0.0)).with_rotation(0.25)),
    );
    let tail_0 = skeleton.add_bone(
        BoneDef::new("tail_0", Some(root), 42.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(14.0, -10.0)).with_rotation(PI)),
    );
    let tail_1 = skeleton.add_bone(
        BoneDef::new("tail_1", Some(tail_0), 38.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(42.0, 0.0))),
    );
    let tail_2 = skeleton.add_bone(
        BoneDef::new("tail_2", Some(tail_1), 34.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(38.0, 0.0))),
    );
    let scarf_0 = skeleton.add_bone(
        BoneDef::new("scarf_0", Some(root), 38.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(54.0, -6.0)).with_rotation(2.35)),
    );
    let scarf_1 = skeleton.add_bone(
        BoneDef::new("scarf_1", Some(scarf_0), 36.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(38.0, 0.0))),
    );
    let scarf_2 = skeleton.add_bone(
        BoneDef::new("scarf_2", Some(scarf_1), 34.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(36.0, 0.0))),
    );

    let rest_pose = skeleton.rest_pose();
    let mut dash_pose = rest_pose.clone();
    dash_pose.set_translation(root, Vec2::new(710.0, 398.0));
    dash_pose.set_rotation(root, -FRAC_PI_2 + 0.16);
    dash_pose.set_rotation(head, -0.10);

    let mut settle_pose = rest_pose.clone();
    settle_pose.set_translation(root, Vec2::new(730.0, 412.0));
    settle_pose.set_rotation(root, -FRAC_PI_2 + 0.04);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, rest_pose, Curve::ANIME_SNAP)
        .with_key(9.0, dash_pose, Curve::EASE_OUT_EXPO)
        .with_key(18.0, settle_pose, Curve::Linear);

    let arm_ik = AnimatedTwoBoneIk::new(
        upper_arm,
        forearm,
        KeyTrack::new()
            .with_key(0.0, Vec2::new(665.0, 365.0), Curve::ANIME_SNAP)
            .with_key(9.0, Vec2::new(820.0, 310.0), Curve::EASE_OUT_EXPO)
            .with_key(18.0, Vec2::new(840.0, 345.0), Curve::Linear),
    )
    .with_bend(BendDirection::Clockwise)
    .with_weight_track(KeyTrack::new().with_key(0.0, 0.85, Curve::Linear).with_key(
        6.0,
        1.0,
        Curve::Linear,
    ));

    let tail_ik = AnimatedFabrikChain::new(
        vec![tail_0, tail_1, tail_2],
        KeyTrack::new()
            .with_key(0.0, Vec2::new(470.0, 445.0), Curve::Linear)
            .with_key(9.0, Vec2::new(605.0, 435.0), Curve::ANIME_SNAP)
            .with_key(18.0, Vec2::new(635.0, 468.0), Curve::Linear),
    )
    .with_iterations(12)
    .with_tolerance(0.25)
    .with_pole_hint(
        KeyTrack::new()
            .with_key(0.0, Vec2::new(500.0, 380.0), Curve::Linear)
            .with_key(18.0, Vec2::new(660.0, 390.0), Curve::Linear),
    );

    let scarf_spring = SpringBoneChain::new(
        "scarf",
        vec![scarf_0, scarf_1, scarf_2],
        SpringBoneConfig::scarf()
            .with_wind(Vec2::new(-140.0, -25.0))
            .with_max_angle_rad(1.35),
    );

    let wind_track = KeyTrack::new()
        .with_key(0.0, Vec2::new(-110.0, -15.0), Curve::Linear)
        .with_key(9.0, Vec2::new(-240.0, -35.0), Curve::EASE_OUT_EXPO)
        .with_key(18.0, Vec2::new(-60.0, 0.0), Curve::Linear);

    let scarf_ribbon = DeformMesh::ribbon_strip(
        &[scarf_0, scarf_1, scarf_2],
        &skeleton,
        &[14.0, 11.0, 7.0, 3.0],
        &[Color::rgb(0.92, 0.22, 0.30), Color::rgb(0.72, 0.12, 0.24)],
        3,
    );
    let scarf_mesh = MeshCel::new(scarf_ribbon)
        .with_outline(InkOutline::new(Color::rgb(0.08, 0.05, 0.12), 2.2))
        .with_z_order(3);

    let lattice_bounds = Rect {
        x: 420.0,
        y: 250.0,
        w: 440.0,
        h: 260.0,
    };
    let lattice_track = LatticeTrack::new()
        .with_key(0.0, Lattice2d::new(lattice_bounds, 3, 3), Curve::ANIME_SNAP)
        .with_key(
            6.0,
            Lattice2d::squash_stretch(lattice_bounds, Vec2::new(0.5, 1.0), 1.14),
            Curve::Linear,
        )
        .with_key(
            12.0,
            Lattice2d::shear_smear(lattice_bounds, 0.14, 1.0),
            Curve::EASE_OUT_EXPO,
        )
        .with_key(18.0, Lattice2d::new(lattice_bounds, 3, 3), Curve::Linear);

    let subtitle = SubtitleCue::new("Strike now—cut the gale!", 2, 16)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Dramatic);
    let lip_sync = LipSyncTrack::from_subtitle(&subtitle, FrameRate::FPS_24, Cadence::OnTwos);
    let blinks = BlinkTrack::new(12, 0xFACE_5EED)
        .with_brow_key(0, BrowMood::Neutral)
        .with_brow_key(6, BrowMood::Fierce);

    let face = FaceAttachment::new(head, AnimeFaceRig::default())
        .with_offset(Transform2d::from_position(Vec2::new(24.0, 0.0)).with_rotation(FRAC_PI_2))
        .with_lip_sync(lip_sync)
        .with_blinks(blinks)
        .with_z_order(10)
        .with_global_frame_sync(true);

    let rig_layer = RigLayer::new("hero_rig", skeleton)
        .with_depth(ParallaxDepth::STAGE)
        .with_z_order(5)
        .with_poses(poses)
        .with_two_bone_ik(arm_ik)
        .with_fabrik_chain(tail_ik)
        .with_spring_chain(scarf_spring)
        .with_wind(wind_track)
        .with_slot(
            RigSlot::new(
                "torso_coat",
                root,
                make_capsule_cel(34.0, 22.0, Color::rgb(0.18, 0.24, 0.42)),
            )
            .with_z_order(0),
        )
        .with_slot(
            RigSlot::new(
                "head_base",
                head,
                make_capsule_cel(28.0, 28.0, Color::rgb(0.98, 0.87, 0.80)),
            )
            .with_z_order(6),
        )
        .with_mesh(scarf_mesh)
        .with_lattice(lattice_track)
        .with_face(face)
        .with_onion_skin(
            OnionSkinConfig::default()
                .with_range(2, 1)
                .with_frame_step(2),
        )
        .with_debug_skeleton(SkeletonDebugStyle::default());

    let shot = Shot::new("rig_sakuga_pass", 20)
        .with_background(Color::rgb(0.06, 0.08, 0.15))
        .with_camera(CameraMotion::Dolly {
            from: CameraPose::at(Vec2::new(620.0, 360.0)).with_zoom(1.0),
            to: CameraPose::at(Vec2::new(690.0, 355.0)).with_zoom(1.16),
            ease_power: 1.5,
        })
        .with_rig_layer(rig_layer);

    Arc::new(
        Cutscene::new("wave2_rig_determinism")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::CINEMASCOPE)
            .add_shot(shot)
            .add_subtitle(subtitle),
    )
}

#[test]
fn rig_layer_determinism_across_independent_players() {
    let cutscene_a = build_full_wave2_rig_cutscene();
    let cutscene_b = build_full_wave2_rig_cutscene();
    let total_frames = cutscene_a.total_frames();
    assert_eq!(total_frames, 20);

    let mut player_a = CutscenePlayer::new(cutscene_a);
    let mut player_b = CutscenePlayer::new(cutscene_b);
    let world_a = World::new();
    let world_b = World::new();

    let frame_dt = FrameRate::FPS_24.frame_duration_secs();
    let mut saw_triangles = false;
    let mut saw_paths = false;
    let mut saw_ghost_layers = false;

    for step_idx in 0..=(total_frames as usize) {
        let dt = if step_idx == 0 { 0.0 } else { frame_dt };
        let cues_a = player_a.step(dt);
        let cues_b = player_b.step(dt);
        assert_eq!(cues_a, cues_b, "step {step_idx}: fired cues diverged");

        let sample_a = player_a.sample(false).expect("sample A");
        let sample_b = player_b.sample(false).expect("sample B");
        assert_frame_sample_bit_exact(&sample_a, &sample_b, step_idx);

        let mut canvas_a = Canvas::new();
        let mut canvas_b = Canvas::new();
        player_a.paint(&world_a, &mut canvas_a, VIEWPORT, false);
        player_b.paint(&world_b, &mut canvas_b, VIEWPORT, false);

        let ops_a = &canvas_a.scene().commands;
        let ops_b = &canvas_b.scene().commands;
        assert!(!ops_a.is_empty(), "step {step_idx}: expected painted ops");
        assert_ops_bit_exact(ops_a, ops_b, step_idx);

        if ops_a.iter().any(|op| matches!(op, Op::Triangles(_))) {
            saw_triangles = true;
        }
        if ops_a.iter().any(|op| matches!(op, Op::Path(_))) {
            saw_paths = true;
        }
        if ops_a
            .iter()
            .any(|op| matches!(op, Op::PushLayer(layer) if layer.opacity < 0.99))
        {
            saw_ghost_layers = true;
        }
    }

    assert!(saw_triangles, "expected skinned mesh triangle ops");
    assert!(saw_paths, "expected cel, outline, face, and debug path ops");
    assert!(
        saw_ghost_layers,
        "expected translucent onion-skin ghost layers"
    );
    assert_eq!(player_a.state(), PlaybackState::Finished);
    assert_eq!(player_b.state(), PlaybackState::Finished);
}

#[test]
fn ik_drives_skinned_mesh_vertices_accurately() {
    let mut skeleton = Skeleton2d::new();
    let upper = skeleton.add_bone(
        BoneDef::new("upper_arm", None, 70.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(200.0, 300.0))),
    );
    let forearm = skeleton.add_bone(
        BoneDef::new("forearm", Some(upper), 60.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(70.0, 0.0))),
    );
    let tail_0 = skeleton.add_bone(
        BoneDef::new("tail_0", None, 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(200.0, 300.0)).with_rotation(PI)),
    );
    let tail_1 = skeleton.add_bone(
        BoneDef::new("tail_1", Some(tail_0), 45.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0))),
    );
    let tail_2 = skeleton.add_bone(
        BoneDef::new("tail_2", Some(tail_1), 40.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(45.0, 0.0))),
    );

    let arm_mesh = DeformMesh::ribbon_strip(
        &[upper, forearm],
        &skeleton,
        &[12.0, 9.0, 5.0],
        &[Color::rgb(0.25, 0.55, 0.95), Color::rgb(0.75, 0.88, 1.0)],
        3,
    );
    let tail_mesh = DeformMesh::ribbon_strip(
        &[tail_0, tail_1, tail_2],
        &skeleton,
        &[14.0, 10.0, 6.0, 2.0],
        &[Color::rgb(0.92, 0.28, 0.36), Color::rgb(0.50, 0.10, 0.22)],
        3,
    );

    let rest_world = skeleton.evaluate_rest_world();

    // 1. Rest-pose skinning must preserve every vertex as exact identity.
    for (label, mesh) in [("arm_mesh", &arm_mesh), ("tail_mesh", &tail_mesh)] {
        let rest_skinned = mesh.skin(&rest_world, &rest_world);
        assert_eq!(rest_skinned.len(), mesh.vertices.len());
        for (idx, (v, p)) in mesh.vertices.iter().zip(rest_skinned.iter()).enumerate() {
            assert!(
                (v.rest_pos - *p).length() < 1.0e-4,
                "{label}[{idx}] rest identity drift: rest={:?}, skinned={:?}",
                v.rest_pos,
                p
            );
        }
    }

    // 2. Analytic TwoBoneIk updates Skeleton2d world tip and pulls weighted arm mesh tip vertices.
    let mut pose = skeleton.rest_pose();
    let arm_target_a = Vec2::new(265.0, 220.0);
    let ik_a = TwoBoneIk::new(upper, forearm, arm_target_a).with_bend(BendDirection::Clockwise);
    assert!(ik_a.solve(&skeleton, &mut pose), "TwoBoneIk solve failed");

    let world_a = skeleton.evaluate_world(&pose);
    let arm_tip_a = world_a[forearm.0].tip;
    assert!(
        (arm_tip_a - arm_target_a).length() < 0.5,
        "TwoBoneIk tip {arm_tip_a:?} missed target {arm_target_a:?}"
    );
    let skinned_arm_a = arm_mesh.skin(&rest_world, &world_a);
    let n_arm = skinned_arm_a.len();
    let arm_root_mid_a = (skinned_arm_a[0] + skinned_arm_a[1]) * 0.5;
    let arm_tip_mid_a = (skinned_arm_a[n_arm - 2] + skinned_arm_a[n_arm - 1]) * 0.5;
    assert!(
        (arm_root_mid_a - world_a[upper.0].origin).length() < 1.0e-3,
        "arm root slice drifted from shoulder origin"
    );
    assert!(
        (arm_tip_mid_a - arm_tip_a).length() < 1.0e-3,
        "arm skinned tip midpoint {arm_tip_mid_a:?} != solved bone tip {arm_tip_a:?}"
    );
    assert!(
        (arm_tip_mid_a - arm_target_a).length() < 0.5,
        "arm skinned tip midpoint {arm_tip_mid_a:?} did not follow IK target {arm_target_a:?}"
    );

    // Moving the TwoBoneIk target moves the solved tip and skinned mesh tip along with it.
    let arm_target_b = Vec2::new(280.0, 375.0);
    let ik_b = TwoBoneIk::new(upper, forearm, arm_target_b).with_bend(BendDirection::Clockwise);
    assert!(
        ik_b.solve(&skeleton, &mut pose),
        "second TwoBoneIk solve failed"
    );
    let world_b = skeleton.evaluate_world(&pose);
    let skinned_arm_b = arm_mesh.skin(&rest_world, &world_b);
    let arm_tip_mid_b = (skinned_arm_b[n_arm - 2] + skinned_arm_b[n_arm - 1]) * 0.5;
    assert!(
        (arm_tip_mid_b - world_b[forearm.0].tip).length() < 1.0e-3,
        "moved arm tip midpoint != new bone tip"
    );
    assert!(
        (arm_tip_mid_b - arm_target_b).length() < 0.5,
        "moved arm tip midpoint {arm_tip_mid_b:?} missed new target {arm_target_b:?}"
    );
    assert!(
        (arm_tip_mid_b - arm_tip_mid_a).length() > 100.0,
        "moving TwoBoneIk target must pull skinned tip vertices substantially"
    );

    // 3. FabrikChain updates multi-bone Skeleton2d world tip and pulls weighted tail mesh tip vertices.
    let tail_target_a = Vec2::new(112.0, 230.0);
    let fabrik_a = FabrikChain::new(vec![tail_0, tail_1, tail_2], tail_target_a)
        .with_iterations(16)
        .with_tolerance(0.1)
        .with_pole_hint(Vec2::new(160.0, 190.0));
    assert!(
        fabrik_a.solve(&skeleton, &mut pose),
        "FabrikChain solve failed"
    );

    let world_tail_a = skeleton.evaluate_world(&pose);
    let tail_tip_a = world_tail_a[tail_2.0].tip;
    assert!(
        (tail_tip_a - tail_target_a).length() < 0.5,
        "FABRIK tip {tail_tip_a:?} missed target {tail_target_a:?}"
    );
    let skinned_tail_a = tail_mesh.skin(&rest_world, &world_tail_a);
    let n_tail = skinned_tail_a.len();
    let tail_tip_mid_a = (skinned_tail_a[n_tail - 2] + skinned_tail_a[n_tail - 1]) * 0.5;
    assert!(
        (tail_tip_mid_a - tail_tip_a).length() < 1.0e-3,
        "tail skinned tip midpoint {tail_tip_mid_a:?} != solved bone tip {tail_tip_a:?}"
    );
    assert!(
        (tail_tip_mid_a - tail_target_a).length() < 0.5,
        "tail skinned tip midpoint {tail_tip_mid_a:?} did not follow FABRIK target {tail_target_a:?}"
    );

    let tail_target_b = Vec2::new(125.0, 385.0);
    let fabrik_b = FabrikChain::new(vec![tail_0, tail_1, tail_2], tail_target_b)
        .with_iterations(16)
        .with_tolerance(0.1)
        .with_pole_hint(Vec2::new(165.0, 415.0));
    assert!(
        fabrik_b.solve(&skeleton, &mut pose),
        "second FabrikChain solve failed"
    );
    let world_tail_b = skeleton.evaluate_world(&pose);
    let skinned_tail_b = tail_mesh.skin(&rest_world, &world_tail_b);
    let tail_tip_mid_b = (skinned_tail_b[n_tail - 2] + skinned_tail_b[n_tail - 1]) * 0.5;
    assert!(
        (tail_tip_mid_b - world_tail_b[tail_2.0].tip).length() < 1.0e-3,
        "moved tail tip midpoint != new FABRIK tip"
    );
    assert!(
        (tail_tip_mid_b - tail_target_b).length() < 0.5,
        "moved tail tip midpoint {tail_tip_mid_b:?} missed new FABRIK target {tail_target_b:?}"
    );
    assert!(
        (tail_tip_mid_b - tail_tip_mid_a).length() > 100.0,
        "moving FabrikChain target must pull skinned tail vertices substantially"
    );
}

#[test]
fn spring_chain_lags_behind_root_dash_and_settles_with_determinism() {
    let mut skeleton = Skeleton2d::new();
    let root = skeleton.add_bone(
        BoneDef::new("root", None, 40.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(100.0, 300.0))),
    );
    // Scarf hangs straight down (+Y, world angle +PI/2) at rest.
    let scarf_0 = skeleton.add_bone(
        BoneDef::new("scarf_0", Some(root), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(40.0, 0.0)).with_rotation(FRAC_PI_2)),
    );
    let scarf_1 = skeleton.add_bone(
        BoneDef::new("scarf_1", Some(scarf_0), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0))),
    );
    let scarf_2 = skeleton.add_bone(
        BoneDef::new("scarf_2", Some(scarf_1), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(50.0, 0.0))),
    );

    let chain_bones = [scarf_0, scarf_1, scarf_2];
    let max_angle_rad = 1.2_f32;

    let rest_pose = skeleton.rest_pose();
    let mut dash_end_pose = rest_pose.clone();
    dash_end_pose.set_translation(root, Vec2::new(740.0, 300.0));

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, rest_pose, Curve::Linear)
        .with_key(8.0, dash_end_pose.clone(), Curve::Linear)
        .with_key(96.0, dash_end_pose, Curve::Linear);

    let spring_config = SpringBoneConfig::scarf()
        .with_stiffness(22.0)
        .with_damping(0.08)
        .with_gravity(Vec2::new(0.0, 260.0))
        .with_wind(Vec2::ZERO)
        .with_max_angle_rad(max_angle_rad)
        .with_inertia(1.15);

    // Headwind gust during the dash, dropping to calm air at sudden stop so whip & settle are pure.
    let wind = KeyTrack::new()
        .with_key(0.0, Vec2::new(-180.0, 0.0), Curve::Linear)
        .with_key(7.0, Vec2::new(-180.0, 0.0), Curve::Linear)
        .with_key(8.0, Vec2::ZERO, Curve::Linear);

    let scarf_mesh = MeshCel::new(DeformMesh::ribbon_strip(
        &chain_bones,
        &skeleton,
        &[12.0, 9.0, 6.0, 2.0],
        &[Color::rgb(0.95, 0.25, 0.30), Color::rgb(0.65, 0.10, 0.20)],
        2,
    ))
    .with_outline(InkOutline::new(Color::BLACK, 2.0));

    let rig_layer = RigLayer::new("dash_scarf_rig", skeleton.clone())
        .with_poses(poses)
        .with_spring_chain(SpringBoneChain::new(
            "dash_scarf",
            chain_bones.to_vec(),
            spring_config,
        ))
        .with_wind(wind)
        .with_mesh(scarf_mesh);

    let fps = 24.0_f64;
    let total_frames = 96usize;
    let mut seq_poses = Vec::with_capacity(total_frames);
    let mut seq_worlds = Vec::with_capacity(total_frames);

    let mut min_dash_offset_x = f32::INFINITY;
    let mut max_whip_offset_x = f32::NEG_INFINITY;

    for f in 0..total_frames {
        let (pose, world, _) = rig_layer.evaluate(f as f64, fps);

        // Enforce max_angle_rad on every spring bone at every single frame.
        for &bone_id in &chain_bones {
            let rest_rot = skeleton.bones()[bone_id.0].rest.rotation;
            let rel_angle = wrap_angle(pose.locals[bone_id.0].rotation - rest_rot).abs();
            assert!(
                rel_angle <= max_angle_rad + 1.0e-3,
                "frame {f}: bone {} exceeded max_angle_rad ({rel_angle} > {max_angle_rad})",
                skeleton.bones()[bone_id.0].name
            );
        }

        let anchor_x = world[scarf_0.0].origin.x;
        let tip_x = world[scarf_2.0].tip.x;
        let tip_offset_x = tip_x - anchor_x;

        if (2..=8).contains(&f) {
            min_dash_offset_x = min_dash_offset_x.min(tip_offset_x);
        }
        if (9..=40).contains(&f) {
            max_whip_offset_x = max_whip_offset_x.max(tip_offset_x);
        }

        seq_poses.push(pose);
        seq_worlds.push(world);
    }

    // 1. During the rightward (+X) dash, the scarf trails behind (-X) the dashing root.
    assert!(
        min_dash_offset_x < -40.0,
        "expected scarf tip to lag behind dashing root (min_dash_offset_x={min_dash_offset_x})"
    );

    // 2. Upon abrupt stop at frame 8, inertia whips the scarf tip forward (+X) past rest.
    assert!(
        max_whip_offset_x > 20.0,
        "expected scarf tip to whip forward past rest after sudden stop (max_whip_offset_x={max_whip_offset_x})"
    );

    // 3. After holding still, the chain settles back close to vertical rest (tip.x ~= anchor.x).
    let settled_world = &seq_worlds[total_frames - 1];
    let settled_offset_x =
        (settled_world[scarf_2.0].tip.x - settled_world[scarf_0.0].origin.x).abs();
    assert!(
        settled_offset_x < 5.0,
        "expected scarf tip to settle near vertical rest by frame {} (offset={settled_offset_x})",
        total_frames - 1
    );

    // 4. Stateless roll-forward determinism: direct random-order scrubbing matches sequential evaluation bit-for-bit.
    for &probe_frame in &[95usize, 11, 5, 36, 14, 0, 8, 64, 22] {
        let (scrub_pose, scrub_world, _) = rig_layer.evaluate(probe_frame as f64, fps);
        assert_pose_bit_exact(
            &seq_poses[probe_frame],
            &scrub_pose,
            &format!("scrub frame {probe_frame}"),
        );
        assert_world_bones_bit_exact(
            &seq_worlds[probe_frame],
            &scrub_world,
            &format!("scrub frame {probe_frame}"),
        );
    }

    // Also verify bit-exact Canvas ops between a stepped CutscenePlayer and a scrubbed CutscenePlayer.
    let cutscene = Arc::new(
        Cutscene::new("spring_scrub_determinism")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(Shot::new("dash", total_frames as u64).with_rig_layer(rig_layer)),
    );
    let mut stepped_player = CutscenePlayer::new(Arc::clone(&cutscene));
    let mut scrubbed_player = CutscenePlayer::new(cutscene);
    let world = World::new();
    let frame_dt = FrameRate::FPS_24.frame_duration_secs();

    for f in 0..=24usize {
        stepped_player.step(if f == 0 { 0.0 } else { frame_dt });
        if f == 6 || f == 12 || f == 24 {
            scrubbed_player.seek_frame(f as f64);
            let mut stepped_canvas = Canvas::new();
            let mut scrubbed_canvas = Canvas::new();
            stepped_player.paint(&world, &mut stepped_canvas, VIEWPORT, false);
            scrubbed_player.paint(&world, &mut scrubbed_canvas, VIEWPORT, false);
            assert_ops_bit_exact(
                &stepped_canvas.scene().commands,
                &scrubbed_canvas.scene().commands,
                f,
            );
        }
    }
}

#[test]
fn subtitle_lip_sync_and_blink_face_attachment_stays_synced_in_stage() {
    let mut skeleton = Skeleton2d::new();
    let head = skeleton.add_bone(
        BoneDef::new("head", None, 60.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(640.0, 340.0))),
    );

    // Subtitle lives inside Shot 1 (global frames 14..34, shot-local frames 2..22),
    // exercising FaceAttachment::use_global_frame = true across a shot boundary.
    let subtitle = SubtitleCue::new("Aoi, break through now!", 14, 34)
        .with_speaker("Ren")
        .with_emphasis(SubtitleEmphasis::Dramatic);
    let lip_sync = LipSyncTrack::from_subtitle(&subtitle, FrameRate::FPS_24, Cadence::OnTwos);
    let blinks = BlinkTrack::new(16, 0xA11E_0001)
        .with_blink_duration(4)
        .with_brow_key(14, BrowMood::Fierce)
        .with_brow_key(34, BrowMood::Neutral);

    let face_attachment = FaceAttachment::new(head, AnimeFaceRig::default())
        .with_lip_sync(lip_sync)
        .with_blinks(blinks.clone())
        .with_z_order(5)
        .with_global_frame_sync(true);

    let rig_layer = RigLayer::new("speaker_rig", skeleton)
        .with_slot(
            RigSlot::new(
                "head_silhouette",
                head,
                make_capsule_cel(54.0, 62.0, Color::rgb(0.98, 0.88, 0.82)),
            )
            .with_z_order(0),
        )
        .with_face(face_attachment);

    let cutscene = Arc::new(
        Cutscene::new("stage_lipsync_contract")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::CINEMASCOPE)
            .add_shot(Shot::new("lead_in", 12).with_rig_layer(rig_layer.clone()))
            .add_shot(Shot::new("dialogue", 36).with_rig_layer(rig_layer))
            .add_subtitle(subtitle.clone()),
    );

    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(1280.0, 720.0));
    sim.app.add_plugin(AnimationPlugin);
    let entity = AnimationStage::spawn(sim.world(), cutscene);

    let step_dt = Duration::from_secs_f64(FrameRate::FPS_24.frame_duration_secs());
    let mut spoken_visemes = HashSet::new();
    let mut observed_eye_states = HashSet::new();
    let mut saw_subtitle_started_cue = false;
    let mut open_mouth_draw_count: Option<usize> = None;
    let mut closed_mouth_draw_count: Option<usize> = None;

    for step_idx in 0..44u64 {
        if step_idx > 0 {
            sim.advance(step_dt);
        }

        let painted = frame(&mut sim.app);
        assert!(
            !painted.draws.is_empty(),
            "frame {step_idx}: expected non-empty painted draws"
        );
        assert_balanced_draws(&painted.draws);

        let stage = sim
            .world()
            .get_mut::<AnimationStage>(entity)
            .expect("mounted AnimationStage");
        let cues = stage.take_cues();
        if cues
            .iter()
            .any(|c| matches!(c, FiredCue::SubtitleStarted(s) if s.text == subtitle.text))
        {
            assert_eq!(
                step_idx, subtitle.start_frame,
                "SubtitleStarted should fire on start_frame"
            );
            saw_subtitle_started_cue = true;
        }

        let sample = stage.player().sample(false).expect("frame sample");
        assert_eq!(sample.global_frame_index, step_idx);

        // Query the mounted shot's RigLayer FaceAttachment directly.
        let shot_face = stage.player().cutscene().shots[sample.shot_index].rig_layers[0]
            .face
            .as_ref()
            .expect("FaceAttachment on RigLayer");
        assert!(shot_face.use_global_frame);
        let expr =
            shot_face.sample_expression(sample.effective_shot_frame, sample.global_frame_index);

        // Deterministic blink timing must match a standalone BlinkTrack at global_frame_index.
        assert_eq!(
            expr.eyes,
            blinks.sample_eyes(step_idx),
            "frame {step_idx}: blink state diverged from deterministic BlinkTrack"
        );
        observed_eye_states.insert(expr.eyes);

        if step_idx < subtitle.start_frame {
            assert_eq!(
                expr.viseme,
                Viseme::Closed,
                "frame {step_idx}: mouth must remain closed before subtitle start"
            );
            assert!(sample.active_subtitle.is_none());
        } else if step_idx < subtitle.end_frame {
            assert_eq!(sample.active_subtitle.as_ref(), Some(&subtitle));
            assert_eq!(expr.brows, BrowMood::Fierce);
            spoken_visemes.insert(expr.viseme);
            if expr.viseme != Viseme::Closed
                && expr.eyes == EyeState::Open
                && open_mouth_draw_count.is_none()
            {
                open_mouth_draw_count = Some(painted.draws.len());
            }
        } else {
            assert_eq!(
                expr.viseme,
                Viseme::Closed,
                "frame {step_idx}: mouth must close cleanly at and after subtitle end_frame"
            );
            assert_eq!(expr.brows, BrowMood::Neutral);
            assert!(sample.active_subtitle.is_none());
            if expr.eyes == EyeState::Open && closed_mouth_draw_count.is_none() {
                closed_mouth_draw_count = Some(painted.draws.len());
            }
        }
    }

    assert!(
        saw_subtitle_started_cue,
        "expected SubtitleStarted cue at frame {}",
        subtitle.start_frame
    );
    assert!(
        spoken_visemes.len() >= 3,
        "expected multiple distinct mouth visemes across spoken frames, got {spoken_visemes:?}"
    );
    assert!(
        spoken_visemes.iter().any(|&v| v != Viseme::Closed),
        "expected open visemes during dialogue, got {spoken_visemes:?}"
    );
    assert!(
        observed_eye_states.contains(&EyeState::Open)
            && observed_eye_states.contains(&EyeState::HalfBlink)
            && observed_eye_states.contains(&EyeState::Closed),
        "expected full deterministic blink cycle (Open, HalfBlink, Closed), got {observed_eye_states:?}"
    );
    assert!(
        open_mouth_draw_count.is_some() && closed_mouth_draw_count.is_some(),
        "expected both speaking and post-speech open-eye painted frames"
    );
    assert_ne!(
        open_mouth_draw_count, closed_mouth_draw_count,
        "speaking frame with open viseme + subtitle should emit a distinct draw count from post-speech closed frame"
    );
}

#[test]
fn onion_skin_and_skeleton_debug_obey_reduced_motion() {
    let mut skeleton = Skeleton2d::new();
    let root = skeleton.add_bone(
        BoneDef::new("root", None, 60.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(500.0, 380.0))),
    );
    let upper = skeleton.add_bone(
        BoneDef::new("upper", Some(root), 55.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(60.0, 0.0))),
    );
    let lower = skeleton.add_bone(
        BoneDef::new("lower", Some(upper), 50.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(55.0, 0.0))),
    );

    let rest_pose = skeleton.rest_pose();
    let mut moved_pose = rest_pose.clone();
    moved_pose.set_translation(root, Vec2::new(680.0, 340.0));
    moved_pose.set_rotation(root, -0.25);

    let poses = PoseTrack::new()
        .with_cadence(Cadence::OnOnes)
        .with_key(0.0, rest_pose, Curve::Linear)
        .with_key(16.0, moved_pose, Curve::Linear);

    let ik = AnimatedTwoBoneIk::new(
        upper,
        lower,
        KeyTrack::new()
            .with_key(0.0, Vec2::new(645.0, 340.0), Curve::Linear)
            .with_key(16.0, Vec2::new(820.0, 310.0), Curve::Linear),
    );

    let arm_mesh = MeshCel::new(DeformMesh::ribbon_strip(
        &[upper, lower],
        &skeleton,
        &[12.0, 8.0, 4.0],
        &[Color::rgb(0.25, 0.65, 0.95), Color::rgb(0.15, 0.35, 0.78)],
        2,
    ))
    .with_outline(InkOutline::new(Color::BLACK, 2.0));

    let base_rig = RigLayer::new("onion_rig", skeleton)
        .with_poses(poses)
        .with_two_bone_ik(ik)
        .with_slot(RigSlot::new(
            "body",
            root,
            make_capsule_cel(32.0, 22.0, Color::rgb(0.92, 0.30, 0.32)),
        ))
        .with_mesh(arm_mesh);

    let onion_cfg = OnionSkinConfig::default()
        .with_range(2, 2)
        .with_frame_step(2);
    let debug_style = SkeletonDebugStyle::default();

    let rig_with_onion_and_debug = base_rig
        .clone()
        .with_onion_skin(onion_cfg)
        .with_debug_skeleton(debug_style);
    let rig_no_onion_with_debug = base_rig.clone().with_debug_skeleton(debug_style);
    let rig_live_only = base_rig;

    let wrap_cutscene = |rig: RigLayer| {
        Arc::new(
            Cutscene::new("onion_reduced_motion")
                .with_frame_rate(FrameRate::FPS_24)
                .with_letterbox(Letterbox::NONE)
                .add_shot(Shot::new("pose_sweep", 20).with_rig_layer(rig)),
        )
    };

    let mut player_full = CutscenePlayer::new(wrap_cutscene(rig_with_onion_and_debug));
    let mut player_no_onion = CutscenePlayer::new(wrap_cutscene(rig_no_onion_with_debug));
    let mut player_live_only = CutscenePlayer::new(wrap_cutscene(rig_live_only));

    // At frame 8.0 in a 20-frame shot (max_frame = 19.0), onion_cfg (past=2, future=2, step=2)
    // yields 4 ghost frames: 4.0, 6.0, 10.0, 12.0.
    let probe_frame = 8.0;
    let expected_ghosts = onion_samples(&onion_cfg, probe_frame, Some(19.0)).len();
    assert_eq!(expected_ghosts, 4);

    player_full.seek_frame(probe_frame);
    player_no_onion.seek_frame(probe_frame);
    player_live_only.seek_frame(probe_frame);

    let world = World::new();
    let mut normal_canvas = Canvas::new();
    let mut reduced_canvas = Canvas::new();
    let mut no_onion_canvas = Canvas::new();
    let mut live_only_canvas = Canvas::new();

    player_full.paint(&world, &mut normal_canvas, VIEWPORT, false);
    player_full.paint(&world, &mut reduced_canvas, VIEWPORT, true);
    player_no_onion.paint(&world, &mut no_onion_canvas, VIEWPORT, false);
    player_live_only.paint(&world, &mut live_only_canvas, VIEWPORT, false);

    let normal_ops = &normal_canvas.scene().commands;
    let reduced_ops = &reduced_canvas.scene().commands;
    let no_onion_ops = &no_onion_canvas.scene().commands;
    let live_only_ops = &live_only_canvas.scene().commands;

    assert_balanced_ops(normal_ops);
    assert_balanced_ops(reduced_ops);
    assert_balanced_ops(no_onion_ops);
    assert_balanced_ops(live_only_ops);

    let count_triangles = |ops: &[Op]| {
        ops.iter()
            .filter(|op| matches!(op, Op::Triangles(_)))
            .count()
    };
    let count_translucent_layers = |ops: &[Op]| {
        ops.iter()
            .filter(|op| matches!(op, Op::PushLayer(layer) if layer.opacity < 0.99))
            .count()
    };
    let count_paths = |ops: &[Op]| ops.iter().filter(|op| matches!(op, Op::Path(_))).count();

    // Normal mode emits all 4 ghost passes + 1 live pass = 5 mesh triangle batches and 4 ghost layers.
    assert_eq!(count_triangles(normal_ops), expected_ghosts + 1);
    assert_eq!(count_translucent_layers(normal_ops), expected_ghosts);

    // Reduced-motion mode suppresses onion-skinning ghost passes completely while keeping
    // the live rig + SkeletonDebugStyle bit-exact with a rig that has no onion-skinning.
    assert_eq!(count_triangles(reduced_ops), 1);
    assert_eq!(count_translucent_layers(reduced_ops), 0);
    assert_ops_bit_exact(reduced_ops, no_onion_ops, 8);

    // Confirm SkeletonDebugStyle (bone diamonds, joints, root halo, IK target crosshair) is still
    // rendered cleanly under reduced_motion == true.
    assert!(
        count_paths(reduced_ops) > count_paths(live_only_ops) + 5,
        "expected SkeletonDebugStyle to remain painted under reduced_motion"
    );
    let ik_color_bits = color_bits(debug_style.ik_target_color);
    let has_ik_crosshair = |ops: &[Op]| {
        ops.iter().any(|op| {
            matches!(
                op,
                Op::Path(path_op)
                    if path_op
                        .stroke
                        .as_ref()
                        .is_some_and(|s| color_bits(s.color) == ik_color_bits)
            )
        })
    };
    assert!(
        has_ik_crosshair(reduced_ops),
        "expected IK crosshair stroke in reduced_motion debug overlay"
    );
    assert!(!has_ik_crosshair(live_only_ops));

    // Also verify SystemAppearance::reduced_motion propagates through AnimationStage.
    let mut sim = Sim::new();
    sim.world().insert_resource(Viewport::new(1280.0, 720.0));
    sim.app.add_plugin(AnimationPlugin);
    let stage_cutscene = Arc::clone(player_full.cutscene());
    let entity = AnimationStage::spawn(sim.world(), stage_cutscene);
    sim.world()
        .get_mut::<AnimationStage>(entity)
        .unwrap()
        .player_mut()
        .seek_frame(probe_frame);
    let stage_normal = frame(&mut sim.app);
    assert_balanced_draws(&stage_normal.draws);
    let stage_normal_tris = stage_normal
        .draws
        .iter()
        .filter(|p| matches!(p.op, Op::Triangles(_)))
        .count();
    assert_eq!(stage_normal_tris, expected_ghosts + 1);

    publish_system_appearance(
        sim.world(),
        SystemAppearance {
            reduced_motion: true,
            ..SystemAppearance::default()
        },
    );
    let stage_reduced = frame(&mut sim.app);
    assert_balanced_draws(&stage_reduced.draws);
    let stage_reduced_tris = stage_reduced
        .draws
        .iter()
        .filter(|p| matches!(p.op, Op::Triangles(_)))
        .count();
    assert_eq!(stage_reduced_tris, 1);
}

#[test]
fn pose_library_and_wave2_tracks_serde_roundtrip() {
    // 1. Skeleton2d & Pose2d
    let mut skeleton = Skeleton2d::new();
    let root =
        skeleton.add_bone(BoneDef::new("root", None, 60.0).with_rest(
            BoneLocal::from_translation(Vec2::new(640.0, 420.0)).with_rotation(-FRAC_PI_2),
        ));
    let spine = skeleton.add_bone(
        BoneDef::new("spine", Some(root), 52.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(60.0, 0.0))),
    );
    let arm = skeleton.add_bone(
        BoneDef::new("sword_arm", Some(spine), 48.0)
            .with_rest(BoneLocal::from_translation(Vec2::new(52.0, 8.0)).with_rotation(0.35)),
    );
    let decoded_skeleton = assert_json_roundtrip(&skeleton);

    let rest_pose = skeleton.rest_pose();
    let mut windup_pose = rest_pose.clone();
    windup_pose.set_translation(root, Vec2::new(612.0, 434.0));
    windup_pose.set_rotation(spine, -0.32);
    windup_pose.set_rotation(arm, 2.85);

    let mut follow_pose = rest_pose.clone();
    follow_pose.set_translation(root, Vec2::new(698.0, 405.0));
    follow_pose.set_rotation(spine, 0.28);
    follow_pose.set_rotation(arm, -2.75);
    follow_pose.set_scale(arm, Vec2::new(1.125, 0.925));

    let mut breathe_pose = rest_pose.clone();
    breathe_pose.set_translation(root, Vec2::new(640.0, 412.0));
    breathe_pose.set_rotation(spine, 0.08);
    breathe_pose.set_scale(spine, Vec2::new(1.04, 0.96));

    let decoded_pose = assert_json_roundtrip(&follow_pose);
    assert_world_bones_bit_exact(
        &skeleton.evaluate_world(&follow_pose),
        &decoded_skeleton.evaluate_world(&decoded_pose),
        "skeleton_pose_roundtrip_fk",
    );

    // 2. PoseLibrary round-trip + blend() & apply_additive() behavioral equivalence
    let mut library = PoseLibrary::new();
    library.insert_tagged("rest", ["base", "idle"], rest_pose.clone());
    library.insert_tagged("slash_windup", ["combat", "sakuga"], windup_pose);
    library.insert_tagged("slash_follow", ["combat", "sakuga"], follow_pose.clone());
    library.insert_tagged("breathe_in", ["additive"], breathe_pose);

    let decoded_library = assert_json_roundtrip(&library);
    assert_eq!(decoded_library.names(), library.names());
    assert_eq!(
        decoded_library.by_tag("combat").len(),
        library.by_tag("combat").len()
    );

    let orig_blend = library
        .blend("slash_windup", "slash_follow", 0.35)
        .expect("original blend");
    let decoded_blend = decoded_library
        .blend("slash_windup", "slash_follow", 0.35)
        .expect("decoded blend");
    assert_pose_bit_exact(&orig_blend, &decoded_blend, "pose_library_blend");

    let orig_additive = library
        .apply_additive("slash_follow", "rest", "breathe_in", 0.65)
        .expect("original additive");
    let decoded_additive = decoded_library
        .apply_additive("slash_follow", "rest", "breathe_in", 0.65)
        .expect("decoded additive");
    assert_pose_bit_exact(&orig_additive, &decoded_additive, "pose_library_additive");

    // 3. SpringBoneConfig (+ SpringBoneChain, SpringBoneState, TwoBoneIk, FabrikChain, PoseTrack)
    for config in [
        SpringBoneConfig::default(),
        SpringBoneConfig::hair(),
        SpringBoneConfig::scarf().with_wind(Vec2::new(-95.0, 12.5)),
        SpringBoneConfig::cape()
            .with_max_angle_rad(1.05)
            .with_inertia(1.25),
    ] {
        assert_json_roundtrip(&config);
    }
    let spring_chain = SpringBoneChain::new("cape", vec![spine, arm], SpringBoneConfig::cape());
    assert_json_roundtrip(&spring_chain);
    let spring_state = SpringBoneState::from_pose(&spring_chain, &skeleton, &rest_pose);
    assert_json_roundtrip(&spring_state);
    let two_bone_ik = TwoBoneIk::new(spine, arm, Vec2::new(710.0, 310.0))
        .with_bend(BendDirection::CounterClockwise)
        .with_weight(0.75);
    assert_json_roundtrip(&two_bone_ik);
    let fabrik = FabrikChain::new(vec![root, spine, arm], Vec2::new(700.0, 290.0))
        .with_iterations(14)
        .with_tolerance(0.25)
        .with_pole_hint(Vec2::new(600.0, 300.0));
    assert_json_roundtrip(&fabrik);
    let pose_track = PoseTrack::new()
        .with_cadence(Cadence::OnTwos)
        .with_loop_mode(LoopMode::PingPong)
        .with_key(0.0, rest_pose, Curve::ANIME_SNAP)
        .with_key(12.0, follow_pose, Curve::Linear);
    assert_json_roundtrip(&pose_track);

    // 4. LipSyncTrack & BlinkTrack
    let cue = SubtitleCue::new("刃が閃く—今だ！", 4, 28)
        .with_speaker("Aoi")
        .with_emphasis(SubtitleEmphasis::Dramatic);
    let lip_sync = LipSyncTrack::from_subtitle(&cue, FrameRate::FPS_24, Cadence::OnTwos);
    let decoded_lip_sync = assert_json_roundtrip(&lip_sync);

    let blinks = BlinkTrack::new(48, 0xBEEF_CAFE)
        .with_blink_duration(4)
        .with_eye_override(10, 16, EyeState::Glare)
        .with_brow_key(0, BrowMood::Neutral)
        .with_brow_key(8, BrowMood::Fierce)
        .with_brow_key(24, BrowMood::Smirk);
    let decoded_blinks = assert_json_roundtrip(&blinks);

    for f in 0..36u64 {
        assert_eq!(
            decoded_lip_sync.sample(f),
            lip_sync.sample(f),
            "frame {f}: LipSyncTrack sample mismatch after round-trip"
        );
        assert_eq!(
            decoded_blinks.sample_expression(f, Some(&decoded_lip_sync)),
            blinks.sample_expression(f, Some(&lip_sync)),
            "frame {f}: FacialExpression mismatch after round-trip"
        );
    }

    // 5. OnionSkinConfig
    let onion = OnionSkinConfig::default()
        .with_range(3, 2)
        .with_frame_step(2)
        .with_cadence(Some(Cadence::OnTwos));
    let decoded_onion = assert_json_roundtrip(&onion);
    assert_eq!(
        onion_samples(&decoded_onion, 10.0, Some(24.0)),
        onion_samples(&onion, 10.0, Some(24.0))
    );

    // 6. OutlineLoop & BoneWeight
    let closed_loop = OutlineLoop::closed(vec![0, 2, 4, 5, 3, 1]);
    let open_loop = OutlineLoop::open(vec![1, 3, 5]);
    assert_json_roundtrip(&closed_loop);
    assert_json_roundtrip(&open_loop);
    assert_json_roundtrip(&BoneWeight::new(arm, 0.75));
}
