use super::*;
fn fixture() -> App {
    let mut app = App::new();
    build(&mut app);
    app.update();
    app
}
fn key(app: &mut App, key: NamedKey) {
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .push_key(KeyEvent::named(key, Modifiers::new()), Platform::Mac);
    app.update();
    app.world_mut().insert_resource(Input::default());
    let mut release = KeyEvent::named(key, Modifiers::new());
    release.released = true;
    app.world_mut()
        .resource_mut::<Input>()
        .unwrap()
        .push_key(release, Platform::Mac);
    app.update();
    app.world_mut().insert_resource(Input::default());
}
fn pointer(app: &mut App, p: [f32; 2], pressed: bool, down: bool, released: bool) {
    app.world_mut().insert_resource(Input {
        pointer: Pointer {
            position: p,
            press_at: pressed.then_some(p),
            pressed,
            down,
            released,
            ..Default::default()
        },
        ..Default::default()
    });
    app.update();
}
fn click(app: &mut App, p: [f32; 2]) {
    pointer(app, p, true, true, false);
    pointer(app, p, false, false, true);
    app.world_mut().insert_resource(Input::default());
}
#[test]
fn configurable_state_clamps_nonfinite_boundaries_and_transport() {
    let mut s = Slider::new(3.0, -2.0, 8.0, 0.5);
    s.set(99.0);
    assert_eq!(s.value, 8.0);
    s.set(-99.0);
    assert_eq!(s.value, -2.0);
    s.set(0.24);
    assert_eq!(s.value, 0.0);
    s.set(f32::NAN);
    assert_eq!(s.value, 0.0);
    let mut m = widgets::Material::default();
    m.set(-1.0);
    assert_eq!(m.strength, 0.0);
    m.set(f32::INFINITY);
    assert_eq!(m.strength, 0.0);
    m.set(2.0);
    assert_eq!(m.strength, 1.0);
    let mut p = Player {
        titles: vec!["One".into(), "Two".into()],
        duration: 8.0,
        ..Player::default()
    };
    p.skip(-1);
    assert_eq!(p.track, 1);
    p.playing = true;
    p.advance(20.0);
    assert_eq!(p.position, 8.0);
    assert!(!p.playing);
    p.skip(1);
    assert_eq!((p.track, p.position), (0, 0.0));
    let mut n = Notification::default();
    n.dismiss();
    assert!(!n.visible);
    n.trigger();
    assert!(n.visible);
    assert_eq!(n.count, 2);
}
#[test]
fn slider_keyboard_drag_capture_numeric_access_and_scroll_ownership() {
    let mut app = fixture();
    let volume = app.world().resource::<Demo>().unwrap().volume;
    request_focus(app.world_mut(), volume);
    key(&mut app, NamedKey::Home);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 0.0);
    key(&mut app, NamedKey::ArrowRight);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 1.0);
    key(&mut app, NamedKey::PageUp);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 11.0);
    key(&mut app, NamedKey::End);
    assert_eq!(
        app.world().get::<NumericAccess>(volume).unwrap().value,
        100.0
    );
    pointer(&mut app, [120.0, 384.0], true, true, false);
    assert_eq!(
        app.world().resource::<ScrollDrag>().unwrap().entity,
        None,
        "control drag cannot start scroll"
    );
    pointer(&mut app, [740.0, 590.0], false, true, false);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 100.0);
    pointer(&mut app, [0.0, 590.0], false, false, true);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 0.0);
    app.world_mut().insert_resource(Input::default());
    send(
        app.world_mut(),
        NumericAccessSet {
            entity: volume,
            value: 37.0,
        },
    );
    app.update();
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 37.0);
    let article = app.world().resource::<Demo>().unwrap().article;
    pointer(&mut app, [65.0, 560.0], true, true, false);
    pointer(&mut app, [65.0, 520.0], false, true, false);
    assert!(
        app.world().get::<Scroll>(article).unwrap().offset[1] < 0.0,
        "empty preview drags the article"
    );
    pointer(&mut app, [65.0, 520.0], false, false, true);
}
#[test]
fn toggle_activation_disabled_readonly_and_hidden_controls() {
    let mut app = fixture();
    let (focus, volume) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.focus, d.volume)
    };
    // The decorative caption backing must not intercept a pointer activation.
    click(&mut app, [145.0, 470.0]);
    assert!(!app.world().get::<Toggle>(focus).unwrap().on);
    assert_eq!(access_details(app.world(), focus).checked, Some(false));
    request_focus(app.world_mut(), focus);
    key(&mut app, NamedKey::Space);
    assert!(app.world().get::<Toggle>(focus).unwrap().on);
    app.world_mut()
        .get_mut::<Semantics>(focus)
        .unwrap()
        .readonly = true;
    key(&mut app, NamedKey::Enter);
    assert!(app.world().get::<Toggle>(focus).unwrap().on);
    app.world_mut().insert(volume, ControlDisabled);
    pointer(&mut app, [120.0, 384.0], true, true, false);
    assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 68.0);
    pointer(&mut app, [120.0, 384.0], false, false, true);
}
#[test]
fn appearance_accent_notification_transport_and_focus_recovery() {
    let mut app = fixture();
    click(&mut app, [150.0, 130.0]);
    assert!(!dark(app.world()));
    click(&mut app, [600.0, 130.0]);
    assert_eq!(
        app.world().resource::<Demo>().unwrap().appearance,
        Appearance::Auto
    );
    publish_system_appearance(
        app.world_mut(),
        SystemAppearance {
            dark: Some(false),
            ..Default::default()
        },
    );
    app.update();
    assert!(!dark(app.world()));
    click(&mut app, [500.0, 724.0]);
    assert_eq!(app.world().resource::<Demo>().unwrap().accent, 2);
    let (dismiss, trigger, play, next) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.dismiss, d.trigger, d.play, d.next)
    };
    request_focus(app.world_mut(), dismiss);
    key(&mut app, NamedKey::Enter);
    assert!(!app.world().resource::<Demo>().unwrap().notification.visible);
    assert!(!interaction_visible(app.world(), dismiss));
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(trigger)
    );
    key(&mut app, NamedKey::Enter);
    assert!(app.world().resource::<Demo>().unwrap().notification.visible);
    assert!(interaction_visible(app.world(), dismiss));
    request_focus(app.world_mut(), play);
    key(&mut app, NamedKey::Space);
    assert!(app.world().resource::<Demo>().unwrap().player.playing);
    assert!(effects_animating(app.world()));
    request_focus(app.world_mut(), next);
    key(&mut app, NamedKey::Enter);
    assert_eq!(app.world().resource::<Demo>().unwrap().player.track, 1);
    request_focus(app.world_mut(), play);
    key(&mut app, NamedKey::Enter);
    assert!(!effects_animating(app.world()));
}
#[test]
fn material_and_reduced_motion_never_start_an_idle_loop() {
    let mut app = fixture();
    let (strength, motion, effect) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.strength, d.motion, d.effect)
    };
    request_focus(app.world_mut(), strength);
    key(&mut app, NamedKey::Home);
    assert_eq!(app.world().get::<EffectSlot>(effect).unwrap().data[0], 0.0);
    key(&mut app, NamedKey::End);
    assert_eq!(app.world().get::<EffectSlot>(effect).unwrap().data[0], 1.0);
    request_focus(app.world_mut(), motion);
    key(&mut app, NamedKey::Space);
    assert!(app.world().resource::<Demo>().unwrap().reduced);
    for _ in 0..8 {
        app.update();
        assert!(!effects_animating(app.world()));
    }
    app.world_mut().get_mut::<Toggle>(motion).unwrap().on = false;
    publish_system_appearance(
        app.world_mut(),
        SystemAppearance {
            reduced_motion: true,
            ..Default::default()
        },
    );
    app.update();
    assert!(app.world().resource::<Demo>().unwrap().reduced);
    assert!(!effects_animating(app.world()));
}
#[test]
fn components_mount_at_new_origins_with_configuration_and_semantics() {
    let mut app = fixture();
    let parent = app.world().resource::<Demo>().unwrap().content;
    let config = components::GlassSlider {
        surface: GlassSurface::new(10.0, 20.0, 300.0, 100.0, 18.0),
        label: "A second slider",
        initial: 24.0,
    };
    let control = config.mount(app.world_mut(), parent);
    app.update();
    assert_eq!(app.world().get::<Slider>(control).unwrap().value, 24.0);
    assert_eq!(app.world().get::<Rect>(control).unwrap().x, 28.0);
    let tree = access_tree(app.world());
    assert!(tree
        .nodes
        .iter()
        .any(|n| n.role == AccessRole::Slider && n.name == "A second slider"));
    let player = Player {
        duration: 60.0,
        position: 12.0,
        ..Player::default()
    };
    let component = components::CompactPlayer {
        surface: GlassSurface::new(10.0, 30.0, 350.0, 152.0, 20.0),
        subtitle: "Another demo",
    };
    let mounted = component.mount(app.world_mut(), parent, &player, action);
    assert_eq!(
        app.world().get::<NumericAccess>(mounted.scrub).unwrap().max,
        60.0
    );
}

#[test]
fn playback_keeps_subsecond_progress_and_does_not_consume_idle_delta() {
    let mut app = fixture();
    app.world_mut()
        .resource_mut::<Demo>()
        .unwrap()
        .player
        .playing = true;
    app.world_mut().resource_mut::<Time>().unwrap().delta = std::time::Duration::from_secs(30);
    sync(app.world_mut());
    assert_eq!(
        app.world().resource::<Demo>().unwrap().player.position,
        42.0,
        "starting playback must not consume preceding idle time"
    );
    for _ in 0..120 {
        app.world_mut().resource_mut::<Time>().unwrap().delta =
            std::time::Duration::from_secs_f32(1.0 / 60.0);
        sync(app.world_mut());
    }
    let d = app.world().resource::<Demo>().unwrap();
    assert!(
        (d.player.position - 44.0).abs() < 0.002,
        "fractional progress was lost: {}",
        d.player.position
    );
    let scrub = d.scrub;
    let play = d.play;
    set_slider(app.world_mut(), scrub, 179.0);
    sync(app.world_mut());
    app.world_mut().resource_mut::<Time>().unwrap().delta = std::time::Duration::from_secs(2);
    sync(app.world_mut());
    assert!(!app.world().resource::<Demo>().unwrap().player.playing);
    assert!(!effects_animating(app.world()));
    action(app.world_mut(), play);
    sync(app.world_mut());
    assert!(
        app.world().resource::<Demo>().unwrap().player.position < 0.001,
        "replay at end must restart"
    );
}

fn render(app: &mut App, exporter: &mut rndr::Exporter, scale: f32) -> rndr::RgbaImage {
    app.update();
    let frame = rndr_paint::frame(app);
    exporter
        .render_frame(
            Some(app.world()),
            &frame,
            (W * scale) as u32,
            (H * scale) as u32,
            scale,
        )
        .unwrap()
}
#[test]
#[ignore = "requires GPU readback of the native material pass"]
fn gpu_focus_highlight_follows_contour_without_inset_glow() {
    let mut app = fixture();
    let mut exporter = rndr::Exporter::new().expect("GPU required");
    let focus = app.world().resource::<Demo>().unwrap().focus;
    let card = *app.world().get::<Rect>(focus).unwrap();
    let radius = FOCUS.surface.radius;
    for scale in [1.0, 2.0] {
        let left = render(&mut app, &mut exporter, scale);
        key(&mut app, NamedKey::F(10));
        let right = render(&mut app, &mut exporter, scale);
        key(&mut app, NamedKey::F(10));
        let mut lit_left = 0;
        let mut lit_right = 0;
        let mut interior = 0;
        for y in (card.y * scale) as usize..((card.y + card.h) * scale) as usize {
            for x in (card.x * scale) as usize..((card.x + card.w) * scale) as usize {
                let px = (x as f32 + 0.5) / scale - card.x;
                let py = (y as f32 + 0.5) / scale - card.y;
                if py >= radius || (px >= radius && px <= card.w - radius) {
                    continue;
                }
                // Upper corner arcs. Distance from each circle center gives an
                // independent measure of how far the pixel lies inside the rim.
                let dx = px.min(card.w - px) - radius;
                let depth = radius - dx.hypot(py - radius);
                let i = (y * left.width as usize + x) * 4;
                if (0.5..2.0).contains(&depth) {
                    let (a, b) = (left.rgba[i], right.rgba[i]);
                    if px < radius {
                        lit_left += usize::from(a.saturating_sub(b) > 5);
                    } else {
                        lit_right += usize::from(b.saturating_sub(a) > 5);
                    }
                } else if depth >= 4.5 {
                    interior += 1;
                    assert_eq!(
                        left.rgba[i..i + 4],
                        right.rgba[i..i + 4],
                        "light leaked into the corner at {scale}x, depth={depth}, ({x},{y})"
                    );
                }
            }
        }
        assert!(interior > 50);
        assert!(
            lit_left > 8 && lit_right > 8,
            "highlight must move between the corner rims at {scale}x: {lit_left}, {lit_right}"
        );
    }
}

#[test]
#[ignore = "real GPU acceptance, captures and pixel invariants; run explicitly"]
fn gpu_material_live_backdrop_confined_foreground_and_capture_order() {
    let mut exporter = rndr::Exporter::new().expect("GPU required; do not silently skip");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../local-captures/glass-settings");
    std::fs::create_dir_all(&out).unwrap();
    let mut outside = 0usize;
    let mut labels = 0usize;
    let mut changed = 0usize;
    let mut shadowed = 0usize;
    let reach = rndr::Material::glass()
        .bevel(12.)
        .resolve(None)
        .shadow_reach();
    let focus = FOCUS.surface.rect;
    let focus_shadow = rect(
        focus.x - reach,
        focus.y - reach,
        focus.w + 2.0 * reach,
        focus.h + 2.0 * reach,
    );
    for scale in [1.0, 2.0] {
        for light in [false, true] {
            let mut app = fixture();
            // The raw foreground mask below is an 8-bit readback; it cannot
            // model the scrim's sub-byte alpha tail. Test scrim locality separately.
            app.world_mut().resource_mut::<Demo>().unwrap().focus_scrim = false;
            app.world_mut().insert_resource(Viewport::new(W, H));
            let strength = {
                let d = app.world_mut().resource_mut::<Demo>().unwrap();
                d.appearance = if light {
                    Appearance::Light
                } else {
                    Appearance::Dark
                };
                d.strength
            };
            app.world_mut().resource_mut::<Demo>().unwrap().no_effect = true;
            let reference = render(&mut app, &mut exporter, scale);
            let repeated = render(&mut app, &mut exporter, scale);
            assert_eq!(
                reference.rgba, repeated.rgba,
                "same static scene must render identically"
            );
            app.world_mut().resource_mut::<Demo>().unwrap().no_effect = false;
            let mut foreground = rndr_paint::Canvas::new();
            rndr_paint::CanvasPainter::paint(&paint::Foreground, app.world(), &mut foreground);
            let mask_frame = rndr_paint::Frame {
                quads: vec![],
                draws: foreground
                    .finish_clipped(rect(0.0, 0.0, W, H))
                    .into_iter()
                    .map(|op| rndr_paint::Placed { z: 0, op })
                    .collect(),
                slots: vec![],
            };
            let mask = exporter
                .render_frame(
                    Some(app.world()),
                    &mask_frame,
                    (W * scale) as u32,
                    (H * scale) as u32,
                    scale,
                )
                .unwrap();
            let mut scenes = vec![];
            for strength_value in [0.0, 100.0] {
                set_slider(app.world_mut(), strength, strength_value);
                // Compare the exact same UI state: moving the material thumb can
                // change the foreground layer's cropped viewport and nearest glyph
                // rasterization by one texel. That is not a glass sampling effect.
                app.world_mut().resource_mut::<Demo>().unwrap().no_effect = true;
                let reference = render(&mut app, &mut exporter, scale);
                app.world_mut().resource_mut::<Demo>().unwrap().no_effect = false;
                app.world_mut()
                    .resource_mut::<Demo>()
                    .unwrap()
                    .no_foreground = true;
                let material_only = render(&mut app, &mut exporter, scale);
                app.world_mut()
                    .resource_mut::<Demo>()
                    .unwrap()
                    .no_foreground = false;
                let image = render(&mut app, &mut exporter, scale);
                for y in 0..image.height {
                    for x in 0..image.width {
                        let i = ((y * image.width + x) * 4) as usize;
                        let point = [(x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale];
                        let near_surface = SURFACES.iter().any(|s| {
                            rect(
                                s.rect.x - 1.0,
                                s.rect.y - 1.0,
                                s.rect.w + 2.0,
                                s.rect.h + 2.0,
                            )
                            .contains(point[0], point[1])
                        });
                        let slider = rect(68.0, 596.0, 624.0, 40.0).contains(point[0], point[1]);
                        // The declarative focus card casts its shadow outward;
                        // around it the backdrop may only darken.
                        if !near_surface && !slider && focus_shadow.contains(point[0], point[1]) {
                            let (a, b) = (&image.rgba[i..i + 3], &reference.rgba[i..i + 3]);
                            assert!(
                                a.iter().zip(b).all(|(a, b)| a <= b),
                                "shadow brightened the backdrop at {point:?}: {a:?} vs {b:?}"
                            );
                            shadowed += usize::from(a != b);
                        } else if !near_surface && !slider {
                            assert_eq!(
                                &image.rgba[i..i + 4],
                                &reference.rgba[i..i + 4],
                                "effect escaped at {point:?}"
                            );
                            outside += 1;
                        }
                        let text_region = rect(100.0, 329.0, 100.0, 18.0)
                            .contains(point[0], point[1])
                            || rect(436.0, 304.0, 222.0, 18.0).contains(point[0], point[1]);
                        if text_region && mask.rgba[i + 3] >= 64 {
                            // Linear-filtered small glyphs need not contain any
                            // fully opaque texels. Verify their independent sharp
                            // RGBA coverage via Porter-Duff composition instead
                            // of incorrectly expecting translucent RGB to stay
                            // identical when the backdrop changes beneath it.
                            let alpha = mask.rgba[i + 3] as f64 / 255.0;
                            for channel in 0..3 {
                                let decode = |v: u8| {
                                    let s = v as f64 / 255.0;
                                    if s <= 0.04045 {
                                        s / 12.92
                                    } else {
                                        ((s + 0.055) / 1.055).powf(2.4)
                                    }
                                };
                                let linear = (decode(mask.rgba[i + channel])
                                    + decode(material_only.rgba[i + channel]) * (1.0 - alpha))
                                    .clamp(0.0, 1.0);
                                let expected = if linear <= 0.0031308 {
                                    12.92 * linear
                                } else {
                                    1.055 * linear.powf(1.0 / 2.4) - 0.055
                                };
                                let expected = (expected * 255.0).round() as u8;
                                assert!(image.rgba[i+channel].abs_diff(expected)<=4,"foreground coverage was warped/blurred at {point:?}, channel={channel}, actual={}, expected={expected}, mask={:?}",image.rgba[i+channel],&mask.rgba[i..i+4]);
                            }
                            labels += 1;
                        }
                    }
                }
                std::fs::write(
                    out.join(format!(
                        "{}-{}-{}x.png",
                        if light { "light" } else { "dark" },
                        if strength_value == 0.0 {
                            "clear"
                        } else {
                            "tinted"
                        },
                        scale
                    )),
                    rndr::encode_png(&image).unwrap(),
                )
                .unwrap();
                scenes.push(image);
            }
            // Removing foreground must not change any glass/backdrop-only pixel:
            // this detects accidental inclusion of labels/controls in the capture.
            app.world_mut()
                .resource_mut::<Demo>()
                .unwrap()
                .no_foreground = true;
            let glass_only = render(&mut app, &mut exporter, scale);
            let mut capture_samples = 0;
            for y in (PREVIEW.y * scale) as u32..((PREVIEW.y + PREVIEW.h) * scale) as u32 {
                for x in (PREVIEW.x * scale) as u32..((PREVIEW.x + PREVIEW.w) * scale) as u32 {
                    let i = ((y * glass_only.width + x) * 4) as usize;
                    if mask.rgba[i + 3] == 0 {
                        assert_eq!(
                            &glass_only.rgba[i..i + 4],
                            &scenes[1].rgba[i..i + 4],
                            "foreground fed back into glass"
                        );
                        capture_samples += 1;
                    }
                }
            }
            assert!(capture_samples > 10000);
            app.world_mut()
                .resource_mut::<Demo>()
                .unwrap()
                .no_foreground = false;
            for (a, b) in scenes[0]
                .rgba
                .chunks_exact(4)
                .zip(scenes[1].rgba.chunks_exact(4))
            {
                if a != b {
                    changed += 1;
                }
            }
            assert_ne!(
                scenes[0], scenes[1],
                "material strength must affect rendered pixels"
            );
            // Background changes beneath stationary widgets, with no foreground feedback.
            let article = app.world().resource::<Demo>().unwrap().article;
            app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = -178.0;
            let scrolled = render(&mut app, &mut exporter, scale);
            let mut live = 0;
            for y in (320.0 * scale) as u32..(410.0 * scale) as u32 {
                for x in (85.0 * scale) as u32..(340.0 * scale) as u32 {
                    let i = ((y * scrolled.width + x) * 4) as usize;
                    if scrolled.rgba[i..i + 3] != scenes[1].rgba[i..i + 3] {
                        live += 1;
                    }
                }
            }
            assert!(live > 1000, "live backdrop did not update beneath surface");
            std::fs::write(
                out.join(format!(
                    "{}-tinted-scrolled-{}x.png",
                    if light { "light" } else { "dark" },
                    scale
                )),
                rndr::encode_png(&scrolled).unwrap(),
            )
            .unwrap();
            // Whole-page scroll moves optical surfaces with their foreground at
            // HiDPI too; compare to the same content translated in the base image.
            let content = app.world().resource::<Demo>().unwrap().content;
            let root = app.world().get::<Parent>(content).unwrap().entity;
            app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = 0.0;
            app.world_mut().insert_resource(Viewport::new(W, WINDOW_H));
            app.world_mut().get_mut::<Scroll>(root).unwrap().offset[1] = -40.0;
            let page_scrolled = render(&mut app, &mut exporter, scale);
            let mut same = 0;
            for y in (320.0 * scale) as u32..(390.0 * scale) as u32 {
                for x in (90.0 * scale) as u32..(340.0 * scale) as u32 {
                    let source = ((y * scenes[1].width + x) * 4) as usize;
                    let target =
                        (((y - (40.0 * scale) as u32) * page_scrolled.width + x) * 4) as usize;
                    if scenes[1].rgba[source..source + 4] == page_scrolled.rgba[target..target + 4]
                    {
                        same += 1;
                    }
                }
            }
            assert!(
                same as f32 > 250.0 * 70.0 * scale * scale * 0.96,
                "page scroll misaligned optics or labels: {same}"
            );
        }
    }
    assert!(
        labels > 1000,
        "missing independent glyph coverage samples: {labels}"
    );
    assert!(changed > 10000);
    assert!(shadowed > 100, "focus glass must cast a shadow: {shadowed}");
    eprintln!("GPU acceptance: outside pixels={outside}, shadowed pixels={shadowed}, independently composited sharp label pixels={labels}, tuning-changed pixels={changed}; 4 appearance/scale combinations, 12 saved scenes");
}

#[path = "optical_tests.rs"]
mod optical;

#[test]
#[ignore = "real GPU acceptance for Focus mode caption contrast and locality"]
fn gpu_focus_caption_contrast_leaves_exposed_glass_unchanged() {
    use rndr_paint::{Canvas, FillRule, Frame, Path, Placed};

    fn linear(s: f32) -> f32 {
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    fn luminance(rgb: [f32; 3]) -> f32 {
        0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
    }
    fn pixels(image: &rndr::RgbaImage) -> impl Iterator<Item = &[u8]> {
        image.rgba.chunks_exact(4)
    }

    let mut exporter = rndr::Exporter::new().expect("GPU required; do not silently skip");
    let mut app = fixture();
    app.world_mut().insert_resource(Viewport::new(W, H));
    let (article, focus) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.article, d.focus)
    };
    let card = FOCUS.surface.rect;
    for scale in [1.0, 2.0] {
        for dark in [true, false] {
            let colors = paint::foreground_colors(dark, ACCENTS[0]);
            // Use the actual backing and rasterized glyph positions, but put
            // the backing over the worst possible background for this theme.
            // Contrast is based on the specified ink, not antialiased edges.
            let draw = |exporter: &mut rndr::Exporter, canvas: Canvas| {
                let frame = Frame {
                    quads: vec![],
                    draws: canvas
                        .finish_clipped(rect(0.0, 0.0, W, H))
                        .into_iter()
                        .map(|op| Placed { z: 0, op })
                        .collect(),
                    slots: vec![],
                };
                exporter
                    .render_frame(
                        Some(app.world()),
                        &frame,
                        (W * scale) as u32,
                        (H * scale) as u32,
                        scale,
                    )
                    .unwrap()
            };
            let mut background = Canvas::new();
            let worst = if dark { 1.0 } else { 0.0 };
            background.fill(
                Path::round_rect(card, FOCUS.surface.radius),
                Color::rgb(worst, worst, worst),
                FillRule::NonZero,
            );
            FOCUS.paint_caption_scrim(&mut background, dark);
            let background = draw(&mut exporter, background);
            for on in [true, false] {
                let mut glyphs = Canvas::new();
                FOCUS.paint_caption(&mut glyphs, app.world(), on, colors);
                let glyphs = draw(&mut exporter, glyphs);
                let mut samples = [0; 2];
                for (i, (glyph, bg)) in pixels(&glyphs).zip(pixels(&background)).enumerate() {
                    if glyph[3] < 64 {
                        continue;
                    }
                    let y = (i / glyphs.width as usize) as f32 / scale;
                    let row = usize::from(y >= card.y + 41.0);
                    let ink = [colors.ink, colors.secondary][row];
                    let a = luminance([ink.r, ink.g, ink.b]);
                    let b = luminance([bg[0], bg[1], bg[2]].map(|v| v as f32 / 255.0));
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(
                        contrast >= 4.5,
                        "contrast {contrast:.2}: dark={dark}, on={on}, scale={scale}, ({}, {y})",
                        (i % glyphs.width as usize) as f32 / scale
                    );
                    samples[row] += 1;
                }
                assert!(samples.into_iter().all(|count| count > 60));
            }

            app.world_mut().resource_mut::<Demo>().unwrap().appearance = if dark {
                Appearance::Dark
            } else {
                Appearance::Light
            };
            let mut scrolled_frames = Vec::new();
            for offset in [0.0, -178.0] {
                app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = offset;
                app.world_mut().resource_mut::<Demo>().unwrap().focus_scrim = false;
                let before = render(&mut app, &mut exporter, scale);
                let material = *app.world().get::<rndr::Material>(focus).unwrap();
                app.world_mut().resource_mut::<Demo>().unwrap().focus_scrim = true;
                let after = render(&mut app, &mut exporter, scale);
                assert_eq!(app.world().get::<rndr::Material>(focus), Some(&material));
                let mut changed = 0;
                for (i, (a, b)) in pixels(&before).zip(pixels(&after)).enumerate() {
                    if a != b {
                        let x = ((i % after.width as usize) as f32 + 0.5) / scale;
                        let y = ((i / after.width as usize) as f32 + 0.5) / scale;
                        assert!(
                            rect(card.x + 4.0, card.y + 3.0, 187.0, 71.0).contains(x, y),
                            "scrim changed exposed pixels at ({x}, {y})"
                        );
                        changed += 1;
                    }
                }
                assert!(
                    changed > 1000,
                    "scrim did not visibly affect the caption area"
                );
                scrolled_frames.push(after);
            }
            assert!(
                pixels(&scrolled_frames[0])
                    .zip(pixels(&scrolled_frames[1]))
                    .enumerate()
                    .any(|(i, (a, b))| {
                        let width = scrolled_frames[0].width as usize;
                        let x = (i % width) as f32 / scale;
                        let y = (i / width) as f32 / scale;
                        a != b && rect(card.x + 194.0, card.y + 8.0, 58.0, 12.0).contains(x, y)
                    }),
                "the exposed glass no longer shows article scrolling"
            );
        }
    }
}
