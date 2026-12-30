//! Screen-space reflections (SSR) over HDR color, depth, and 1x G-buffer prepass.
//!
//! Uses fullscreen-triangle render passes (no compute shaders or storage textures) so it
//! works across Vulkan, Metal, DX12, and WebGPU.

use glam::{Mat4, Vec3};
use rndr_render::wgpu;

use crate::viewport::bytes;

/// Output and intermediate SSR texture format (`rgb` = reflected HDR colour, `a` = confidence).
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Uniform payload size for `SsrUniform` in `ssr.wgsl`:
/// three `mat4x4<f32>` (48 floats) + three `vec4<f32>` (12 floats) = 60 floats.
const UNIFORM_FLOATS: usize = 60;
const UNIFORM_BYTES: u64 = (UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

/// Default maximum roughness beyond which reflections fade smoothly to zero.
const DEFAULT_MAX_ROUGHNESS: f32 = 0.55;
/// Default maximum world-space raymarch travel distance.
const DEFAULT_MAX_DISTANCE: f32 = 28.0;
/// Default view-space depth thickness threshold for hit acceptance.
const DEFAULT_THICKNESS: f32 = 0.28;

const MIN_DISTANCE: f32 = 0.25;
const MAX_DISTANCE: f32 = 500.0;
const MIN_THICKNESS: f32 = 0.01;
const MAX_THICKNESS: f32 = 10.0;

/// Per-frame camera and quality parameters for [`Ssr`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SsrParams {
    /// World-to-clip matrix (WebGPU `[0, 1]` depth).
    pub view_proj: Mat4,
    /// Clip-to-world inverse matrix matching [`Self::view_proj`].
    pub inv_view_proj: Mat4,
    /// World-to-view right-handed matrix (camera looking down `-Z`).
    pub view: Mat4,
    /// World-space camera position.
    pub eye: Vec3,
    /// Overall reflection intensity in `0.0..=1.0` (`<= 0.0` skips raymarching).
    pub strength: f32,
    /// Surfaces rougher than this fade SSR smoothly to zero (default `0.55`).
    pub max_roughness: f32,
    /// Maximum raymarch travel distance in world units (default `28.0`).
    pub max_distance: f32,
    /// View-space depth thickness threshold in world units (default `0.28`).
    pub thickness: f32,
}

impl Default for SsrParams {
    fn default() -> Self {
        Self {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            view: Mat4::IDENTITY,
            eye: Vec3::ZERO,
            strength: 0.0,
            max_roughness: DEFAULT_MAX_ROUGHNESS,
            max_distance: DEFAULT_MAX_DISTANCE,
            thickness: DEFAULT_THICKNESS,
        }
    }
}

/// Two-pass screen-space reflections: raymarch trace followed by roughness-guided resolve.
pub(crate) struct Ssr {
    trace_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    trace_pipeline: wgpu::RenderPipeline,
    resolve_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    linear_sampler: wgpu::Sampler,
    neutral_tex: wgpu::Texture,
    neutral_view: wgpu::TextureView,
    neutral_ready: bool,
    active: bool,
    targets: Option<Targets>,
}

struct Targets {
    size: [u32; 2],
    #[expect(dead_code, reason = "texture kept alive for view")]
    trace_tex: wgpu::Texture,
    trace_view: wgpu::TextureView,
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    resolve_tex: wgpu::Texture,
    resolve_view: wgpu::TextureView,
}

impl Ssr {
    /// Create SSR render pipelines, uniform buffer, linear sampler, and 1x1 neutral fallback.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-ssr"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ssr.wgsl").into()),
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
        let float_tex = |binding| {
            entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        };
        let depth_entry = entry(
            2,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );
        let sampler_entry = entry(
            4,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        );

        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-ssr-trace"),
            entries: &[
                uniform_entry,
                float_tex(1),
                depth_entry,
                float_tex(3),
                sampler_entry,
                float_tex(6),
            ],
        });
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-ssr-resolve"),
            entries: &[uniform_entry, depth_entry, float_tex(3), float_tex(5)],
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
                    entry_point: Some("ssr_vs"),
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

        let trace_pipeline = make_pipeline("motion-ssr-trace", &trace_layout, "ssr_trace_fs");
        let resolve_pipeline =
            make_pipeline("motion-ssr-resolve", &resolve_layout, "ssr_resolve_fs");

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-ssr-params"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-ssr-linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        #[cfg(test)]
        let neutral_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC;
        #[cfg(not(test))]
        let neutral_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;

        let (neutral_tex, neutral_view) = create_ssr_texture(device, [1, 1], neutral_usage);

        Self {
            trace_layout,
            resolve_layout,
            trace_pipeline,
            resolve_pipeline,
            uniform,
            linear_sampler,
            neutral_tex,
            neutral_view,
            neutral_ready: false,
            active: false,
            targets: None,
        }
    }

    /// Release resolution-dependent targets when the viewport resizes.
    pub(crate) fn forget(&mut self) {
        self.targets = None;
        self.active = false;
    }

    /// Trace and roughness-resolve screen-space reflections for the current frame.
    ///
    /// When `params.strength <= 0.001` or either dimension is zero, no GPU raymarch passes
    /// are recorded and [`Self::view`] returns the 1x1 transparent black neutral texture.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        params: &SsrParams,
        hdr_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        normal_roughness_view: &wgpu::TextureView,
        f0_view: &wgpu::TextureView,
    ) {
        if !self.neutral_ready {
            // 1x1 Rgba16Float transparent black (4 x f16 zero = 8 zero bytes).
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.neutral_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &[0u8; 8],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(8),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            self.neutral_ready = true;
        }

        let packed = pack_uniform(params, width, height);
        let sanitized_strength = packed[51];
        if sanitized_strength <= 0.001 || width == 0 || height == 0 {
            self.active = false;
            return;
        }

        let size = [width, height];
        let needs_alloc = self.targets.as_ref().is_none_or(|t| t.size != size);
        if needs_alloc {
            let trace_usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            #[cfg(test)]
            let resolve_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let resolve_usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

            let (trace_tex, trace_view) = create_ssr_texture(device, size, trace_usage);
            let (resolve_tex, resolve_view) = create_ssr_texture(device, size, resolve_usage);
            self.targets = Some(Targets {
                size,
                trace_tex,
                trace_view,
                resolve_tex,
                resolve_view,
            });
        }

        let targets = self.targets.as_ref().expect("SSR targets just allocated");
        queue.write_buffer(&self.uniform, 0, &bytes(&packed));

        let trace_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-ssr-trace"),
            layout: &self.trace_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(normal_roughness_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(f0_view),
                },
            ],
        });

        let resolve_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-ssr-resolve"),
            layout: &self.resolve_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(normal_roughness_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&targets.trace_view),
                },
            ],
        });

        // Pass 1: Raymarch screen-space reflections into `trace_view`.
        run_fullscreen_pass(
            encoder,
            "motion-ssr-trace",
            &targets.trace_view,
            &self.trace_pipeline,
            &trace_bind,
        );
        // Pass 2: Roughness-guided 3x3 edge-preserving resolve into `resolve_view`.
        run_fullscreen_pass(
            encoder,
            "motion-ssr-resolve",
            &targets.resolve_view,
            &self.resolve_pipeline,
            &resolve_bind,
        );

        self.active = true;
    }

    /// Resolved `Rgba16Float` SSR texture view (`rgb` = reflected HDR colour, `a` = blend weight).
    ///
    /// Returns [`Self::neutral_view`] when SSR has not rendered or is disabled.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        if self.active {
            if let Some(targets) = &self.targets {
                return &targets.resolve_view;
            }
        }
        &self.neutral_view
    }

    /// 1x1 transparent black `(0, 0, 0, 0)` `Rgba16Float` fallback view when SSR is disabled.
    #[cfg(test)]
    pub(crate) fn neutral_view(&self) -> &wgpu::TextureView {
        &self.neutral_view
    }

    /// Linear clamp-to-edge sampler for sampling the resolved SSR texture in the composite pass.
    #[cfg(test)]
    pub(crate) fn sampler(&self) -> &wgpu::Sampler {
        &self.linear_sampler
    }

    #[cfg(test)]
    fn active_texture(&self) -> (&wgpu::Texture, u32, u32) {
        if self.active {
            if let Some(targets) = &self.targets {
                return (&targets.resolve_tex, targets.size[0], targets.size[1]);
            }
        }
        (&self.neutral_tex, 1, 1)
    }
}

fn create_ssr_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-ssr"),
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

/// Sanitize and pack [`SsrParams`] into the 60-float uniform layout expected by `ssr.wgsl`.
pub(crate) fn pack_uniform(params: &SsrParams, width: u32, height: u32) -> [f32; UNIFORM_FLOATS] {
    let matrices_ok =
        params.view_proj.is_finite() && params.inv_view_proj.is_finite() && params.view.is_finite();
    let eye_ok = params.eye.is_finite();

    let view_proj = if matrices_ok {
        params.view_proj
    } else {
        Mat4::IDENTITY
    };
    let inv_view_proj = if matrices_ok {
        params.inv_view_proj
    } else {
        Mat4::IDENTITY
    };
    let view = if matrices_ok {
        params.view
    } else {
        Mat4::IDENTITY
    };
    let eye = if eye_ok { params.eye } else { Vec3::ZERO };

    let strength = if matrices_ok && eye_ok && params.strength.is_finite() {
        params.strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let max_roughness = if params.max_roughness.is_finite() {
        params.max_roughness.clamp(0.0, 1.0)
    } else {
        DEFAULT_MAX_ROUGHNESS
    };
    let max_distance = if params.max_distance.is_finite() && params.max_distance > 0.0 {
        params.max_distance.clamp(MIN_DISTANCE, MAX_DISTANCE)
    } else {
        DEFAULT_MAX_DISTANCE
    };
    let thickness = if params.thickness.is_finite() && params.thickness > 0.0 {
        params.thickness.clamp(MIN_THICKNESS, MAX_THICKNESS)
    } else {
        DEFAULT_THICKNESS
    };

    let w = width.max(1) as f32;
    let h = height.max(1) as f32;

    let mut out = [0.0f32; UNIFORM_FLOATS];
    out[0..16].copy_from_slice(&view_proj.to_cols_array());
    out[16..32].copy_from_slice(&inv_view_proj.to_cols_array());
    out[32..48].copy_from_slice(&view.to_cols_array());
    out[48..52].copy_from_slice(&[eye.x, eye.y, eye.z, strength]);
    out[52..56].copy_from_slice(&[w, h, 1.0 / w, 1.0 / h]);
    out[56..60].copy_from_slice(&[max_roughness, max_distance, thickness, 0.0]);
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
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
    use std::sync::{mpsc, Arc, Mutex};

    use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
    use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects};

    use super::*;

    fn align_256(bytes: u32) -> u32 {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        bytes.div_ceil(align) * align
    }

    fn f16_to_f32(bits: u16) -> f32 {
        let sign = u32::from((bits >> 15) & 1) << 31;
        let exp = u32::from((bits >> 10) & 0x1f);
        let frac = u32::from(bits & 0x3ff);
        let f32_bits = if exp == 0 {
            if frac == 0 {
                sign
            } else {
                let mut e = 127 - 14;
                let mut f = frac;
                while (f & 0x400) == 0 {
                    f <<= 1;
                    e -= 1;
                }
                f &= 0x3ff;
                sign | (e << 23) | (f << 13)
            }
        } else if exp == 31 {
            sign | (0xff << 23) | (frac << 13)
        } else {
            sign | ((exp + (127 - 15)) << 23) | (frac << 13)
        };
        f32::from_bits(f32_bits)
    }

    #[test]
    fn ssr_params_default_has_sane_values() {
        let p = SsrParams::default();
        assert_eq!(p.strength, 0.0);
        assert!(p.max_roughness > 0.0 && p.max_roughness < 1.0);
        assert!(p.max_distance > 1.0);
        assert!(p.thickness > 0.0);
        assert!(p.view_proj.is_finite());
        assert!(p.inv_view_proj.is_finite());
        assert!(p.view.is_finite());
    }

    #[test]
    fn pack_uniform_sanitizes_ranges_thickness_and_non_finite_inputs() {
        let eye = Vec3::new(0.0, 1.5, 4.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(0.0, 0.5, 0.0), Vec3::Y);
        let proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0);
        let view_proj = proj * view;
        let inv_view_proj = view_proj.inverse();

        // Out-of-range parameters are clamped cleanly.
        let clamped = pack_uniform(
            &SsrParams {
                view_proj,
                inv_view_proj,
                view,
                eye,
                strength: 2.5,
                max_roughness: 1.7,
                max_distance: -5.0,
                thickness: 0.0,
            },
            128,
            64,
        );
        assert!(clamped.iter().all(|v| v.is_finite()));
        assert_eq!(clamped[48..52], [0.0, 1.5, 4.0, 1.0]);
        assert_eq!(clamped[52..54], [128.0, 64.0]);
        assert!((clamped[54] - 1.0 / 128.0).abs() < 1e-6);
        assert!((clamped[55] - 1.0 / 64.0).abs() < 1e-6);
        assert_eq!(clamped[56], 1.0);
        assert_eq!(clamped[57], DEFAULT_MAX_DISTANCE);
        assert_eq!(clamped[58], DEFAULT_THICKNESS);

        // Very small positive thickness clamps to MIN_THICKNESS (never zero).
        let tiny_thick = pack_uniform(
            &SsrParams {
                view_proj,
                inv_view_proj,
                view,
                eye,
                strength: -0.5,
                max_roughness: -0.2,
                max_distance: 0.01,
                thickness: 1e-6,
            },
            0,
            0,
        );
        assert!(tiny_thick.iter().all(|v| v.is_finite()));
        assert_eq!(tiny_thick[51], 0.0);
        assert_eq!(tiny_thick[52..56], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(tiny_thick[56], 0.0);
        assert_eq!(tiny_thick[57], MIN_DISTANCE);
        assert_eq!(tiny_thick[58], MIN_THICKNESS);

        // Non-finite matrices fall back to identity and disable strength.
        let nan_mat = Mat4::from_cols_array(&[f32::NAN; 16]);
        let guarded = pack_uniform(
            &SsrParams {
                view_proj: nan_mat,
                inv_view_proj,
                view,
                eye: Vec3::new(f32::INFINITY, 0.0, 0.0),
                strength: 1.0,
                max_roughness: f32::NAN,
                max_distance: f32::INFINITY,
                thickness: f32::NEG_INFINITY,
            },
            64,
            64,
        );
        assert!(guarded.iter().all(|v| v.is_finite()));
        assert_eq!(&guarded[0..16], &Mat4::IDENTITY.to_cols_array());
        assert_eq!(&guarded[16..32], &Mat4::IDENTITY.to_cols_array());
        assert_eq!(&guarded[32..48], &Mat4::IDENTITY.to_cols_array());
        assert_eq!(guarded[48..52], [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(guarded[56], DEFAULT_MAX_ROUGHNESS);
        assert_eq!(guarded[57], DEFAULT_MAX_DISTANCE);
        assert_eq!(guarded[58], DEFAULT_THICKNESS);
    }

    struct Capture {
        device: wgpu::Device,
        buffer: wgpu::Buffer,
        width: u32,
        height: u32,
        bytes_per_row: u32,
    }

    struct SyntheticRun {
        width: u32,
        height: u32,
        floor_roughness: f32,
        strength: f32,
        capture: Option<Capture>,
    }

    struct SsrTestEffect {
        ssr: Option<Ssr>,
        shared: Arc<Mutex<SyntheticRun>>,
    }

    /// Renders a synthetic analytical scene (floor at `y = 0`, bright HDR red wall at `z = -2`,
    /// sky elsewhere) into HDR color (`Rgba16Float`), normal+roughness (`Rgba8Unorm`), and depth
    /// (`Depth32Float`), then executes [`Ssr::render`] and copies the output for CPU readback.
    const SYNTHETIC_SCENE_WGSL: &str = r#"
        struct SceneParams {
            view_proj: mat4x4<f32>,
            inv_view_proj: mat4x4<f32>,
            eye_rough: vec4<f32>,
        }
        @group(0) @binding(0) var<uniform> sc: SceneParams;

        struct VsOut {
            @builtin(position) clip: vec4<f32>,
            @location(0) uv: vec2<f32>,
        }

        @vertex
        fn vs(@builtin(vertex_index) i: u32) -> VsOut {
            let at = vec2<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
            return VsOut(vec4<f32>(at, 0.0, 1.0), vec2<f32>(at.x * 0.5 + 0.5, 0.5 - at.y * 0.5));
        }

        struct FragOut {
            @location(0) hdr: vec4<f32>,
            @location(1) nr: vec4<f32>,
            @builtin(frag_depth) depth: f32,
        }

        @fragment
        fn fs(in: VsOut) -> FragOut {
            let ndc = vec4<f32>(in.uv.x * 2.0 - 1.0, (1.0 - in.uv.y) * 2.0 - 1.0, 1.0, 1.0);
            let far_w = sc.inv_view_proj * ndc;
            let far_pos = far_w.xyz / far_w.w;
            let eye = sc.eye_rough.xyz;
            let dir = normalize(far_pos - eye);

            var best_t = 1e20;
            var hit_kind: u32 = 0u; // 0 = sky, 1 = floor, 2 = red wall
            var hit_pos = vec3<f32>(0.0);

            // Floor plane at y = 0, z in [-2, 4], x in [-6, 6].
            if (dir.y < -1e-4) {
                let t = -eye.y / dir.y;
                let p = eye + dir * t;
                if (t > 0.0 && t < best_t && p.z >= -2.0 && p.z <= 4.0 && abs(p.x) <= 6.0) {
                    best_t = t;
                    hit_kind = 1u;
                    hit_pos = p;
                }
            }

            // Bright red vertical wall at z = -2, y in [0, 5], x in [-6, 6].
            if (dir.z < -1e-4) {
                let t = (-2.0 - eye.z) / dir.z;
                let p = eye + dir * t;
                if (t > 0.0 && t < best_t && p.y >= 0.0 && p.y <= 5.0 && abs(p.x) <= 6.0) {
                    best_t = t;
                    hit_kind = 2u;
                    hit_pos = p;
                }
            }

            if (hit_kind == 2u) {
                let clip = sc.view_proj * vec4<f32>(hit_pos, 1.0);
                return FragOut(
                    vec4<f32>(2.5, 0.1, 0.08, 1.0),
                    vec4<f32>(0.5, 0.5, 1.0, 1.0),
                    clamp(clip.z / clip.w, 0.0, 1.0),
                );
            }
            if (hit_kind == 1u) {
                let clip = sc.view_proj * vec4<f32>(hit_pos, 1.0);
                return FragOut(
                    vec4<f32>(0.05, 0.05, 0.06, 1.0),
                    vec4<f32>(0.5, 1.0, 0.5, sc.eye_rough.w),
                    clamp(clip.z / clip.w, 0.0, 1.0),
                );
            }
            return FragOut(
                vec4<f32>(0.1, 0.15, 0.3, 1.0),
                vec4<f32>(0.5, 1.0, 0.5, 1.0),
                1.0,
            );
        }
    "#;

    impl GpuEffect for SsrTestEffect {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            let mut state = self.shared.lock().unwrap();
            let width = state.width;
            let height = state.height;
            let floor_roughness = state.floor_roughness;
            let strength = state.strength;

            let ssr = self.ssr.get_or_insert_with(|| Ssr::new(cx.device));

            let eye = Vec3::new(0.0, 1.5, 4.0);
            let target = Vec3::new(0.0, 0.5, 0.0);
            let aspect = width as f32 / height as f32;
            let view = Mat4::look_at_rh(eye, target, Vec3::Y);
            let proj = Mat4::perspective_rh(0.8, aspect, 0.1, 100.0);
            let view_proj = proj * view;
            let inv_view_proj = view_proj.inverse();

            // Allocate synthetic G-buffer + HDR color textures.
            let make_tex = |label, format| {
                let tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                (tex, view)
            };

            let (_hdr_tex, hdr_view) = make_tex("ssr-test-hdr", wgpu::TextureFormat::Rgba16Float);
            let (_nr_tex, nr_view) = make_tex("ssr-test-nr", wgpu::TextureFormat::Rgba8Unorm);
            let (_depth_tex, depth_view) =
                make_tex("ssr-test-depth", wgpu::TextureFormat::Depth32Float);

            let scene_module = cx
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("ssr-test-scene"),
                    source: wgpu::ShaderSource::Wgsl(SYNTHETIC_SCENE_WGSL.into()),
                });
            let scene_layout =
                cx.device
                    .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("ssr-test-scene"),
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
            let scene_pipeline_layout =
                cx.device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("ssr-test-scene"),
                        bind_group_layouts: &[Some(&scene_layout)],
                        immediate_size: 0,
                    });
            let scene_pipeline =
                cx.device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("ssr-test-scene"),
                        layout: Some(&scene_pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &scene_module,
                            entry_point: Some("vs"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &scene_module,
                            entry_point: Some("fs"),
                            compilation_options: Default::default(),
                            targets: &[
                                Some(wgpu::ColorTargetState {
                                    format: wgpu::TextureFormat::Rgba16Float,
                                    blend: None,
                                    write_mask: wgpu::ColorWrites::ALL,
                                }),
                                Some(wgpu::ColorTargetState {
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    blend: None,
                                    write_mask: wgpu::ColorWrites::ALL,
                                }),
                            ],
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

            let mut scene_data = [0.0f32; 36];
            scene_data[0..16].copy_from_slice(&view_proj.to_cols_array());
            scene_data[16..32].copy_from_slice(&inv_view_proj.to_cols_array());
            scene_data[32..36].copy_from_slice(&[eye.x, eye.y, eye.z, floor_roughness]);
            let scene_buf = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ssr-test-scene-uniform"),
                size: (scene_data.len() * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            cx.queue.write_buffer(&scene_buf, 0, &bytes(&scene_data));
            let scene_bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssr-test-scene-bind"),
                layout: &scene_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene_buf.as_entire_binding(),
                }],
            });

            {
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ssr-test-scene"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: &hdr_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: &nr_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                    ],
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
                pass.set_pipeline(&scene_pipeline);
                pass.set_bind_group(0, &scene_bind, &[]);
                pass.draw(0..3, 0..1);
            }

            let f0_tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ssr-test-f0"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let f0_pixels = vec![255u8; (width * height * 4) as usize];
            cx.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &f0_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &f0_pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let f0_view = f0_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let params = SsrParams {
                view_proj,
                inv_view_proj,
                view,
                eye,
                strength,
                ..SsrParams::default()
            };
            ssr.render(
                cx.device,
                cx.queue,
                cx.encoder,
                width,
                height,
                &params,
                &hdr_view,
                &depth_view,
                &nr_view,
                &f0_view,
            );

            // Verify accessor APIs return valid views/samplers.
            let _ = ssr.view();
            let _ = ssr.neutral_view();
            let _ = ssr.sampler();

            let (out_tex, out_w, out_h) = ssr.active_texture();
            let bytes_per_row = align_256(out_w * 8);
            let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ssr-test-readback"),
                size: u64::from(bytes_per_row) * u64::from(out_h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            cx.encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: out_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(out_h),
                    },
                },
                wgpu::Extent3d {
                    width: out_w,
                    height: out_h,
                    depth_or_array_layers: 1,
                },
            );

            state.capture = Some(Capture {
                device: cx.device.clone(),
                buffer,
                width: out_w,
                height: out_h,
                bytes_per_row,
            });
        }
    }

    struct SsrRig {
        app: App,
        gpu: Exporter,
        shared: Arc<Mutex<SyntheticRun>>,
        _gpu_guard: std::sync::MutexGuard<'static, ()>,
    }

    impl SsrRig {
        fn new() -> Self {
            let gpu_guard = crate::test_gpu_lock();
            let shared = Arc::new(Mutex::new(SyntheticRun {
                width: 64,
                height: 64,
                floor_roughness: 0.05,
                strength: 1.0,
                capture: None,
            }));
            let mut app = App::new();
            let world = app.world_mut();
            world.insert_resource(WindowArea::new(16.0, 16.0));
            let mut effects = GpuEffects::new();
            effects.insert(
                1,
                SsrTestEffect {
                    ssr: None,
                    shared: Arc::clone(&shared),
                },
            );
            world.insert_resource(effects);
            world.spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },
                EffectSlot::new(1),
            ));
            let gpu = Exporter::new().expect("a headless graphics adapter");
            Self {
                app,
                gpu,
                shared,
                _gpu_guard: gpu_guard,
            }
        }

        fn run(&mut self, floor_roughness: f32, strength: f32) -> (u32, u32, Vec<[f32; 4]>) {
            {
                let mut state = self.shared.lock().unwrap();
                state.floor_roughness = floor_roughness;
                state.strength = strength;
                state.capture = None;
            }
            self.app.update();
            let frame = rndr_paint::frame(&mut self.app);
            self.gpu
                .render_frame(Some(self.app.world()), &frame, 16, 16, 1.0)
                .expect("headless render_frame succeeded");

            let capture = self
                .shared
                .lock()
                .unwrap()
                .capture
                .take()
                .expect("SSR readback capture populated");

            let slice = capture.buffer.slice(..);
            let (tx, rx) = mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            capture
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("device poll");
            rx.recv().unwrap().expect("buffer map");

            let mapped = slice.get_mapped_range().expect("mapped range");
            let mut pixels = Vec::with_capacity((capture.width * capture.height) as usize);
            for y in 0..capture.height {
                let row = &mapped[(y * capture.bytes_per_row) as usize..];
                for x in 0..capture.width {
                    let i = (x * 8) as usize;
                    let r = f16_to_f32(u16::from_le_bytes([row[i], row[i + 1]]));
                    let g = f16_to_f32(u16::from_le_bytes([row[i + 2], row[i + 3]]));
                    let b = f16_to_f32(u16::from_le_bytes([row[i + 4], row[i + 5]]));
                    let a = f16_to_f32(u16::from_le_bytes([row[i + 6], row[i + 7]]));
                    pixels.push([r, g, b, a]);
                }
            }
            drop(mapped);
            capture.buffer.unmap();
            (capture.width, capture.height, pixels)
        }
    }

    #[test]
    fn ssr_gpu_reflects_red_wall_on_smooth_floor_and_zeros_matte_or_disabled() {
        let mut rig = SsrRig::new();

        // 1. Mirror-smooth floor (roughness = 0.05) reflects the bright red HDR wall in upper half.
        let (w, h, mirror_px) = rig.run(0.05, 1.0);
        assert_eq!((w, h), (64, 64));
        for px in &mirror_px {
            assert!(
                px.iter().all(|c| c.is_finite() && *c >= 0.0),
                "non-finite/negative SSR output: {px:?}"
            );
        }
        let sample_idx = ((h * 70 / 100) * w + (w / 2)) as usize;
        let mirror_floor = mirror_px[sample_idx];
        assert!(
            mirror_floor[0] > 0.4,
            "expected bright red reflection on smooth floor, got {mirror_floor:?}"
        );
        assert!(
            mirror_floor[3] > 0.2,
            "expected reflection confidence > 0.2 on smooth floor, got {mirror_floor:?}"
        );
        assert!(
            mirror_floor[0] > mirror_floor[1] * 2.0,
            "expected reflected colour strongly red-dominant, got {mirror_floor:?}"
        );

        // Matte upper-half red wall (roughness = 1.0) should not emit SSR.
        let wall_idx = ((h / 4) * w + (w / 2)) as usize;
        let wall_px = mirror_px[wall_idx];
        assert!(
            wall_px[3] < 0.01,
            "expected matte wall to have zero SSR weight, got {wall_px:?}"
        );

        // 2. Glossy floor (roughness = 0.30) still reflects red through the 3x3 resolve pass,
        //    with lower confidence than the mirror floor due to roughness fade.
        let (_, _, glossy_px) = rig.run(0.30, 1.0);
        let glossy_floor = glossy_px[sample_idx];
        assert!(
            glossy_floor[0] > 0.4 && glossy_floor[0] > glossy_floor[1] * 2.0,
            "expected glossy floor to reflect red wall, got {glossy_floor:?}"
        );
        assert!(
            glossy_floor[3] > 0.05 && glossy_floor[3] < mirror_floor[3],
            "expected glossy floor confidence ({}) in (0.05, mirror={})",
            glossy_floor[3],
            mirror_floor[3]
        );

        // 3. Matte floor (roughness = 0.95) produces zero reflection.
        let (_, _, matte_px) = rig.run(0.95, 1.0);
        let matte_floor = matte_px[sample_idx];
        assert!(
            matte_floor[3] < 0.01 && matte_floor[0] < 0.01,
            "expected matte floor to produce zero reflection, got {matte_floor:?}"
        );

        // 4. Disabled SSR (strength = 0.0) skips raymarching and returns the 1x1 neutral view.
        let (nw, nh, neutral_px) = rig.run(0.05, 0.0);
        assert_eq!((nw, nh), (1, 1));
        assert_eq!(neutral_px[0], [0.0, 0.0, 0.0, 0.0]);
    }
}
