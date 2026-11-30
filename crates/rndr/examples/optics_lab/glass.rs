//! Fourth mode: one union solid, a finite ray tree and a forward receiver.
#[path = "glass_gpu.rs"]
mod gpu;
#[path = "glass_math.rs"]
pub mod optics;
#[cfg(test)]
#[path = "glass_tests.rs"]
mod tests;
use super::{text, Experiment, Lab};
use optics::{Event, Illumination, Solid, P};
use rndr::{wgpu, EffectContext, GpuEffect, GpuEffects};
use rndr_core::*;
use rndr_paint::{Canvas, CanvasPainter, FillRule, Path, Stroke};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    pub solid: Solid,
    pub lamp: P,
    pub index: f64,
    pub budget: u32,
    pub debug: bool,
    pub reflection: bool,
    pub caustic: bool,
    pub revision: u32,
    pub scroll: f32,
    pub probe_inside: bool,
    pub probe_union: bool,
    drag: Option<Grab>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grab {
    target: usize, // 0/1 body, 2 lamp, 3 volume-preserving shape handle
    press: [f32; 2],
    start: P,
}
impl Default for Glass {
    fn default() -> Self {
        Self {
            solid: Solid::default(),
            lamp: P(350.0, 260.0, -320.0),
            index: 1.5,
            budget: 6,
            debug: false,
            reflection: true,
            caustic: true,
            revision: 0,
            scroll: 0.0,
            probe_inside: false,
            probe_union: false,
            drag: None,
        }
    }
}
impl Glass {
    pub fn release(&mut self) {
        self.drag = None;
    }
    pub fn key(&mut self, ch: char) {
        // A geometry/control edit cannot continue an old anchored gesture.
        if matches!(ch, 'r' | 'b' | 'a' | 'd' | 'i' | '[' | ']') {
            self.release();
        }
        match ch {
            'r' => *self = Self::default(),
            'i' => self.index = if self.index == 1.0 { 1.5 } else { 1.0 },
            'b' => self.solid.second = !self.solid.second,
            'n' => self.debug = !self.debug,
            'f' => self.reflection = !self.reflection,
            'c' => self.caustic = !self.caustic,
            't' => {
                self.probe_inside = !self.probe_inside;
                self.probe_union = false;
                self.debug = true;
            }
            'u' => {
                self.probe_union = !self.probe_union;
                self.probe_inside = false;
                self.debug = true;
            }
            '[' => self.budget = (self.budget - 1).max(1),
            ']' => self.budget = (self.budget + 1).min(6),
            'a' | 'd' => {
                let x =
                    (self.solid.radii.0 + if ch == 'a' { -8.0 } else { 8.0 }).clamp(78.0, 168.0);
                self.solid.radii = P(x, 118.0 * 94.0 / x, 52.0);
            }
            'v' => self.revision = self.revision.wrapping_add(1),
            'j' => self.scroll = (self.scroll + 36.0).min(360.0),
            'k' => self.scroll = (self.scroll - 36.0).max(0.0),
            _ => {}
        }
    }
    pub fn shape_handle(&self) -> [f32; 2] {
        (self.solid.centers[0] + P(self.solid.radii.0, 0.0, 0.0)).xy()
    }
    /// Pick the visible front surface, not whichever body happens to be last.
    /// Equal depths choose A. Hard-union overlap ownership is deterministic.
    fn pick_body(&self, p: [f32; 2]) -> Option<usize> {
        let mut best = None;
        let mut depth = f64::INFINITY;
        for i in 0..if self.solid.second { 2 } else { 1 } {
            let q = P(p[0] as f64, p[1] as f64, 0.0) - self.solid.centers[i];
            let r = (q.0 / self.solid.radii.0).powi(2) + (q.1 / self.solid.radii.1).powi(2);
            if r <= 1.0 {
                let z = self.solid.centers[i].2 - self.solid.radii.2 * (1.0 - r).sqrt();
                if z < depth {
                    depth = z;
                    best = Some(i);
                }
            }
        }
        best
    }
    pub fn pointer(&mut self, input: &Input) {
        self.scroll = (self.scroll + input.scroll[1]).clamp(0.0, 360.0);
        if input.pointer.pressed && input.pointer.button == PointerButton::Left {
            self.release();
            if let Some(p) = input.pointer.press_at {
                if (65.0..=99.0).contains(&p[1]) {
                    let i = ((p[0] - 30.0) / 104.0).floor() as usize;
                    if p[0] >= 30.0 && i < 10 {
                        self.key(['i', 'b', 'n', 'f', 'c', 'a', 'd', '[', ']', 'r'][i]);
                    }
                } else if (p[0] - self.lamp.0 as f32).hypot(p[1] - self.lamp.1 as f32) < 28.0 {
                    self.drag = Some(Grab {
                        target: 2,
                        press: p,
                        start: self.lamp,
                    });
                } else if (p[0] - self.shape_handle()[0]).hypot(p[1] - self.shape_handle()[1])
                    <= 12.0
                {
                    self.drag = Some(Grab {
                        target: 3,
                        press: p,
                        start: self.solid.radii,
                    });
                } else if let Some(i) = self.pick_body(p) {
                    self.drag = Some(Grab {
                        target: i,
                        press: p,
                        start: self.solid.centers[i],
                    });
                }
            }
        }
        if input.pointer.button == PointerButton::Left
            && (input.pointer.down || input.pointer.released)
        {
            if let Some(Grab {
                target: i,
                press: p,
                start,
            }) = self.drag
            {
                if i == 3 {
                    let x =
                        (start.0 + (input.pointer.position[0] - p[0]) as f64).clamp(78.0, 168.0);
                    self.solid.radii = P(x, 118.0 * 94.0 / x, 52.0);
                } else {
                    let pos = P(
                        (start.0 + (input.pointer.position[0] - p[0]) as f64).clamp(180.0, 900.0),
                        (start.1 + (input.pointer.position[1] - p[1]) as f64).clamp(210.0, 510.0),
                        start.2,
                    );
                    if i == 2 {
                        self.lamp = pos;
                    } else {
                        self.solid.centers[i] = pos;
                    }
                }
            }
        }
        if !input.pointer.down || input.pointer.button != PointerButton::Left {
            self.release();
        }
    }
    fn optical_key(&self) -> (Solid, P, f64, u32) {
        (self.solid, self.lamp, self.index, self.budget)
    }
}
#[derive(Clone)]
pub struct Snapshot {
    pub glass: Glass,
    pub light: Illumination,
    pub baseline: f32,
    pub micros: u128,
    pub directions: usize,
    pub source_samples: usize,
}
pub struct Shared(pub Arc<Mutex<Option<Snapshot>>>);
pub struct Slot(pub Entity);
pub fn sync(world: &mut World) {
    let lab = world.resource::<Lab>().unwrap();
    let active = lab.experiment == Experiment::Glass;
    let glass = lab.glass.clone();
    let entity = world.resource::<Slot>().unwrap().0;
    if active {
        let shared = &world.resource::<Shared>().unwrap().0;
        let mut state = shared.lock().unwrap();
        let changed = state
            .as_ref()
            .is_none_or(|s| s.glass.optical_key() != glass.optical_key());
        let settle = glass.drag.is_none()
            && state
                .as_ref()
                .is_some_and(|s| s.source_samples != optics::SOURCE_SAMPLES);
        // Press alone keeps the exact settled field. Movement uses a cheaper
        // coherent quadrature; release ALWAYS solves the exact latest state.
        // Synchronous ownership: no worker/completion can publish stale output
        // after release, mode switch, cancellation, or reset. No idle timer.
        if changed || settle {
            let dragging = glass.drag.is_some();
            let directions = if dragging {
                optics::DRAG_DIRECTIONS
            } else {
                optics::SETTLED_DIRECTIONS
            };
            let source_samples = if dragging {
                optics::DRAG_SOURCE_SAMPLES
            } else {
                optics::SOURCE_SAMPLES
            };
            let started = std::time::Instant::now();
            let light = if dragging {
                optics::illuminate_samples(
                    &glass.solid,
                    glass.lamp,
                    glass.index,
                    glass.budget,
                    directions,
                    source_samples,
                )
            } else {
                optics::illuminate(
                    &glass.solid,
                    glass.lamp,
                    glass.index,
                    glass.budget,
                    directions,
                )
            };
            let baseline = optics::matched_peak(glass.lamp);
            let micros = started.elapsed().as_micros();
            if std::env::var_os("RNDR_GLASS_PROBE").is_some() {
                eprintln!("glass solve_us={micros} rays={} quality={} peak={} baseline={baseline} received={} escaped={} cutoff={} input={} lamp=({:.3},{:.3}) body=({:.3},{:.3}) shape={:.3}",directions*(directions/2)*source_samples,if dragging {"drag"} else {"settled"},light.peak(),light.received,light.escaped,light.cutoff,light.input,glass.lamp.0,glass.lamp.1,glass.solid.centers[0].0,glass.solid.centers[0].1,glass.solid.radii.0);
            }
            *state = Some(Snapshot {
                glass: glass.clone(),
                light,
                baseline,
                micros,
                directions,
                source_samples,
            });
        } else if let Some(s) = state.as_mut() {
            s.glass = glass;
        }
        drop(state);
        world.remove::<Hidden>(entity);
    } else {
        world.insert(entity, Hidden);
    }
}
pub fn install(world: &mut World, root: Entity) {
    let shared = Arc::new(Mutex::new(None));
    world.resource_mut::<GpuEffects>().unwrap().insert(
        4,
        Shader {
            shared: shared.clone(),
            pipes: HashMap::new(),
            frames: 0,
        },
    );
    world.insert_resource(Shared(shared));
    let effect = world.spawn((
        Layout {
            width: Size::Fill,
            height: Size::Fill,
            ..Layout::column()
        },
        Absolute::fill(0.0),
        EffectSlot::new(4).with_backdrop(),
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
        SurfaceSlot { id: 3 },
    ));
    set_parent(world, foreground, effect);
    world.insert_resource(Slot(effect));
}
pub fn paint(c: &mut Canvas, w: &World, g: &Glass) {
    for (i, label) in [
        if g.index == 1.0 {
            "I Matched"
        } else {
            "I n=1.50"
        },
        if g.solid.second {
            "B 2 bodies"
        } else {
            "B 1 body"
        },
        if g.debug { "N Paths on" } else { "N Paths off" },
        if g.reflection {
            "F Refl on"
        } else {
            "F Refl off"
        },
        if g.caustic {
            "C Light on"
        } else {
            "C Light off"
        },
        "A Squash",
        "D Stretch",
        "[ Budget−",
        "] Budget+",
        "R Reset",
    ]
    .iter()
    .enumerate()
    {
        let x = 30.0 + i as f32 * 104.0;
        c.fill(
            Path::polygon(&[[x, 65.0], [x + 99.0, 65.0], [x + 99.0, 99.0], [x, 99.0]]),
            Color::rgb(0.10, 0.22, 0.28),
            FillRule::NonZero,
        );
        text(c, w, x + 5.0, 74.0, 14.0, *label);
    }
    text(c,w,30.0,108.0,14.0,"DRAG glass / gold lamp / cyan shape handle · A/D shape · B second body · T TIR / U union · V content · scroll/J/K");
    // Actual RNDR pixels behind the effect: a matte ruled work surface + live labels.
    c.fill(
        Path::polygon(&[
            [30.0, 140.0],
            [1070.0, 140.0],
            [1070.0, 640.0],
            [30.0, 640.0],
        ]),
        Color::rgb(0.065, 0.105, 0.13),
        FillRule::NonZero,
    );
    for x in (30..1071).step_by(40) {
        c.stroke(
            Path::line([x as f32, 140.0], [x as f32, 640.0]),
            Color::rgb(0.10, 0.16, 0.18),
            Stroke::solid(0.7),
        );
    }
    for y in (160..641).step_by(40) {
        c.stroke(
            Path::line([30.0, y as f32], [1070.0, y as f32]),
            Color::rgb(0.10, 0.16, 0.18),
            Stroke::solid(0.7),
        );
    }
    text(
        c,
        w,
        64.0,
        168.0,
        13.0,
        "ATELIER / 04                          DIRECTIONAL WINDOW / DIELECTRIC GLASS",
    );
    text(
        c,
        w,
        362.0,
        309.0 - g.scroll * 0.45,
        66.0,
        if g.revision.is_multiple_of(2) {
            "GLASS"
        } else {
            "LIGHT"
        },
    );
    text(
        c,
        w,
        365.0,
        386.0 - g.scroll * 0.45,
        14.0,
        "FORM FOLLOWS LIGHT",
    );
    for row in 0..12 {
        let y = 218.0 + row as f32 * 48.0 - g.scroll;
        if (205.0..587.0).contains(&y) {
            text(
                c,
                w,
                65.0,
                y,
                13.0,
                format!("{:02}   /   RNDR live · v{}", row, g.revision),
            );
            c.stroke(
                Path::line([65.0, y + 24.0], [275.0, y + 24.0]),
                Color::rgb(0.14, 0.20, 0.22),
                Stroke::solid(0.7),
            );
        }
    }
    text(c, w, 780.0, 205.0, 18.0, "LIGHT STUDY");
    text(c, w, 780.0, 235.0, 13.0, "A window in the rim.");
    text(c, w, 780.0, 256.0, 13.0, "A lamp in the surface.");
    text(c, w, 780.0, 277.0, 13.0, "A focus on the desk.");
    text(
        c,
        w,
        365.0,
        550.0 - g.scroll * 0.2,
        14.0,
        format!("LIVE RNDR BACKDROP / REVISION {}", g.revision),
    );
    text(c,w,40.0,615.0,12.0,"MATTE RECEIVER z=180 · linear energy → common exposure · gold = concentrated transmitted power");
    if let Some(s) = w.resource::<Shared>().unwrap().0.lock().unwrap().as_ref() {
        // Equal ellipsoids have positive-volume overlap iff their midpoint
        // is strictly inside the union; mere tangency is not coalescence.
        let connected = g.solid.second
            && g.solid
                .contains((g.solid.centers[0] + g.solid.centers[1]) * 0.5);
        text(c,w,30.0,653.0,15.0,format!("UNION {} · n={:.2} · budget {} · peak {:.2} / matched {:.2} = {:.1}× · solve {:.1} ms",if connected {"CONNECTED / no overlap interface"} else if g.solid.second {"two disjoint volumes"} else {"one volume"},g.index,g.budget,s.light.peak(),s.baseline,s.light.peak()/s.baseline,s.micros as f64/1000.0));
        text(c,w,30.0,679.0,14.0,format!("Bundle {} · energy in {:.4} / receiver {:.4} / escaped {:.4} / cutoff {:.5} · TIR events {}",s.directions*(s.directions/2)*s.source_samples,s.light.input,s.light.received,s.light.escaped,s.light.cutoff,s.light.tir));
    }
    text(c,w,30.0,706.0,13.0,"Exact dielectric Fresnel · analytic ellipsoid union (crease at join) · 6-interface max · no scattering / absorption / wave optics");
}
pub struct Foreground;
impl CanvasPainter for Foreground {
    fn paint(&self, w: &World, c: &mut Canvas) {
        let lab = w.resource::<Lab>().unwrap();
        if lab.experiment != Experiment::Glass {
            return;
        }
        let g = &lab.glass;
        let handle = g.shape_handle();
        c.stroke(
            Path::ellipse(handle, [7.0, 7.0]),
            Color::rgb(0.25, 0.9, 1.0),
            Stroke::solid(2.0),
        );
        text(
            c,
            w,
            handle[0] + 12.0,
            handle[1] - 8.0,
            11.0,
            "SHAPE / drag",
        );
        let gold = Color::rgb(1.0, 0.77, 0.36);
        c.stroke(
            Path::ellipse(g.lamp.xy(), [20.0, 20.0]),
            gold,
            Stroke::solid(2.0),
        );
        c.fill(
            Path::ellipse(g.lamp.xy(), [8.0, 8.0]),
            gold,
            FillRule::NonZero,
        );
        text(
            c,
            w,
            g.lamp.0 as f32 + 25.0,
            g.lamp.1 as f32 - 10.0,
            13.0,
            "LAMP / drag",
        );
        // This label is deliberately above the effect, crossing the glass.
        c.fill(
            Path::polygon(&[
                [410.0, 404.0],
                [646.0, 404.0],
                [646.0, 432.0],
                [410.0, 432.0],
            ]),
            Color::rgb(0.025, 0.04, 0.065),
            FillRule::NonZero,
        );
        text(c, w, 420.0, 411.0, 14.0, "FOREGROUND / unwarped UI");
        if g.solid.second {
            text(
                c,
                w,
                g.solid.centers[1].0 as f32 - 28.0,
                g.solid.centers[1].1 as f32 + 8.0,
                12.0,
                "B / drag",
            );
        }
        if !g.debug {
            return;
        }
        let (origin, dir) = if g.probe_union {
            (
                g.solid.centers[0] - P(g.solid.radii.0 + 20.0, 0.0, 0.0),
                P(1.0, 0.0, 0.0),
            )
        } else if g.probe_inside {
            (g.solid.centers[0] + P(0.0, 0.0, 40.0), P(1.0, 0.0, 0.0))
        } else {
            (g.lamp, (g.solid.centers[0] - g.lamp).unit())
        };
        let t = optics::trace(&g.solid, origin, dir, g.index, g.budget, true);
        // Side elevation exposes z, so internal reflections cannot collapse in projection.
        let project = |p: P| {
            [
                (800.0 + (p.0 - 450.0) * 0.37) as f32,
                (495.0 + p.2 * 0.28) as f32,
            ]
        };
        c.fill(
            Path::polygon(&[
                [750.0, 395.0],
                [1060.0, 395.0],
                [1060.0, 602.0],
                [750.0, 602.0],
            ]),
            Color::rgba(0.015, 0.025, 0.04, 0.94),
            FillRule::NonZero,
        );
        text(
            c,
            w,
            762.0,
            402.0,
            12.0,
            format!(
                "SIDE x/z · {} probe · {} hits / {} TIR",
                if g.probe_union {
                    "union"
                } else if g.probe_inside {
                    "inside"
                } else {
                    "lamp"
                },
                t.hits,
                t.tir
            ),
        );
        // Projected exterior silhouette: do not draw a phantom overlap seam.
        for i in 0..if g.solid.second { 2 } else { 1 } {
            for j in 0..128 {
                let point = |t: f64| {
                    g.solid.centers[i]
                        + P(g.solid.radii.0 * t.cos(), 0.0, g.solid.radii.2 * t.sin())
                };
                let a = std::f64::consts::TAU * j as f64 / 128.0;
                let b = std::f64::consts::TAU * (j + 1) as f64 / 128.0;
                let mid = point((a + b) * 0.5) - g.solid.centers[1 - i];
                if g.solid.second
                    && (mid.0 / g.solid.radii.0).powi(2) + (mid.2 / g.solid.radii.2).powi(2) < 1.0
                {
                    continue;
                }
                c.stroke(
                    Path::line(project(point(a)), project(point(b))),
                    Color::rgb(0.22, 0.35, 0.4),
                    Stroke::solid(1.0),
                );
            }
        }
        c.stroke(
            Path::line([756.0, 545.4], [1054.0, 545.4]),
            Color::rgb(0.3, 0.4, 0.42),
            Stroke::solid(1.0),
        );
        text(c, w, 950.0, 548.0, 10.0, "receiver z=180");
        for s in &t.segments {
            if s.energy < 0.0001 {
                continue;
            }
            let color = match s.event {
                Event::Tir => Color::rgb(1.0, 0.4, 0.1),
                Event::Cutoff => Color::rgb(1.0, 0.2, 0.75),
                Event::Split => Color::rgb(0.25, 0.9, 1.0),
                Event::Escape => gold,
            };
            let a = project(s.a);
            let b = project(s.b);
            c.stroke(
                Path::line(a, b),
                color,
                Stroke::solid((0.8 + s.energy as f32 * 1.7).min(2.5)),
            );
            if s.event != Event::Escape {
                c.fill(Path::ellipse(b, [2.5, 2.5]), color, FillRule::NonZero);
                c.stroke(
                    Path::line(b, project(s.b + s.normal * 28.0)),
                    Color::rgb(0.25, 0.8, 0.5),
                    Stroke::solid(1.0),
                );
            }
        }
        text(
            c,
            w,
            762.0,
            570.0,
            11.0,
            format!("cyan split · orange TIR · pink cutoff {:.4}", t.cutoff),
        );
        text(
            c,
            w,
            762.0,
            586.0,
            11.0,
            "gold escape · green normals · T TIR / U union",
        );
    }
}
struct Shader {
    shared: Arc<Mutex<Option<Snapshot>>>,
    pipes: HashMap<(wgpu::TextureFormat, u32), (wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    frames: u64,
}
impl GpuEffect for Shader {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let started = std::time::Instant::now();
        let state = self.shared.lock().unwrap();
        let Some(s) = state.as_ref() else {
            return;
        };
        let g = &s.glass;
        let Some(back) = cx.backdrop().cloned() else {
            eprintln!("glass: missing native backdrop");
            return;
        };
        let site = cx.site;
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
            g.solid.radii.0 as f32,
            g.solid.radii.1 as f32,
            g.solid.radii.2 as f32,
            0.0,
            g.solid.centers[0].0 as f32,
            g.solid.centers[0].1 as f32,
            0.0,
            0.0,
            g.solid.centers[1].0 as f32,
            g.solid.centers[1].1 as f32,
            0.0,
            0.0,
            g.lamp.0 as f32,
            g.lamp.1 as f32,
            g.lamp.2 as f32,
            optics::LAMP_RADIUS as f32,
            g.index as f32,
            g.budget as f32,
            if g.solid.second { 1.0 } else { 0.0 },
            1.0,
            site.scale,
            if g.reflection { 1.0 } else { 0.0 },
            if g.caustic { 1.0 } else { 0.0 },
            0.0,
        ];
        let uniform = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glass parameters"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bytes: Vec<_> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        cx.write_buffer(&uniform, 0, &bytes);
        let texture = cx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("forward energy receiver"),
            size: wgpu::Extent3d {
                width: optics::NX as u32,
                height: optics::NY as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<_> = s.light.grid.iter().flat_map(|v| v.to_le_bytes()).collect();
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
                bytes_per_row: Some(optics::NX as u32 * 4),
                rows_per_image: None,
            },
            texture.size(),
        );
        let view = texture.create_view(&Default::default());
        let bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glass bind"),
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
        {
            let mut pass = cx.begin_pass();
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..4, 0..1);
        }
        self.frames += 1;
        if std::env::var_os("RNDR_GLASS_PROBE").is_some() {
            eprintln!("glass frame={} cpu_encode_us={} target={}x{} scale={} lamp=({:.0},{:.0}) shape=({:.0},{:.0}) second={} n={} budget={}",self.frames,started.elapsed().as_micros(),site.size[0],site.size[1],site.scale,g.lamp.0,g.lamp.1,g.solid.radii.0,g.solid.radii.1,g.solid.second,g.index,g.budget);
        }
    }
}
