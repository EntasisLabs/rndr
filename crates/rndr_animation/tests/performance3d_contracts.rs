#![cfg(all(feature = "scene3d", feature = "export"))]

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rndr_animation::{
    event_expression, event_gaze, ActorPerformanceBinding, AnimationGpuPlugin, AnimationPlugin,
    AnimationScene3dPlugin, AnimationStage, BlinkTrack, Cadence, Cel3dParams, Cel3dTrack,
    Character3dActor, Cutscene, ExpressionPreset, FrameRate, GazeTarget, HybridStage3d,
    HybridStageEntities, Letterbox, Shot, Shot3dBackdrop, SubtitleCue, Viseme, VisemeMorphMap,
};
use rndr_character::{Cut, Finish, Garment, Person, Style};
use rndr_core::{Color, EffectSlot, Entity, Layout, Size};
use rndr_motion::glam::{Mat4, Quat, Vec2, Vec3};
use rndr_motion::{
    retarget_bvh, BoneMask, BoneRegion, BvhMotion, Controls, Document, Edit, FootIkTarget,
    HandIkTarget, IkPostPassConfig, Interactable, LayerBlendMode, LayeredPoseMixer, LimbIkSolver,
    LimbIkTargets, MocapProfile, Model, Object, OrbitCamera, PerspectiveMode, PerspectivePreset,
    Play, PoseLayer, Project, RetargetConfig, Scene3d, SharedScene, SkeletonDescriptor, Sky, Track,
    Viewport,
};
use rndr_paint::frame_with_snapshot_frame;
use rndr_render::sequence::CaptureApp;
use rndr_render::{Exporter, GpuEffects, RgbaImage};

const TEST_W: u32 = 320;
const TEST_H: u32 = 180;

/// Compact Mixamo-style BVH clip with 15 humanoid joints and 3 motion frames.
const SAMPLE_MIXAMO_BVH: &str = r#"HIERARCHY
ROOT mixamorig:Hips
{
    OFFSET 0.0 95.0 0.0
    CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
    JOINT mixamorig:Spine
    {
        OFFSET 0.0 20.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:Head
        {
            OFFSET 0.0 35.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            End Site
            {
                OFFSET 0.0 15.0 0.0
            }
        }
        JOINT mixamorig:LeftArm
        {
            OFFSET 18.0 25.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:LeftForeArm
            {
                OFFSET 28.0 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT mixamorig:LeftHand
                {
                    OFFSET 26.0 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    End Site
                    {
                        OFFSET 10.0 0.0 0.0
                    }
                }
            }
        }
        JOINT mixamorig:RightArm
        {
            OFFSET -18.0 25.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:RightForeArm
            {
                OFFSET -28.0 0.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                JOINT mixamorig:RightHand
                {
                    OFFSET -26.0 0.0 0.0
                    CHANNELS 3 Zrotation Xrotation Yrotation
                    End Site
                    {
                        OFFSET -10.0 0.0 0.0
                    }
                }
            }
        }
    }
    JOINT mixamorig:LeftUpLeg
    {
        OFFSET 10.0 -5.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:LeftLeg
        {
            OFFSET 0.0 -42.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:LeftFoot
            {
                OFFSET 0.0 -40.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                End Site
                {
                    OFFSET 0.0 -8.0 12.0
                }
            }
        }
    }
    JOINT mixamorig:RightUpLeg
    {
        OFFSET -10.0 -5.0 0.0
        CHANNELS 3 Zrotation Xrotation Yrotation
        JOINT mixamorig:RightLeg
        {
            OFFSET 0.0 -42.0 0.0
            CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT mixamorig:RightFoot
            {
                OFFSET 0.0 -40.0 0.0
                CHANNELS 3 Zrotation Xrotation Yrotation
                End Site
                {
                    OFFSET 0.0 -8.0 12.0
                }
            }
        }
    }
}
MOTION
Frames: 3
Frame Time: 0.033333335
0.0 0.0 0.0 0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0
0.0 4.0 30.0 0.0 0.0 0.0  0.0 6.0 0.0  0.0 0.0 15.0  0.0 20.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 -15.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 22.0 0.0  0.0 -35.0 0.0  0.0 0.0 0.0  0.0 -18.0 0.0  0.0 -10.0 0.0  0.0 0.0 0.0
0.0 0.0 60.0 0.0 0.0 0.0  0.0 -4.0 0.0  0.0 0.0 -10.0  0.0 -15.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 20.0 0.0  0.0 0.0 0.0  0.0 0.0 0.0  0.0 -15.0 0.0  0.0 -12.0 0.0  0.0 0.0 0.0  0.0 24.0 0.0  0.0 -30.0 0.0  0.0 0.0 0.0
"#;

fn shared_person_model() -> Arc<Model> {
    static MODEL: OnceLock<Arc<Model>> = OnceLock::new();
    Arc::clone(MODEL.get_or_init(|| {
        let person = Person {
            style: Style::Simple,
            clothes: vec![
                Garment::new(Cut::Jacket, Finish::cloth(0.86, 0.16, 0.22)),
                Garment::new(Cut::Trousers, Finish::cloth(0.14, 0.34, 0.84)),
                Garment::new(Cut::Boots, Finish::leather(0.12, 0.10, 0.10)),
            ],
            ..Person::default()
        };
        let glb = person
            .to_glb()
            .expect("procedural Person(Style::Simple) should compile to GLB");
        Arc::new(Model::read(glb).expect("procedural Person GLB should parse into Model"))
    }))
}

fn shared_aoi_document() -> Arc<Document> {
    static DOC: OnceLock<Arc<Document>> = OnceLock::new();
    Arc::clone(DOC.get_or_init(|| {
        let mut project = Project::default();
        project
            .edit(Edit::SetSky(Some(Sky::default())))
            .expect("Day sky should apply cleanly to Project");
        Character3dActor::from_model("Aoi", shared_person_model())
            .at([0.0, 0.0, 0.0])
            .spawn_into(&mut project)
            .expect("shared Person model should spawn into Project");
        Arc::new(project.document().clone())
    }))
}

fn close_up_face_camera() -> OrbitCamera {
    OrbitCamera::looking(Vec3::new(0.0, 1.55, 1.15), Vec3::new(0.0, 1.55, 0.0))
}

fn setup_hybrid_capture(
    cutscene: Arc<Cutscene>,
    backdrops: BTreeMap<usize, Shot3dBackdrop>,
) -> (CaptureApp, HybridStageEntities) {
    let mut capture = CaptureApp::new(TEST_W, TEST_H, 1.0).expect("CaptureApp::new");
    capture.app.add_plugin(AnimationPlugin);
    capture.app.add_plugin(AnimationGpuPlugin);
    capture.app.add_plugin(AnimationScene3dPlugin);
    let entities = HybridStage3d::spawn(capture.app.world_mut(), cutscene, backdrops);
    (capture, entities)
}

fn render_hybrid_frame(
    capture: &mut CaptureApp,
    stage2d: Entity,
    exporter: &mut Exporter,
    frame: f64,
) -> RgbaImage {
    if let Some(stage) = capture.app.world_mut().get_mut::<AnimationStage>(stage2d) {
        stage.player_mut().pause();
        stage.player_mut().seek_frame(frame);
        stage.sync_fx_params(false);
    }
    let (_, rendered) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, TEST_W, TEST_H, 1.0)
    });
    rendered.expect("Exporter::render_frame should succeed")
}

fn luma(px: [u8; 4]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

fn distinct_rgb_count(img: &RgbaImage) -> usize {
    let mut colors = HashSet::new();
    for px in img.rgba.as_chunks::<4>().0 {
        colors.insert([px[0], px[1], px[2]]);
    }
    colors.len()
}

fn luma_stddev(img: &RgbaImage) -> f64 {
    let chunks = img.rgba.as_chunks::<4>().0;
    if chunks.is_empty() {
        return 0.0;
    }
    let mean = chunks.iter().map(|px| luma(*px)).sum::<f64>() / chunks.len() as f64;
    let variance = chunks
        .iter()
        .map(|px| {
            let d = luma(*px) - mean;
            d * d
        })
        .sum::<f64>()
        / chunks.len() as f64;
    variance.sqrt()
}

fn count_differing_pixels(a: &RgbaImage, b: &RgbaImage, min_channel_diff: u8) -> usize {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    assert_eq!(a.rgba.len(), b.rgba.len());
    a.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
        .filter(|(pa, pb)| {
            pa[0]
                .abs_diff(pb[0])
                .max(pa[1].abs_diff(pb[1]))
                .max(pa[2].abs_diff(pb[2]))
                >= min_channel_diff
        })
        .count()
}

/// Counts differing pixels restricted to the horizontal band `y_start..y_end`
/// (used to isolate the 3D face region strictly above any 2D bottom subtitle plate).
fn count_differing_pixels_in_rows(
    a: &RgbaImage,
    b: &RgbaImage,
    y_start: u32,
    y_end: u32,
    min_channel_diff: u8,
) -> usize {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    let w = a.width as usize;
    let start = (y_start.min(a.height) as usize) * w;
    let end = (y_end.min(a.height) as usize) * w;
    a.rgba.as_chunks::<4>().0[start..end]
        .iter()
        .zip(b.rgba.as_chunks::<4>().0[start..end].iter())
        .filter(|(pa, pb)| {
            pa[0]
                .abs_diff(pb[0])
                .max(pa[1].abs_diff(pb[1]))
                .max(pa[2].abs_diff(pb[2]))
                >= min_channel_diff
        })
        .count()
}

#[test]
fn subtitle_viseme_morphs_change_rendered_3d_face_pixels() {
    let doc = shared_aoi_document();
    let binding = ActorPerformanceBinding::new("Aoi")
        .with_morph_map(VisemeMorphMap::rndr_character())
        .with_blink_track(BlinkTrack::new(0, 1))
        .with_default_gaze(GazeTarget::None)
        .with_head_world_pos([0.0, 1.55, 0.0])
        .with_lip_sync_cadence(Cadence::OnTwos);

    let backdrop = Shot3dBackdrop::new(doc, close_up_face_camera())
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::OFF))
        .with_actor_performance(binding);

    let mut backdrops = BTreeMap::new();
    backdrops.insert(0, backdrop);

    let cutscene = Arc::new(
        Cutscene::new("subtitle_viseme_3d")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(Shot::new("closeup_talk", 24).with_background(Color::TRANSPARENT))
            .add_subtitle(SubtitleCue::new("Aaaah! Ooooh!", 4, 16).with_speaker("Aoi")),
    );

    let (mut capture, entities) = setup_hybrid_capture(cutscene, backdrops);
    let mut exporter = Exporter::new().expect("Exporter::new");

    // Frame 0: before speech -> Viseme::Closed and zero mouth morph weight.
    let f0 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 0.0);
    let sample0 = capture
        .app
        .world()
        .get::<HybridStage3d>(entities.root)
        .expect("HybridStage3d")
        .last_performance_samples()
        .first()
        .expect("Aoi performance sample at frame 0")
        .clone();
    assert_eq!(sample0.active_viseme, Viseme::Closed);
    let mouth_f0 = sample0
        .morph_weights
        .get("Mouth open")
        .copied()
        .unwrap_or(0.0);
    assert!(
        mouth_f0.abs() < 1.0e-5,
        "expected zero 'Mouth open' before subtitle starts, got {mouth_f0}"
    );

    // Frame 6: active open vowel inside "Aaaah! Ooooh!" -> strong "Mouth open" morph.
    let f6 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 6.0);
    let sample6 = capture
        .app
        .world()
        .get::<HybridStage3d>(entities.root)
        .expect("HybridStage3d")
        .last_performance_samples()
        .first()
        .expect("Aoi performance sample at frame 6")
        .clone();
    assert_ne!(sample6.active_viseme, Viseme::Closed);
    let mouth_f6 = sample6
        .morph_weights
        .get("Mouth open")
        .copied()
        .unwrap_or(0.0);
    assert!(
        mouth_f6 > 0.3,
        "expected active open-vowel 'Mouth open' > 0.3 at frame 6, got {mouth_f6} (viseme={:?})",
        sample6.active_viseme
    );

    // Restrict pixel diff to the upper two-thirds (rows 0..120) so the 2D subtitle plate at
    // the bottom of the frame is excluded and only actual 3D face morph deformation counts!
    let face_changed_pixels = count_differing_pixels_in_rows(&f0, &f6, 0, 120, 8);
    let total_changed_pixels = count_differing_pixels(&f0, &f6, 8);
    assert!(
        face_changed_pixels > 40,
        "3D facial viseme morph should measurably change rendered 3D face pixels (face_roi_changed={face_changed_pixels}, total_changed={total_changed_pixels})"
    );
}

#[test]
fn event_gaze_and_expression_rotate_3d_head_and_render_deterministically() {
    let doc = shared_aoi_document();

    let build_setup = || {
        let binding = ActorPerformanceBinding::new("Aoi")
            .with_morph_map(VisemeMorphMap::rndr_character())
            .with_blink_track(BlinkTrack::new(0, 1))
            .with_default_gaze(GazeTarget::WorldPoint([-2.0, 1.55, 1.5]))
            .with_head_world_pos([0.0, 1.55, 0.0]);

        let backdrop = Shot3dBackdrop::new(Arc::clone(&doc), close_up_face_camera())
            .with_cel_shading(Cel3dTrack::constant(Cel3dParams::OFF))
            .with_actor_performance(binding);

        let mut backdrops = BTreeMap::new();
        backdrops.insert(0, backdrop);

        let cutscene = Arc::new(
            Cutscene::new("event_gaze_expression_3d")
                .with_frame_rate(FrameRate::FPS_24)
                .with_letterbox(Letterbox::NONE)
                .add_shot(Shot::new("gaze_react", 24).with_background(Color::TRANSPARENT))
                .add_event(event_gaze(
                    0,
                    "Aoi",
                    GazeTarget::WorldPoint([-2.0, 1.55, 1.5]),
                ))
                .add_event(event_expression(0, "Aoi", ExpressionPreset::Neutral, 1.0))
                .add_event(event_gaze(
                    8,
                    "Aoi",
                    GazeTarget::WorldPoint([2.0, 1.55, 1.5]),
                ))
                .add_event(event_expression(8, "Aoi", ExpressionPreset::Surprised, 1.0)),
        );
        setup_hybrid_capture(cutscene, backdrops)
    };

    let (mut capture_a, entities_a) = build_setup();
    let mut exporter_a = Exporter::new().expect("Exporter::new");

    let frame0 = render_hybrid_frame(&mut capture_a, entities_a.stage2d, &mut exporter_a, 0.0);
    let sample0 = capture_a
        .app
        .world()
        .get::<HybridStage3d>(entities_a.root)
        .expect("HybridStage3d")
        .last_performance_samples()
        .first()
        .expect("sample at frame 0")
        .clone();
    assert_eq!(sample0.expression, ExpressionPreset::Neutral);

    let frame12_a = render_hybrid_frame(&mut capture_a, entities_a.stage2d, &mut exporter_a, 12.0);
    let sample12 = capture_a
        .app
        .world()
        .get::<HybridStage3d>(entities_a.root)
        .expect("HybridStage3d")
        .last_performance_samples()
        .first()
        .expect("sample at frame 12")
        .clone();
    assert_eq!(sample12.expression, ExpressionPreset::Surprised);
    assert!(
        sample0.gaze.head_yaw < -0.1 && sample12.gaze.head_yaw > 0.1,
        "expected opposing head_yaw between frame 0 ({}) and frame 12 ({})",
        sample0.gaze.head_yaw,
        sample12.gaze.head_yaw
    );

    // Second completely independent capture + Vulkan Exporter run at frame 12.
    let (mut capture_b, entities_b) = build_setup();
    let mut exporter_b = Exporter::new().expect("second Exporter::new");
    let frame12_b = render_hybrid_frame(&mut capture_b, entities_b.stage2d, &mut exporter_b, 12.0);

    let changed_pixels = count_differing_pixels(&frame0, &frame12_a, 12);
    assert!(
        changed_pixels > 200,
        "left-gaze neutral (frame 0) vs right-gaze surprised (frame 12) should produce strong pixel delta (changed_pixels={changed_pixels})"
    );
    assert_eq!(
        frame12_a.rgba, frame12_b.rgba,
        "independent Vulkan renders of gaze + expression at frame 12 must be byte-for-byte identical"
    );
}

#[test]
fn bvh_retarget_ik_and_layered_pose_pipeline_integrates_with_person_model() {
    let model = shared_person_model();
    let skel = SkeletonDescriptor::from_model(&model);
    assert_eq!(skel.bone_count(), model.bone_names().len());

    // 1. Parse Mixamo BVH and retarget onto the real procedural Person skeleton.
    let bvh = BvhMotion::parse(SAMPLE_MIXAMO_BVH).expect("Mixamo BVH should parse");
    let retarget_cfg = RetargetConfig {
        profile: MocapProfile::Mixamo,
        normalize_hip_scale: true,
        extract_root_motion: true,
        lock_foot_contacts: false,
        ..RetargetConfig::default()
    };
    let clip = retarget_bvh("PersonWalk", &bvh, &skel, &retarget_cfg)
        .expect("retarget_bvh should succeed on Person model");
    assert!(
        clip.mapped_bones >= 8,
        "expected >= 8 mapped bones on Person skeleton, got {}",
        clip.mapped_bones
    );
    assert_eq!(clip.frames.len(), bvh.frame_count());

    // 2. Layer a masked RightArm override wave on top of the retargeted walk pose.
    let base_pose = clip.sample(0.5 / clip.fps, false);
    let mut wave_pose = skel.rest_local.clone();
    let right_arm_idx = skel
        .find_bone("RightArm")
        .expect("Person skeleton has RightArm");
    let right_forearm_idx = skel
        .find_bone("RightForeArm")
        .expect("Person skeleton has RightForeArm");
    let left_upleg_idx = skel
        .find_bone("LeftUpLeg")
        .expect("Person skeleton has LeftUpLeg");
    let wave_arm_rot = Quat::from_rotation_z(1.15);
    let wave_forearm_rot = Quat::from_rotation_z(0.55);
    wave_pose[right_arm_idx].rotation = wave_arm_rot;
    wave_pose[right_forearm_idx].rotation = wave_forearm_rot;

    let right_arm_mask = BoneMask::for_region(&skel, BoneRegion::RightArm);
    assert_eq!(right_arm_mask.weight(right_arm_idx), 1.0);
    assert_eq!(right_arm_mask.weight(left_upleg_idx), 0.0);

    let wave_layer = PoseLayer {
        name: "RightArmWave".into(),
        pose: wave_pose,
        mask: right_arm_mask,
        weight: 1.0,
        mode: LayerBlendMode::Override,
        reference_pose: None,
    };

    let mut blended = LayeredPoseMixer::evaluate(&base_pose, &[wave_layer]);
    assert!(
        blended[right_arm_idx].rotation.angle_between(wave_arm_rot) < 1.0e-4,
        "RightArm override layer should drive RightArm rotation"
    );
    assert_eq!(
        blended[left_upleg_idx], base_pose[left_upleg_idx],
        "RightArm mask must preserve lower-body LeftUpLeg pose"
    );

    // 3. Solve stepped stair FootIkTargets + reachable HandIkTarget on the blended pose.
    let rest_world = skel.rest_world_positions();
    let left_foot_idx = skel
        .find_bone("LeftFoot")
        .expect("Person skeleton has LeftFoot");
    let right_foot_idx = skel
        .find_bone("RightFoot")
        .expect("Person skeleton has RightFoot");
    let left_shoulder_idx = skel
        .find_bone("LeftArm")
        .expect("Person skeleton has LeftArm");
    let left_forearm_idx = skel
        .find_bone("LeftForeArm")
        .expect("Person skeleton has LeftForeArm");
    let left_hand_idx = skel
        .find_bone("LeftHand")
        .expect("Person skeleton has LeftHand");

    let left_ankle_rest = rest_world[left_foot_idx];
    let right_ankle_rest = rest_world[right_foot_idx];
    let ankle_height = left_ankle_rest.y.max(0.05);

    // Left foot steps up onto a +0.16m stair; right foot steps down onto a -0.14m lower step
    // requiring a downward pelvis drop to remain reachable.
    let left_foot_target = FootIkTarget {
        world_position: Vec3::new(left_ankle_rest.x, 0.16, left_ankle_rest.z + 0.04),
        surface_normal: Vec3::Y,
        weight: 1.0,
        ankle_height,
    };
    let right_foot_target = FootIkTarget {
        world_position: Vec3::new(right_ankle_rest.x, -0.14, right_ankle_rest.z),
        surface_normal: Vec3::Y,
        weight: 1.0,
        ankle_height,
    };

    // Place left hand target comfortably within 65% of the left arm's total reach in front of shoulder.
    let pre_mats = skel.world_transforms(&blended, Mat4::IDENTITY);
    let shoulder_pos = pre_mats[left_shoulder_idx].w_axis.truncate();
    let elbow_pos = pre_mats[left_forearm_idx].w_axis.truncate();
    let hand_pos = pre_mats[left_hand_idx].w_axis.truncate();
    let arm_len = shoulder_pos.distance(elbow_pos) + elbow_pos.distance(hand_pos);
    let hand_reach = Vec3::new(
        shoulder_pos.x + 0.06,
        shoulder_pos.y - 0.12,
        shoulder_pos.z + arm_len * 0.55,
    );

    let targets = LimbIkTargets {
        left_foot: Some(left_foot_target),
        right_foot: Some(right_foot_target),
        left_hand: Some(HandIkTarget {
            world_position: hand_reach,
            pole_hint: -Vec3::Z,
            desired_rotation: None,
            weight: 1.0,
        }),
        right_hand: None,
    };

    let ik_cfg = IkPostPassConfig::default();
    let report = LimbIkSolver::solve_pose(&skel, &mut blended, Mat4::IDENTITY, &targets, &ik_cfg);

    assert!(
        report.pelvis_offset_y < -0.02 && report.pelvis_offset_y >= -ik_cfg.max_pelvis_drop - 1e-4,
        "stepped stair lower foot should induce a non-zero downward pelvis drop, got {}",
        report.pelvis_offset_y
    );
    assert!(
        report.left_foot_error < 5.0e-3,
        "left foot IK error too high: {}",
        report.left_foot_error
    );
    assert!(
        report.right_foot_error < 5.0e-3,
        "right foot IK error too high: {}",
        report.right_foot_error
    );
    assert!(
        report.left_hand_error < 5.0e-3,
        "left hand IK error too high: {}",
        report.left_hand_error
    );
    assert!(blended
        .iter()
        .all(|b| b.translation.is_finite() && b.rotation.is_finite() && b.scale.is_finite()));
}

#[test]
fn play_presentation_first_person_vs_third_person_renders_distinct_views_and_hides_head() {
    let mut project = Project::default();
    project
        .edit(Edit::SetSky(Some(Sky::default())))
        .expect("Day sky should apply cleanly");
    project
        .add_model(shared_person_model(), "Hero", Vec3::ZERO)
        .expect("Hero Person should spawn into Project");

    // Colorful target gate cube placed directly ahead along +Z.
    let gate_pos = Vec3::new(0.0, 1.35, 3.0);
    let gate_scale = Vec3::new(1.8, 2.7, 0.4);
    let mut gate = Object::cube("TargetGate", Color::rgb(0.95, 0.20, 0.16)).at(gate_pos);
    gate.scale = Track::new(gate_scale);
    project
        .add(gate)
        .expect("TargetGate cube should add cleanly");

    let mut play = Play::new(project.document(), None, 0.0).expect("Play::new should succeed");
    play.set_perspective(PerspectivePreset::third_person());
    // Level pitch so the camera looks straight ahead toward the colorful target gate.
    let initial_pitch = play.camera().pitch;
    play.look(0.0, -initial_pitch);

    // Anchor interactable on the front surface of the gate facing the player so LOS is unobstructed.
    let gate_front = Vec3::new(gate_pos.x, 1.5, gate_pos.z - gate_scale.z * 0.5 - 0.02);
    play.add_interactable(Interactable {
        id: 42,
        label: "Crimson Gate".to_owned(),
        verb: "Open".to_owned(),
        position: gate_front,
        max_range: 6.0,
        cone_cos: 0.65,
        hold_seconds: 0.0,
        priority: 1,
        enabled: true,
    });

    // Step in third-person mode and capture Scene3d.
    for _ in 0..10 {
        play.step_presentation(
            Duration::from_secs_f32(1.0 / 60.0),
            Controls::default(),
            Vec2::ZERO,
            false,
            false,
        );
    }
    let tp_rig = play
        .camera_rig_output()
        .expect("third-person rig output populated");
    assert_eq!(play.perspective(), Some(PerspectiveMode::ThirdPerson));
    assert!(!tp_rig.hide_local_head);
    let tp_scene = play.scene();

    // Locate the Hero's Head bone cube index via the skinned model.
    assert_eq!(tp_scene.skins.len(), 1);
    let head_bone_idx = tp_scene.skins[0]
        .model
        .bone_names()
        .iter()
        .position(|&name| name == "Head")
        .expect("Hero Person model has Head bone");
    let head_cube_idx = tp_scene.skins[0].bones[head_bone_idx];
    assert!(
        tp_scene.cubes[head_cube_idx].scale.length() > 0.1,
        "Hero Head cube should have non-zero scale in third-person, got {:?}",
        tp_scene.cubes[head_cube_idx].scale
    );

    // Switch to first-person perspective and step until settled (`hide_local_head == true`).
    play.set_perspective(PerspectivePreset::first_person());
    for _ in 0..90 {
        play.step_presentation(
            Duration::from_secs_f32(1.0 / 60.0),
            Controls::default(),
            Vec2::ZERO,
            false,
            false,
        );
    }
    let fp_rig = play
        .camera_rig_output()
        .expect("first-person rig output populated");
    assert_eq!(play.perspective(), Some(PerspectiveMode::FirstPerson));
    assert!(
        fp_rig.hide_local_head,
        "settled first-person camera should set hide_local_head = true"
    );
    assert!(
        (fp_rig.fp_weight - 1.0).abs() < 1.0e-2,
        "first-person blend should settle near 1.0, got {}",
        fp_rig.fp_weight
    );

    let prompt = play
        .interaction_prompt()
        .expect("first-person view looking at gate should focus Crimson Gate");
    assert_eq!(prompt.target_id, 42);
    assert_eq!(prompt.label, "Crimson Gate");
    assert_eq!(prompt.verb, "Open");

    let fp_scene = play.scene();
    assert_eq!(
        fp_scene.cubes[head_cube_idx].scale,
        Vec3::ZERO,
        "hide_local_head must collapse the Hero's Head cube scale to Vec3::ZERO in first-person Scene3d"
    );

    // Render both 3P and 1P Scene3d snapshots via headless Vulkan Viewport + Exporter.
    let shared_scene: SharedScene = Arc::new(Mutex::new(Scene3d::default()));
    let mut capture = CaptureApp::new(TEST_W, TEST_H, 1.0).expect("CaptureApp::new");
    let mut effects = GpuEffects::new();
    const PLAY_VIEWPORT_SLOT: u64 = 0x504C_4159_0000_0042;
    effects.insert(PLAY_VIEWPORT_SLOT, Viewport::new(Arc::clone(&shared_scene)));
    capture.app.world_mut().insert_resource(effects);
    capture.app.world_mut().spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            min_width: 0.0,
            min_height: 0.0,
            ..Layout::column()
        },
        EffectSlot::new(PLAY_VIEWPORT_SLOT),
    ));

    let mut exporter = Exporter::new().expect("Exporter::new");

    *shared_scene.lock().expect("lock shared scene for 3P") = tp_scene;
    let (_, tp_img) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, TEST_W, TEST_H, 1.0)
    });
    let tp_img = tp_img.expect("3P Vulkan render should succeed");

    *shared_scene.lock().expect("lock shared scene for 1P") = fp_scene;
    let (_, fp_img) = frame_with_snapshot_frame(&mut capture.app, |world, painted| {
        exporter.render_frame(Some(world), painted, TEST_W, TEST_H, 1.0)
    });
    let fp_img = fp_img.expect("1P Vulkan render should succeed");

    for (label, img) in [("3P", &tp_img), ("1P", &fp_img)] {
        assert_eq!(img.width, TEST_W);
        assert_eq!(img.height, TEST_H);
        assert_eq!(img.rgba.len(), (TEST_W * TEST_H * 4) as usize);
        let distinct = distinct_rgb_count(img);
        let stddev = luma_stddev(img);
        assert!(
            distinct > 80 && stddev > 10.0,
            "{label} Play presentation render should be non-uniform (distinct_rgb={distinct}, luma_stddev={stddev:.2})"
        );
    }

    let changed_pixels = count_differing_pixels(&tp_img, &fp_img, 16);
    assert!(
        changed_pixels > 2000,
        "3P vs 1P perspectives should produce strongly distinct rendered frames (changed_pixels={changed_pixels})"
    );
}
