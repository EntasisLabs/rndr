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
/// that shows its own: a texture is all it holds, as all the painters of a
/// renderer draw with the same pipelines. The texture lives on the effect's
/// device, so it works the same in a window and in an
/// [`Exporter`](crate::Exporter), with no readback.
///
/// Text and images come from the frame being drawn: record the scene in the
/// same frame it is painted, as any canvas painter does. An older scene can
/// name glyphs the atlas has since dropped, and an image that was evicted from
/// the image budget is left out. Effect slots inside the scene draw nothing.
#[derive(Default)]
pub struct ScenePainter {
    target: Option<Target>,
}

/// What it takes to draw canvases in a format. It is slow to make, and the same
/// for every painter.
pub(crate) struct PainterTools {
    format: wgpu::TextureFormat,
    scene: SceneGpu,
    mips: MipPipe,
}

struct MipPipe {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

struct Target {
    device: wgpu::Device,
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
        if !self
            .target
            .as_ref()
            .is_some_and(|target| target.fits(cx.device, format, width, height))
        {
            self.target = Some(Target::new(cx.device, format, width, height));
        }
        let target = self.target.as_ref()?;
        let mut all = cx.painting.lock().unwrap();
        let known = all.iter().position(|tools| tools.format == format);
        let known = known.unwrap_or_else(|| {
            all.push(PainterTools::new(cx, format));
            all.len() - 1
        });
        let tools = &mut all[known];
        let images = scene.commands.iter().filter_map(|op| match op {
            Op::Image(image) => Some(image.id),
            _ => None,
        });
        tools.scene.borrow_images(cx.images, images);
        let mut encoder = cx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("scene-painter"),
            });
        tools.scene.render(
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
        tools.mips.fill(cx.device, &mut encoder, &target.levels);
        cx.queue.submit(Some(encoder.finish()));
        Some(&target.view)
    }

    /// The texture from the last [`Self::paint`].
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        Some(&self.target.as_ref()?.view)
    }
}

impl PainterTools {
    fn new(cx: &EffectContext<'_>, format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            scene: SceneGpu::new(
                cx.device.clone(),
                cx.queue.clone(),
                format,
                choose_samples(cx.adapter, format),
                cx.adapter.clone(),
            ),
            mips: MipPipe::new(cx.device, format),
        }
    }
}

impl Target {
    fn fits(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> bool {
        let texture = &self.texture;
        self.device == *device
            && texture.format() == format
            && (texture.width(), texture.height()) == (width, height)
    }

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
            device: device.clone(),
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use rndr_core::{App, EffectSlot, Layout, Size, Viewport};
    use rndr_paint::{Canvas, FillRule, Path};

    use super::*;
    use crate::{Exporter, GpuEffect, GpuEffects};

    /// Paints a canvas with each of its painters, and counts the tools there are then.
    struct Many {
        painters: [ScenePainter; 3],
        tools: Arc<Mutex<Vec<usize>>>,
    }

    impl GpuEffect for Many {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            let mut canvas = Canvas::new();
            let all = Path::polygon(&[[0.0, 0.0], [9.0, 0.0], [9.0, 9.0]]);
            canvas.fill(all, rndr_core::Color::WHITE, FillRule::NonZero);
            let scene = canvas.into_scene();
            for (at, painter) in self.painters.iter_mut().enumerate() {
                let size = 16.0 * (at + 1) as f32;
                let rect = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: size,
                    h: size,
                };
                assert!(painter.paint(cx, &scene, rect, 1.0).is_some());
            }
            let count = cx.painting.lock().unwrap().len();
            self.tools.lock().unwrap().push(count);
        }
    }

    #[test]
    fn all_painters_draw_with_the_same_tools() {
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(Viewport::new(32.0, 32.0));
        let tools = Arc::new(Mutex::new(Vec::new()));
        let mut effects = GpuEffects::new();
        effects.insert(
            1,
            Many {
                painters: Default::default(),
                tools: Arc::clone(&tools),
            },
        );
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Px(32.0),
                height: Size::Px(32.0),
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        let mut gpu = Exporter::new().unwrap();
        for _ in 0..2 {
            app.update();
            let frame = rndr_paint::frame(&mut app);
            gpu.render_frame(Some(app.world()), &frame, 32, 32, 1.0)
                .unwrap();
        }
        assert_eq!(*tools.lock().unwrap(), [1, 1]);
    }
}
