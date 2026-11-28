//! Finite 3D solid / fixed-camera projection. See PRISM.md.
use super::solid::{self, Solid, P};
use super::{
    line,
    math::{self, End},
    text, Experiment, Lab,
};
use rndr::{wgpu, EffectContext, GpuEffect, GpuEffects};
use rndr_core::*;
use rndr_paint::{Canvas, FillRule, Path, Stroke};
use std::collections::HashMap;
#[path = "prism_gpu.rs"]
mod gpu;
#[cfg(test)]
use super::math::V;
const SAMPLES: usize = 131;
#[cfg(test)]
const HALF: f64 = 3.0;
#[cfg(test)]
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
#[cfg(test)]
fn signature(t: &math::Trace) -> (Option<usize>, Option<usize>, End) {
    (t.entry.map(|h| h.face), t.exit.map(|h| h.face), t.end)
}
#[cfg(test)]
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
#[cfg(test)]
fn legacy_samples(lab: &Lab) -> Vec<[f32; 4]> {
    let poly = math::shape(lab.slab, lab.angle);
    let mut data = Vec::with_capacity(SAMPLES * 6);
    for (i, rgb) in weights().iter().enumerate() {
        let n = math::ior(420.0 + i as f64 * 2.0, lab.dispersion, lab.matched);
        bundle(&poly, n, *rgb, 0.0, 1.0, 0, &mut data);
    }
    data
}

// The aperture is a finite 6 x 6 square. Partition cells at optical face
// transitions; all four corners and center must share a face sequence. Within
// one sequence planar Snell maps parallel rays affinely, not by a screen warp.
fn cell(s: &Solid, n: f64, rgb: [f32; 3], r: [f64; 4], depth: u32, data: &mut Vec<[f32; 4]>) {
    let [y0, y1, z0, z1] = r;
    let origins = [
        solid::source(y0, z0),
        solid::source(y1, z0),
        solid::source(y1, z1),
        solid::source(y0, z1),
    ];
    let traces = origins.map(|o| solid::trace(s, o, solid::D, n));
    let mid = solid::trace(
        s,
        solid::source((y0 + y1) * 0.5, (z0 + z1) * 0.5),
        solid::D,
        n,
    );
    if traces.iter().any(|t| t.signature() != mid.signature()) {
        if depth < 9 {
            let y = (y0 + y1) * 0.5;
            let z = (z0 + z1) * 0.5;
            for r in [
                [y0, y, z0, z],
                [y, y1, z0, z],
                [y0, y, z, z1],
                [y, y1, z, z1],
            ] {
                cell(s, n, rgb, r, depth + 1, data);
            }
        }
        return; // only unresolved transition cells omitted; never bridge faces
    }
    let entry = std::array::from_fn(|i| traces[i].entry.map_or(origins[i], |h| h.point));
    let exit = std::array::from_fn(|i| traces[i].exit.map_or(entry[i], |h| h.point));
    let screen = std::array::from_fn(|i| traces[i].screen.unwrap_or(exit[i]));
    let section = |points: [P; 4], data: &mut Vec<[f32; 4]>| {
        let q = points.map(|p| p.project().xy());
        data.push([q[0][0], q[0][1], q[1][0], q[1][1]]);
        data.push([q[3][0], q[3][1], q[2][0], q[2][1]]);
    };
    section(origins, data);
    section(entry, data);
    section(exit, data);
    section(screen, data);
    data.push([
        rgb[0],
        rgb[1],
        rgb[2],
        ((y1 - y0) * (z1 - z0) / 36.0) as f32,
    ]);
    data.push([
        mid.power[1] as f32,
        if mid.screen.is_some() {
            mid.power[2] as f32
        } else {
            0.0
        },
        (screen[1] - screen[0])
            .cross(screen[3] - screen[0])
            .dot((screen[1] - screen[0]).cross(screen[3] - screen[0]))
            .sqrt() as f32,
        ((y1 - y0) * (z1 - z0)) as f32,
    ]);
}
fn samples(lab: &Lab) -> Vec<[f32; 4]> {
    let s = Solid::new(lab.angle, lab.pitch, lab.slab);
    let mut data = Vec::new();
    for (i, rgb) in weights().iter().enumerate() {
        cell(
            &s,
            math::ior(420.0 + i as f64 * 2.0, lab.dispersion, lab.matched),
            *rgb,
            [-3.0, 3.0, -3.0, 3.0],
            0,
            &mut data,
        );
    }
    data
}
// Pack bundles in both texture dimensions: a face-transition aperture can
// have many more cells than the default 131, exceeding a single texture column.
fn texture_grid(cells: usize, limit: u32) -> (u32, u32) {
    let columns = ((cells as f64 / 10.0).sqrt().ceil() as u32)
        .max(1)
        .min(limit / 10);
    let rows = (cells as u32).div_ceil(columns);
    assert!(
        rows <= limit,
        "finite beam partition exceeds GPU texture capacity"
    );
    (columns, rows)
}
pub fn paint(c: &mut Canvas, w: &World, lab: &Lab) {
    let s = Solid::new(lab.angle, lab.pitch, lab.slab);
    let polygon =
        |pts: &[P]| Path::polygon(&pts.iter().map(|p| p.project().xy()).collect::<Vec<_>>());
    // The receiver is the actual x=900 finite plane, not a painted stripe.
    let screen = solid::screen_corners();
    c.fill_stroke(
        polygon(&screen),
        Color::rgb(0.14, 0.15, 0.16),
        FillRule::NonZero,
        Color::rgb(0.34, 0.36, 0.37),
        Stroke::solid(1.0),
    );
    // Camera direction is the null space of the fixed parallel projection.
    let view = P(0.88, 0.0, -0.45).cross(P(-0.13, 0.86, -0.36)) * -1.0;
    let mut faces: Vec<_> = s
        .faces
        .iter()
        .filter(|f| f.normal.dot(view) > 0.0)
        .collect();
    faces.sort_by(|a, b| a.points[0].dot(view).total_cmp(&b.points[0].dot(view)));
    for f in faces {
        let shade = (0.5 + 0.5 * f.normal.dot(P(-0.3, -0.4, 0.866))).clamp(0.0, 1.0) as f32;
        c.fill_stroke(
            polygon(&f.points),
            Color::rgb(
                0.06 + 0.10 * shade,
                0.11 + 0.16 * shade,
                0.15 + 0.19 * shade,
            ),
            FillRule::NonZero,
            Color::rgb(0.40, 0.57, 0.63),
            Stroke::solid(1.0),
        );
    }
    // Finite source housing and aperture, all in the same world coordinates.
    for face in [
        [
            P(65.0, 260.0, -16.0),
            P(110.0, 260.0, -16.0),
            P(110.0, 300.0, -16.0),
            P(65.0, 300.0, -16.0),
        ],
        [
            P(65.0, 260.0, -16.0),
            P(110.0, 260.0, -16.0),
            P(110.0, 260.0, 16.0),
            P(65.0, 260.0, 16.0),
        ],
        [
            P(65.0, 260.0, -16.0),
            P(65.0, 300.0, -16.0),
            P(65.0, 300.0, 16.0),
            P(65.0, 260.0, 16.0),
        ],
    ] {
        c.fill_stroke(
            polygon(&face),
            Color::rgb(0.14, 0.17, 0.19),
            FillRule::NonZero,
            Color::rgb(0.37, 0.42, 0.45),
            Stroke::solid(1.0),
        );
    }
    let aperture = [
        solid::source(-3.0, -3.0),
        solid::source(3.0, -3.0),
        solid::source(3.0, 3.0),
        solid::source(-3.0, 3.0),
    ];
    c.fill(
        polygon(&aperture),
        Color::rgb(0.82, 0.85, 0.87),
        FillRule::NonZero,
    );
    for (a, b) in [
        (P(900.0, 240.0, -140.0), P(900.0, 290.0, -140.0)),
        (P(900.0, 240.0, -140.0), P(900.0, 240.0, -90.0)),
    ] {
        line(c, a.project(), b.project(), Color::rgb(0.5, 0.55, 0.6), 1.0);
    }
    text(c, w, 105.0, 350.0, 13.0, "FINITE WHITE INPUT");
    text(c, w, 330.0, 460.0, 13.0, "SOLID GLASS / 140 depth");
    text(c, w, 800.0, 105.0, 13.0, "SCREEN / u=y-280, v=z");
    let mut tir = 0;
    for nm in [420.0, 550.0, 680.0] {
        let t = solid::trace(
            &s,
            solid::source(0.0, 0.0),
            solid::D,
            math::ior(nm, lab.dispersion, lab.matched),
        );
        tir += usize::from(t.end == End::TotalInternalReflection);
        if lab.debug {
            for h in [t.entry, t.exit].into_iter().flatten() {
                line(
                    c,
                    (h.point - h.normal * 24.0).project(),
                    (h.point + h.normal * 24.0).project(),
                    Color::rgb(0.2, 0.85, 0.68),
                    1.0,
                );
            }
        }
        if nm == 550.0 {
            text(
                c,
                w,
                30.0,
                610.0,
                14.0,
                match t.screen {
                    Some(p) => format!(
                        "550 nm screen local: u={:+.3}, v={:+.3}  |  faces {:?} → {:?}",
                        p.1 - 280.0,
                        p.2,
                        t.entry.map(|h| h.face),
                        t.exit.map(|h| h.face)
                    ),
                    None => format!("550 nm: {:?}, no received ray", t.end),
                },
            );
        }
    }
    text(
        c,
        w,
        30.0,
        580.0,
        14.0,
        "Fixed camera / light / screen · 6 × 6 aperture · 131 wavelengths · linear-light sum",
    );
    text(
        c,
        w,
        30.0,
        650.0,
        16.0,
        format!(
            "{} | dispersion {} | yaw {:+.1}° / pitch {:+.1}°",
            if lab.slab { "SLAB" } else { "FINITE PRISM" },
            if lab.dispersion {
                "ON"
            } else {
                "OFF — bent white"
            },
            lab.angle.to_degrees(),
            lab.pitch.to_degrees()
        ),
    );
    text(c,w,30.0,690.0,13.0,format!("N normals · I index match · S slab · {tir}/3 TIR probes stopped · haze illustrative; receiver geometrically traced"));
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
    // Four local effect parameters; slab uses the disjoint pitch+4 range
    // (pitch is bounded to ±0.9), leaving core EffectSlot unchanged.
    let data = [
        lab.angle as f32,
        u8::from(lab.dispersion) as f32,
        u8::from(lab.matched) as f32,
        lab.pitch as f32 + if lab.slab { 4.0 } else { 0.0 },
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
            slab: site.data[3] > 2.0,
            pitch: if site.data[3] > 2.0 {
                site.data[3] - 4.0
            } else {
                site.data[3]
            } as f64,
            ..Lab::default()
        };
        let mut data = samples(&lab);
        let count = data.len() / 10;
        let (columns, rows) = texture_grid(count, cx.device.limits().max_texture_dimension_2d);
        data.resize((columns * rows * 10) as usize, [0.0; 4]);
        let screen = solid::screen_corners().map(|p| p.project());
        let values = [
            site.rect[0],
            site.rect[1],
            site.rect[2],
            site.rect[3],
            site.size[0] as f32,
            site.size[1] as f32,
            site.scale,
            u8::from(site.format.is_srgb()) as f32,
            screen[0].0 as f32,
            screen[0].1 as f32,
            screen[1].0 as f32,
            screen[1].1 as f32,
            screen[3].0 as f32,
            screen[3].1 as f32,
            screen[2].0 as f32,
            screen[2].1 as f32,
            count as f32,
            columns as f32,
            0.0,
            0.0,
        ];
        let uniform = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prism uniform"),
            size: 80,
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
                width: columns * 10,
                height: rows,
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
                bytes_per_row: Some(columns * 160),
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
            eprintln!("prism cpu_encode_us={} target={}x{} scale={} format={:?} angle_deg={:.3} pitch_deg={:.3} dispersion={} bundles={}",started.elapsed().as_micros(),site.size[0],site.size[1],site.scale,site.format,lab.angle.to_degrees(),lab.pitch.to_degrees(),lab.dispersion,count);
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
        let data = legacy_samples(&Lab {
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
            let data = legacy_samples(&lab);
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
        assert_ne!(samples(lab)[6], samples(&Lab::default())[6]);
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

    #[test]
    fn solid_cells_overlap_and_pitch_drag() {
        let off = Lab {
            dispersion: false,
            ..Lab::default()
        };
        let data = samples(&off);
        assert_eq!(data.len(), SAMPLES * 10);
        for row in data.chunks_exact(10) {
            assert_eq!(&row[..8], &data[..8]);
            assert_eq!(row[9], data[9]);
        }
        for pitch in [0.0, 15_f64.to_radians(), -0.4, 0.7] {
            let data = samples(&Lab {
                pitch,
                ..Lab::default()
            });
            assert!(!data.is_empty());
            for row in data.chunks_exact(10) {
                assert!(row.iter().flatten().all(|v| v.is_finite()));
                assert!((0.0..=row[9][0]).contains(&row[9][1]));
            }
        }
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
        input.pointer.position = [420.0, 430.0];
        app.world_mut().insert_resource(input);
        super::super::navigate(app.world_mut());
        assert!((app.world().resource::<Lab>().unwrap().pitch - 130.0 / 300.0).abs() < 1e-7);
    }
    #[test]
    fn transition_texture_packing_keeps_all_bundles() {
        for cells in [131, 2663, 131_000, 400_000] {
            let (c, r) = texture_grid(cells, 8192);
            assert!(c * 10 <= 8192 && r <= 8192);
            for i in 0..cells as u32 {
                let x = (i % c) * 10;
                let y = i / c;
                assert!(x + 9 < c * 10 && y < r);
                assert_eq!(y * c + x / 10, i);
            }
        }
    }
    #[test]
    fn finite_aperture_transition_coverage_and_receiver_jacobian() {
        for (yaw, pitch) in [
            (0.0, 0.0),
            (0.0, 0.261799),
            (-0.7, -0.9),
            (0.4, 0.5),
            (-0.4, -0.7),
        ] {
            let s = Solid::new(yaw, pitch, false);
            let mut data = Vec::new();
            cell(&s, 1.62, [1.0; 3], [-3.0, 3.0, -3.0, 3.0], 0, &mut data);
            let coverage: f32 = data.chunks_exact(10).map(|r| r[8][3]).sum();
            assert!(
                (0.97..=1.00001).contains(&coverage),
                "coverage={coverage} yaw={yaw} pitch={pitch}"
            );
            for row in data.chunks_exact(10) {
                assert!(row[9][2] >= 0.0 && row[9][3] > 0.0);
                if row[9][1] > 0.0 {
                    assert!(row[9][2] > 0.0);
                }
            }
        }
    }
    #[test]
    #[ignore = "requires real GPU; saves eight deterministic review exports"]
    fn gpu_solid_receiver_at_1x_2x() {
        use super::super::{build, navigate, H, W};
        let mut app = App::new();
        build(&mut app);
        app.world_mut().insert_resource(Viewport::new(W, H));
        let mut exporter = rndr::Exporter::new().unwrap();
        let evidence =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evidence/prism-solid");
        std::fs::create_dir_all(&evidence).unwrap();
        let pixel = |im: &rndr::RgbaImage, p: V, scale: u32| -> [u8; 3] {
            let x = (p.0 * scale as f64).round() as u32;
            let y = (p.1 * scale as f64).round() as u32;
            let i = ((y * im.width + x) * 4) as usize;
            im.rgba[i..i + 3].try_into().unwrap()
        };
        for scale in [1, 2] {
            for (name, pitch, dispersion) in [
                ("default", 0.0, true),
                ("tilted", 15_f64.to_radians(), true),
                ("off", 0.0, false),
                ("off-tilted", 15_f64.to_radians(), false),
            ] {
                *app.world_mut().resource_mut::<Lab>().unwrap() = Lab {
                    pitch,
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
                let white = pixel(&image, P(200.0, 280.0, 0.0).project(), scale);
                assert!(white.into_iter().min().unwrap() > 210, "input {white:?}");
                assert!(
                    white.into_iter().max().unwrap() - white.into_iter().min().unwrap() < 4,
                    "input neutral {white:?}"
                );
                let s = Solid::new(0.0, pitch, false);
                let spot = |nm: f64| {
                    solid::trace(
                        &s,
                        solid::source(0.0, 0.0),
                        solid::D,
                        math::ior(nm, dispersion, false),
                    )
                    .screen
                    .unwrap()
                };
                let r = spot(620.0);
                let b = spot(450.0);
                let red = pixel(&image, r.project(), scale);
                let blue = pixel(&image, b.project(), scale);
                println!("{name} {scale}x white={white:?} red={red:?} blue={blue:?} red_uv=({:.6},{:.6}) blue_uv=({:.6},{:.6})",r.1-280.0,r.2,b.1-280.0,b.2);
                if dispersion {
                    assert!(red[0] > red[2] + 20, "red {red:?}");
                    assert!(blue[2] > blue[0] + 20, "blue {blue:?}");
                } else {
                    assert_eq!(red, blue);
                    assert!(red.into_iter().min().unwrap() > 240, "off white {red:?}");
                }
            }
        }
    }
}
