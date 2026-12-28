//! Drawing views with wgpu, through `rndr_render`'s device, encoder and paint
//! order. There is no surface, submit or readback of its own.
//!
//! Add [`SpaceRenderer`] and every [`SpaceView`] is drawn. Nothing else here
//! is needed unless the host registers its own effects.

use crate::camera::NEAR;
use crate::frame::{turn, Frame};
use crate::scene::MAX_FIBERS;
use crate::view::{lock, Feed, Picture, SpaceView};
use rndr_core::{App, Color, Plugin, Schedule, World};
use rndr_render::{wgpu, EffectContext, EffectSite, GpuEffect, GpuEffects};
use std::sync::Arc;

/// Longest side of the texture light is gathered in. A larger slot is drawn
/// at this size and stretched, which soft light hides.
const MAX_SIDE: u32 = 1920;
/// Points along each ring of a shell.
const RING_STEPS: u32 = 480;
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const LDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Draws every [`SpaceView`], and lets go of the ones that are despawned.
pub struct SpaceRenderer;

impl Plugin for SpaceRenderer {
    fn build(self, app: &mut App) {
        app.add_system(Schedule::PostUpdate, mount);
    }
}

/// Slots this plugin registered an effect for.
#[derive(Default)]
struct Mounted(Vec<u64>);

fn mount(world: &mut World) {
    let shown: Vec<(u64, Feed)> = world
        .query::<SpaceView>()
        .into_iter()
        .map(|(_, view)| (view.slot(), view.feed()))
        .collect();
    if world.resource::<GpuEffects>().is_none() {
        world.insert_resource(GpuEffects::new());
    }
    let mut mounted = world
        .resource_mut::<Mounted>()
        .map(|m| std::mem::take(&mut m.0))
        .unwrap_or_default();
    if let Some(effects) = world.resource_mut::<GpuEffects>() {
        mounted.retain(|slot| {
            let kept = shown.iter().any(|(s, _)| s == slot);
            if !kept {
                effects.remove(*slot);
            }
            kept
        });
        for (slot, feed) in shown {
            if !effects.contains(slot) {
                effects.insert(slot, SpaceEffect { feed, gpu: None });
                mounted.push(slot);
            }
        }
    }
    world.insert_resource(Mounted(mounted));
}

/// The [`GpuEffect`] that draws one view. [`SpaceRenderer`] makes these; make
/// one to register it by hand under [`SpaceView::slot`]. What it makes stays
/// on the device that first draws it, so give each renderer its own.
pub struct SpaceEffect {
    feed: Feed,
    gpu: Option<Gpu>,
}

impl SpaceEffect {
    /// Draws `view`'s latest frame whenever its slot is painted.
    pub fn new(view: &SpaceView) -> Self {
        Self {
            feed: view.feed(),
            gpu: None,
        }
    }
}

impl GpuEffect for SpaceEffect {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let site = cx.site;
        let light = if cx.float_color_target() { HDR } else { LDR };
        let able = cx.can_render(site.format, site.samples);
        let Some(ready) = self.prepare(cx.device, &site, light, able) else {
            return;
        };
        for (buffer, bytes) in ready.writes() {
            cx.write_buffer(buffer, 0, bytes);
        }
        ready.gpu.gather(cx.encoder, &ready.frame, &ready.upload);
        ready.gpu.show(&mut cx.begin_pass());
    }
}

/// One frame with everything it needs made, to be written and drawn.
struct Ready<'a> {
    gpu: &'a Gpu,
    frame: Arc<Frame>,
    upload: Upload,
    uniform: Vec<u8>,
}

impl Ready<'_> {
    fn writes(&self) -> impl Iterator<Item = (&wgpu::Buffer, &[u8])> {
        let bytes: [&[u8]; 4] = [
            &self.uniform,
            &self.upload.strands,
            &self.upload.knots,
            &self.upload.beads,
        ];
        self.gpu.buffers.iter().zip(bytes)
    }
}

impl SpaceEffect {
    /// Makes what the latest frame needs on `device`, or notes that it can't
    /// be drawn there.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        site: &EffectSite,
        light: wgpu::TextureFormat,
        able: bool,
    ) -> Option<Ready<'_>> {
        let frame = lock(&self.feed).frame.clone()?;
        if site.rect[2] < 1.0 || site.rect[3] < 1.0 {
            return None;
        }
        let limits = device.limits();
        let upload = Upload::new(&frame);
        let picture = if !able || !upload.fits(&limits) {
            Picture::Unsupported
        } else if light == HDR {
            Picture::Full
        } else {
            Picture::Reduced
        };
        lock(&self.feed).picture = picture;
        if picture == Picture::Unsupported {
            self.gpu = None;
            return None;
        }
        let target = Target {
            light,
            format: site.format,
            samples: site.samples,
        };
        if self
            .gpu
            .as_ref()
            .is_none_or(|gpu| gpu.target != target || gpu.device != *device)
        {
            self.gpu = Some(Gpu::new(device, target));
        }
        let gpu = self.gpu.as_mut()?;
        gpu.fit(
            device,
            [site.rect[2], site.rect[3]],
            limits.max_texture_dimension_2d,
        );
        gpu.reserve(device, &upload);
        let uniform = gpu.uniform(&frame, site.rect, site.size);
        Some(Ready {
            gpu,
            frame,
            upload,
            uniform,
        })
    }

    /// Records the latest frame into `target` with no renderer around it, so
    /// a test can check every command on a device without hardware. Not part
    /// of the public API.
    #[doc(hidden)]
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        site: &EffectSite,
        float: bool,
    ) -> bool {
        let light = if float { HDR } else { LDR };
        let Some(ready) = self.prepare(device, site, light, true) else {
            return false;
        };
        for (buffer, bytes) in ready.writes() {
            queue.write_buffer(buffer, 0, bytes);
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        ready.gpu.gather(&mut encoder, &ready.frame, &ready.upload);
        ready
            .gpu
            .show(&mut encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                })],
                ..Default::default()
            }));
        queue.submit([encoder.finish()]);
        true
    }
}

/// 32-bit values as the shader reads them.
#[derive(Default)]
struct Words(Vec<u8>);

impl Words {
    fn f(&mut self, values: [f32; 4]) {
        for v in values {
            self.0.extend_from_slice(&v.to_ne_bytes());
        }
    }

    fn u(&mut self, values: [u32; 4]) {
        for v in values {
            self.0.extend_from_slice(&v.to_ne_bytes());
        }
    }
}

/// One strand's draw: its instances and how many steps each fiber takes.
struct Bundle {
    fibers: u32,
    steps: u32,
}

/// A frame's variable-length data, laid out as `space.wgsl` declares it.
/// Nothing outside this file knows these offsets.
struct Upload {
    strands: Vec<u8>,
    knots: Vec<u8>,
    beads: Vec<u8>,
    bundles: Vec<Bundle>,
    bead_count: u32,
}

impl Upload {
    fn new(frame: &Frame) -> Self {
        let mut strands = Words::default();
        let mut knots = Words::default();
        let mut bundles = Vec::new();
        let mut next = 0u32;
        let scene = &frame.scene;
        for ((strand, laid), swayed) in scene.strands.iter().zip(&scene.laid).zip(&frame.strands) {
            let segments = swayed.knots.len() as u32 - 1;
            let (first, held) = (next, next + swayed.knots.len() as u32);
            next = held + laid.held.len() as u32;
            for &[x, y, z] in &swayed.knots {
                knots.f([x, y, z, 0.0]);
            }
            for &t in &laid.held {
                knots.f([t, 0.0, 0.0, 0.0]);
            }
            // Enough for the curve to look smooth, no more on a short one.
            let steps = (segments * 24).clamp(48, 256);
            strands.f([strand.color.r, strand.color.g, strand.color.b, strand.core]);
            // Shared between the fibers, so more are finer and not brighter.
            let each = strand.brightness * 145.0 / strand.fibers as f32;
            strands.f([strand.spread, each, strand.through, turn(laid.seed)]);
            strands.f([strand.taper[0], strand.taper[1], swayed.emphasis, 0.0]);
            strands.u([first, segments, held, laid.held.len() as u32]);
            strands.u([strand.fibers, laid.seed, steps, 0]);
            bundles.push(Bundle {
                fibers: strand.fibers,
                steps,
            });
        }
        let mut beads = Words::default();
        let mut bead_count = 0;
        for bead in frame.beads() {
            beads.f([bead.at[0], bead.at[1], bead.radius, 0.0]);
            let [r, g, b] = bead.light;
            beads.f([r, g, b, 0.0]);
            bead_count += 1;
        }
        Self {
            strands: strands.0,
            knots: knots.0,
            beads: beads.0,
            bundles,
            bead_count,
        }
    }

    /// Whether this device can bind it all. Checked before anything is made.
    fn fits(&self, limits: &wgpu::Limits) -> bool {
        let most = [&self.strands, &self.knots, &self.beads]
            .into_iter()
            .map(|b| b.len() as u64)
            .max()
            .unwrap_or(0)
            .max(SMALLEST);
        limits.max_storage_buffers_per_shader_stage >= 3
            && most.next_power_of_two() <= limits.max_buffer_size
            && most.next_power_of_two() <= limits.max_storage_buffer_binding_size
            && self.bundles.len() < (u32::MAX / MAX_FIBERS) as usize
    }
}

/// Smallest storage buffer made. One of each struct fits, which an empty
/// scene's binding still has to.
const SMALLEST: u64 = 256;
/// Bytes in the shader's `Space`.
const UNIFORM: u64 = 14 * 16;

/// What the pipelines are built for.
#[derive(Clone, Copy, PartialEq)]
struct Target {
    light: wgpu::TextureFormat,
    format: wgpu::TextureFormat,
    samples: u32,
}

/// The texture light is gathered in, its mips, and their bindings. Made again
/// when the slot changes size; the pipelines are not.
struct Pyramid {
    size: [u32; 2],
    mips: Vec<wgpu::TextureView>,
    /// Each mip but the last, to shrink from.
    from: Vec<wgpu::BindGroup>,
    all: wgpu::BindGroup,
}

struct Gpu {
    device: wgpu::Device,
    target: Target,
    shell: wgpu::RenderPipeline,
    strands: wgpu::RenderPipeline,
    beads: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    scene_layout: wgpu::BindGroupLayout,
    light_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The uniform, then strands, knots and beads.
    buffers: [wgpu::Buffer; 4],
    scene: wgpu::BindGroup,
    pyramid: Option<Pyramid>,
}

impl Gpu {
    fn new(device: &wgpu::Device, target: Target) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("space"),
            source: wgpu::ShaderSource::Wgsl(include_str!("space.wgsl").into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let storage = |binding| {
            entry(
                binding,
                wgpu::ShaderStages::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space scene"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                storage(1),
                storage(2),
                storage(3),
            ],
        });
        let light_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("space light"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space"),
            bind_group_layouts: &[Some(&scene_layout), Some(&light_layout)],
            immediate_size: 0,
        });
        let drawn = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("space light"),
            bind_group_layouts: &[Some(&scene_layout)],
            immediate_size: 0,
        });
        let pipeline = |vs: &str, fs: &str, adds: bool, to: wgpu::TextureFormat, samples: u32| {
            let sum = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(if adds { &drawn } else { &layout }),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: to,
                        blend: adds.then_some(wgpu::BlendState {
                            color: sum,
                            alpha: sum,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let buffers = [
            buffer(device, wgpu::BufferUsages::UNIFORM, UNIFORM),
            buffer(device, wgpu::BufferUsages::STORAGE, SMALLEST),
            buffer(device, wgpu::BufferUsages::STORAGE, SMALLEST),
            buffer(device, wgpu::BufferUsages::STORAGE, SMALLEST),
        ];
        Self {
            device: device.clone(),
            target,
            shell: pipeline("shell_strip", "silk", true, target.light, 1),
            strands: pipeline("strand_strip", "silk", true, target.light, 1),
            beads: pipeline("bead", "pearl", true, target.light, 1),
            shrink: pipeline("whole", "shrink", false, target.light, 1),
            show: pipeline("slot", "show", false, target.format, target.samples),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("space light"),
                min_filter: wgpu::FilterMode::Linear,
                mag_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            scene: bind_scene(device, &scene_layout, &buffers),
            scene_layout,
            light_layout,
            buffers,
            pyramid: None,
        }
    }

    /// Makes the light texture for a slot of `slot` pixels, unless it is
    /// already that size.
    fn fit(&mut self, device: &wgpu::Device, slot: [f32; 2], limit: u32) {
        let shrink = (limit.min(MAX_SIDE) as f32 / slot[0].max(slot[1])).min(1.0);
        let size = slot.map(|v| ((v * shrink).round() as u32).max(1));
        if self.pyramid.as_ref().is_some_and(|p| p.size == size) {
            return;
        }
        // Down to about a dozen pixels on the short side, so a glow is the
        // same share of the slot at any scale.
        let short = size[0].min(size[1]).max(1) as f32;
        let most = 32 - size[0].max(size[1]).leading_zeros();
        let count = ((short / 12.0).log2().round() as i32 + 1).clamp(1, most as i32) as u32;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("space light"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.target.light,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let mips: Vec<_> = (0..count)
            .map(|mip| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let bind = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("space light"),
                layout: &self.light_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        self.pyramid = Some(Pyramid {
            size,
            from: mips[..mips.len() - 1].iter().map(bind).collect(),
            all: bind(&texture.create_view(&Default::default())),
            mips,
        });
    }

    /// Grows the storage buffers to hold `upload`, which must
    /// [fit](Upload::fits) the device.
    fn reserve(&mut self, device: &wgpu::Device, upload: &Upload) {
        let mut grew = false;
        for (held, bytes) in
            self.buffers[1..]
                .iter_mut()
                .zip([&upload.strands, &upload.knots, &upload.beads])
        {
            if held.size() < bytes.len() as u64 {
                let size = (bytes.len() as u64).next_power_of_two();
                *held = buffer(device, wgpu::BufferUsages::STORAGE, size);
                grew = true;
            }
        }
        if grew {
            self.scene = bind_scene(device, &self.scene_layout, &self.buffers);
        }
    }

    /// The shader's `Space`, field by field.
    fn uniform(&self, frame: &Frame, slot: [f32; 4], output: [u32; 2]) -> Vec<u8> {
        let mut w = Words::default();
        let p = &frame.projection;
        let axis = |v: [f32; 3], last: f32| [v[0], v[1], v[2], last];
        let color = |c: Color, last: f32| [c.r, c.g, c.b, last];
        let pyramid = self.pyramid.as_ref().expect("fitted first");
        let [tw, th] = pyramid.size.map(|v| v as f32);
        w.f(axis(p.eye, p.focal));
        w.f(axis(p.right, p.middle[0]));
        w.f(axis(p.down, p.middle[1]));
        w.f(axis(p.forward, NEAR));
        w.f([p.size[0], p.size[1], tw, th]);
        w.f(slot);
        // An sRGB or float target takes linear values.
        let linear = self.target.format.is_srgb() || self.target.format == HDR;
        w.f([
            output[0] as f32,
            output[1] as f32,
            f32::from(u8::from(linear)),
            pyramid.mips.len() as f32,
        ]);
        let shell = frame.scene.shell.unwrap_or_default();
        // Without a shell nothing confines the strands.
        let edge = frame.scene.shell.map_or(1.0e6, |s| s.radius);
        w.f([frame.shot.phase, frame.shot.reveal, edge, 0.0]);
        w.f([
            shell.radius,
            shell.rings.max(1) as f32,
            shell.brightness,
            RING_STEPS as f32,
        ]);
        w.f(color(shell.colors[0], 0.0));
        w.f(color(shell.colors[1], 0.0));
        w.f(color(shell.warm, 0.0));
        let backdrop = frame.scene.backdrop;
        w.f(color(backdrop.center, backdrop.bloom));
        w.f(color(backdrop.edge, backdrop.exposure));
        debug_assert_eq!(w.0.len() as u64, UNIFORM);
        w.0
    }

    /// Draws the scene's light, then halves it down the mips.
    fn gather(&self, encoder: &mut wgpu::CommandEncoder, frame: &Frame, upload: &Upload) {
        let pyramid = self.pyramid.as_ref().expect("fitted first");
        for (mip, view) in pyramid.mips.iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("space light"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.scene, &[]);
            if mip > 0 {
                pass.set_pipeline(&self.shrink);
                pass.set_bind_group(1, &pyramid.from[mip - 1], &[]);
                pass.draw(0..4, 0..1);
                continue;
            }
            if let Some(shell) = frame.scene.shell {
                pass.set_pipeline(&self.shell);
                pass.draw(0..2 * (RING_STEPS + 1), 0..shell.rings.max(1));
            }
            pass.set_pipeline(&self.strands);
            for (k, bundle) in upload.bundles.iter().enumerate() {
                let first = k as u32 * MAX_FIBERS;
                pass.draw(0..2 * (bundle.steps + 1), first..first + bundle.fibers);
            }
            if upload.bead_count > 0 {
                pass.set_pipeline(&self.beads);
                pass.draw(0..4, 0..upload.bead_count);
            }
        }
    }

    /// Fits the light to the screen, over the slot.
    fn show(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.show);
        pass.set_bind_group(0, &self.scene, &[]);
        pass.set_bind_group(1, &self.pyramid.as_ref().expect("fitted first").all, &[]);
        pass.draw(0..4, 0..1);
    }
}

fn buffer(device: &wgpu::Device, usage: wgpu::BufferUsages, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("space"),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind_scene(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffers: &[wgpu::Buffer; 4],
) -> wgpu::BindGroup {
    let entries: [_; 4] = std::array::from_fn(|n| wgpu::BindGroupEntry {
        binding: n as u32,
        resource: buffers[n].as_entire_binding(),
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("space scene"),
        layout,
        entries: &entries,
    })
}
