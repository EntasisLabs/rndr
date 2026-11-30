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
fn click(app: &mut App, point: [f32; 2]) {
    app.world_mut().insert_resource(Input {
        pointer: Pointer {
            position: point,
            press_at: Some(point),
            pressed: true,
            down: true,
            ..Default::default()
        },
        ..Default::default()
    });
    app.update();
    app.world_mut().insert_resource(Input {
        pointer: Pointer {
            position: point,
            released: true,
            ..Default::default()
        },
        ..Default::default()
    });
    app.update();
    app.world_mut().insert_resource(Input::default());
}
#[test]
fn shared_native_manual_tabs_pointer_keyboard_and_relations() {
    let mut app = fixture();
    let groups = app.world().resource::<Demo>().unwrap().groups;
    let tabs = app.world().resource::<Demo>().unwrap().tabs;
    for row in 0..2 {
        request_focus(app.world_mut(), tabs[row][0]);
        key(&mut app, NamedKey::ArrowRight);
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(tabs[row][1])
        );
        assert_eq!(app.world().get::<Tabs>(groups[row]).unwrap().selected, 0);
        key(&mut app, NamedKey::Enter);
        assert_eq!(app.world().get::<Tabs>(groups[row]).unwrap().selected, 1);
        key(&mut app, NamedKey::End);
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(tabs[row][2])
        );
        key(&mut app, NamedKey::Space);
        assert_eq!(app.world().get::<Tabs>(groups[row]).unwrap().selected, 2);
        key(&mut app, NamedKey::Home);
        assert_eq!(
            app.world().resource::<Focus>().unwrap().entity,
            Some(tabs[row][0])
        );
        click(&mut app, [X + STEP + 90.0, Y[row] + 30.0]);
        assert_eq!(app.world().get::<Tabs>(groups[row]).unwrap().selected, 1);
        let details = access_details(app.world(), tabs[row][1]);
        assert!(details.controls.is_some());
        assert!(details.activate && details.focus);
    }
    app.world_mut().resource_mut::<Focus>().unwrap().entity = None;
    key(&mut app, NamedKey::Tab);
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(tabs[0][1])
    );
    key(&mut app, NamedKey::Tab);
    assert_eq!(
        app.world().resource::<Focus>().unwrap().entity,
        Some(tabs[1][1])
    );
}
#[test]
fn spring_retargets_continuously_and_stops() {
    let mut slide = Slide::default();
    assert!(slide.advance(STEP * 2.0, 0.016, false));
    let before = slide.clone();
    assert!(slide.advance(STEP, 0.0, false));
    assert_eq!(slide, before, "retarget does not teleport/reset velocity");
    for _ in 0..180 {
        slide.advance(STEP, 1.0 / 60.0, false);
    }
    assert_eq!(slide.position, STEP);
    assert_eq!(slide.velocity, 0.0);
    assert!(!slide.advance(STEP, 1.0 / 60.0, false));
    assert!(!slide.advance(0.0, 0.0, true));
    assert_eq!(slide, Slide::default());
}
#[test]
fn explicit_and_system_reduced_motion_snap_and_idle_has_no_frame_requests() {
    for system in [false, true] {
        let mut app = fixture();
        if system {
            let mut appearance = system_appearance(app.world());
            appearance.reduced_motion = true;
            app.world_mut().insert_resource(appearance);
        } else {
            let button = app.world().resource::<Demo>().unwrap().motion_button;
            assert_eq!(
                try_activate(app.world_mut(), button),
                ActivationResult::Accepted
            );
        }
        let (group, effect) = {
            let d = app.world().resource::<Demo>().unwrap();
            (d.groups[0], d.effect)
        };
        app.world_mut().get_mut::<Tabs>(group).unwrap().selected = 2;
        sync(app.world_mut());
        assert_eq!(
            app.world().resource::<Demo>().unwrap().slides[0].position,
            STEP * 2.0
        );
        assert!(!app.world().get::<EffectSlot>(effect).unwrap().animated);
        let selected = app.world().get::<Tabs>(group).unwrap().selected;
        let button = app.world().resource::<Demo>().unwrap().scenery_button;
        try_activate(app.world_mut(), button);
        sync(app.world_mut());
        assert_eq!(app.world().resource::<Demo>().unwrap().revision, 1);
        assert_eq!(app.world().get::<Tabs>(group).unwrap().selected, selected);
        for _ in 0..10 {
            app.update();
            assert!(!effects_animating(app.world()));
        }
    }
}
#[test]
fn input_after_long_idle_animates_retargets_and_releases_frame_requests() {
    let mut app = fixture();
    let (group, effect) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.groups[0], d.effect)
    };
    app.world_mut().insert_resource(Time {
        delta: std::time::Duration::from_secs(30),
        ..Default::default()
    });
    app.world_mut().get_mut::<Tabs>(group).unwrap().selected = 2;
    sync(app.world_mut());
    assert_eq!(
        app.world().resource::<Demo>().unwrap().slides[0].position,
        0.0
    );
    assert!(app.world().get::<EffectSlot>(effect).unwrap().animated);
    app.world_mut().insert_resource(Time {
        delta: std::time::Duration::from_secs_f32(1.0 / 60.0),
        ..Default::default()
    });
    for _ in 0..6 {
        sync(app.world_mut());
    }
    let before = app.world().resource::<Demo>().unwrap().slides[0].clone();
    app.world_mut().get_mut::<Tabs>(group).unwrap().selected = 1;
    sync(app.world_mut());
    assert_eq!(app.world().resource::<Demo>().unwrap().slides[0], before);
    for _ in 0..180 {
        sync(app.world_mut());
    }
    assert_eq!(
        app.world().resource::<Demo>().unwrap().slides[0].position,
        STEP
    );
    assert!(!app.world().get::<EffectSlot>(effect).unwrap().animated);
    assert!(!effects_animating(app.world()));
}
fn render(app: &mut App, exporter: &mut rndr::Exporter, scale: u32) -> rndr::RgbaImage {
    let root = app
        .world()
        .entities_with::<SurfaceSlot>()
        .into_iter()
        .find(|e| app.world().get::<SurfaceSlot>(*e).unwrap().id == 1)
        .unwrap();
    let (quads, draws) = rndr_paint::paint_subtree(app.world(), root);
    exporter
        .render_frame(
            Some(app.world()),
            &rndr_paint::Frame {
                quads,
                draws,
                slots: vec![],
            },
            W as u32 * scale,
            H as u32 * scale,
            scale as f32,
        )
        .unwrap()
}
fn px(image: &rndr::RgbaImage, x: u32, y: u32) -> &[u8] {
    let i = ((y * image.width + x) * 4) as usize;
    &image.rgba[i..i + 4]
}
// Independent f64 reference for the production capsule's two Snell boundaries.
fn sample(x: f64, y: f64, left: f64) -> (f64, f64) {
    let center = (x.clamp(left + 32.0, left + 224.0), 260.0);
    let q = ((x - center.0) * 0.25, (y - center.1) * 0.25);
    let f = 1.0 - (q.0 * q.0 + q.1 * q.1) / 64.0;
    let nx = 8.0 * q.0 / 64.0 * f;
    let ny = 8.0 * q.1 / 64.0 * f;
    let norm = (nx * nx + ny * ny + 1.0).sqrt();
    let n = (nx / norm, ny / norm, -1.0 / norm);
    let eta = 1.0 / 1.45;
    let c = -n.2;
    let a = eta * c - (1.0 - eta * eta * (1.0 - c * c)).sqrt();
    let inside = (a * n.0, a * n.1, eta + a * n.2);
    let out_z = (1.0 - 1.45 * 1.45 * (1.0 - inside.2 * inside.2)).sqrt();
    let depth = 0.6 + 2.0 * f * f;
    (
        center.0 + (q.0 + inside.0 * depth / inside.2 + 1.45 * inside.0 * 12.0 / out_z) / 0.25,
        center.1 + (q.1 + inside.1 * depth / inside.2 + 1.45 * inside.1 * 12.0 / out_z) / 0.25,
    )
}
#[test]
#[ignore = "native GPU required; run --ignored --nocapture"]
fn gpu_live_current_position_clipping_and_stationary_labels_at_1x_2x() {
    let mut app = fixture();
    let effect = app.world().resource::<Demo>().unwrap().effect;
    let mut exporter = rndr::Exporter::new().unwrap();
    let evidence = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../local-captures/glass-segmented");
    std::fs::create_dir_all(&evidence).unwrap();
    for scale in [1, 2] {
        let mut previous = None;
        for revision in [0, 1] {
            for left in [X, X + 123.25, X + STEP * 2.0] {
                {
                    let demo = app.world_mut().resource_mut::<Demo>().unwrap();
                    demo.revision = revision;
                    demo.slides[0].position = left - X;
                }
                let slot = EffectSlot::new(1)
                    .with_backdrop()
                    .with_data([left, Y[0], PILL_W, 0.0]);
                app.world_mut().insert(effect, slot);
                let base = render(&mut app, &mut exporter, scale);
                for y in Y {
                    let marker = px(&base, 208 * scale, (y as u32 + 54) * scale);
                    assert!(
                        marker[..3].iter().all(|v| *v > 200),
                        "selection must remain visible with optics disabled: {marker:?}"
                    );
                }
                let mut registry = CanvasRegistry::new();
                registry.insert(1, Backdrop);
                app.world_mut().insert_resource(registry);
                let scenery = render(&mut app, &mut exporter, scale);
                let mut registry = CanvasRegistry::new();
                registry.insert(1, Backdrop);
                registry.insert(2, Foreground);
                app.world_mut().insert_resource(registry);
                app.world_mut()
                    .insert(effect, slot.with_data([left, Y[0], PILL_W, -PILL_H]));
                let identity = render(&mut app, &mut exporter, scale);
                assert_eq!(
                    identity, base,
                    "identity capture equals independently drawn scene"
                );
                app.world_mut()
                    .insert(effect, slot.with_data([left, Y[0], PILL_W, PILL_H]));
                let glass = render(&mut app, &mut exporter, scale);
                let mut checked = 0;
                let mut changed = 0;
                let mut outside = 0;
                let mut labels = 0;
                for y in 0..H as u32 * scale {
                    for x in 0..W as u32 * scale {
                        let sx = (x as f64 + 0.5) / scale as f64;
                        let sy = (y as f64 + 0.5) / scale as f64;
                        let dx = sx - sx.clamp(left as f64 + 32.0, left as f64 + 224.0);
                        let dy = sy - 260.0;
                        if dx * dx + dy * dy > 32.0 * 32.0 {
                            assert_eq!(
                                px(&glass, x, y),
                                px(&base, x, y),
                                "effect leaked at {sx},{sy}"
                            );
                            outside += 1;
                            continue;
                        }
                        let plaque = (0..3).any(|i| {
                            let xx = X as f64 + i as f64 * STEP as f64;
                            (xx + 58.0..xx + 198.0).contains(&sx) && (247.0..273.0).contains(&sy)
                        });
                        if plaque {
                            assert_eq!(
                                px(&glass, x, y),
                                px(&base, x, y),
                                "stationary label changed"
                            );
                            labels += 1;
                        }
                        // Exclude foreground plaque/rim/selection marker and pixel boundaries.
                        if !(233.0..241.0).contains(&sy) && !(277.0..280.0).contains(&sy) {
                            continue;
                        }
                        if dx * dx + dy * dy > 27.0 * 27.0 {
                            continue;
                        }
                        let (tx, ty) = sample(sx, sy, left as f64);
                        let tx = tx * scale as f64;
                        let ty = ty * scale as f64;
                        if (tx - tx.round()).abs() < 0.003 || (ty - ty.round()).abs() < 0.003 {
                            continue;
                        }
                        let actual = px(&glass, x, y);
                        let expected = px(&scenery, tx.floor() as u32, ty.floor() as u32);
                        assert!(
                            actual
                                .iter()
                                .zip(expected)
                                .all(|(a, b)| a.abs_diff(*b) <= 2),
                            "Snell mismatch {sx},{sy} -> {tx},{ty}: {actual:?} vs {expected:?}"
                        );
                        checked += 1;
                        changed += usize::from(actual != px(&base, x, y));
                    }
                }
                assert!(
                    checked > 500 && changed > 100 && outside > 500000 && labels > 1000,
                    "{checked} {changed} {outside} {labels}"
                );
                if left == X {
                    if let Some(prev) = previous.take() {
                        assert_ne!(glass, prev, "stationary pill must see new scenery");
                    }
                    previous = Some(glass.clone());
                }
                let path = evidence.join(format!("glass-{scale}x-r{revision}-x{left:.2}.png"));
                std::fs::write(path, rndr::encode_png(&glass).unwrap()).unwrap();
                if revision == 0 && left == X {
                    std::fs::write(
                        evidence.join(format!("base-{scale}x.png")),
                        rndr::encode_png(&base).unwrap(),
                    )
                    .unwrap();
                }
                eprintln!("scale={scale} revision={revision} x={left} optical_checked={checked} displaced={changed} outside_identical={outside} label_identical={labels}");
            }
        }
    }
}
