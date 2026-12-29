#![cfg(feature = "export")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rndr_animation::export::{
    export_keyframes, export_png_sequence, render_frame_rgba, CutsceneExportConfig,
};
use rndr_animation::{
    AnimePostParams, AnimePostTrack, AnimeVfxParams, AnimeVfxTrack, AudioChannel, AudioCue,
    CelFrame, CelShape, Cutscene, EventCue, FiredCue, FrameRate, InkOutline, LayerAnimation,
    Letterbox, ParallaxDepth, Shot, SubtitleCue,
};
use rndr_core::Color;
use rndr_paint::Path;
use rndr_render::RgbaImage;

const TEST_W: u32 = 320;
const TEST_H: u32 = 180;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "rndr_animation_{label}_{}_{seq}_{nanos}",
            std::process::id()
        ));
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_config() -> CutsceneExportConfig {
    CutsceneExportConfig::new(TEST_W, TEST_H)
}

fn pixel_at(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * img.width + x) * 4) as usize;
    [
        img.rgba[idx],
        img.rgba[idx + 1],
        img.rgba[idx + 2],
        img.rgba[idx + 3],
    ]
}

fn luma(px: [u8; 4]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

fn mean_luma(img: &RgbaImage) -> f64 {
    let pixels = (img.width as usize) * (img.height as usize);
    if pixels == 0 {
        return 0.0;
    }
    let sum: f64 = img.rgba.as_chunks::<4>().0.iter().map(|px| luma(*px)).sum();
    sum / pixels as f64
}

fn count_bright_pixels(img: &RgbaImage, min_luma: f64) -> usize {
    img.rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| luma(**px) >= min_luma)
        .count()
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

fn annulus_luma_stats(
    img: &RgbaImage,
    cx: f64,
    cy: f64,
    r_min: f64,
    r_max: f64,
    x_min: u32,
) -> (f64, f64) {
    let r_min_sq = r_min * r_min;
    let r_max_sq = r_max * r_max;
    let mut sum = 0.0;
    let mut max_v = 0.0_f64;
    let mut count = 0usize;
    for y in 0..img.height {
        for x in x_min..img.width {
            let dx = f64::from(x) - cx;
            let dy = f64::from(y) - cy;
            let d2 = dx * dx + dy * dy;
            if d2 >= r_min_sq && d2 <= r_max_sq {
                let v = luma(pixel_at(img, x, y));
                sum += v;
                max_v = max_v.max(v);
                count += 1;
            }
        }
    }
    let mean = if count > 0 { sum / count as f64 } else { 0.0 };
    (mean, max_v)
}

fn rect_luma_stddev(img: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> f64 {
    let mut values = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            values.push(luma(pixel_at(img, x, y)));
        }
    }
    if values.is_empty() {
        return 0.0;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let variance = values
        .iter()
        .map(|v| {
            let d = v - mean;
            d * d
        })
        .sum::<f64>()
        / values.len() as f64;
    variance.sqrt()
}

fn dark_vfx_cutscene(vfx: AnimeVfxParams) -> Arc<Cutscene> {
    Arc::new(
        Cutscene::new("gpu_vfx_contract")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(
                Shot::new("vfx_stage", 12)
                    .with_background(Color::rgb(0.02, 0.03, 0.05))
                    .with_vfx(AnimeVfxTrack::constant(vfx)),
            ),
    )
}

fn cel_post_cutscene(post: AnimePostParams, vfx: AnimeVfxParams) -> Arc<Cutscene> {
    // Stage is 1280x720 -> 320x180 maps stage coordinates by 0.25x:
    // - Midtone silhouette block covers pixels x in 20..110, y in 35..145 (for halftone contrast).
    // - Bright glowing moon orb centered at (160, 90) with radius 18px (for bloom halo & invert).
    let cel = CelFrame::new()
        .with_shape(
            CelShape::new(Path::polygon(&[
                [80.0, 140.0],
                [440.0, 140.0],
                [440.0, 580.0],
                [80.0, 580.0],
            ]))
            .with_fill(Color::rgb(0.48, 0.42, 0.56))
            .with_outline(InkOutline::new(Color::rgb(0.08, 0.06, 0.14), 3.0)),
        )
        .with_shape(
            CelShape::new(Path::ellipse([640.0, 360.0], [72.0, 72.0]))
                .with_fill(Color::rgb(1.0, 0.98, 0.92)),
        );

    let layer = LayerAnimation::new("cel_subject")
        .with_depth(ParallaxDepth::STAGE)
        .with_cels(vec![cel]);

    Arc::new(
        Cutscene::new("gpu_post_contract")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(
                Shot::new("post_stage", 12)
                    .with_background(Color::rgb(0.08, 0.10, 0.22))
                    .with_layer(layer)
                    .with_vfx(AnimeVfxTrack::constant(vfx))
                    .with_post_fx(AnimePostTrack::constant(post)),
            ),
    )
}

#[test]
fn gpu_vfx_shader_draws_visible_aura_speedlines_beam_and_ring_pixels() {
    let cfg = test_config();

    let none_img = render_frame_rgba(dark_vfx_cutscene(AnimeVfxParams::NONE), 2.0, &cfg)
        .expect("render AnimeVfxParams::NONE");
    let ki_img = render_frame_rgba(dark_vfx_cutscene(AnimeVfxParams::KI_CHARGE), 2.0, &cfg)
        .expect("render AnimeVfxParams::KI_CHARGE");
    let beam_img = render_frame_rgba(dark_vfx_cutscene(AnimeVfxParams::ENERGY_BEAM), 2.0, &cfg)
        .expect("render AnimeVfxParams::ENERGY_BEAM");
    let ring_img = render_frame_rgba(
        dark_vfx_cutscene(AnimeVfxParams::SHOCKWAVE_BURST),
        2.0,
        &cfg,
    )
    .expect("render AnimeVfxParams::SHOCKWAVE_BURST");

    for img in [&none_img, &ki_img, &beam_img, &ring_img] {
        assert_eq!(img.width, TEST_W);
        assert_eq!(img.height, TEST_H);
        assert_eq!(img.rgba.len(), (TEST_W * TEST_H * 4) as usize);
    }

    let none_mean = mean_luma(&none_img);
    assert!(
        none_mean < 25.0,
        "expected AnimeVfxParams::NONE to remain dark backdrop, got mean luma {none_mean:.2}"
    );
    assert_eq!(
        count_bright_pixels(&none_img, 100.0),
        0,
        "AnimeVfxParams::NONE must not emit bright VFX pixels"
    );

    // KI_CHARGE: bright central turbulent cyan aura + outer radial speedlines.
    let ki_bright = count_bright_pixels(&ki_img, 140.0);
    let ki_mean = mean_luma(&ki_img);
    let ki_center_luma = luma(pixel_at(&ki_img, TEST_W / 2, TEST_H / 2));
    assert!(
        ki_bright > 400 && ki_mean > none_mean + 12.0 && ki_center_luma > 150.0,
        "KI_CHARGE should render luminous aura pixels (bright={ki_bright}, mean={ki_mean:.2}, center={ki_center_luma:.2})"
    );

    // ENERGY_BEAM: blazing diagonal beam core + focal glint + speedlines.
    let beam_bright = count_bright_pixels(&beam_img, 140.0);
    let beam_mean = mean_luma(&beam_img);
    let beam_center_luma = luma(pixel_at(&beam_img, TEST_W / 2, TEST_H / 2));
    assert!(
        beam_bright > 400 && beam_mean > none_mean + 12.0 && beam_center_luma > 170.0,
        "ENERGY_BEAM should render bright beam pixels (bright={beam_bright}, mean={beam_mean:.2}, center={beam_center_luma:.2})"
    );

    // SHOCKWAVE_BURST: bright expanding ring around r = 0.38 * 180 ≈ 68.4px + speedlines, darker center.
    let ring_bright = count_bright_pixels(&ring_img, 140.0);
    let ring_mean = mean_luma(&ring_img);
    let ring_center_luma = luma(pixel_at(&ring_img, TEST_W / 2, TEST_H / 2));
    let (ring_band_mean, ring_band_max) = annulus_luma_stats(
        &ring_img,
        f64::from(TEST_W) * 0.5,
        f64::from(TEST_H) * 0.5,
        62.0,
        75.0,
        0,
    );
    assert!(
        ring_bright > 400
            && ring_mean > none_mean + 12.0
            && ring_band_max > 150.0
            && ring_band_mean > ring_center_luma + 40.0,
        "SHOCKWAVE_BURST should render a luminous outer ring (bright={ring_bright}, mean={ring_mean:.2}, band_mean={ring_band_mean:.2}, band_max={ring_band_max:.2}, center={ring_center_luma:.2})"
    );

    // Each VFX preset must produce distinct GPU output.
    assert_ne!(ki_img.rgba, beam_img.rgba);
    assert_ne!(ki_img.rgba, ring_img.rgba);
    assert_ne!(beam_img.rgba, ring_img.rgba);
}

#[test]
fn gpu_post_fx_shader_modifies_backdrop_for_bloom_shockwave_halftone_and_invert() {
    let cfg = test_config();

    let clean = render_frame_rgba(
        cel_post_cutscene(AnimePostParams::CLEAN, AnimeVfxParams::NONE),
        2.0,
        &cfg,
    )
    .expect("render CLEAN");
    let bloom = render_frame_rgba(
        cel_post_cutscene(AnimePostParams::CINEMA_BLOOM, AnimeVfxParams::NONE),
        2.0,
        &cfg,
    )
    .expect("render CINEMA_BLOOM");
    let shockwave = render_frame_rgba(
        cel_post_cutscene(AnimePostParams::IMPACT_SHOCKWAVE, AnimeVfxParams::NONE),
        2.0,
        &cfg,
    )
    .expect("render IMPACT_SHOCKWAVE");
    let screentone = render_frame_rgba(
        cel_post_cutscene(AnimePostParams::MANGA_SCREENTONE, AnimeVfxParams::NONE),
        2.0,
        &cfg,
    )
    .expect("render MANGA_SCREENTONE");
    let invert = render_frame_rgba(
        cel_post_cutscene(
            AnimePostParams::CLEAN.with_impact_invert(1.0),
            AnimeVfxParams::NONE,
        ),
        2.0,
        &cfg,
    )
    .expect("render impact_invert");

    let cx = f64::from(TEST_W) * 0.5;
    let cy = f64::from(TEST_H) * 0.5;

    // 1. CINEMA_BLOOM brightens the dark-sky halo ring immediately outside the 18px bright orb.
    let (clean_halo_mean, _) = annulus_luma_stats(&clean, cx, cy, 20.0, 24.5, 0);
    let (bloom_halo_mean, _) = annulus_luma_stats(&bloom, cx, cy, 20.0, 24.5, 0);
    assert!(
        bloom_halo_mean > clean_halo_mean + 8.0,
        "CINEMA_BLOOM should brighten halo around bright orb (clean={clean_halo_mean:.2}, bloom={bloom_halo_mean:.2})"
    );

    // 2. IMPACT_SHOCKWAVE lights up and refracts the ring at r = 0.42 * 180 ≈ 75.6px over the right-side sky.
    let (clean_ring_mean, _) = annulus_luma_stats(&clean, cx, cy, 68.0, 82.0, TEST_W / 2);
    let (shock_ring_mean, shock_ring_max) =
        annulus_luma_stats(&shockwave, cx, cy, 68.0, 82.0, TEST_W / 2);
    assert!(
        shock_ring_mean > clean_ring_mean + 25.0 && shock_ring_max > 140.0,
        "IMPACT_SHOCKWAVE should visibly illuminate/refract along shockwave ring (clean={clean_ring_mean:.2}, shock={shock_ring_mean:.2}, max={shock_ring_max:.2})"
    );

    // 3. MANGA_SCREENTONE modulates the flat midtone silhouette into crisp 45-degree halftone dots.
    let clean_mid_std = rect_luma_stddev(&clean, 26, 42, 104, 138);
    let tone_mid_std = rect_luma_stddev(&screentone, 26, 42, 104, 138);
    assert!(
        clean_mid_std < 2.0 && tone_mid_std > clean_mid_std + 8.0,
        "MANGA_SCREENTONE should introduce strong halftone dot modulation in midtones (clean_std={clean_mid_std:.2}, tone_std={tone_mid_std:.2})"
    );

    // 4. impact_invert = 1.0 drives dark sky to near-white and bright orb center to near-black.
    let clean_sky_luma = luma(pixel_at(&clean, 280, 90));
    let invert_sky_luma = luma(pixel_at(&invert, 280, 90));
    let clean_orb_luma = luma(pixel_at(&clean, TEST_W / 2, TEST_H / 2));
    let invert_orb_luma = luma(pixel_at(&invert, TEST_W / 2, TEST_H / 2));
    assert!(
        clean_sky_luma < 60.0 && invert_sky_luma > 200.0,
        "impact_invert should invert dark sky to near-white (clean={clean_sky_luma:.2}, invert={invert_sky_luma:.2})"
    );
    assert!(
        clean_orb_luma > 220.0 && invert_orb_luma < 40.0,
        "impact_invert should invert bright orb to near-black (clean={clean_orb_luma:.2}, invert={invert_orb_luma:.2})"
    );

    // All 5 post-FX modes must yield distinct GPU images.
    let modes = [
        ("clean", &clean),
        ("bloom", &bloom),
        ("shockwave", &shockwave),
        ("screentone", &screentone),
        ("invert", &invert),
    ];
    for i in 0..modes.len() {
        for j in (i + 1)..modes.len() {
            let diff = mean_abs_diff(modes[i].1, modes[j].1);
            assert!(
                diff > 1.0,
                "expected distinct GPU output between {} and {} (mean_abs_diff={diff:.2})",
                modes[i].0,
                modes[j].0
            );
        }
    }
}

#[test]
fn gpu_export_is_pixel_deterministic_and_obeys_reduced_motion() {
    let cfg = test_config();

    // Determinism: combined GPU VFX + Post-FX (including deterministic cel grain) rendered twice
    // must match byte-for-byte.
    let combined_vfx = AnimeVfxParams::KI_CHARGE
        .with_ring(0.85, 0.36, 0.07)
        .with_phase(1.5);
    let combined_post = AnimePostParams::IMPACT_SHOCKWAVE;
    let det_cutscene = cel_post_cutscene(combined_post, combined_vfx);

    let img_a = render_frame_rgba(Arc::clone(&det_cutscene), 4.0, &cfg).expect("first GPU render");
    let img_b = render_frame_rgba(det_cutscene, 4.0, &cfg).expect("second GPU render");
    assert_eq!(img_a.width, img_b.width);
    assert_eq!(img_a.height, img_b.height);
    assert_eq!(
        img_a.rgba, img_b.rgba,
        "repeated headless GPU exports of the same frame must be byte-for-byte identical"
    );

    // Reduced motion: IMPACT_SHOCKWAVE + impact_invert = 1.0 + SHOCKWAVE_BURST must calm down
    // dramatically when reduced_motion = true (clearing impact_invert and shockwave_strength).
    let intense_post = AnimePostParams::IMPACT_SHOCKWAVE.with_impact_invert(1.0);
    let intense_cutscene = cel_post_cutscene(intense_post, AnimeVfxParams::SHOCKWAVE_BURST);

    let full_img = render_frame_rgba(Arc::clone(&intense_cutscene), 3.0, &cfg)
        .expect("render full motion frame");
    let reduced_cfg = cfg.with_reduced_motion(true);
    let calm_img = render_frame_rgba(intense_cutscene, 3.0, &reduced_cfg)
        .expect("render reduced motion frame");

    let diff = mean_abs_diff(&full_img, &calm_img);
    assert!(
        diff > 40.0,
        "expected reduced_motion to visibly calm IMPACT_SHOCKWAVE + impact_invert output (mean_abs_diff={diff:.2})"
    );

    // Full motion inverts the dark sky to near-white; reduced_motion disables impact_invert so sky stays dark.
    let full_sky = luma(pixel_at(&full_img, 280, 90));
    let calm_sky = luma(pixel_at(&calm_img, 280, 90));
    assert!(
        full_sky > 180.0 && calm_sky < 80.0,
        "reduced_motion should suppress strobe invert on sky backdrop (full={full_sky:.2}, calm={calm_sky:.2})"
    );
}

#[test]
fn export_keyframes_and_png_sequence_write_valid_png_files() {
    let temp = TempDirGuard::new("export_contract");
    let kf_dir = temp.path().join("keyframes");
    let seq_dir = temp.path().join("sequence");

    let cel = CelFrame::new().with_shape(
        CelShape::new(Path::ellipse([640.0, 360.0], [90.0, 90.0]))
            .with_fill(Color::rgb(0.95, 0.35, 0.45)),
    );

    let cutscene = Arc::new(
        Cutscene::new("export_io_contract")
            .with_frame_rate(FrameRate::FPS_24)
            .with_letterbox(Letterbox::NONE)
            .add_shot(
                Shot::new("intro", 3)
                    .with_background(Color::rgb(0.05, 0.06, 0.12))
                    .with_layer(LayerAnimation::new("hero").with_cels(vec![cel.clone()]))
                    .with_vfx(AnimeVfxTrack::constant(AnimeVfxParams::KI_CHARGE))
                    .with_post_fx(AnimePostTrack::constant(AnimePostParams::CINEMA_BLOOM)),
            )
            .add_shot(
                Shot::new("burst", 3)
                    .with_background(Color::rgb(0.10, 0.04, 0.10))
                    .with_layer(LayerAnimation::new("hero_burst").with_cels(vec![cel]))
                    .with_vfx(AnimeVfxTrack::constant(AnimeVfxParams::SHOCKWAVE_BURST))
                    .with_post_fx(AnimePostTrack::constant(AnimePostParams::SAKUGA_ACTION)),
            )
            .add_audio(AudioCue::new("bgm_start", AudioChannel::Bgm, 0))
            .add_event(EventCue::new("charge_cue", 1))
            .add_event(EventCue::new("hit_cue", 2))
            .add_subtitle(SubtitleCue::new("Ready!", 0, 6).with_speaker("Aoi")),
    );

    // 1. Export 2 keyframes (testing both implicit and explicit ".png" suffixes).
    let cfg = test_config();
    let kf_report = export_keyframes(
        Arc::clone(&cutscene),
        &[("kf_intro", 0.0), ("kf_burst.png", 4.0)],
        &kf_dir,
        &cfg,
    )
    .expect("export_keyframes should succeed");

    assert_eq!(kf_report.frames_rendered, 2);
    assert_eq!(kf_report.width, TEST_W);
    assert_eq!(kf_report.height, TEST_H);
    assert!((kf_report.fps - 24.0).abs() < 1.0e-6);

    let kf0_bytes = std::fs::read(kf_dir.join("kf_intro.png")).expect("read kf_intro.png");
    let kf1_bytes = std::fs::read(kf_dir.join("kf_burst.png")).expect("read kf_burst.png");
    assert!(kf0_bytes.starts_with(PNG_SIGNATURE));
    assert!(kf1_bytes.starts_with(PNG_SIGNATURE));
    assert_ne!(
        kf0_bytes, kf1_bytes,
        "distinct shots should produce distinct keyframe PNGs"
    );

    // 2. Export 3-frame PNG sequence and verify PNG headers + drained cues across all 3 frames.
    let seq_cfg = cfg.with_frame_count(3);
    let seq_report = export_png_sequence(cutscene, &seq_dir, "frame_{index:04}.png", &seq_cfg)
        .expect("export_png_sequence should succeed");

    assert_eq!(seq_report.frames_rendered, 3);
    assert_eq!(seq_report.width, TEST_W);
    assert_eq!(seq_report.height, TEST_H);
    assert!((seq_report.fps - 24.0).abs() < 1.0e-6);

    for idx in 0..3u64 {
        let path = seq_dir.join(format!("frame_{idx:04}.png"));
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("expected PNG at {}: {err}", path.display()));
        assert!(
            bytes.starts_with(PNG_SIGNATURE),
            "file {} must start with valid PNG signature",
            path.display()
        );
    }

    assert!(seq_report.cues_fired.iter().any(|c| matches!(
        c,
        FiredCue::ShotChanged {
            shot_index: 0,
            shot_name
        } if shot_name == "intro"
    )));
    assert!(seq_report
        .cues_fired
        .iter()
        .any(|c| matches!(c, FiredCue::Audio(a) if a.id == "bgm_start")));
    assert!(seq_report
        .cues_fired
        .iter()
        .any(|c| matches!(c, FiredCue::SubtitleStarted(s) if s.text == "Ready!")));
    assert!(seq_report
        .cues_fired
        .iter()
        .any(|c| matches!(c, FiredCue::Event(e) if e.name == "charge_cue")));
    assert!(seq_report
        .cues_fired
        .iter()
        .any(|c| matches!(c, FiredCue::Event(e) if e.name == "hit_cue")));
}
