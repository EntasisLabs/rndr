//! Screen-space Ground-Truth Ambient Occlusion (GTAO) with depth-aware bilateral blur.
//!
//! Uses fullscreen-triangle render passes (no compute shaders) across
//! Vulkan, Metal, DX12, and WebGPU.

use glam::Mat4;
use rndr_render::{wgpu, EffectContext};

use crate::viewport::bytes;

/// Output and intermediate AO / contact-shadow texture format.
///
/// `Rgba8Unorm` is guaranteed renderable and filterable across backends.
/// The `.r` channel stores ambient occlusion in `[0, 1]`, and `.g` stores
/// screen-space contact shadow sun visibility in `[0, 1]`.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Uniform payload size for `GtaoParams` in `gtao.wgsl` (two `mat4x4<f32>` + four `vec4<f32>`).
const PARAMS_FLOATS: usize = 48;
const PARAMS_BYTES: u64 = (PARAMS_FLOATS * std::mem::size_of::<f32>()) as u64;

/// World-space horizon search radius in scene units.
const WORLD_RADIUS: f32 = 0.6;
/// Fraction of `WORLD_RADIUS` where smooth distance falloff begins.
const FALLOFF_START: f32 = 0.2;
/// View-scaled normal bias to eliminate flat-plane depth quantization self-occlusion.
const NORMAL_BIAS: f32 = 0.0015;
/// Relative linear depth threshold for edge-preserving bilateral filtering.
const BILATERAL_DEPTH_THRESHOLD: f32 = 0.025;

/// Multi-pass horizon-based screen-space ambient occlusion.
pub(crate) struct Gtao {
    eval_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    eval_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    eval_uniform: wgpu::Buffer,
    blur_h_uniform: wgpu::Buffer,
    blur_v_uniform: wgpu::Buffer,
    fallback_tex: wgpu::Texture,
    fallback_view: wgpu::TextureView,
    fallback_ready: bool,
    targets: Option<Targets>,
}

struct Targets {
    /// Viewport depth buffer size these targets match.
    depth_size: [u32; 2],
    /// Half-resolution AO target size.
    ao_size: [u32; 2],
    /// Ping-pong target A (receives Pass 1 eval and Pass 3 vertical blur output).
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    ao_a_tex: wgpu::Texture,
    ao_a_view: wgpu::TextureView,
    /// Ping-pong target B (receives Pass 2 horizontal blur output).
    #[expect(dead_code, reason = "texture kept alive for view")]
    ao_b_tex: wgpu::Texture,
    ao_b_view: wgpu::TextureView,
}

impl Gtao {
    /// Create GTAO pipelines, uniform buffers, and the 1x1 unoccluded fallback texture.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-gtao"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gtao.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let uniform_entry = entry(
            0,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        );
        let depth_entry = entry(
            1,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );
        let ao_entry = entry(
            2,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );

        let eval_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-gtao-eval"),
            entries: &[uniform_entry, depth_entry],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-gtao-blur"),
            entries: &[uniform_entry, depth_entry, ao_entry],
        });

        let make_pipeline = |label, layout: &wgpu::BindGroupLayout, fragment| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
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
                        blend: None,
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

        let eval_pipeline = make_pipeline("motion-gtao-eval", &eval_layout, "eval_fs");
        let blur_pipeline = make_pipeline("motion-gtao-blur", &blur_layout, "blur_fs");

        let make_uniform = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: PARAMS_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        #[cfg(test)]
        let fallback_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC;
        #[cfg(not(test))]
        let fallback_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;

        let (fallback_tex, fallback_view) = create_ao_texture(device, [1, 1], fallback_usage);

        Self {
            eval_layout,
            blur_layout,
            eval_pipeline,
            blur_pipeline,
            eval_uniform: make_uniform("motion-gtao-eval-params"),
            blur_h_uniform: make_uniform("motion-gtao-blur-h-params"),
            blur_v_uniform: make_uniform("motion-gtao-blur-v-params"),
            fallback_tex,
            fallback_view,
            fallback_ready: false,
            targets: None,
        }
    }

    /// Drop resolution-dependent intermediate targets when the viewport resizes.
    pub fn forget(&mut self) {
        self.targets = None;
    }

    /// Compute and bilaterally filter ambient occlusion (`.r`) and optional screen-space
    /// contact shadow sun visibility (`.g`) from a resolved `Depth32Float` texture.
    ///
    /// `light_view` packs `[lx, ly, lz, contact_strength]` where `(lx, ly, lz)` is the
    /// unit directional sun vector in right-handed camera view space and `contact_strength`
    /// is clamped to `0..=1`.
    ///
    /// When both `strength <= 0.001` and `light_view[3] <= 0.001`, returns a pre-cleared
    /// 1x1 white (`[255, 255, 255, 255]`) texture without running any passes.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        cx: &mut EffectContext<'_>,
        depth: &wgpu::TextureView,
        size: [u32; 2],
        proj: Mat4,
        inv_proj: Mat4,
        strength: f32,
        light_view: [f32; 4],
    ) -> &wgpu::TextureView {
        self.draw_with(
            cx.device, cx.queue, cx.encoder, depth, size, proj, inv_proj, strength, light_view,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_with(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        size: [u32; 2],
        proj: Mat4,
        inv_proj: Mat4,
        strength: f32,
        light_view: [f32; 4],
    ) -> &wgpu::TextureView {
        if !self.fallback_ready {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.fallback_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &[255u8, 255, 255, 255],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            self.fallback_ready = true;
        }

        let ao_strength = if strength.is_finite() {
            strength.max(0.0)
        } else {
            0.0
        };
        let contact_strength = if light_view[3].is_finite() {
            light_view[3].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let light_view = if contact_strength > 0.001
            && light_view[0].is_finite()
            && light_view[1].is_finite()
            && light_view[2].is_finite()
        {
            [
                light_view[0],
                light_view[1],
                light_view[2],
                contact_strength,
            ]
        } else {
            [0.0; 4]
        };

        if (ao_strength <= 0.001 && contact_strength <= 0.001) || size[0] == 0 || size[1] == 0 {
            return &self.fallback_view;
        }

        let needs_alloc = self.targets.as_ref().is_none_or(|t| t.depth_size != size);
        if needs_alloc {
            let ao_size = [size[0].div_ceil(2).max(1), size[1].div_ceil(2).max(1)];
            #[cfg(test)]
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

            let (ao_a_tex, ao_a_view) = create_ao_texture(device, ao_size, usage);
            let (ao_b_tex, ao_b_view) = create_ao_texture(device, ao_size, usage);
            self.targets = Some(Targets {
                depth_size: size,
                ao_size,
                ao_a_tex,
                ao_a_view,
                ao_b_tex,
                ao_b_view,
            });
        }

        let targets = self.targets.as_ref().expect("targets just allocated");

        let eval_data = pack_params(
            proj,
            inv_proj,
            size,
            targets.ao_size,
            [0.0, 0.0],
            1.0,
            light_view,
        );
        let blur_h_data = pack_params(
            proj,
            inv_proj,
            size,
            targets.ao_size,
            [1.0, 0.0],
            1.0,
            light_view,
        );
        let blur_v_data = pack_params(
            proj,
            inv_proj,
            size,
            targets.ao_size,
            [0.0, 1.0],
            ao_strength,
            light_view,
        );

        queue.write_buffer(&self.eval_uniform, 0, &bytes(&eval_data));
        queue.write_buffer(&self.blur_h_uniform, 0, &bytes(&blur_h_data));
        queue.write_buffer(&self.blur_v_uniform, 0, &bytes(&blur_v_data));

        let eval_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-gtao-eval"),
            layout: &self.eval_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.eval_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
            ],
        });

        let make_blur_bind = |label, uniform: &wgpu::Buffer, ao_src: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.blur_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(ao_src),
                    },
                ],
            })
        };

        let blur_h_bind = make_blur_bind(
            "motion-gtao-blur-h",
            &self.blur_h_uniform,
            &targets.ao_a_view,
        );
        let blur_v_bind = make_blur_bind(
            "motion-gtao-blur-v",
            &self.blur_v_uniform,
            &targets.ao_b_view,
        );

        // Pass 1: Evaluate horizon-based GTAO into ao_a.
        run_fullscreen_pass(
            encoder,
            "motion-gtao-eval",
            &targets.ao_a_view,
            &self.eval_pipeline,
            &eval_bind,
        );
        // Pass 2: Horizontal depth-aware bilateral blur (ao_a -> ao_b).
        run_fullscreen_pass(
            encoder,
            "motion-gtao-blur-h",
            &targets.ao_b_view,
            &self.blur_pipeline,
            &blur_h_bind,
        );
        // Pass 3: Vertical depth-aware bilateral blur + strength exponent (ao_b -> ao_a).
        run_fullscreen_pass(
            encoder,
            "motion-gtao-blur-v",
            &targets.ao_a_view,
            &self.blur_pipeline,
            &blur_v_bind,
        );

        &targets.ao_a_view
    }
}

fn create_ao_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-gtao"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn pack_params(
    proj: Mat4,
    inv_proj: Mat4,
    depth_size: [u32; 2],
    ao_size: [u32; 2],
    blur_dir: [f32; 2],
    strength: f32,
    light_view: [f32; 4],
) -> [f32; PARAMS_FLOATS] {
    let mut out = [0.0f32; PARAMS_FLOATS];
    out[0..16].copy_from_slice(&proj.to_cols_array());
    out[16..32].copy_from_slice(&inv_proj.to_cols_array());
    out[32..36].copy_from_slice(&[
        depth_size[0] as f32,
        depth_size[1] as f32,
        ao_size[0] as f32,
        ao_size[1] as f32,
    ]);
    out[36..40].copy_from_slice(&[WORLD_RADIUS, FALLOFF_START, blur_dir[0], blur_dir[1]]);
    out[40..44].copy_from_slice(&[strength, BILATERAL_DEPTH_THRESHOLD, NORMAL_BIAS, 0.0]);
    out[44..48].copy_from_slice(&light_view);
    out
}

fn run_fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::sync::{Mutex, MutexGuard};
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(out) => return out,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn gpu_lock() -> MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn headless_device() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: None,
            ..Default::default()
        }))
        .expect("a headless graphics adapter");
        block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gtao-test"),
            ..Default::default()
        }))
        .expect("a headless graphics device")
    }

    fn readback_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(align) * align;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gtao-readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();

        let mapped = slice.get_mapped_range().unwrap();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height as usize {
            let start = row * padded as usize;
            pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        buffer.unmap();
        pixels
    }

    /// Render synthetic depth geometry into a `Depth32Float` texture using `@builtin(frag_depth)`.
    ///
    /// Modes:
    /// - `0.0`: flat plane facing the camera at `z = -4.0`
    /// - `1.0`: tilted flat plane `z = -4.0 + 0.7 * x`
    /// - `2.0`: 90-degree concave interior corner `z = -4.0 + |x|`
    /// - `3.0`: empty sky background (`depth = 1.0`)
    fn render_synthetic_depth(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        proj: Mat4,
        mode: f32,
    ) -> wgpu::TextureView {
        const DEPTH_WRITER_WGSL: &str = r#"
            struct Params {
                proj: mat4x4<f32>,
                mode: vec4<f32>,
            }
            @group(0) @binding(0) var<uniform> p: Params;

            struct Out {
                @builtin(position) clip: vec4<f32>,
                @location(0) uv: vec2<f32>,
            }

            @vertex
            fn vs(@builtin(vertex_index) i: u32) -> Out {
                let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
                return Out(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
            }

            @fragment
            fn fs(in: Out) -> @builtin(frag_depth) f32 {
                if (p.mode.x > 2.5) {
                    return 1.0;
                }
                let ndc_x = in.uv.x * 2.0 - 1.0;
                let ray_x = ndc_x / p.proj[0].x;
                var z_dist = 4.0;
                if (p.mode.x > 1.5) {
                    // 90-degree concave corner: z = -4.0 + |x|, where x = ray_x * z_dist.
                    z_dist = 4.0 / (1.0 + abs(ray_x));
                } else if (p.mode.x > 0.5) {
                    // Tilted flat plane: z = -4.0 + 0.7 * x.
                    z_dist = 4.0 / (1.0 + 0.7 * ray_x);
                }
                let clip = p.proj * vec4<f32>(ray_x * z_dist, 0.0, -z_dist, 1.0);
                return clamp(clip.z / clip.w, 0.0, 1.0);
            }
        "#;

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gtao-test-depth"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gtao-test-depth-writer"),
            source: wgpu::ShaderSource::Wgsl(DEPTH_WRITER_WGSL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gtao-test-depth-writer"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gtao-test-depth-writer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gtao-test-depth-writer"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let mut payload = [0.0f32; 20];
        payload[0..16].copy_from_slice(&proj.to_cols_array());
        payload[16] = mode;
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gtao-test-depth-params"),
            size: (payload.len() * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform, 0, &bytes(&payload));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gtao-test-depth-bind"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-test-depth"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gtao-test-depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
        depth_view
    }

    #[test]
    fn gtao_and_tonemap_shaders_compile_and_agx_properties_hold() {
        let _guard = gpu_lock();
        let (device, queue) = headless_device();

        // 1. Validate gtao.wgsl by constructing all pipelines via Gtao::new.
        let _gtao = Gtao::new(&device);

        // 2. Validate tonemap.wgsl on the GPU and verify AgX invariants:
        //    - agx_tonemap(vec3(0.0)) == vec3(0.0)
        //    - strictly monotonic luminance over HDR grey ramp
        //    - bright saturated red desaturates smoothly toward white
        //    - agx_tonemap_preserve_sdr preserves SDR 0.5 faithfully
        let source = format!(
            "{}\n{}",
            include_str!("tonemap.wgsl"),
            r#"
            @vertex
            fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
                return vec4<f32>(at, 0.0, 1.0);
            }

            @fragment
            fn test_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
                let idx = i32(pos.x);
                let dither = ign_dither(pos.xy);
                // Guard ign_dither stays in [-0.5, 0.5].
                let dither_ok = select(0.0, 1.0, dither >= -0.5 && dither <= 0.5);
                if (idx == 0) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(0.0)), dither_ok);
                } else if (idx == 1) {
                    return vec4<f32>(agx_tonemap(apply_exposure(vec3<f32>(0.18), 0.0)), dither_ok);
                } else if (idx == 2) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(0.5)), dither_ok);
                } else if (idx == 3) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(1.0)), dither_ok);
                } else if (idx == 4) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(4.0)), dither_ok);
                } else if (idx == 5) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(16.0)), dither_ok);
                } else if (idx == 6) {
                    return vec4<f32>(agx_tonemap(vec3<f32>(15.0, 0.0, 0.0)), dither_ok);
                } else {
                    return vec4<f32>(agx_tonemap_preserve_sdr(vec3<f32>(0.5, 0.25, 0.75)), dither_ok);
                }
            }
            "#
        );

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tonemap-test"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tonemap-test"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("test_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("test_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let (tex, view) = create_ao_texture(
            &device,
            [8, 1],
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("tonemap-test"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tonemap-test"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);

        let px = readback_rgba8(&device, &queue, &tex, 8, 1);
        let at = |i: usize| &px[i * 4..i * 4 + 4];

        // Every pixel verified ign_dither in [-0.5, 0.5].
        for i in 0..8 {
            assert_eq!(at(i)[3], 255, "ign_dither out of range at pixel {i}");
        }
        // Black stays strictly zero.
        assert_eq!(&at(0)[..3], &[0, 0, 0], "agx_tonemap(0) must be 0");
        // Strictly monotonic grey ramp (0.0 < 0.18 < 0.5 < 1.0 < 4.0 < 16.0) and achromatic.
        let greys: Vec<u8> = (0..=5)
            .map(|i| {
                let p = at(i);
                assert!(
                    p[0].abs_diff(p[1]) <= 1 && p[1].abs_diff(p[2]) <= 1,
                    "grey {i}: {p:?}"
                );
                p[0]
            })
            .collect();
        for pair in greys.windows(2) {
            assert!(
                pair[0] < pair[1],
                "AgX ramp not strictly monotonic: {greys:?}"
            );
        }
        assert!(greys[5] >= 250, "HDR 16.0 should approach white: {greys:?}");
        // Bright saturated red desaturates smoothly toward white (no clipped pure red).
        let hot_red = at(6);
        assert!(
            hot_red[0] >= 250
                && hot_red[1] >= 80
                && hot_red[2] >= 80
                && hot_red[1].abs_diff(hot_red[2]) <= 3,
            "intense red should desaturate cleanly toward white: {hot_red:?}"
        );
        // Preserve-SDR keeps (0.5, 0.25, 0.75) exact.
        let sdr = at(7);
        assert!(
            sdr[0].abs_diff(128) <= 2 && sdr[1].abs_diff(64) <= 2 && sdr[2].abs_diff(191) <= 2,
            "agx_tonemap_preserve_sdr altered SDR values: {sdr:?}"
        );
    }

    #[test]
    fn gtao_flat_plane_and_background_and_disabled_fallback() {
        let _guard = gpu_lock();
        let (device, queue) = headless_device();
        let size = [128, 128];
        let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
        let inv_proj = proj.inverse();

        let mut gtao = Gtao::new(&device);

        // 1. Flat front-facing plane -> AO ≈ 1.0 (> 0.95).
        let flat_depth = render_synthetic_depth(&device, &queue, size, proj, 0.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-flat"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &flat_depth,
            size,
            proj,
            inv_proj,
            1.0,
            [0.0; 4],
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let [w, h] = targets.ao_size;
        let pixels = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);
        let center_idx = ((h / 2 * w + w / 2) * 4) as usize;
        let center_ao = pixels[center_idx] as f32 / 255.0;
        assert!(
            center_ao > 0.95,
            "flat plane center AO too dark: {center_ao}"
        );
        assert_eq!(
            pixels[center_idx + 1],
            255,
            "disabled contact shadow (.g) must be 1.0"
        );

        // 2. Tilted 35-degree flat plane -> still no false self-occlusion (> 0.95).
        let tilted_depth = render_synthetic_depth(&device, &queue, size, proj, 1.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-tilted"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &tilted_depth,
            size,
            proj,
            inv_proj,
            1.0,
            [0.0; 4],
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let pixels = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);
        let tilted_ao = pixels[((h / 2 * w + w / 2) * 4) as usize] as f32 / 255.0;
        assert!(
            tilted_ao > 0.95,
            "tilted plane center AO too dark: {tilted_ao}"
        );

        // 3. Background pixels (depth == 1.0) -> exact 1.0.
        let sky_depth = render_synthetic_depth(&device, &queue, size, proj, 3.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-sky"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &sky_depth,
            size,
            proj,
            inv_proj,
            1.0,
            [0.0; 4],
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let pixels = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);
        assert_eq!(pixels[((h / 2 * w + w / 2) * 4) as usize], 255);

        // 4. strength <= 0.001 & contact <= 0.001 returns the pre-cleared 1x1 white fallback.
        gtao.forget();
        assert!(gtao.targets.is_none());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-disabled"),
        });
        let _view = gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &flat_depth,
            size,
            proj,
            inv_proj,
            0.0,
            [0.0; 4],
        );
        queue.submit([encoder.finish()]);
        assert!(
            gtao.targets.is_none(),
            "disabled GTAO must not allocate or run passes"
        );
        let fb = readback_rgba8(&device, &queue, &gtao.fallback_tex, 1, 1);
        assert_eq!(fb, vec![255, 255, 255, 255]);
    }

    #[test]
    fn gtao_concave_corner_occludes_crease_more_than_open_face() {
        let _guard = gpu_lock();
        let (device, queue) = headless_device();
        let size = [128, 128];
        let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
        let inv_proj = proj.inverse();

        let corner_depth = render_synthetic_depth(&device, &queue, size, proj, 2.0);
        let mut gtao = Gtao::new(&device);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("gtao-corner"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &corner_depth,
            size,
            proj,
            inv_proj,
            1.0,
            [0.0; 4],
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let [w, h] = targets.ao_size;
        let pixels = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);

        let ao_at = |x: u32, y: u32| pixels[((y * w + x) * 4) as usize] as f32 / 255.0;
        let mid_y = h / 2;
        let open_left = ao_at(w / 6, mid_y);
        let open_right = ao_at(w - w / 6, mid_y);
        let crease = ao_at(w / 2, mid_y);

        assert!(
            open_left > 0.95,
            "open left wall should be unoccluded: {open_left}"
        );
        assert!(
            open_right > 0.95,
            "open right wall should be unoccluded: {open_right}"
        );
        assert!(
            crease + 0.15 < open_left && crease + 0.15 < open_right,
            "90-degree concave crease ({crease:.3}) must be noticeably darker than open faces ({open_left:.3}, {open_right:.3})"
        );
        assert!(
            crease > 0.15 && crease < 0.85,
            "crease AO should be physically bounded: {crease:.3}"
        );
    }

    #[test]
    fn aces_filmic_tonemap_and_gtao_params_packing_hold() {
        let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
        let inv_proj = proj.inverse();
        let light_view = [0.5, 0.7, 0.5099, 0.85];
        let packed = pack_params(
            proj,
            inv_proj,
            [640, 360],
            [320, 180],
            [0.0, 1.0],
            0.65,
            light_view,
        );
        assert_eq!(packed.len(), 48);
        assert_eq!(&packed[44..48], &light_view);

        let _guard = gpu_lock();
        let (device, queue) = headless_device();
        let source = format!(
            "{}\n{}",
            include_str!("tonemap.wgsl"),
            r#"
            @vertex
            fn test_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
                return vec4<f32>(at, 0.0, 1.0);
            }

            @fragment
            fn test_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
                let idx = i32(pos.x);
                if (idx == 0) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(0.0)), 1.0);
                } else if (idx == 1) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(0.18)), 1.0);
                } else if (idx == 2) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(0.5)), 1.0);
                } else if (idx == 3) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(1.0)), 1.0);
                } else if (idx == 4) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(4.0)), 1.0);
                } else if (idx == 5) {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(16.0)), 1.0);
                } else {
                    return vec4<f32>(aces_filmic_tonemap(vec3<f32>(15.0, 0.0, 0.0)), 1.0);
                }
            }
            "#
        );

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aces-tonemap-test"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aces-tonemap-test"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("test_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("test_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let (tex, view) = create_ao_texture(
            &device,
            [7, 1],
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("aces-tonemap-test"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("aces-tonemap-test"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);

        let px = readback_rgba8(&device, &queue, &tex, 7, 1);
        let at = |i: usize| &px[i * 4..i * 4 + 4];
        assert_eq!(&at(0)[..3], &[0, 0, 0], "aces_filmic_tonemap(0) must be 0");

        let greys: Vec<u8> = (0..=5)
            .map(|i| {
                let p = at(i);
                assert!(
                    p[0].abs_diff(p[1]) <= 1 && p[1].abs_diff(p[2]) <= 1,
                    "ACES grey {i} must stay achromatic: {p:?}"
                );
                p[0]
            })
            .collect();
        for pair in greys.windows(2) {
            assert!(
                pair[0] < pair[1],
                "ACES grey ramp must be strictly monotonic: {greys:?}"
            );
        }
        assert!(greys[5] >= 248, "HDR 16.0 should approach white: {greys:?}");

        let hot_red = at(6);
        assert!(
            hot_red[0] >= 240 && hot_red[1] >= 40,
            "intense red should roll off smoothly under ACES: {hot_red:?}"
        );
    }

    #[test]
    fn contact_shadows_ground_concave_occluder_without_flat_plane_self_shadow() {
        let _guard = gpu_lock();
        let (device, queue) = headless_device();
        let size = [128, 128];
        let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
        let inv_proj = proj.inverse();
        let mut gtao = Gtao::new(&device);

        // Directional sun coming from the right (+X) and slightly toward camera (+Z).
        let sun = glam::Vec3::new(0.92, 0.0, 0.39).normalize();
        let light_view = [sun.x, sun.y, sun.z, 1.0];

        // 1. Flat front-facing plane facing the sun -> zero false contact self-shadowing.
        let flat_depth = render_synthetic_depth(&device, &queue, size, proj, 0.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("sscs-flat"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &flat_depth,
            size,
            proj,
            inv_proj,
            0.0,
            light_view,
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let [w, h] = targets.ao_size;
        let flat_px = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);
        let mid_idx = ((h / 2 * w + w / 2) * 4) as usize;
        assert_eq!(
            flat_px[mid_idx], 255,
            "ao_strength == 0 must keep .r unoccluded when only SSCS runs"
        );
        let flat_cs = flat_px[mid_idx + 1] as f32 / 255.0;
        assert!(
            flat_cs > 0.95,
            "flat plane should not self-shadow under SSCS: {flat_cs}"
        );

        // 2. Concave 90-degree corner: left wall just left of crease is occluded by right wall.
        let corner_depth = render_synthetic_depth(&device, &queue, size, proj, 2.0);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("sscs-corner"),
        });
        gtao.draw_with(
            &device,
            &queue,
            &mut encoder,
            &corner_depth,
            size,
            proj,
            inv_proj,
            0.65,
            light_view,
        );
        queue.submit([encoder.finish()]);

        let targets = gtao.targets.as_ref().unwrap();
        let corner_px = readback_rgba8(&device, &queue, &targets.ao_a_tex, w, h);
        let cs_at = |x: u32, y: u32| corner_px[((y * w + x) * 4 + 1) as usize] as f32 / 255.0;
        let mid_y = h / 2;
        let open_left = cs_at(w / 6, mid_y);
        let shadowed_near_crease = (w / 2 - 4..=w / 2 - 1)
            .map(|x| cs_at(x, mid_y))
            .fold(1.0_f32, f32::min);
        assert!(
            open_left > 0.95,
            "open left face far from corner should be unoccluded: {open_left}"
        );
        assert!(
            shadowed_near_crease < 0.7,
            "left face just next to protruding right wall should receive dark SSCS contact shadow: {shadowed_near_crease:.3} (open={open_left:.3})"
        );
    }
}
