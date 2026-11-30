//! Targeted Sound optical proof regressions.
use super::*;

#[test]
fn proof_switches_preserve_control_state_and_native_contracts() {
    let mut app = fixture();
    let (volume, article) = {
        let d = app.world().resource::<Demo>().unwrap();
        (d.volume, d.article)
    };
    set_slider(app.world_mut(), volume, 37.0);
    app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = -178.25;
    for (key_name, expected) in [
        (NamedKey::F(6), ProofMode::Original),
        (NamedKey::F(6), ProofMode::Optical),
        (NamedKey::F(7), ProofMode::IndexMatched),
        (NamedKey::F(7), ProofMode::Optical),
    ] {
        key(&mut app, key_name);
        let d = app.world().resource::<Demo>().unwrap();
        assert_eq!(d.optical_mode, expected);
        assert_eq!(app.world().get::<Slider>(volume).unwrap().value, 37.0);
        assert_eq!(
            app.world().get::<Scroll>(article).unwrap().offset[1],
            -178.25
        );
        assert!(!effects_animating(app.world()));
    }
    key(&mut app, NamedKey::F(8));
    assert!(app.world().resource::<Demo>().unwrap().no_effect);
    assert_eq!(
        app.world().get::<NumericAccess>(volume).unwrap().value,
        37.0
    );
}

#[test]
fn bevel_height_normal_and_device_coverage_are_coherent() {
    // Independent finite difference of h(signed distance), not a second renderer.
    let height = |d: f64, scale: f64| {
        let t = (-d / (8.0 * scale)).clamp(0.0, 1.0);
        scale * (1.0 + 3.0 * (2.0 * t - t * t))
    };
    for scale in [1.0, 2.0] {
        for distance in [-0.25, -1.0, -4.0, -7.9] {
            let d = distance * scale;
            let derivative = (height(d + 1e-4, scale) - height(d - 1e-4, scale)) / 2e-4;
            let slope = 2.0 * 3.0 / 8.0 * (1.0 - (-d / (8.0 * scale)).clamp(0.0, 1.0));
            assert!((derivative + slope).abs() < 1e-8);
            assert!((height(d, scale) / scale - height(distance, 1.0)).abs() < 1e-12);
        }
    }
    let coverage = |d: f64| (0.5 - d).clamp(0.0, 1.0);
    for i in -20..20 {
        let d = i as f64 / 40.0;
        assert!((coverage(d) + coverage(-d) - 1.0).abs() < 1e-12);
        assert!((coverage(d + 0.01) - coverage(d)).abs() <= 0.01000001);
    }
}

#[test]
#[ignore = "real GPU index-match, A/B, motion and fractional-caption evidence"]
fn gpu_optical_proof_index_match_and_fractional_motion() {
    let mut exporter = rndr::Exporter::new().expect("GPU required");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../local-captures/optical-slider");
    std::fs::create_dir_all(&out).unwrap();
    let mut unchanged = 0usize;
    let mut matched_pixels = 0usize;
    let mut changed = 0usize;
    for scale in [1.0, 2.0] {
        for light in [false, true] {
            let mut app = fixture();
            app.world_mut().insert_resource(Viewport::new(W, WINDOW_H));
            app.world_mut().resource_mut::<Demo>().unwrap().appearance = if light {
                Appearance::Light
            } else {
                Appearance::Dark
            };
            let (content, article) = {
                let d = app.world().resource::<Demo>().unwrap();
                (d.content, d.article)
            };
            let root = app.world().get::<Parent>(content).unwrap().entity;
            for fraction in [0.0, 0.25, 0.5, 0.75] {
                app.world_mut().get_mut::<Scroll>(root).unwrap().offset[1] = -20.0 - fraction;
                app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = -178.0 - fraction;
                let mut images = vec![];
                for mode in [
                    ProofMode::Original,
                    ProofMode::Optical,
                    ProofMode::IndexMatched,
                    ProofMode::NeutralInterface,
                ] {
                    app.world_mut().resource_mut::<Demo>().unwrap().optical_mode = mode;
                    let image = render(&mut app, &mut exporter, scale);
                    std::fs::write(
                        out.join(format!(
                            "{}-{mode:?}-{scale}x-{fraction}.png",
                            if light { "light" } else { "dark" }
                        )),
                        rndr::encode_png(&image).unwrap(),
                    )
                    .unwrap();
                    images.push(image);
                }
                assert_eq!(images[2].rgba,images[3].rgba,"equal indices must match independent interface bypass, {scale} {light} {fraction}");
                matched_pixels += images[2].rgba.len() / 4;
                let mut bent = 0;
                for y in 0..images[0].height {
                    for x in 0..images[0].width {
                        let i = ((y * images[0].width + x) * 4) as usize;
                        let point = [
                            (x as f32 + 0.5) / scale,
                            (y as f32 + 0.5) / scale + 20.0 + fraction,
                        ];
                        if !SURFACES.iter().any(|s| {
                            rect(s.rect.x - 1., s.rect.y - 1., s.rect.w + 2., s.rect.h + 2.)
                                .contains(point[0], point[1])
                        }) {
                            assert_eq!(
                                &images[0].rgba[i..i + 4],
                                &images[1].rgba[i..i + 4],
                                "A/B changed another widget/setting"
                            );
                            unchanged += 1;
                        } else if images[1].rgba[i..i + 4] != images[2].rgba[i..i + 4] {
                            bent += 1;
                        }
                    }
                }
                assert!(
                    bent > 1000,
                    "normal IOR must visibly differ from index matching"
                );
                changed += bent;
                // Glass off/on with IDENTICAL native caption, content and control state.
                app.world_mut().resource_mut::<Demo>().unwrap().optical_mode = ProofMode::Optical;
                app.world_mut().resource_mut::<Demo>().unwrap().no_effect = true;
                let off = render(&mut app, &mut exporter, scale);
                app.world_mut().resource_mut::<Demo>().unwrap().no_effect = false;
                let on = render(&mut app, &mut exporter, scale);
                std::fs::write(
                    out.join(format!(
                        "{}-off-{scale}x-{fraction}.png",
                        if light { "light" } else { "dark" }
                    )),
                    rndr::encode_png(&off).unwrap(),
                )
                .unwrap();
                assert_ne!(off.rgba, on.rgba, "glass off must remove blur/tint too");
                let mut retained_material = 0;
                for y in (320.0 * scale) as u32..(380.0 * scale) as u32 {
                    for x in (100.0 * scale) as u32..(320.0 * scale) as u32 {
                        let i = ((y * off.width + x) * 4) as usize;
                        if off.rgba[i..i + 4] != images[2].rgba[i..i + 4] {
                            retained_material += 1;
                        }
                    }
                }
                assert!(
                    retained_material > 1000,
                    "index matching must retain Sound's independent blur/tint/coverage"
                );
                // Static repeat at each fractional position catches temporal history/input drift.
                assert_eq!(on.rgba, render(&mut app, &mut exporter, scale).rgba);
            }
        }
    }
    eprintln!("Optical acceptance: index-matched == independent interface bypass at {matched_pixels} pixels; {unchanged} A/B pixels outside participants unchanged; {changed} normal-vs-matched participant pixels differ; 16 fractional scenes static-repeat exact");
}

#[test]
#[ignore = "real GPU device-pixel coverage against analytic moving rounded boundary"]
fn gpu_bevel_silhouette_coverage_in_fractional_motion() {
    struct Solid;
    impl rndr_paint::CanvasPainter for Solid {
        fn paint(&self, _: &World, c: &mut rndr_paint::Canvas) {
            c.fill(
                rndr_paint::Path::round_rect(rect(0.0, 0.0, W, H), 0.0),
                Color::rgb(0.2, 0.3, 0.4),
                rndr_paint::FillRule::NonZero,
            );
        }
    }
    let decode = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let mut exporter = rndr::Exporter::new().expect("GPU required");
    let mut partial = 0;
    let mut total = 0;
    for scale in [1.0, 2.0] {
        let mut app = fixture();
        let mut registry = rndr_paint::CanvasRegistry::new();
        registry.insert(1, Solid);
        registry.insert(2, paint::Foreground);
        app.world_mut().insert_resource(registry);
        let content = {
            let d = app.world_mut().resource_mut::<Demo>().unwrap();
            d.optical_mode = ProofMode::IndexMatched;
            d.no_foreground = true;
            d.content
        };
        let root = app.world().get::<Parent>(content).unwrap().entity;
        for phase in 0..16 {
            let offset = -(phase as f32) / 16.0;
            app.world_mut().get_mut::<Scroll>(root).unwrap().offset[1] = offset;
            let image = render(&mut app, &mut exporter, scale);
            let r = *app.world().get::<Rect>(content).unwrap();
            // Sample reference backdrop and fully covered material from the same
            // image: removes sRGB/tint rounding assumptions from coverage test.
            let sample = |x: f32, y: f32| {
                let i = (((y * scale) as u32 * image.width + (x * scale) as u32) * 4) as usize;
                [
                    decode(image.rgba[i]),
                    decode(image.rgba[i + 1]),
                    decode(image.rgba[i + 2]),
                ]
            };
            let back = sample(60.0, 300.0);
            let body = sample(130.0, 350.0);
            for y in ((308.0 + r.y) * scale) as u32..((420.0 + r.y) * scale) as u32 {
                for x in (78.0 * scale) as u32..(350.0 * scale) as u32 {
                    let qx =
                        ((x as f32 + 0.5) - (214.0 + r.x) * scale).abs() - (134.0 - 22.0) * scale;
                    let qy =
                        ((y as f32 + 0.5) - (364.0 + r.y) * scale).abs() - (54.0 - 22.0) * scale;
                    let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 22.0 * scale;
                    if d.abs() > 1.0 {
                        continue;
                    }
                    let coverage = (0.5 - d).clamp(0.0, 1.0) as f64;
                    let i = ((y * image.width + x) * 4) as usize;
                    for channel in 0..3 {
                        let expected = body[channel] * coverage + back[channel] * (1.0 - coverage);
                        assert!((decode(image.rgba[i+channel])-expected).abs()<0.008,"wrong device coverage phase={phase} scale={scale} d={d} channel={channel}");
                    }
                    if coverage > 0.0 && coverage < 1.0 {
                        partial += 1;
                    }
                    total += 1;
                }
            }
        }
    }
    assert!(partial > 1000);
    eprintln!("Moving silhouette: {total} contour pixels checked, {partial} fractional-coverage pixels, 16 subpixel phases at 1x/2x");
}

#[test]
#[ignore = "real GPU identical native caption coverage glass off/on at fractional placement"]
fn gpu_identical_captions_glass_off_on_fractional_placement() {
    use rndr_paint::CanvasPainter;
    let decode = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let encode = |linear: f64| {
        let v = linear.clamp(0.0, 1.0);
        (255.0
            * if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            })
        .round() as u8
    };
    let mut exporter = rndr::Exporter::new().expect("GPU required");
    let mut samples = 0;
    for scale in [1.0, 2.0] {
        for light in [false, true] {
            for fraction in [0.0, 0.25, 0.5, 0.75] {
                let mut app = fixture();
                // Isolate raw glyph coverage. The independent caption backing
                // is intentionally present only when glass is enabled.
                app.world_mut().resource_mut::<Demo>().unwrap().focus_scrim = false;
                app.world_mut().resource_mut::<Demo>().unwrap().appearance = if light {
                    Appearance::Light
                } else {
                    Appearance::Dark
                };
                let (content, article) = {
                    let d = app.world().resource::<Demo>().unwrap();
                    (d.content, d.article)
                };
                let root = app.world().get::<Parent>(content).unwrap().entity;
                app.world_mut().get_mut::<Scroll>(root).unwrap().offset[1] = -20.0 - fraction;
                app.world_mut().get_mut::<Scroll>(article).unwrap().offset[1] = -178.0 - fraction;
                app.update();
                let content_y = app.world().get::<Rect>(content).unwrap().y;
                let mut canvas = rndr_paint::Canvas::new();
                paint::Foreground.paint(app.world(), &mut canvas);
                let mask_frame = rndr_paint::Frame {
                    quads: vec![],
                    draws: canvas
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
                for glass_off in [true, false] {
                    {
                        let d = app.world_mut().resource_mut::<Demo>().unwrap();
                        d.no_effect = glass_off;
                        d.no_foreground = true;
                    }
                    let background = render(&mut app, &mut exporter, scale);
                    app.world_mut()
                        .resource_mut::<Demo>()
                        .unwrap()
                        .no_foreground = false;
                    let image = render(&mut app, &mut exporter, scale);
                    for y in (300.0 * scale) as u32..(500.0 * scale) as u32 {
                        for x in (98.0 * scale) as u32..(660.0 * scale) as u32 {
                            let point = [
                                (x as f32 + 0.5) / scale,
                                (y as f32 + 0.5) / scale - content_y,
                            ];
                            let caption = rect(100.0, 329.0, 230.0, 18.0)
                                .contains(point[0], point[1])
                                || rect(100.0, 475.0, 190.0, 18.0).contains(point[0], point[1])
                                || rect(436.0, 326.0, 220.0, 18.0).contains(point[0], point[1]);
                            let i = ((y * image.width + x) * 4) as usize;
                            if !caption || mask.rgba[i + 3] < 64 {
                                continue;
                            }
                            let alpha = mask.rgba[i + 3] as f64 / 255.0;
                            for channel in 0..3 {
                                let expected = encode(
                                    decode(mask.rgba[i + channel])
                                        + decode(background.rgba[i + channel]) * (1.0 - alpha),
                                );
                                assert!(image.rgba[i+channel].abs_diff(expected)<=4,"caption coverage changed: scale={scale} light={light} phase={fraction} glass_off={glass_off} point={point:?}");
                            }
                            samples += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(samples > 10000);
    eprintln!("Identical native captions: {samples} independently composited samples, glass off/on at 4 fractional placements x light/dark x 1x/2x");
}

#[test]
#[ignore = "actual production WGSL pure transport: separate bend and reflection readback"]
fn gpu_production_transport_index_match_bend_and_reflection() {
    use rndr_render::wgpu;
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        struct Wake(std::thread::Thread);
        impl std::task::Wake for Wake {
            fn wake(self: std::sync::Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = std::task::Waker::from(std::sync::Arc::new(Wake(std::thread::current())));
        let mut cx = std::task::Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(v) => return v,
                std::task::Poll::Pending => std::thread::park(),
            }
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = block_on(adapter.request_device(&Default::default())).unwrap();
    let source = concat!(
        include_str!("../../../rndr_render/src/optical_material/interface.wgsl"),
        "\n",
        include_str!("../../../rndr_render/src/optical_material/bevel.wgsl"),
        r#"
@group(0) @binding(0) var<storage,read_write> results:array<vec4<f32>>;
@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id:vec3<u32>) {
    let i=id.x;
    if(i>=20u) {let n=bevel_normal(-f32(i-20u)*2.0,select(vec2<f32>(0.6,0.8),vec2<f32>(0.0),i==23u),vec3<f32>(8.0,3.0,1.0));results[i]=vec4<f32>(n,length(n));return;}
    if(i>=16u) {let a=select(vec3<f32>(0.01,0.02,0.03),vec3<f32>(0.0),i==16u);let len=select(select(10.0,0.0,i==18u),256.0,i==19u);results[i]=vec4<f32>(beer_lambert(a,len),1.0);return;}
    if(i==8u) {let r=split(vec3<f32>(0.0,0.0,1.0),vec3<f32>(0.0,0.0,-1.0),1.0,1.5);results[i]=vec4<f32>(r.transmitted,1.0);return;}
    if(i==9u) {let r=split(vec3<f32>(0.6,0.0,0.8),vec3<f32>(0.0,0.0,-1.0),1.5,1.5);results[i]=vec4<f32>(r.transmitted,r.r);return;}
    if(i==10u) {let r=split(normalize(vec3<f32>(0.9,0.0,0.1)),vec3<f32>(0.0,0.0,-1.0),1.5,1.0);results[i]=vec4<f32>(select(1.0,0.0,r.tir),length(r.reflected),r.r,0.0);return;}
    if(i==11u) {let r=split(vec3<f32>(0.6,0.0,0.8),vec3<f32>(0.0,0.0,-1.0),1.0,1.5);let s=split(r.transmitted,vec3<f32>(0.0,0.0,-1.0),1.5,1.0);results[i]=vec4<f32>(s.transmitted,1.0);return;}
    if(i>=12u) {
        let shape=select(vec3<f32>(8.0,3.0,1.0),vec3<f32>(8.0,3.0,8.0),i==13u);
        let profile=select(shape,vec3<f32>(0.25,32.0,32.0),i>=14u);
        let r=bevel_transport(select(-2.0,-0.01,i>=14u),vec2<f32>(0.0,-1.0),profile,select(1.5,2.5,i==15u),64.0);
        results[i]=vec4<f32>(r.offset,r.reflectance,r.length);return;
    }
    let matched=(i%2u)==1u;
    let scale=select(1.0,2.0,i>=4u);
    let center=(i%4u)>=2u;
    let d=select(-2.0,-16.0,center)*scale;
    let path=bevel_transport(d,vec2<f32>(0.0,-1.0),vec3<f32>(8.0,3.0,1.0)*scale,select(1.5,1.0,matched),12.0*scale);
    results[i]=vec4<f32>(path.offset,path.reflectance,1.0-path.reflectance);
}
"#
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("production bevel math proof"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let size = 24 * 16;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: output.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(24, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    read.slice(..)
        .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let bytes = read.slice(..).get_mapped_range().unwrap();
    let values: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    for i in 0..8 {
        let v = &values[i * 4..i * 4 + 4];
        eprintln!(
            "production bevel i={i} offset_px=({:.7},{:.7}) reflection={:.7} transmission={:.7}",
            v[0], v[1], v[2], v[3]
        );
        if i % 2 == 1 {
            assert_eq!(v, &[0.0, 0.0, 0.0, 1.0]);
        } else {
            assert!(v[2] > 0.07 && v[2] < 0.10);
            assert!((v[2] + v[3] - 1.0).abs() < 1e-6);
            if i % 4 < 2 {
                assert!(v[0].hypot(v[1]) > 0.1);
            } else {
                assert_eq!(v[0], 0.0);
                assert_eq!(v[1], 0.0);
            }
        }
    }
    for channel in 0..2 {
        assert!((values[16 + channel] - 2.0 * values[channel]).abs() < 1e-6);
    }
    assert!(values.iter().all(|v| v.is_finite()));
    assert_eq!(&values[32..36], &[0., 0., 1., 1.]);
    for c in 0..3 {
        assert!((values[36 + c] - [0.6, 0., 0.8][c]).abs() < 1e-6);
        assert!((values[44 + c] - [0.6, 0., 0.8][c]).abs() < 1e-6);
    }
    assert_eq!(values[39], 0., "matched reflection");
    assert_eq!(
        &values[40..43],
        &[0., 1., 1.],
        "TIR validity, unit reflection, energy"
    );
    assert!(
        values[55] > values[51],
        "thicker material increases internal path"
    );
    for i in 12..16 {
        assert!((0. ..=1.).contains(&values[i * 4 + 2]));
        assert!(values[i * 4 + 3] >= 0.);
    }
    for i in 16..20 {
        for c in 0..3 {
            let a = if i == 16 {
                0.0
            } else {
                [0.01_f64, 0.02, 0.03][c]
            };
            let len = if i == 18 {
                0.0
            } else if i == 19 {
                128.0
            } else {
                10.0
            };
            assert!(
                (f64::from(values[i * 4 + c]) - (-a * len).exp()).abs() < 1e-6,
                "linear Beer–Lambert case {i} channel {c}"
            );
        }
    }
    for i in 20..24 {
        assert!((values[i * 4 + 3] - 1.).abs() < 1e-6);
        assert!(values[i * 4 + 2] < 0.);
    }
    eprintln!("Linear-light Beer–Lambert (zero absorption/zero length/path cap) and production unit normals passed");
    eprintln!("Additional production GPU cases: normal incidence, matched oblique, reciprocal interfaces, TIR, thickness and extreme bounded profiles passed");
}

#[test]
#[ignore = "real GPU shared material, lighting, absorption and opaque fallback"]
fn gpu_shared_material_presets_light_absorption_and_opaque() {
    let mut app = fixture();
    let mut exporter = rndr::Exporter::new().expect("GPU required");
    let state = app
        .world()
        .resource::<Demo>()
        .unwrap()
        .shared_material
        .clone();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../local-captures/shared-material");
    std::fs::create_dir_all(&out).unwrap();
    for scale in [1., 2.] {
        let reference = render(&mut app, &mut exporter, scale);
        state.lock().unwrap().material = optical_material::OpticalMaterial::acrylic();
        let acrylic = render(&mut app, &mut exporter, scale);
        assert_ne!(
            reference.rgba, acrylic.rgba,
            "non-glass preset must visibly differ"
        );
        state.lock().unwrap().material = Default::default();
        state.lock().unwrap().material.light.direction = [0.4, 0.6, -1.];
        let moved_light = render(&mut app, &mut exporter, scale);
        let mut changed = 0;
        let mut per_surface = [0usize; 4];
        for (i, (a, b)) in reference
            .rgba
            .chunks_exact(4)
            .zip(moved_light.rgba.chunks_exact(4))
            .enumerate()
        {
            if a != b {
                changed += 1;
                let x = (i as u32 % reference.width) as f32 / scale;
                let y = (i as u32 / reference.width) as f32 / scale;
                for (j, s) in SURFACES.iter().enumerate() {
                    if s.rect.contains(x, y) {
                        per_surface[j] += 1;
                    }
                }
                // The declarative focus card's shadow follows the light too.
                let reach = rndr::Material::glass()
                    .bevel(12.)
                    .resolve(None)
                    .shadow_reach();
                let f = FOCUS.surface.rect;
                assert!(
                    SURFACES.iter().any(|s| rect(
                        s.rect.x - 1.,
                        s.rect.y - 1.,
                        s.rect.w + 2.,
                        s.rect.h + 2.
                    )
                    .contains(x, y))
                        || rect(f.x - reach, f.y - reach, f.w + 2. * reach, f.h + 2. * reach)
                            .contains(x, y),
                    "light changed a pixel beyond the glass and its shadow at {x},{y}"
                );
            }
        }
        assert!(
            changed > 500,
            "movable shared source must change reflected highlights"
        );
        assert!(
            per_surface.iter().all(|n| *n > 10),
            "each widget must use shared lighting: {per_surface:?}"
        );
        state.lock().unwrap().material = optical_material::OpticalMaterial {
            absorption: [0.; 3],
            ..Default::default()
        };
        let zero = render(&mut app, &mut exporter, scale);
        assert_ne!(reference.rgba, zero.rgba);
        state.lock().unwrap().opaque = true;
        let opaque = render(&mut app, &mut exporter, scale);
        state.lock().unwrap().material = optical_material::OpticalMaterial::acrylic();
        state.lock().unwrap().material.light.direction = [-1., 1., 1.];
        let opaque_other = render(&mut app, &mut exporter, scale);
        assert_eq!(
            opaque.rgba, opaque_other.rgba,
            "opaque fallback must not depend on transport or lighting"
        );
        for (name, image) in [
            ("glass", reference),
            ("acrylic", acrylic),
            ("moved-light", moved_light),
            ("zero-absorption", zero),
            ("opaque", opaque),
        ] {
            std::fs::write(
                out.join(format!("settings-{name}-{scale}x.png")),
                rndr::encode_png(&image).unwrap(),
            )
            .unwrap();
        }
        {
            let mut s = state.lock().unwrap();
            s.opaque = false;
            s.material = Default::default();
        }
    }
}
