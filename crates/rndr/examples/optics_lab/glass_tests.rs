//! Deterministic interaction checks and explicit opt-in GPU/reference checks.
#[path = "glass_boundary_tests.rs"]
mod boundary;
use super::super::{build, navigate, H, W};
use super::*;
fn key(app: &mut App, chars: &str) {
    let mut input = Input::default();
    for ch in chars.chars() {
        input
            .keys
            .push(KeyEvent::character(ch, Modifiers::default()));
    }
    app.world_mut().insert_resource(input);
    navigate(app.world_mut());
}
#[test]
fn controls_drag_lamp_deform_merge_switch_and_settle() {
    let mut app = App::new();
    build(&mut app);
    key(&mut app, "4");
    assert_eq!(
        app.world().resource::<Lab>().unwrap().experiment,
        Experiment::Glass
    );
    let slot = app.world().resource::<Slot>().unwrap().0;
    assert!(!app.world().get::<EffectSlot>(slot).unwrap().animated);
    fn drag(app: &mut App, from: [f32; 2], to: [f32; 2]) {
        let mut input = Input::default();
        input.pointer.pressed = true;
        input.pointer.down = true;
        input.pointer.press_at = Some(from);
        input.pointer.position = from;
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = to;
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        input.pointer.down = false;
        input.pointer.released = true;
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
    }
    drag(&mut app, [350.0, 260.0], [510.0, 290.0]);
    assert_eq!(
        app.world().resource::<Lab>().unwrap().glass.lamp,
        P(510.0, 290.0, -320.0)
    );
    key(&mut app, "dbn");
    drag(&mut app, [740.0, 365.0], [620.0, 355.0]);
    let g = app.world().resource::<Lab>().unwrap().glass.clone();
    assert_eq!(g.solid.centers[1], P(620.0, 355.0, 0.0));
    assert_eq!(g.solid.radii.0, 126.0);
    assert!(g.solid.contains(P(540.0, 355.0, 0.0)));
    key(&mut app, "i[fcvjt");
    let saved = app.world().resource::<Lab>().unwrap().glass.clone();
    assert_eq!(saved.index, 1.0);
    assert_eq!(saved.budget, 5);
    assert!(!saved.reflection && !saved.caustic);
    key(&mut app, "1234");
    assert_eq!(app.world().resource::<Lab>().unwrap().glass, saved);
    for _ in 0..5 {
        app.world_mut().insert_resource(Input::default());
        navigate(app.world_mut());
    }
    assert_eq!(app.world().resource::<Lab>().unwrap().glass, saved);
    // Every old mode still hides this effect and preserves Glass state.
    for ch in ["1", "2", "3"] {
        key(&mut app, ch);
        assert!(app.world().has::<Hidden>(slot));
    }
    key(&mut app, "4r");
    assert_eq!(
        app.world().resource::<Lab>().unwrap().glass,
        Glass::default()
    );
    key(&mut app, "u");
    let g = &app.world().resource::<Lab>().unwrap().glass;
    assert!(g.probe_union && g.debug && !g.probe_inside);
    key(&mut app, "t");
    let g = &app.world().resource::<Lab>().unwrap().glass;
    assert!(g.probe_inside && !g.probe_union);
}
#[test]
fn contact_separation_overlap_and_grazing_crossings() {
    for gap in [-0.02, 0.0, 0.0005, 0.02, 1.0] {
        let mut s = Solid {
            second: true,
            ..Solid::default()
        };
        s.centers[1] = P(696.0 + gap, 355.0, 0.0);
        let mut p = P(200.0, 355.0, 0.0);
        let mut xs = vec![];
        while let Some(h) = s.hit(p, P(1.0, 0.0, 0.0)) {
            assert!(h.p.0 > p.0);
            assert!((h.n.dot(h.n) - 1.0).abs() < 1e-12);
            p = h.p;
            xs.push(p.0);
            assert!(xs.len() <= 4);
        }
        assert_eq!(
            xs.len(),
            if gap <= 0.001 { 2 } else { 4 },
            "gap={gap} {xs:?}"
        );
        assert!((xs[0] - 342.0).abs() < 1e-9);
        assert!((xs.last().unwrap() - (814.0 + gap)).abs() < 1e-9);
    }
    let s = Solid::default();
    assert!(s.hit(P(200.0, 449.0, 0.0), P(1.0, 0.0, 0.0)).is_none());
    assert!(s.hit(P(200.0, 449.02, 0.0), P(1.0, 0.0, 0.0)).is_none());
    for inset in [0.02, 0.2, 2.0] {
        let h = s
            .hit(P(200.0, 449.0 - inset, 0.0), P(1.0, 0.0, 0.0))
            .unwrap();
        let exit = s.hit(h.p, P(1.0, 0.0, 0.0)).unwrap();
        assert!(exit.p.0 > h.p.0);
        assert!(s.hit(exit.p, P(1.0, 0.0, 0.0)).is_none());
    }
}
#[test]
fn anchored_grabs_release_cancel_and_shape_settle_exactly() {
    let mut app = App::new();
    build(&mut app);
    key(&mut app, "4");
    for (from, to, target) in [
        ([365.0, 270.0], [405.0, 295.0], 2),
        ([480.0, 365.0], [493.0, 372.0], 0),
        ([578.0, 355.0], [600.0, 355.0], 3),
    ] {
        key(&mut app, "r");
        let mut input = Input::default();
        input.pointer.button = PointerButton::Left;
        input.pointer.down = true;
        input.pointer.pressed = true;
        input.pointer.press_at = Some(from);
        input.pointer.position = from;
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert_eq!(
            app.world()
                .resource::<Lab>()
                .unwrap()
                .glass
                .drag
                .unwrap()
                .target,
            target
        );
        assert_eq!(
            app.world().resource::<Lab>().unwrap().glass.optical_key(),
            Glass::default().optical_key()
        );
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = to;
        app.world_mut().insert_resource(input.clone());
        navigate(app.world_mut());
        assert_eq!(
            app.world()
                .resource::<Shared>()
                .unwrap()
                .0
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .source_samples,
            optics::DRAG_SOURCE_SAMPLES
        );
        // Release carries a final position not previously delivered by a move.
        input.pointer.position[0] += 1.0;
        input.pointer.down = false;
        input.pointer.released = true;
        app.world_mut().insert_resource(input);
        navigate(app.world_mut());
        let g = app.world().resource::<Lab>().unwrap().glass.clone();
        assert!(g.drag.is_none());
        if target == 2 {
            assert_eq!(g.lamp, P(391.0, 285.0, -320.0));
        }
        if target == 0 {
            assert_eq!(g.solid.centers[0], P(474.0, 362.0, 0.0));
        }
        if target == 3 {
            assert_eq!(g.solid.radii.0, 141.0);
            assert!((g.solid.radii.0 * g.solid.radii.1 - 118.0 * 94.0).abs() < 1e-9);
        }
        let exact = optics::illuminate(
            &g.solid,
            g.lamp,
            g.index,
            g.budget,
            optics::SETTLED_DIRECTIONS,
        );
        let lock = app.world().resource::<Shared>().unwrap().0.lock().unwrap();
        let snap = lock.as_ref().unwrap();
        assert_eq!(snap.light.grid, exact.grid);
        assert_eq!(snap.source_samples, optics::SOURCE_SAMPLES);
    }
    // Missing-down cancellation retains the last known geometry and settles it.
    let mut input = Input::default();
    input.pointer.button = PointerButton::Left;
    input.pointer.pressed = true;
    input.pointer.down = true;
    input.pointer.press_at = Some([460.0, 355.0]);
    input.pointer.position = [460.0, 355.0];
    app.world_mut().insert_resource(input.clone());
    navigate(app.world_mut());
    input.pointer.pressed = false;
    input.pointer.position = [470.0, 355.0];
    app.world_mut().insert_resource(input);
    navigate(app.world_mut());
    app.world_mut().insert_resource(Input::default());
    navigate(app.world_mut());
    assert!(app.world().resource::<Lab>().unwrap().glass.drag.is_none());
    assert_eq!(
        app.world()
            .resource::<Shared>()
            .unwrap()
            .0
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .source_samples,
        optics::SOURCE_SAMPLES
    );
    key(&mut app, "1234r");
    assert_eq!(
        app.world().resource::<Lab>().unwrap().glass,
        Glass::default()
    );
}
#[test]
fn sampling_is_repeatable_and_idle_or_content_does_not_resolve() {
    let solid = Solid::default();
    let lamp = Glass::default().lamp;
    let a = optics::illuminate_samples(&solid, lamp, 1.5, 6, 52, 4);
    let b = optics::illuminate_samples(&solid, lamp, 1.5, 6, 52, 4);
    assert_eq!(a.grid, b.grid);
    assert_eq!(a.input, b.input);
    assert!((a.input - a.received - a.escaped - a.cutoff).abs() < 1e-9);
    let mut app = App::new();
    build(&mut app);
    key(&mut app, "4");
    let before = {
        let lock = app.world().resource::<Shared>().unwrap().0.lock().unwrap();
        let s = lock.as_ref().unwrap();
        (s.light.grid.as_ptr() as usize, s.micros)
    };
    key(&mut app, "vjnfc");
    for _ in 0..5 {
        app.world_mut().insert_resource(Input::default());
        navigate(app.world_mut());
    }
    let lock = app.world().resource::<Shared>().unwrap().0.lock().unwrap();
    let s = lock.as_ref().unwrap();
    assert_eq!(before, (s.light.grid.as_ptr() as usize, s.micros));
}
fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn environment(o: P, d: P, g: &Glass) -> [f64; 3] {
    if !g.reflection {
        return [0.0; 3];
    }
    let az = d.0.atan2(-d.2);
    let el = d.1.clamp(-1.0, 1.0).asin();
    let strip = (1.0 - smoothstep(0.10, 0.14, (el + 0.26).abs()))
        * (1.0 - smoothstep(0.65, 0.72, (az - 0.3).abs()));
    let mullion = if (az - 0.08).abs() < 0.025 || (az - 0.5).abs() < 0.025 {
        0.12
    } else {
        1.0
    };
    let t = (-d.1 * 0.5 + 0.5).clamp(0.0, 1.0);
    let mut c = [
        0.025 + 0.155 * t + 2.7 * strip * mullion,
        0.045 + 0.195 * t + 3.0 * strip * mullion,
        0.07 + 0.24 * t + 3.2 * strip * mullion,
    ];
    let v = g.lamp - o;
    let along = v.dot(d);
    if along > 0.0 {
        let q = v - d * along;
        let lamp = 1.0 - smoothstep(11.2, 14.0, q.dot(q).sqrt());
        for (c, l) in c.iter_mut().zip([12.0, 8.0, 3.0]) {
            *c += lamp * l;
        }
    }
    c
}
fn linear(x: u8) -> f64 {
    let s = x as f64 / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(x: f64) -> u8 {
    let v = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
fn pixel(image: &rndr::RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.rgba[i..i + 4].try_into().unwrap()
}
fn reference(screen: P, s: &Snapshot, base: &rndr::RgbaImage, scale: u32) -> [u8; 3] {
    let g = &s.glass;
    let rays = optics::trace(&g.solid, screen, P(0.0, 0.0, 1.0), g.index, g.budget, false);
    let mut color = [0.0; 3];
    for r in rays.escaped {
        let c = if r.d.2 > 0.00001 && r.o.2 < 180.0 {
            let q = r.o + r.d * ((180.0 - r.o.2) / r.d.2);
            if q.0 < 30.0 || q.0 >= 1070.0 || q.1 < 140.0 || q.1 >= 640.0 {
                [0.012, 0.02, 0.03]
            } else {
                let b = pixel(
                    base,
                    (q.0 * scale as f64).floor() as u32,
                    (q.1 * scale as f64).floor() as u32,
                );
                let (gx, gy) = ((q.0 - 30.0) / 5.0 - 0.5, (q.1 - 130.0) / 5.0 - 0.5);
                let (ix, iy) = (gx.floor() as isize, gy.floor() as isize);
                let (fx, fy) = (gx - gx.floor(), gy - gy.floor());
                let mut e = 0.0;
                for (ox, wx) in [(0, 1.0 - fx), (1, fx)] {
                    for (oy, wy) in [(0, 1.0 - fy), (1, fy)] {
                        let (x, y) = (ix + ox, iy + oy);
                        if x >= 0 && y >= 0 && x < optics::NX as isize && y < optics::NY as isize {
                            e +=
                                s.light.grid[y as usize * optics::NX + x as usize] as f64 * wx * wy;
                        }
                    }
                }
                let light = if g.caustic {
                    1.0 - (-e * 0.9).exp()
                } else {
                    0.0
                };
                [
                    linear(b[0]) + light,
                    linear(b[1]) + 0.72 * light,
                    linear(b[2]) + 0.32 * light,
                ]
            }
        } else {
            environment(r.o, r.d, g)
        };
        for i in 0..3 {
            color[i] += c[i] * r.energy;
        }
    }
    color.map(srgb)
}
#[test]
#[ignore = "requires native GPU; explicit representative shader/reference verification"]
fn gpu_view_matches_reference_and_foreground_is_unaffected() {
    let mut app = App::new();
    build(&mut app);
    app.world_mut().insert_resource(Viewport::new(W, H));
    app.world_mut().resource_mut::<Lab>().unwrap().experiment = Experiment::Glass;
    let slot = app.world().resource::<Slot>().unwrap().0;
    let mut exporter = rndr::Exporter::new().unwrap();
    app.update();
    fn render(app: &mut App, exporter: &mut rndr::Exporter, scale: u32) -> rndr::RgbaImage {
        let root = app
            .world()
            .entities_with::<SurfaceSlot>()
            .into_iter()
            .find(|e| app.world().get::<SurfaceSlot>(*e).unwrap().id == 1)
            .unwrap();
        let (quads, draws) = rndr_paint::paint_subtree(app.world(), root);
        let frame = rndr_paint::Frame {
            quads,
            draws,
            slots: vec![],
        };
        exporter
            .render_frame(
                Some(app.world()),
                &frame,
                1100 * scale,
                740 * scale,
                scale as f32,
            )
            .unwrap()
    }
    let mut cases = vec![];
    let matched = Glass {
        index: 1.0,
        caustic: false,
        ..Glass::default()
    };
    cases.push(("matched", matched));
    let mut matched_low = Glass {
        index: 1.0,
        budget: 1,
        caustic: false,
        ..Glass::default()
    };
    matched_low.solid.second = true;
    cases.push(("matched-low-budget", matched_low));
    cases.push(("single", Glass::default()));
    cases.push((
        "live-content",
        Glass {
            revision: 1,
            scroll: 36.0,
            ..Glass::default()
        },
    ));
    let mut merged = Glass::default();
    merged.solid.second = true;
    merged.solid.centers[1] = P(620.0, 355.0, 0.0);
    cases.push(("merged", merged.clone()));
    for (name, gap) in [
        ("contact", 0.0),
        ("near-contact", 0.02),
        ("overlap-edge", -0.02),
    ] {
        let mut contact = Glass::default();
        contact.solid.second = true;
        contact.solid.centers[1] = P(696.0 + gap, 355.0, 0.0);
        cases.push((name, contact));
    }
    merged.key('d');
    merged.key('d');
    merged.lamp = P(520.0, 230.0, -320.0);
    cases.push(("deformed-lamp", merged));
    let mut cutoff = Glass::default();
    cutoff.budget = 1;
    cases.push(("cutoff", cutoff));
    for scale in [1, 2] {
        for (name, g) in &cases {
            app.world_mut().resource_mut::<Lab>().unwrap().glass = g.clone();
            app.world_mut().insert_resource(Input::default());
            navigate(app.world_mut());
            app.world_mut().insert(slot, Hidden);
            let base = render(&mut app, &mut exporter, scale);
            app.world_mut().remove::<Hidden>(slot);
            // Same current scene, without optical composition, retains foreground.
            app.world_mut().remove::<EffectSlot>(slot);
            let plain = render(&mut app, &mut exporter, scale);
            app.world_mut()
                .insert(slot, EffectSlot::new(4).with_backdrop());
            let image = render(&mut app, &mut exporter, scale);
            let shared = app.world().resource::<Shared>().unwrap().0.lock().unwrap();
            let state = shared.as_ref().unwrap();
            let mut checked = 0;
            let mut errors = vec![];
            for y in (175 * scale..475 * scale).step_by(17) {
                for x in (325 * scale..860 * scale).step_by(19) {
                    let px = (x as f64 + 0.5) / scale as f64;
                    let py = (y as f64 + 0.5) / scale as f64;
                    if (403.0..=435.0).contains(&py) && (407.0..=649.0).contains(&px) {
                        continue;
                    }
                    if (px - g.lamp.0).hypot(py - g.lamp.1) < 30.0
                        || ((g.lamp.1 - 15.0)..(g.lamp.1 + 15.0)).contains(&py)
                            && px > g.lamp.0
                            && px < g.lamp.0 + 140.0
                    {
                        continue;
                    }
                    if g.solid.second
                        && (py - g.solid.centers[1].1).abs() < 30.0
                        && (px - g.solid.centers[1].0).abs() < 45.0
                    {
                        continue;
                    }
                    // Foreground shape handle/label is intentionally painted AFTER optics.
                    let handle = g.shape_handle();
                    if (px - handle[0] as f64).abs() < 10.0 && (py - handle[1] as f64).abs() < 10.0
                        || px > handle[0] as f64 + 10.0
                            && px < handle[0] as f64 + 100.0
                            && (py - handle[1] as f64).abs() < 18.0
                    {
                        continue;
                    }
                    let expected = reference(P(px, py, -300.0), state, &base, scale);
                    let actual = pixel(&image, x, y);
                    if !(0..3).all(|i| expected[i].abs_diff(actual[i]) <= 3) {
                        errors.push((px, py, expected, actual));
                    }
                    checked += 1;
                }
            }
            eprintln!(
                "GPU reference {name} scale={scale}: checked={checked} errors={} first={:?}",
                errors.len(),
                errors.first()
            );
            assert!(checked > 400);
            assert!(errors.is_empty(), "{name} scale {scale}: {errors:?}");
            let patch: Vec<_> = (408 * scale..428 * scale)
                .flat_map(|y| (415 * scale..641 * scale).map(move |x| (x, y)))
                .map(|(x, y)| pixel(&image, x, y))
                .collect();
            let plain_patch: Vec<_> = (408 * scale..428 * scale)
                .flat_map(|y| (415 * scale..641 * scale).map(move |x| (x, y)))
                .map(|(x, y)| pixel(&plain, x, y))
                .collect();
            let differences: Vec<_> = patch
                .iter()
                .zip(&plain_patch)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .collect();
            eprintln!(
                "foreground {name} scale={scale} differing={} first={:?}",
                differences.len(),
                differences.first()
            );
            assert!(
                differences.is_empty(),
                "foreground changed: {} pixels",
                differences.len()
            );
            if scale == 1 {
                let evidence = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../local-captures/glass-bench");
                std::fs::create_dir_all(&evidence).unwrap();
                std::fs::write(
                    evidence.join(format!("gpu-{name}.png")),
                    rndr::encode_png(&image).unwrap(),
                )
                .unwrap();
            }
        }
    }
}
