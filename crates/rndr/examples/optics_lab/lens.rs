//! Live pixel lens. No optical/public renderer API; existing effect capture only.
#[cfg(test)]
use super::math::{self, Bend, V};
use super::{text, Experiment, Lab};
use rndr::{wgpu, EffectContext, GpuEffect, GpuEffects};
use rndr_core::*;
use rndr_paint::{Canvas, CanvasPainter, FillRule, Path, SceneLayer, Stroke};
use std::collections::HashMap;
#[path = "lens_gpu.rs"]
mod gpu;

#[derive(Clone, Debug, PartialEq)]
pub struct Lens {
    pub center: [f32; 2],
    pub matched: bool,
    pub scroll: f32,
    revision: u32,
    drag: Option<([f32; 2], [f32; 2])>,
}
impl Default for Lens {
    fn default() -> Self {
        Self {
            center: [550.0, 390.0],
            matched: false,
            scroll: 0.0,
            revision: 0,
            drag: None,
        }
    }
}
impl Lens {
    pub fn key(&mut self, ch: char) {
        match ch {
            'i' => self.matched = !self.matched,
            'r' => *self = Self::default(),
            'c' => self.revision = self.revision.wrapping_add(1),
            'j' => self.scroll = (self.scroll + 60.0).min(1800.0),
            'k' => self.scroll = (self.scroll - 60.0).max(0.0),
            _ => {}
        }
    }
    pub fn release(&mut self) {
        self.drag = None;
    }
    pub fn pointer(&mut self, input: &Input) {
        if input.scroll[1].is_finite() {
            self.scroll = (self.scroll + input.scroll[1]).clamp(0.0, 1800.0);
        }
        if input.pointer.pressed && input.pointer.button == PointerButton::Left {
            if let Some(p) = input.pointer.press_at {
                if (p[0] - self.center[0]).hypot(p[1] - self.center[1]) <= 128.0 {
                    self.drag = Some((p, self.center));
                } else if (62.0..=100.0).contains(&p[1]) {
                    if (30.0..=230.0).contains(&p[0]) {
                        self.matched = !self.matched;
                    }
                    if (245.0..=365.0).contains(&p[0]) {
                        *self = Self::default();
                    }
                }
            }
        }
        if input.pointer.down || input.pointer.released {
            if let Some((p, c)) = self.drag {
                self.center = [
                    (c[0] + input.pointer.position[0] - p[0]).clamp(158.0, 942.0),
                    (c[1] + input.pointer.position[1] - p[1]).clamp(258.0, 522.0),
                ];
            }
        }
        if !input.pointer.down {
            self.release();
        }
    }
}
// Meridional reference shares the prior lab vector Snell implementation.
// r,z in mm. Entrance z=-3-12*(1-r²/32²)², flat exit z=0, backdrop z=30.
#[cfg(test)]
fn sample_radius(r: f64, index: f64) -> Option<f64> {
    if !r.is_finite() || r.abs() > 32.0 || !index.is_finite() || index <= 0.0 {
        return None;
    }
    if index == 1.0 {
        return Some(r);
    }
    let f = 1.0 - r * r / 1024.0;
    let top = -3.0 - 12.0 * f * f;
    let normal = V(48.0 * r / 1024.0 * f, -1.0);
    let Bend::Transmitted(d) = math::refract(V(0.0, 1.0), normal, 1.0, index) else {
        return None;
    };
    if d.1 <= 0.0 {
        return None;
    }
    let bottom = r + d.0 * (-top / d.1);
    if bottom.abs() > 32.0 {
        return None;
    }
    let Bend::Transmitted(out) = math::refract(d, V(0.0, -1.0), index, 1.0) else {
        return None;
    };
    if out.1 <= 0.0 {
        return None;
    }
    Some(bottom + out.0 * 30.0 / out.1)
}
pub fn paint(c: &mut Canvas, w: &World, lens: &Lens) {
    for (x, width, label) in [
        (
            30.0,
            200.0,
            if lens.matched {
                "I  Matched n=1.00"
            } else {
                "I  Glass n=1.50"
            },
        ),
        (245.0, 120.0, "R  Reset"),
    ] {
        c.fill(
            Path::polygon(&[[x, 62.0], [x + width, 62.0], [x + width, 100.0], [x, 100.0]]),
            Color::rgb(0.14, 0.28, 0.36),
            FillRule::NonZero,
        );
        text(c, w, x + 8.0, 70.0, 17.0, label);
    }
    text(
        c,
        w,
        390.0,
        70.0,
        16.0,
        "Drag lens · scroll / J K text · C change content",
    );
    c.push_layer(SceneLayer::scissor(Rect {
        x: 30.0,
        y: 130.0,
        w: 1040.0,
        h: 520.0,
    }));
    for y in 0..14 {
        for x in 0..26 {
            let shade = if (x + y) % 2 == 0 { 0.12 } else { 0.25 };
            let x = 30.0 + x as f32 * 40.0;
            let y = 130.0 + y as f32 * 40.0;
            c.fill(
                Path::polygon(&[[x, y], [x + 40.0, y], [x + 40.0, y + 40.0], [x, y + 40.0]]),
                Color::rgb(shade, shade + 0.04, shade + 0.07),
                FillRule::NonZero,
            );
        }
    }
    for row in 0..65 {
        let y = 145.0 + row as f32 * 36.0 - lens.scroll;
        if y > 95.0 && y < 650.0 {
            text(
                c,
                w,
                52.0,
                y,
                20.0,
                format!(
                    "{:02}   RNDR live text / revision {}   —   optics bends these actual pixels",
                    row, lens.revision
                ),
            );
        }
    }
    c.pop_layer();
    text(c,w,30.0,674.0,16.0,format!("Lens ({:.0}, {:.0}) pt   scroll {:.0} pt   0.25 mm/pt · radius 32 mm · sag 12 mm · plane gap 30 mm",lens.center[0],lens.center[1],lens.scroll));
    text(c,w,30.0,705.0,14.0,"Orthographic reciprocal rays · two Snell interfaces · black = no valid transmission · no blur or caustics");
}
pub struct Foreground;
impl CanvasPainter for Foreground {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let lab = w.resource::<Lab>().unwrap();
        if lab.experiment != Experiment::Lens {
            return;
        }
        let [x, y] = lab.lens.center;
        c.stroke(
            Path::ellipse([x, y], [128.0, 128.0]),
            Color::rgb(0.65, 0.86, 0.92),
            Stroke::solid(1.0),
        );
        c.fill(
            Path::polygon(&[
                [x - 117.0, y - 13.0],
                [x + 117.0, y - 13.0],
                [x + 117.0, y + 20.0],
                [x - 117.0, y + 20.0],
            ]),
            Color::rgb(0.025, 0.04, 0.065),
            FillRule::NonZero,
        );
        text(c, w, x - 109.0, y - 9.0, 18.0, "FOREGROUND / unwarped");
    }
}
pub struct Slot(pub Entity);
pub fn install(world: &mut World, root: Entity) {
    let effect = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute::fill(0.0),
        EffectSlot::new(3).with_backdrop(),
        Hidden,
    ));
    set_parent(world, effect, root);
    let foreground = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute::fill(0.0),
        rndr_core::SurfaceSlot { id: 2 },
    ));
    set_parent(world, foreground, effect);
    world.insert_resource(Slot(effect));
    let mut effects = GpuEffects::new();
    effects.insert(3, Shader::default());
    world.insert_resource(effects);
}
#[derive(Default)]
struct Shader {
    pipes: HashMap<(wgpu::TextureFormat, u32), (wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    frames: u64,
}
impl GpuEffect for Shader {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let started = std::time::Instant::now();
        let site = cx.site;
        let Some(back) = cx.backdrop().cloned() else {
            eprintln!("lens: no backdrop; no fabricated transmission");
            return;
        };
        let (pipe, layout) = self
            .pipes
            .entry((site.format, site.samples))
            .or_insert_with(|| gpu::pipeline(cx.device, site.format, site.samples))
            .clone();
        let values = [
            site.rect[0],
            site.rect[1],
            site.rect[2],
            site.rect[3],
            site.size[0] as f32,
            site.size[1] as f32,
            0.0,
            0.0,
            site.data[0],
            site.data[1],
            site.data[2],
            site.data[3],
            0.0,
            site.scale,
            0.0,
            0.0,
        ];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let uniform = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens-uniform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cx.write_buffer(&uniform, 0, &bytes);
        let bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens-bind"),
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
            ],
        });
        {
            let mut pass = cx.begin_pass();
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..4, 0..1);
        }
        self.frames += 1;
        if std::env::var_os("RNDR_LENS_PROBE").is_some() {
            eprintln!("lens frame={} captures=1 target={}x{} format={:?} bytes={} cpu_effect_encode_us={} scale={} center={:?} n={}",self.frames,site.size[0],site.size[1],site.format,site.size[0] as u64*site.size[1] as u64*4,started.elapsed().as_micros(),site.scale,&site.data[..2],site.data[2]);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centered_and_index_identity() {
        for n in [1.0, 1.3, 1.5, 2.0] {
            assert!(sample_radius(0.0, n).unwrap().abs() < 1e-12);
        }
        for i in -320..=320 {
            let r = i as f64 / 10.0;
            assert_eq!(sample_radius(r, 1.0), Some(r));
        }
    }
    #[test]
    fn bends_symmetrically_and_joins_rim() {
        for i in 1..320 {
            let r = i as f64 / 10.0;
            let s = sample_radius(r, 1.5).unwrap();
            assert!(s < r);
            assert!((s + sample_radius(-r, 1.5).unwrap()).abs() < 1e-12);
        }
        assert_eq!(sample_radius(32.0, 1.5), Some(32.0));
    }
    #[test]
    fn invalid_miss_and_no_transmission() {
        for (r, n) in [
            (33.0, 1.5),
            (f64::NAN, 1.5),
            (4.0, 0.0),
            (4.0, f64::INFINITY),
            (20.0, 0.1),
        ] {
            assert!(sample_radius(r, n).is_none(), "{r} {n}");
        }
    }
    #[test]
    fn stationary_scroll_and_change_settle() {
        let mut lens = Lens::default();
        let center = lens.center;
        lens.pointer(&Input {
            scroll: [0.0, 72.0],
            ..Default::default()
        });
        lens.key('c');
        assert_eq!(lens.center, center);
        assert_eq!(lens.scroll, 72.0);
        let saved = lens.clone();
        for _ in 0..5 {
            lens.pointer(&Input::default());
        }
        assert_eq!(lens, saved);
    }
    /// Explicit opt-in Metal/GPU check: compare shader samples with an independently
    /// rendered live RNDR backdrop and the shared CPU Snell reference, at 1x/2x.
    #[test]
    #[ignore = "requires a native GPU; run --ignored --nocapture"]
    fn gpu_samples_current_backdrop_and_preserves_foreground() {
        use super::super::{build, navigate, H, W};
        let mut app = App::new();
        build(&mut app);
        app.world_mut().insert_resource(Viewport::new(W, H));
        app.world_mut().resource_mut::<Lab>().unwrap().experiment = Experiment::Lens;
        let entity = app.world().resource::<Slot>().unwrap().0;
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
        fn pixel(image: &rndr::RgbaImage, x: u32, y: u32) -> &[u8] {
            let i = ((y * image.width + x) * 4) as usize;
            &image.rgba[i..i + 4]
        }
        for scale in [1, 2] {
            let mut previous = None;
            for scroll in [0.0, 72.0] {
                {
                    let lab = app.world_mut().resource_mut::<Lab>().unwrap();
                    lab.lens.scroll = scroll;
                    lab.lens.matched = true;
                }
                navigate(app.world_mut());
                app.world_mut().insert(entity, Hidden);
                let base = render(&mut app, &mut exporter, scale);
                navigate(app.world_mut());
                let matched = render(&mut app, &mut exporter, scale);
                app.world_mut().resource_mut::<Lab>().unwrap().lens.matched = false;
                navigate(app.world_mut());
                let glass = render(&mut app, &mut exporter, scale);
                let mut checked = 0;
                let mut changed = 0;
                for y in (265 * scale..515 * scale).step_by(3) {
                    for x in (425 * scale..675 * scale).step_by(3) {
                        let px = (x as f64 + 0.5) / scale as f64;
                        let py = (y as f64 + 0.5) / scale as f64;
                        let dx = px - 550.0;
                        let dy = py - 390.0;
                        let radius = dx.hypot(dy);
                        if radius > 124.0 || (376.0..412.0).contains(&py) {
                            continue;
                        }
                        assert_eq!(
                            pixel(&matched, x, y),
                            pixel(&base, x, y),
                            "index identity at {px},{py}"
                        );
                        let mapped = sample_radius(radius * 0.25, 1.5).unwrap() / 0.25;
                        let sx = 550.0 + dx * mapped / radius;
                        let sy = 390.0 + dy * mapped / radius;
                        let tx = sx * scale as f64;
                        let ty = sy * scale as f64;
                        // CPU f64 and shader f32 can straddle an integer texel
                        // boundary. Only within 0.001 texel admit the adjoining
                        // texel; never loosen the colour comparison globally.
                        let actual = pixel(&glass, x, y);
                        let xs = if (tx - tx.round()).abs() < 0.001 {
                            vec![tx.floor() as u32, tx.round() as u32, tx.round() as u32 - 1]
                        } else {
                            vec![tx.floor() as u32]
                        };
                        let ys = if (ty - ty.round()).abs() < 0.001 {
                            vec![ty.floor() as u32, ty.round() as u32, ty.round() as u32 - 1]
                        } else {
                            vec![ty.floor() as u32]
                        };
                        assert!(
                            xs.iter().any(|sx| ys.iter().any(|sy| actual
                                .iter()
                                .zip(pixel(&base, *sx, *sy))
                                .all(|(a, b)| a.abs_diff(*b) <= 2))),
                            "Snell pixel mismatch at {px},{py} mapping {tx},{ty}: {actual:?}"
                        );
                        checked += 1;
                        if pixel(&glass, x, y) != pixel(&base, x, y) {
                            changed += 1;
                        }
                    }
                }
                assert!(
                    checked > 1000 && changed > 100,
                    "must exercise real optical displacement"
                );
                // Opaque foreground is painted after capture. Its whole interior,
                // including antialiased text, must be byte-identical across IOR.
                for y in 378 * scale..408 * scale {
                    for x in 435 * scale..665 * scale {
                        assert_eq!(pixel(&glass, x, y), pixel(&matched, x, y));
                    }
                }
                if let Some(previous) = previous {
                    assert_ne!(glass, previous, "stationary lens must see scrolled content");
                }
                previous = Some(glass);
                eprintln!("scale={scale} scroll={scroll} checked={checked} displaced={changed}");
            }
        }
        // Unsupported no-transmission and backdrop misses must never sample a
        // clamped edge or invent a transmitted ray.
        app.world_mut().insert(
            entity,
            EffectSlot::new(3)
                .with_backdrop()
                .with_data([550.0, 390.0, 0.1, 0.0]),
        );
        let invalid = render(&mut app, &mut exporter, 1);
        assert_eq!(pixel(&invalid, 550, 310), [0, 0, 0, 255]);
        app.world_mut().insert(
            entity,
            EffectSlot::new(3)
                .with_backdrop()
                .with_data([15.0, 260.0, 1.0, 0.0]),
        );
        let outside = render(&mut app, &mut exporter, 1);
        assert_eq!(pixel(&outside, 15, 260), [0, 0, 0, 255]);
    }
}
