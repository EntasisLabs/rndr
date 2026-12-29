#![cfg(all(feature = "scene3d", feature = "export"))]

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, OnceLock};

use rndr_animation::{
    AnimationGpuPlugin, AnimationPlugin, AnimationScene3dPlugin, AnimationStage, AnimePostParams,
    AnimePostTrack, AnimeVfxParams, AnimeVfxTrack, Cadence, Cel3dParams, Cel3dTrack,
    Character3dActor, CharacterCue, Cutscene, FrameRate, HitStop, HybridStage3d,
    HybridStageEntities, Letterbox, Shot, Shot3dBackdrop, SlashClip, SlashRibbon, SpeedLineClip,
    SpeedLines, Vec2,
};
use rndr_character::{Cut, Finish, Garment, Person, Style};
use rndr_core::{Color, Entity};
use rndr_motion::glam::Vec3;
use rndr_motion::{Document, Edit, OrbitCamera, Project, Sky};
use rndr_paint::frame_with_snapshot_frame;
use rndr_render::sequence::CaptureApp;
use rndr_render::{Exporter, RgbaImage};

const TEST_W: u32 = 320;
const TEST_H: u32 = 180;

fn framed_character_camera() -> OrbitCamera {
    OrbitCamera::looking(Vec3::new(0.0, 1.25, 3.0), Vec3::new(0.0, 1.0, 0.0))
}

fn shared_slash_character_document() -> Arc<Document> {
    static DOC: OnceLock<Arc<Document>> = OnceLock::new();
    Arc::clone(DOC.get_or_init(|| {
        let person = Person {
            style: Style::Simple,
            clothes: vec![
                Garment::new(Cut::Jacket, Finish::cloth(0.86, 0.16, 0.22)),
                Garment::new(Cut::Trousers, Finish::cloth(0.14, 0.34, 0.84)),
                Garment::new(Cut::Boots, Finish::leather(0.12, 0.10, 0.10)),
            ],
            ..Person::default()
        };

        let mut project = Project::default();
        project
            .edit(Edit::SetSky(Some(Sky::default())))
            .expect("Day sky should apply cleanly to Project");
        Character3dActor::from_person("Hero", person)
            .at([0.0, 0.0, 0.0])
            .with_cue(CharacterCue::new("Slash", 0, true))
            .spawn_into(&mut project)
            .expect("Person(Style::Simple) with Slash cue should spawn into Project");

        Arc::new(project.document().clone())
    }))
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

fn mean_abs_diff(a: &RgbaImage, b: &RgbaImage) -> f64 {
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    assert_eq!(a.rgba.len(), b.rgba.len());
    let pixels = (a.width as usize) * (a.height as usize);
    if pixels == 0 {
        return 0.0;
    }
    let total: f64 = a
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
        .map(|(pa, pb)| {
            (f64::from(pa[0].abs_diff(pb[0]))
                + f64::from(pa[1].abs_diff(pb[1]))
                + f64::from(pa[2].abs_diff(pb[2])))
                / 3.0
        })
        .sum();
    total / pixels as f64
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

fn mean_saturation(img: &RgbaImage) -> f64 {
    let chunks = img.rgba.as_chunks::<4>().0;
    if chunks.is_empty() {
        return 0.0;
    }
    let total: f64 = chunks
        .iter()
        .map(|px| {
            let max_c = px[0].max(px[1]).max(px[2]);
            let min_c = px[0].min(px[1]).min(px[2]);
            f64::from(max_c - min_c)
        })
        .sum();
    total / chunks.len() as f64
}

fn count_dark_pixels(img: &RgbaImage, max_luma: f64) -> usize {
    img.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| luma(**px) <= max_luma)
        .count()
}

fn count_ink_darkened_pixels(
    baseline: &RgbaImage,
    styled: &RgbaImage,
    min_baseline_luma: f64,
    max_styled_luma: f64,
) -> usize {
    baseline
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(styled.rgba.as_chunks::<4>().0.iter())
        .filter(|(raw, cel)| luma(**raw) >= min_baseline_luma && luma(**cel) <= max_styled_luma)
        .count()
}

fn count_close_pixels(a: &RgbaImage, b: &RgbaImage, max_channel_diff: u8) -> usize {
    a.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.rgba.as_chunks::<4>().0.iter())
        .filter(|(pa, pb)| {
            pa[0].abs_diff(pb[0]) <= max_channel_diff
                && pa[1].abs_diff(pb[1]) <= max_channel_diff
                && pa[2].abs_diff(pb[2]) <= max_channel_diff
        })
        .count()
}

fn count_differing_pixels(a: &RgbaImage, b: &RgbaImage, min_channel_diff: u8) -> usize {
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

#[test]
fn hybrid_3d_character_renders_non_uniform_3d_scene() {
    let doc = shared_slash_character_document();
    let backdrop = Shot3dBackdrop::new(doc, framed_character_camera())
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::OFF));

    let mut backdrops = BTreeMap::new();
    backdrops.insert(0, backdrop);

    let cutscene = Arc::new(
        Cutscene::new("hybrid_3d_character")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(Shot::new("slash_3d", 16).with_background(Color::TRANSPARENT)),
    );

    let (mut capture, entities) = setup_hybrid_capture(cutscene, backdrops);
    let mut exporter = Exporter::new().expect("Exporter::new");

    let f0 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 0.0);
    let f6 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 6.0);

    for img in [&f0, &f6] {
        assert_eq!(img.width, TEST_W);
        assert_eq!(img.height, TEST_H);
        assert_eq!(img.rgba.len(), (TEST_W * TEST_H * 4) as usize);
    }

    let distinct = distinct_rgb_count(&f0);
    let stddev = luma_stddev(&f0);
    assert!(
        distinct > 200 && stddev > 12.0,
        "expected framed 3D Person + floor to render non-uniform scene (distinct_rgb={distinct}, luma_stddev={stddev:.2})"
    );

    let anim_diff = mean_abs_diff(&f0, &f6);
    assert!(
        f0.rgba != f6.rgba && anim_diff > 0.25,
        "expected 3D Slash animation to advance between frame 0 and frame 6 (mean_abs_diff={anim_diff:.3})"
    );
}

#[test]
fn anime_cel3d_shader_quantizes_and_outlines_3d_backdrop() {
    let doc = shared_slash_character_document();
    let backdrop = Shot3dBackdrop::new(doc, framed_character_camera())
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::OFF));
    let mut backdrops = BTreeMap::new();
    backdrops.insert(0, backdrop);

    let cutscene = Arc::new(
        Cutscene::new("cel3d_compare")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(Shot::new("cel_shot", 12).with_background(Color::TRANSPARENT)),
    );

    let (mut capture, entities) = setup_hybrid_capture(cutscene, backdrops);
    let mut exporter = Exporter::new().expect("Exporter::new");

    let raw_off = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 4.0);

    capture
        .app
        .world_mut()
        .get_mut::<HybridStage3d>(entities.root)
        .expect("HybridStage3d")
        .backdrop_mut(0)
        .expect("shot 0 backdrop")
        .cel_shading = Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME);
    let guilty = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 4.0);

    capture
        .app
        .world_mut()
        .get_mut::<HybridStage3d>(entities.root)
        .expect("HybridStage3d")
        .backdrop_mut(0)
        .expect("shot 0 backdrop")
        .cel_shading = Cel3dTrack::constant(Cel3dParams::NOIR_MANGA);
    let noir = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 4.0);

    let guilty_delta = mean_abs_diff(&raw_off, &guilty);
    assert!(
        guilty_delta > 4.0,
        "Cel3dParams::GUILTY_ANIME should measurably stylize raw 3D pixels (mean_abs_diff={guilty_delta:.2})"
    );

    let noir_vs_off = mean_abs_diff(&raw_off, &noir);
    let noir_vs_guilty = mean_abs_diff(&guilty, &noir);
    assert!(
        noir_vs_off > 4.0 && noir_vs_guilty > 4.0,
        "Cel3dParams::NOIR_MANGA should produce distinct pixels from OFF ({noir_vs_off:.2}) and GUILTY_ANIME ({noir_vs_guilty:.2})"
    );

    let guilty_sat = mean_saturation(&guilty);
    let noir_sat = mean_saturation(&noir);
    assert!(
        noir_sat < guilty_sat * 0.65,
        "NOIR_MANGA should substantially reduce mean saturation vs GUILTY_ANIME (guilty={guilty_sat:.2}, noir={noir_sat:.2})"
    );

    let off_dark = count_dark_pixels(&raw_off, 65.0);
    let noir_dark = count_dark_pixels(&noir, 65.0);
    let ink_darkened = count_ink_darkened_pixels(&raw_off, &noir, 80.0, 65.0);
    assert!(
        noir_dark > 200 && noir_dark > off_dark && ink_darkened > 80,
        "NOIR_MANGA should draw dark Sobel ink outlines over lit 3D edges (noir_dark={noir_dark}, off_dark={off_dark}, ink_darkened={ink_darkened})"
    );
}

#[test]
fn hybrid_2d_sakuga_and_gpu_fx_composite_over_3d_deterministically() {
    let doc = shared_slash_character_document();
    let camera = framed_character_camera();

    let build_cutscene = |with_sakuga_and_fx: bool| -> Arc<Cutscene> {
        let mut shot = Shot::new("hybrid_composite", 12).with_background(Color::TRANSPARENT);
        if with_sakuga_and_fx {
            let ribbon = SlashRibbon {
                center: Vec2::new(640.0, 340.0),
                radius_x: 340.0,
                radius_y: 170.0,
                rotation: -0.35,
                start_angle: -2.4,
                end_angle: 0.45,
                max_width: 72.0,
                core_color: Color::rgb(1.0, 0.98, 0.90),
                edge_color: Color::rgb(0.15, 0.92, 1.0),
                segments: 24,
            };
            let mut speed_lines = SpeedLines::radial(Vec2::new(640.0, 360.0), 310.0, 760.0);
            speed_lines.count = 40;
            speed_lines.color = Color::rgb(1.0, 0.96, 0.88);
            speed_lines.opacity = 0.85;

            shot = shot
                .with_slash(SlashClip::new(0.0, 10.0, ribbon))
                .with_speed_lines(SpeedLineClip::new(0.0, 10.0, speed_lines))
                .with_vfx(AnimeVfxTrack::constant(
                    AnimeVfxParams::SHOCKWAVE_BURST.with_phase(0.5),
                ))
                .with_post_fx(AnimePostTrack::constant(AnimePostParams::CINEMA_BLOOM));
        } else {
            shot = shot
                .with_vfx(AnimeVfxTrack::constant(AnimeVfxParams::NONE))
                .with_post_fx(AnimePostTrack::constant(AnimePostParams::CLEAN));
        }

        Arc::new(
            Cutscene::new("hybrid_composite_test")
                .with_frame_rate(FrameRate::FPS_24)
                .with_letterbox(Letterbox::NONE)
                .add_shot(shot),
        )
    };

    let make_backdrops = || {
        let mut map = BTreeMap::new();
        map.insert(
            0,
            Shot3dBackdrop::new(Arc::clone(&doc), camera)
                .with_cel_shading(Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME)),
        );
        map
    };

    // Baseline 3D backdrop with empty transparent 2D shot and FX off.
    let mut exporter_a = Exporter::new().expect("Exporter::new");
    let (mut base_capture, base_entities) =
        setup_hybrid_capture(build_cutscene(false), make_backdrops());
    let backdrop_only = render_hybrid_frame(
        &mut base_capture,
        base_entities.stage2d,
        &mut exporter_a,
        3.0,
    );

    // Full hybrid frame rendered twice independently (fresh CaptureApp + Exporter).
    let (mut capture_a, entities_a) = setup_hybrid_capture(build_cutscene(true), make_backdrops());
    let frame_a = render_hybrid_frame(&mut capture_a, entities_a.stage2d, &mut exporter_a, 3.0);

    let (mut capture_b, entities_b) = setup_hybrid_capture(build_cutscene(true), make_backdrops());
    let mut exporter_b = Exporter::new().expect("second Exporter::new");
    let frame_b = render_hybrid_frame(&mut capture_b, entities_b.stage2d, &mut exporter_b, 3.0);

    // Byte-for-byte determinism across independent headless Vulkan runs.
    assert_eq!(frame_a.width, frame_b.width);
    assert_eq!(frame_a.height, frame_b.height);
    assert_eq!(
        frame_a.rgba, frame_b.rgba,
        "independent hybrid 3D + 2D + GPU FX renders must be byte-for-byte identical"
    );

    // 2D sakuga + GPU FX layer must clearly modify the 3D backdrop where effects appear...
    let total_pixels = (TEST_W * TEST_H) as usize;
    let diff = mean_abs_diff(&backdrop_only, &frame_a);
    let changed_pixels = count_differing_pixels(&backdrop_only, &frame_a, 24);
    assert!(
        diff > 6.0 && changed_pixels > total_pixels / 12,
        "2D SlashRibbon + SpeedLines + GPU FX should visibly composite over 3D (diff={diff:.2}, changed={changed_pixels}/{total_pixels})"
    );

    // ...without wiping out the underlying 3D backdrop (unoccluded 3D pixels remain close).
    let preserved_3d_pixels = count_close_pixels(&backdrop_only, &frame_a, 45);
    assert!(
        preserved_3d_pixels > total_pixels / 3,
        "transparent 2D sakuga + GPU FX must preserve underlying 3D backdrop regions (preserved={preserved_3d_pixels}/{total_pixels})"
    );
}

#[test]
fn hybrid_3d_cadence_and_hitstop_freeze_pixels() {
    let doc = shared_slash_character_document();
    let backdrop = Shot3dBackdrop::new(doc, framed_character_camera())
        .with_character_cadence(Cadence::OnTwos)
        .with_cel_shading(Cel3dTrack::constant(Cel3dParams::GUILTY_ANIME));

    let mut backdrops = BTreeMap::new();
    backdrops.insert(0, backdrop);

    let cutscene = Arc::new(
        Cutscene::new("hybrid_cadence_hitstop")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(
                Shot::new("hitstop_shot", 16)
                    .with_background(Color::TRANSPARENT)
                    .with_hit_stop(HitStop::new(4, 3)),
            ),
    );

    let (mut capture, entities) = setup_hybrid_capture(cutscene, backdrops);
    let mut exporter = Exporter::new().expect("Exporter::new");

    // Under Cadence::OnTwos, global frames 0 and 1 both quantize to 3D document frame 0.
    let f0 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 0.0);
    let f1 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 1.0);
    assert_eq!(
        f0.rgba, f1.rgba,
        "Cadence::OnTwos should produce pixel-identical 3D renders on frames 0 and 1"
    );

    // HitStop::new(4, 3) freezes effective frame at 4 across global frames 4, 5, and 6.
    let f4 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 4.0);
    let f5 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 5.0);
    let f6 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 6.0);
    assert_eq!(
        f4.rgba, f5.rgba,
        "HitStop::new(4, 3) should freeze 3D pixels identically between frames 4 and 5"
    );
    assert_eq!(
        f5.rgba, f6.rgba,
        "HitStop::new(4, 3) should freeze 3D pixels identically between frames 5 and 6"
    );

    // Sanity check: the 3D character actually animated into and out of the hit-stop.
    let f11 = render_hybrid_frame(&mut capture, entities.stage2d, &mut exporter, 11.0);
    assert_ne!(
        f0.rgba, f4.rgba,
        "3D character should advance between frame 0 and hit-stop frame 4"
    );
    assert_ne!(
        f4.rgba, f11.rgba,
        "3D character should resume advancing after hit-stop window (frame 4 vs frame 11)"
    );
}
