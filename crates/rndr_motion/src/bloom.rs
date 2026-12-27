//! Light that spills over from what is brighter than white, such as the sun and
//! what glows.
//!
//! What is too bright is made a quarter as wide and high, then half of that, and so
//! on, and all of those are added up again from the smallest one. That is a wide
//! and smooth blur for little work.

use rndr_render::{wgpu, EffectContext};

use crate::viewport::{bytes, texture};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const LEVELS: u32 = 5;
/// How bright counts. A white wall in full light is just below.
const LEAST: f32 = 1.1;
/// How much of it spills over, and how much of each blur goes into the sharper one.
const SHARE: f32 = 0.26;
const WIDER: f32 = 0.85;

pub(crate) struct Bloom {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bright: wgpu::RenderPipeline,
    smaller: wgpu::RenderPipeline,
    larger: wgpu::RenderPipeline,
    levels: Vec<Level>,
}

struct Level {
    view: wgpu::TextureView,
    /// Into this one from the sharper one, or from the picture.
    down: wgpu::BindGroup,
    /// From this one into the sharper one.
    up: wgpu::BindGroup,
}

impl Bloom {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-bloom"),
            source: wgpu::ShaderSource::Wgsl(include_str!("bloom.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-bloom"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-bloom"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |fragment, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("all_vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let added = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let added = wgpu::BlendState {
            color: added,
            alpha: added,
        };
        Self {
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("motion-bloom"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bright: pipeline("bright_fs", None),
            smaller: pipeline("smaller_fs", None),
            larger: pipeline("larger_fs", Some(added)),
            layout,
            levels: Vec::new(),
        }
    }

    /// The picture has another size, so none of the smaller ones fit.
    pub fn forget(&mut self) {
        self.levels.clear();
    }

    fn fit(&mut self, cx: &EffectContext<'_>, picture: &wgpu::TextureView, size: [u32; 2]) {
        let bind = |view: &wgpu::TextureView, size: [u32; 2], times: f32| {
            let pace = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("motion-bloom"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let texel = size.map(|side| 1.0 / side as f32);
            let numbers = [texel[0], texel[1], LEAST, times];
            cx.queue.write_buffer(&pace, 0, &bytes(&numbers));
            cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion-bloom"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: pace.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let mut levels: Vec<Level> = Vec::new();
        let mut from = size;
        for level in 0..LEVELS {
            let small = size.map(|side| (side >> (level + 2)).max(1));
            let view = texture(cx.device, small, FORMAT, 1, usage);
            let source = levels.last().map_or(picture, |last| &last.view);
            let down = bind(source, from, SHARE);
            let up = bind(&view, small, WIDER);
            levels.push(Level { view, down, up });
            from = small;
        }
        self.levels = levels;
    }

    /// What spills over from `picture`, which is `size`.
    pub fn draw(
        &mut self,
        cx: &mut EffectContext<'_>,
        picture: &wgpu::TextureView,
        size: [u32; 2],
    ) -> &wgpu::TextureView {
        if self.levels.is_empty() {
            self.fit(cx, picture, size);
        }
        let mut pass = |to: &Level, pipeline, bind, load| {
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &to.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        for (at, level) in self.levels.iter().enumerate() {
            let pipeline = if at == 0 { &self.bright } else { &self.smaller };
            pass(level, pipeline, &level.down, clear);
        }
        for pair in self.levels.windows(2).rev() {
            pass(&pair[0], &self.larger, &pair[1].up, wgpu::LoadOp::Load);
        }
        &self.levels[0].view
    }
}
