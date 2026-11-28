use super::widgets::GlassSurface;
use rndr::{wgpu, EffectContext, GpuEffect};
use std::collections::HashMap;
struct Pipelines {
    glass: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}
struct Scratch {
    size: [u32; 2],
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}
// Example-private inputs, separated from widget/input policy. Not a public API.
#[derive(Clone, Copy)]
struct BevelShape {
    width: f32,
    rise: f32,
    base: f32,
}
impl Default for BevelShape {
    fn default() -> Self {
        Self {
            width: 8.0,
            rise: 3.0,
            base: 1.0,
        }
    }
}
#[derive(Clone, Copy)]
struct OpticalMaterial {
    ior: f32,
    receiver_gap: f32,
    environment_exposure: f32,
}
impl Default for OpticalMaterial {
    fn default() -> Self {
        Self {
            ior: 1.5,
            receiver_gap: 12.0,
            environment_exposure: 1.0,
        }
    }
}
pub struct Shader {
    shape: BevelShape,
    material: OpticalMaterial,
    surfaces: Vec<GlassSurface>,
    pipes: HashMap<(wgpu::TextureFormat, u32), Pipelines>,
    scratch: Option<Scratch>,
}
impl Shader {
    pub fn new(surfaces: Vec<GlassSurface>) -> Self {
        assert!(surfaces.len() <= 4);
        Self {
            shape: BevelShape::default(),
            material: OpticalMaterial::default(),
            surfaces,
            pipes: HashMap::new(),
            scratch: None,
        }
    }
}
fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Pipelines {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("settings-glass"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("../optical_interface.wgsl"),
                "\n",
                include_str!("bevel.wgsl"),
                "\n",
                include_str!("glass.wgsl")
            )
            .into(),
        ),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let make = |entry: &'static str, format, samples| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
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
    Pipelines {
        glass: make("fs", format, samples),
        blur: make("fs_blur", wgpu::TextureFormat::Rgba16Float, 1),
        layout,
        sampler: device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glass-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        }),
    }
}
impl GpuEffect for Shader {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let site = cx.site;
        let Some(back) = cx.backdrop().cloned() else {
            return;
        };
        if site.data[3] < 0.0 {
            return;
        }
        let p = self
            .pipes
            .entry((site.format, site.samples))
            .or_insert_with(|| pipeline(cx.device, site.format, site.samples));
        if self.scratch.as_ref().is_none_or(|s| s.size != site.size) {
            let texture = cx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shared-glass-horizontal-blur"),
                size: wgpu::Extent3d {
                    width: site.size[0],
                    height: site.size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            self.scratch = Some(Scratch {
                size: site.size,
                _texture: texture,
                view,
            });
        }
        let scratch = &self.scratch.as_ref().unwrap().view;
        let mut values = vec![
            site.rect[0],
            site.rect[1],
            site.rect[2],
            site.rect[3],
            site.size[0] as f32,
            site.size[1] as f32,
            site.scale,
            self.surfaces.len() as f32,
        ];
        values.extend(site.data);
        values.extend([self.shape.width, self.shape.rise, self.shape.base, 0.0]);
        values.extend([
            self.material.ior,
            self.material.receiver_gap,
            self.material.environment_exposure,
            0.0,
        ]);
        for i in 0..4 {
            if let Some(s) = self.surfaces.get(i) {
                values.extend([
                    s.rect.x, s.rect.y, s.rect.w, s.rect.h, s.radius, 0.0, 0.0, 0.0,
                ]);
            } else {
                values.extend([0.0; 8]);
            }
        }
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let uniform = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("settings-material-and-surfaces"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cx.write_buffer(&uniform, 0, &bytes);
        let bind = |view: &wgpu::TextureView| {
            cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &p.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&p.sampler),
                    },
                ],
            })
        };
        let horizontal = bind(&back);
        let vertical = bind(scratch);
        // Render horizontal blur only over the union of surfaces + kernel padding.
        let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for s in &self.surfaces {
            bounds[0] = bounds[0].min(s.rect.x - 24.0);
            bounds[1] = bounds[1].min(s.rect.y - 24.0);
            bounds[2] = bounds[2].max(s.rect.x + s.rect.w + 24.0);
            bounds[3] = bounds[3].max(s.rect.y + s.rect.h + 24.0);
        }
        let x = (site.rect[0] + bounds[0] * site.scale)
            .floor()
            .max(0.0)
            .min(site.size[0] as f32) as u32;
        let y = (site.rect[1] + bounds[1] * site.scale)
            .floor()
            .max(0.0)
            .min(site.size[1] as f32) as u32;
        let right = (site.rect[0] + bounds[2] * site.scale)
            .ceil()
            .max(x as f32)
            .min(site.size[0] as f32) as u32;
        let bottom = (site.rect[1] + bounds[3] * site.scale)
            .ceil()
            .max(y as f32)
            .min(site.size[1] as f32) as u32;
        if right <= x || bottom <= y {
            return;
        }
        {
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shared-horizontal-glass-blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scratch,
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
            pass.set_scissor_rect(x, y, right - x, bottom - y);
            pass.set_pipeline(&p.blur);
            pass.set_bind_group(0, &horizontal, &[]);
            pass.draw(0..4, 0..1);
        }
        let mut pass = cx.begin_pass();
        pass.set_pipeline(&p.glass);
        pass.set_bind_group(0, &vertical, &[]);
        pass.draw(0..4, 0..1);
    }
}
