//! A recorded canvas drawn into a texture on the renderer's own device.

use rndr_core::Rect;
use rndr_paint::{Op, Scene};

use crate::effect::EffectContext;
use crate::export::frame_for_rect;
use crate::scene::{choose_samples, SceneGpu};

const MIP_SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
struct Vout { @builtin(position) clip: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Vout {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Vout(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment
fn fs(in: Vout) -> @location(0) vec4<f32> { return textureSample(source, linear, in.uv); }
"#;

/// Draws a [`Scene`] into a mipmapped texture from inside a
/// [`GpuEffect`](crate::GpuEffect), so a canvas can cover a mesh or feed
/// another shader.
///
/// Each painter owns one texture, and the frame sees what was painted last.
/// Keep one for every picture an effect shows, including one for each slot
/// that shows its own. The texture lives on the effect's device, so it works the same in a window and in an
/// [`Exporter`](crate::Exporter), with no readback.
///
/// Text and images come from the frame being drawn: record the scene in the
/// same frame it is painted, as any canvas painter does. An older scene can
/// name glyphs the atlas has since dropped, and an image that was evicted from
/// the image budget is left out. Effect slots inside the scene draw nothing.
#[derive(Default)]
pub struct ScenePainter {
    gpu: Option<PainterGpu>,
}

struct PainterGpu {
    device: wgpu::Device,
    format: wgpu::TextureFormat,
    scene: SceneGpu,
    mips: MipPipe,
    target: Option<Target>,
}

struct MipPipe {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
}

impl ScenePainter {
    /// A painter with no texture yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Draw the `rect` part of `scene` at `scale` pixels per scene unit, over
    /// transparent, and return the whole mip chain.
    ///
    /// Colour is premultiplied and stored in
    /// [`EffectSite::format`](crate::EffectSite::format). When that format is
    /// not sRGB, sampling returns encoded values, not linear ones. The scene
    /// camera is not applied, as in
    /// [`Exporter::render_scene`](crate::Exporter::render_scene).
    ///
    /// The pixels are submitted ahead of the frame, so anything recorded in
    /// [`EffectContext::encoder`] can sample them. The texture is reused at an
    /// unchanged size.
    ///
    /// `None` when the size is empty or larger than the device allows.
    pub fn paint(
        &mut self,
        cx: &EffectContext<'_>,
        scene: &Scene,
        rect: Rect,
        scale: f32,
    ) -> Option<&wgpu::TextureView> {
        let limit = cx.device.limits().max_texture_dimension_2d as f32;
        let pixels = |length: f32| {
            let length = (length * scale).round();
            (length >= 1.0 && length <= limit).then_some(length as u32)
        };
        let (width, height) = (pixels(rect.w)?, pixels(rect.h)?);
        let format = cx.site.format;
        if self
            .gpu
            .as_ref()
            .is_none_or(|gpu| gpu.format != format || gpu.device != *cx.device)
        {
            self.gpu = Some(PainterGpu::new(cx, format));
        }
        let gpu = self.gpu.as_mut()?;
        if gpu
            .target
            .as_ref()
            .is_none_or(|t| (t.texture.width(), t.texture.height()) != (width, height))
        {
            gpu.target = Some(Target::new(cx.device, format, width, height));
        }
        let target = gpu.target.as_ref()?;
        let images = scene.commands.iter().filter_map(|op| match op {
            Op::Image(image) => Some(image.id),
            _ => None,
        });
        gpu.scene.borrow_images(cx.images, images);
        let mut encoder = cx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene-painter"),
            });
        gpu.scene.render(
            &mut encoder,
            &target.levels[0],
            Some(&target.texture),
            &frame_for_rect(scene, rect),
            &[],
            u64::MAX,
            cx.coverage,
            cx.color_atlas,
            width,
            height,
            scale,
            wgpu::Color::TRANSPARENT,
            None,
        );
        gpu.mips.fill(cx.device, &mut encoder, &target.levels);
        cx.queue.submit(Some(encoder.finish()));
        Some(&target.view)
    }

    /// The texture from the last [`Self::paint`].
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        Some(&self.gpu.as_ref()?.target.as_ref()?.view)
    }
}

impl PainterGpu {
    fn new(cx: &EffectContext<'_>, format: wgpu::TextureFormat) -> Self {
        Self {
            device: cx.device.clone(),
            format,
            scene: SceneGpu::new(
                cx.device.clone(),
                cx.queue.clone(),
                format,
                choose_samples(cx.adapter, format),
                cx.adapter.clone(),
            ),
            mips: MipPipe::new(cx.device, format),
            target: None,
        }
    }
}

impl Target {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, width: u32, height: u32) -> Self {
        let count = width.max(height).ilog2() + 1;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene-painter"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let levels = (0..count)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            levels,
        }
    }
}

impl MipPipe {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene-painter-mip"),
            source: wgpu::ShaderSource::Wgsl(MIP_SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene-painter-mip"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout: pipeline.get_bind_group_layout(0),
            pipeline,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("scene-painter-mip"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
        }
    }

    fn fill(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        levels: &[wgpu::TextureView],
    ) {
        for pair in levels.windows(2) {
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene-painter-mip"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&pair[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene-painter-mip"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pair[1],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
