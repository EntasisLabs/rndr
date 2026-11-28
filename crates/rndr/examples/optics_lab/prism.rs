//! Finite collimated beam through the existing polygon tracer. See PRISM.md.
use super::{
    line,
    math::{self, End, V},
    text, Experiment, Lab,
};
use rndr::{wgpu, EffectContext, GpuEffect, GpuEffects};
use rndr_core::*;
use rndr_paint::{Canvas, FillRule, Path, Stroke};
use std::collections::HashMap;
#[path = "prism_gpu.rs"]
mod gpu;
const SAMPLES: usize = 131;
const HALF: f64 = 3.0;
const SCREEN: f64 = 900.0;

// Positive display sensitivity basis, NOT CIE colorimetry. Equal-energy 420–680
// nm is calibrated to neutral linear RGB by the discrete integral of each basis.
fn basis(nm: f64) -> [f64; 3] {
    [(610.0, 38.0), (545.0, 32.0), (450.0, 25.0)]
        .map(|(center, sigma)| (-0.5 * ((nm - center) / sigma).powi(2)).exp())
}
fn weights() -> Vec<[f32; 3]> {
    let raw: Vec<_> = (0..SAMPLES)
        .map(|i| basis(420.0 + 2.0 * i as f64))
        .collect();
    let total: [f64; 3] = std::array::from_fn(|c| raw.iter().map(|v| v[c]).sum());
    raw.iter()
        .map(|v| std::array::from_fn(|c| (v[c] / total[c]) as f32))
        .collect()
}
// Piecewise planar bundles. Split the finite aperture at face/TIR transitions,
// so dragging past a vertex never interpolates through a fictitious glass face.
fn signature(t: &math::Trace) -> (Option<usize>, Option<usize>, End) {
    (t.entry.map(|h| h.face), t.exit.map(|h| h.face), t.end)
}
fn bundle(
    poly: &[V],
    n: f64,
    rgb: [f32; 3],
    lo: f64,
    hi: f64,
    depth: u32,
    data: &mut Vec<[f32; 4]>,
) {
    let source = |u: f64| V(110.0, 280.0 - HALF + 2.0 * HALF * u);
    let tr = |u: f64| math::trace(source(u), V(1.0, 0.0), poly, n);
    // The limit on either side of a shared vertex is the physically relevant
    // face, not whichever equally distant face wins a roundoff tie.
    let epsilon = (hi - lo) * 1e-6;
    let traces = [tr(lo + epsilon), tr(hi - epsilon)];
    let mid = tr((lo + hi) * 0.5);
    if signature(&traces[0]) != signature(&traces[1]) || signature(&traces[0]) != signature(&mid) {
        if depth < 18 {
            bundle(poly, n, rgb, lo, (lo + hi) * 0.5, depth + 1, data);
            bundle(poly, n, rgb, (lo + hi) * 0.5, hi, depth + 1, data);
        }
        // At most 6/2^18 pt of aperture per unresolved vertex is omitted.
        return;
    }
    let pair = |p: [V; 2]| [p[0].0 as f32, p[0].1 as f32, p[1].0 as f32, p[1].1 as f32];
    let origins = [source(lo + epsilon), source(hi - epsilon)];
    let mut sections = [pair(origins); 4];
    let mut power = [1.0, 0.0, 0.0, lo as f32];
    if let (Some(a), Some(b)) = (traces[0].entry, traces[1].entry) {
        sections[1] = pair([a.point, b.point]);
        if let (Some(x), Some(y)) = (traces[0].exit, traces[1].exit) {
            sections[2] = pair([x.point, y.point]);
            let inside = (x.point - a.point).unit().unwrap();
            power[1] = math::interface(V(1.0, 0.0), a.normal, 1.0, n)
                .unwrap()
                .transmittance as f32;
            if let (Some(d), Some(e)) = (traces[0].outgoing, traces[1].outgoing) {
                if d.0 > 0.0 && e.0 > 0.0 && x.point.0 < SCREEN && y.point.0 < SCREEN {
                    sections[3] = pair([
                        x.point + d * ((SCREEN - x.point.0) / d.0),
                        y.point + e * ((SCREEN - y.point.0) / e.0),
                    ]);
                    power[2] = power[1]
                        * math::interface(inside, x.normal * -1.0, n, 1.0)
                            .unwrap()
                            .transmittance as f32;
                }
            }
        }
    } else {
        sections[1] = pair([V(SCREEN, origins[0].1), V(SCREEN, origins[1].1)]);
        sections[2] = sections[1];
        sections[3] = sections[1];
        power[1] = 1.0;
        power[2] = 1.0;
    }
    data.extend(sections);
    data.push([rgb[0], rgb[1], rgb[2], hi as f32]);
    data.push(power);
}
fn samples(lab: &Lab) -> Vec<[f32; 4]> {
    let poly = math::shape(lab.slab, lab.angle);
    let mut data = Vec::with_capacity(SAMPLES * 6);
    for (i, rgb) in weights().iter().enumerate() {
        let n = math::ior(420.0 + i as f64 * 2.0, lab.dispersion, lab.matched);
        bundle(&poly, n, *rgb, 0.0, 1.0, 0, &mut data);
    }
    data
}

pub fn paint(c: &mut Canvas, w: &World, lab: &Lab) {
    let poly = math::shape(lab.slab, lab.angle);
    // Offset back silhouette is a visual extrusion only. Optical boundary is
    // always the front triangle, including during rotation.
    let depth = V(23.0, -18.0);
    let polygon = |pts: &[V]| Path::polygon(&pts.iter().map(|v| v.xy()).collect::<Vec<_>>());
    let back: Vec<_> = poly.iter().map(|p| *p + depth).collect();
    c.fill(
        polygon(&back),
        Color::rgb(0.09, 0.16, 0.20),
        FillRule::NonZero,
    );
    for i in 0..poly.len() {
        let j = (i + 1) % poly.len();
        c.fill_stroke(
            polygon(&[poly[i], back[i], back[j], poly[j]]),
            if i == 0 {
                Color::rgb(0.18, 0.29, 0.34)
            } else {
                Color::rgb(0.07, 0.13, 0.17)
            },
            FillRule::NonZero,
            Color::rgb(0.28, 0.40, 0.44),
            Stroke::solid(0.8),
        );
    }
    c.fill_stroke(
        polygon(&poly),
        Color::rgb(0.085, 0.14, 0.18),
        FillRule::NonZero,
        Color::rgb(0.49, 0.65, 0.70),
        Stroke::solid(1.2),
    );
    // Fine bevel, rather than an emissive/glowing outline.
    let center = V(420.0, 280.0);
    let inset: Vec<_> = poly
        .iter()
        .map(|p| center + (*p - center) * 0.975)
        .collect();
    c.stroke(
        polygon(&inset),
        Color::rgba(0.56, 0.73, 0.78, 0.25),
        Stroke::solid(0.7),
    );
    c.fill_stroke(
        Path::round_rect(
            Rect {
                x: 50.0,
                y: 256.0,
                w: 60.0,
                h: 48.0,
            },
            7.0,
        ),
        Color::rgb(0.14, 0.17, 0.19),
        FillRule::NonZero,
        Color::rgb(0.37, 0.42, 0.45),
        Stroke::solid(1.0),
    );
    line(
        c,
        V(109.0, 269.0),
        V(109.0, 291.0),
        Color::rgb(0.82, 0.85, 0.87),
        2.0,
    );
    // A side-view matte receiver: x=900 is the actual optical plane; thickness
    // to the right merely exposes the light footprint to the viewer.
    c.fill_stroke(
        Path::polygon(&[
            [900.0, 130.0],
            [938.0, 145.0],
            [938.0, 650.0],
            [900.0, 650.0],
        ]),
        Color::rgb(0.14, 0.15, 0.16),
        FillRule::NonZero,
        Color::rgb(0.34, 0.36, 0.37),
        Stroke::solid(1.0),
    );
    text(c, w, 48.0, 320.0, 13.0, "COLLIMATED WHITE");
    text(c, w, 350.0, 440.0, 13.0, "GLASS / optical cross-section");
    text(c, w, 865.0, 102.0, 13.0, "MATTE SCREEN");
    text(
        c,
        w,
        40.0,
        580.0,
        14.0,
        "Air paths: illustrative haze · Screen: received light",
    );
    text(
        c,
        w,
        40.0,
        605.0,
        13.0,
        "Finite 6 pt aperture · 131 wavelengths · linear-light spectral sum",
    );
    let mut tir = 0;
    for nm in [420.0, 550.0, 680.0] {
        let t = math::trace(
            V(110.0, 280.0),
            V(1.0, 0.0),
            &poly,
            math::ior(nm, lab.dispersion, lab.matched),
        );
        tir += usize::from(t.end == End::TotalInternalReflection);
        if lab.debug {
            if let (Some(a), Some(b)) = (t.entry, t.exit) {
                for h in [a, b] {
                    line(
                        c,
                        h.point - h.normal * 24.0,
                        h.point + h.normal * 24.0,
                        Color::rgb(0.2, 0.85, 0.68),
                        1.0,
                    );
                }
                line(c, a.point, b.point, Color::rgba(1.0, 1.0, 1.0, 0.6), 0.7);
                if let Some(d) = t.outgoing {
                    line(
                        c,
                        b.point,
                        b.point + d * 450.0,
                        Color::rgba(1.0, 1.0, 1.0, 0.5),
                        0.7,
                    );
                }
            }
        }
    }
    text(
        c,
        w,
        30.0,
        670.0,
        16.0,
        format!(
            "{}  |  dispersion {}  |  {}  |  rotation {:+.1}°",
            if lab.slab { "PARALLEL SLAB" } else { "PRISM" },
            if lab.dispersion {
                "ON"
            } else {
                "OFF — glass still bends"
            },
            if lab.matched {
                "n=1.000 matched"
            } else {
                "Cauchy flint-like glass"
            },
            lab.angle.to_degrees()
        ),
    );
    text(c,w,30.0,700.0,13.0,format!("N ray/normal overlay {} · {tir}/3 probe wavelengths TIR (terminated) · extrusion is illustrative, not a 3D optical solve",if lab.debug {"ON"} else {"OFF"}));
}

struct Slot(Entity);
pub fn install(world: &mut World, root: Entity) {
    world
        .resource_mut::<GpuEffects>()
        .unwrap()
        .insert(5, Shader::default());
    let effect = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute::fill(0.0),
        EffectSlot::new(5).with_backdrop(),
    ));
    set_parent(world, effect, root);
    world.insert_resource(Slot(effect));
}
pub fn sync(world: &mut World) {
    let lab = world.resource::<Lab>().unwrap();
    let active = lab.experiment == Experiment::Prism;
    let data = [
        lab.angle as f32,
        u8::from(lab.dispersion) as f32,
        u8::from(lab.matched) as f32,
        u8::from(lab.slab) as f32,
    ];
    let entity = world.resource::<Slot>().unwrap().0;
    if active {
        world.remove::<Hidden>(entity);
        world.insert(entity, EffectSlot::new(5).with_backdrop().with_data(data));
    } else {
        world.insert(entity, Hidden);
    }
}
#[derive(Default)]
struct Shader {
    pipes: HashMap<(wgpu::TextureFormat, u32), (wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
}
impl GpuEffect for Shader {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let started = std::time::Instant::now();
        let site = cx.site;
        let Some(back) = cx.backdrop().cloned() else {
            return;
        };
        let (pipe, layout) = self
            .pipes
            .entry((site.format, site.samples))
            .or_insert_with(|| gpu::pipeline(cx.device, site.format, site.samples))
            .clone();
        let lab = Lab {
            angle: site.data[0] as f64,
            dispersion: site.data[1] > 0.5,
            matched: site.data[2] > 0.5,
            slab: site.data[3] > 0.5,
            ..Lab::default()
        };
        let data = samples(&lab);
        let values = [
            site.rect[0],
            site.rect[1],
            site.rect[2],
            site.rect[3],
            site.size[0] as f32,
            site.size[1] as f32,
            site.scale,
            u8::from(site.format.is_srgb()) as f32,
        ];
        let uniform = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prism uniform"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cx.write_buffer(
            &uniform,
            0,
            &values
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let texture = cx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("CPU traced spectral sections"),
            size: wgpu::Extent3d {
                width: 6,
                height: (data.len() / 6) as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<_> = data
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        cx.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(96),
                rows_per_image: None,
            },
            texture.size(),
        );
        let view = texture.create_view(&Default::default());
        let bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("prism bind"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&back),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        let mut pass = cx.begin_pass();
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..4, 0..1);
        drop(pass);
        if std::env::var_os("RNDR_PRISM_PROBE").is_some() {
            eprintln!("prism cpu_encode_us={} target={}x{} scale={} format={:?} angle_deg={:.3} dispersion={} bundles={}",started.elapsed().as_micros(),site.size[0],site.size[1],site.scale,site.format,lab.angle.to_degrees(),lab.dispersion,data.len()/6);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neutral_white_integral_and_nondispersive_overlap() {
        let sum: [f32; 3] = std::array::from_fn(|c| weights().iter().map(|v| v[c]).sum());
        for value in sum {
            assert!((value - 1.0).abs() < 2e-6);
        }
        let data = samples(&Lab {
            dispersion: false,
            ..Lab::default()
        });
        for row in data.chunks_exact(6) {
            assert_eq!(&row[..4], &data[..4]);
            assert_eq!(row[5], data[5]);
        }
        let outgoing = data[3];
        assert!(
            outgoing[1] > 400.0,
            "no dispersion must still bend glass light"
        );
    }
    #[test]
    fn prism_deviation_matches_scalar_reference_and_receiver_order() {
        let incidence = (110.0_f64 / 260.0).atan();
        let apex = 2.0 * incidence;
        let poly = math::shape(false, 0.0);
        let mut previous = f64::INFINITY;
        for nm in (420..=680).step_by(2) {
            let n = math::ior(nm as f64, true, false);
            let inner = (incidence.sin() / n).asin();
            let emergence = (n * (apex - inner).sin()).asin();
            let expected = incidence + emergence - apex;
            let t = math::trace(V(110.0, 280.0), V(1.0, 0.0), &poly, n);
            let d = t.outgoing.unwrap();
            let actual = d.1.atan2(d.0);
            assert!((actual - expected).abs() < 1e-12);
            let hit = t.exit.unwrap().point;
            let y = hit.1 + (SCREEN - hit.0) * d.1 / d.0;
            assert!(y < previous, "violet bends farther than red");
            previous = y;
            if [420, 550, 680].contains(&nm) {
                println!(
                    "lambda={nm} n={n:.9} deviation_deg={:.9} screen_y={y:.6}",
                    actual.to_degrees()
                );
            }
        }
    }
    #[test]
    fn bundles_remain_finite_at_vertices_tir_and_escape() {
        let mut split = false;
        let mut tir = false;
        for step in -70..=70 {
            let lab = Lab {
                angle: step as f64 / 100.0,
                ..Lab::default()
            };
            let data = samples(&lab);
            split |= data.len() > SAMPLES * 6;
            for row in data.chunks_exact(6) {
                assert!(row.iter().flatten().all(|v| v.is_finite()));
                assert!((0.0..=1.0).contains(&row[5][1]));
                assert!((0.0..=row[5][1]).contains(&row[5][2]));
                if row[5][2] > 0.0 {
                    assert!((row[3][0] - 900.0).abs() < 1e-4);
                }
            }
            for nm in [420.0, 550.0, 680.0] {
                let t = math::trace(
                    V(110.0, 280.0),
                    V(1.0, 0.0),
                    &math::shape(false, lab.angle),
                    math::ior(nm, true, false),
                );
                tir |= t.end == End::TotalInternalReflection;
                if t.end == End::TotalInternalReflection {
                    assert!(t.outgoing.is_none());
                }
            }
        }
        let diamond = [
            V(420.0, 200.0),
            V(500.0, 280.0),
            V(420.0, 360.0),
            V(340.0, 280.0),
        ];
        let mut vertex_data = Vec::new();
        bundle(&diamond, 1.5, [1.0; 3], 0.0, 1.0, 0, &mut vertex_data);
        split |= vertex_data.len() > 6;
        assert!(
            split,
            "vertex fixture exercises finite-beam face partitions"
        );
        let covered: f32 = vertex_data.chunks_exact(6).map(|r| r[4][3] - r[5][3]).sum();
        assert!(
            (covered - 1.0).abs() < 1e-4,
            "partition preserves finite source energy"
        );
        assert!(tir);
    }
    #[test]
    fn prism_drag_controls_and_tab_visibility() {
        let mut app = App::new();
        super::super::build(&mut app);
        let mut input = Input::default();
        input.pointer.pressed = true;
        input.pointer.down = true;
        input.pointer.button = PointerButton::Left;
        input.pointer.press_at = Some([420.0, 300.0]);
        input.pointer.position = [420.0, 300.0];
        app.world_mut().insert_resource(input.clone());
        super::super::navigate(app.world_mut());
        input.pointer.pressed = false;
        input.pointer.press_at = None;
        input.pointer.position = [480.0, 300.0];
        app.world_mut().insert_resource(input);
        super::super::navigate(app.world_mut());
        let lab = app.world().resource::<Lab>().unwrap();
        assert!((lab.angle - 60.0 / 420.0).abs() < 1e-7);
        assert_ne!(samples(lab)[3], samples(&Lab::default())[3]);
        for key in ['d', '2', '3', '4', '1'] {
            let mut input = Input::default();
            input
                .keys
                .push(KeyEvent::character(key, Modifiers::default()));
            app.world_mut().insert_resource(input);
            super::super::navigate(app.world_mut());
            let e = app.world().resource::<Slot>().unwrap().0;
            assert_eq!(app.world().has::<Hidden>(e), !matches!(key, 'd' | '1'));
        }
        assert!(!app.world().resource::<Lab>().unwrap().dispersion);
    }
    /// Runs real Metal/export shaders. Also retains the six representative frames.
    #[test]
    #[ignore = "native GPU; run explicitly with --ignored --nocapture"]
    fn gpu_white_spectrum_and_overlap_at_1x_2x() {
        use super::super::{build, navigate, H, W};
        let mut app = App::new();
        build(&mut app);
        app.world_mut().insert_resource(Viewport::new(W, H));
        let mut exporter = rndr::Exporter::new().unwrap();
        let evidence =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/prism");
        std::fs::create_dir_all(&evidence).unwrap();
        let pixel = |im: &rndr::RgbaImage, x: u32, y: u32| -> [u8; 3] {
            let i = ((y * im.width + x) * 4) as usize;
            im.rgba[i..i + 3].try_into().unwrap()
        };
        for scale in [1, 2] {
            for (name, angle, dispersion) in [
                ("default", 0.0, true),
                ("angle", 8_f64.to_radians(), true),
                ("off", 0.0, false),
            ] {
                *app.world_mut().resource_mut::<Lab>().unwrap() = Lab {
                    angle,
                    dispersion,
                    ..Lab::default()
                };
                navigate(app.world_mut());
                let frame = rndr_paint::frame(&mut app);
                let image = exporter
                    .render_frame(
                        Some(app.world()),
                        &frame,
                        W as u32 * scale,
                        H as u32 * scale,
                        scale as f32,
                    )
                    .unwrap();
                std::fs::write(
                    evidence.join(format!("{name}-{scale}x.png")),
                    rndr::encode_png(&image).unwrap(),
                )
                .unwrap();
                let white = pixel(&image, 200 * scale, 280 * scale);
                assert!(
                    white.into_iter().min().unwrap() > 210,
                    "white input {white:?}"
                );
                assert!(
                    white.into_iter().max().unwrap() - white.into_iter().min().unwrap() < 3,
                    "neutral white {white:?}"
                );
                // The footprint must agree with the CPU receiver intersection,
                // including when the prism is rotated or dispersion is off.
                let lab = app.world().resource::<Lab>().unwrap();
                let data = samples(lab);
                let y_for = |nm: usize| {
                    let d = data[(nm - 420) / 2 * 6 + 3];
                    (d[1] + d[3]) * 0.5
                };
                let red = pixel(&image, 916 * scale, (y_for(620) * scale as f32) as u32);
                let blue = pixel(&image, 916 * scale, (y_for(450) * scale as f32) as u32);
                if dispersion {
                    assert!(red[0] > red[2] + 20, "red ordered receiver {red:?}");
                    assert!(blue[2] > blue[0] + 20, "blue ordered receiver {blue:?}");
                } else {
                    assert_eq!(red, blue, "nondispersive receiver overlap");
                    assert!(
                        red.into_iter().min().unwrap() > 240,
                        "white receiver {red:?}"
                    );
                }
                println!("{name} scale={scale} white={white:?} red={red:?} blue={blue:?} red_y={:.3} blue_y={:.3}",y_for(620),y_for(450));
            }
        }
    }
}
