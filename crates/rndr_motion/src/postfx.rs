//! Cinematic post-processing pass: Bokeh DoF, camera motion blur, chromatic aberration,
//! vignette, film grain, and Lift/Gamma/Gain + temperature/tint color grading.
//!
//! Uses a single fullscreen-triangle fragment pass (no compute shaders or storage textures)
//! so it works identically across Vulkan, Metal, DX12, WebGPU, and WebGL2.

use glam::{Mat4, Vec4};
use rndr_render::wgpu;

use crate::scene::PostProcess;
use crate::viewport::bytes;

/// Output HDR post-processing texture format.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Uniform payload size for `PostFxUniform` in `postfx.wgsl`:
/// two `mat4x4<f32>` (32 floats) + seven `vec4<f32>` (28 floats) = 60 floats (240 bytes).
const UNIFORM_FLOATS: usize = 60;
const UNIFORM_BYTES: u64 = (UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

const DEFAULT_NEAR: f32 = 0.05;
const DEFAULT_FAR: f32 = 200.0;
const DEFAULT_FOCUS_DIST: f32 = 5.0;
const DEFAULT_MAX_BLUR: f32 = 10.0;

/// Per-frame camera matrices and authored [`PostProcess`] controls for [`PostFx`].
#[allow(dead_code)] // Wired into viewport.rs during Phase 2 integration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PostFxFrameParams {
    /// Authored cinematic post-processing settings.
    pub post: PostProcess,
    /// Clip-to-world inverse camera matrix (`(projection * view).inverse()`).
    pub inv_view_proj: Mat4,
    /// Previous frame's world-to-clip matrix for camera motion blur velocity.
    /// When equal to the current `view_proj`, screen velocity is zero.
    pub prev_view_proj: Mat4,
    /// Negative row 2 of the current camera view matrix (`dot(view_z_row, vec4(world, 1.0))` = positive linear depth).
    pub view_z_row: Vec4,
    /// Camera near clip plane distance in world units.
    pub near: f32,
    /// Camera far clip plane distance in world units.
    pub far: f32,
}

impl Default for PostFxFrameParams {
    fn default() -> Self {
        Self {
            post: PostProcess::neutral(),
            inv_view_proj: Mat4::IDENTITY,
            prev_view_proj: Mat4::IDENTITY,
            view_z_row: Vec4::new(0.0, 0.0, -1.0, 0.0),
            near: DEFAULT_NEAR,
            far: DEFAULT_FAR,
        }
    }
}

/// Sanitize and clamp a scalar float, falling back to `default` for NaN/infinity.
fn finite_clamp(v: f32, default: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

/// Sanitize and pack [`PostFxFrameParams`] into the 60-float uniform layout matching `postfx.wgsl`.
///
/// Layout (240 bytes, 16-byte aligned):
/// - `0..16`:  `inv_view_proj: mat4x4<f32>`
/// - `16..32`: `prev_view_proj: mat4x4<f32>`
/// - `32..36`: `view_z_row: vec4<f32>`
/// - `36..40`: `dof_motion: vec4<f32>` (`dof_focus_distance`, `dof_aperture`, `dof_max_blur`, `motion_blur`)
/// - `40..44`: `lens_grain: vec4<f32>` (`vignette`, `chromatic_aberration`, `film_grain`, `grain_time`)
/// - `44..48`: `grade_basic: vec4<f32>` (`contrast`, `saturation`, `temperature`, `tint`)
/// - `48..52`: `lift_w: vec4<f32>` (`lift[0]`, `lift[1]`, `lift[2]`, `width`)
/// - `52..56`: `gamma_h: vec4<f32>` (`gamma[0]`, `gamma[1]`, `gamma[2]`, `height`)
/// - `56..60`: `gain_far: vec4<f32>` (`gain[0]`, `gain[1]`, `gain[2]`, `far`)
#[allow(dead_code)] // Wired into viewport.rs during Phase 2 integration.
pub(crate) fn pack_uniform(
    params: &PostFxFrameParams,
    width: u32,
    height: u32,
) -> [f32; UNIFORM_FLOATS] {
    let inv_ok = params.inv_view_proj.is_finite();
    let prev_ok = params.prev_view_proj.is_finite();
    let z_ok = params.view_z_row.is_finite();

    let inv_view_proj = if inv_ok {
        params.inv_view_proj
    } else {
        Mat4::IDENTITY
    };
    let prev_view_proj = if prev_ok {
        params.prev_view_proj
    } else {
        Mat4::IDENTITY
    };
    let view_z_row = if z_ok {
        params.view_z_row
    } else {
        Vec4::new(0.0, 0.0, -1.0, 0.0)
    };

    let near = finite_clamp(params.near, DEFAULT_NEAR, 1e-4, 1_000.0);
    let far = if params.far.is_finite() && params.far > near {
        params.far.clamp(near + 1e-3, 100_000.0)
    } else {
        (near + 199.95).max(DEFAULT_FAR)
    };

    let post = params.post;
    let dof_focus_distance = finite_clamp(
        post.dof_focus_distance,
        DEFAULT_FOCUS_DIST,
        near.max(0.05),
        far,
    );
    let dof_aperture = if inv_ok && z_ok {
        finite_clamp(post.dof_aperture, 0.0, 0.0, 4.0)
    } else {
        0.0
    };
    let dof_max_blur = finite_clamp(post.dof_max_blur, DEFAULT_MAX_BLUR, 0.0, 64.0);
    let motion_blur = if inv_ok && prev_ok {
        finite_clamp(post.motion_blur, 0.0, 0.0, 2.0)
    } else {
        0.0
    };

    let vignette = finite_clamp(post.vignette, 0.0, 0.0, 1.0);
    let chromatic_aberration = finite_clamp(post.chromatic_aberration, 0.0, 0.0, 2.0);
    let film_grain = finite_clamp(post.film_grain, 0.0, 0.0, 1.0);
    let grain_time = if post.grain_time.is_finite() {
        post.grain_time.rem_euclid(10_000.0)
    } else {
        0.0
    };

    let contrast = finite_clamp(post.contrast, 1.0, 0.1, 4.0);
    let saturation = finite_clamp(post.saturation, 1.0, 0.0, 4.0);
    let temperature = finite_clamp(post.temperature, 0.0, -1.0, 1.0);
    let tint = finite_clamp(post.tint, 0.0, -1.0, 1.0);

    let lift = [
        finite_clamp(post.lift[0], 0.0, -1.0, 1.0),
        finite_clamp(post.lift[1], 0.0, -1.0, 1.0),
        finite_clamp(post.lift[2], 0.0, -1.0, 1.0),
    ];
    let gamma = [
        finite_clamp(post.gamma[0], 1.0, 0.05, 4.0),
        finite_clamp(post.gamma[1], 1.0, 0.05, 4.0),
        finite_clamp(post.gamma[2], 1.0, 0.05, 4.0),
    ];
    let gain = [
        finite_clamp(post.gain[0], 1.0, 0.0, 4.0),
        finite_clamp(post.gain[1], 1.0, 0.0, 4.0),
        finite_clamp(post.gain[2], 1.0, 0.0, 4.0),
    ];

    let w = width.max(1) as f32;
    let h = height.max(1) as f32;

    let mut out = [0.0f32; UNIFORM_FLOATS];
    out[0..16].copy_from_slice(&inv_view_proj.to_cols_array());
    out[16..32].copy_from_slice(&prev_view_proj.to_cols_array());
    out[32..36].copy_from_slice(&view_z_row.to_array());
    out[36..40].copy_from_slice(&[dof_focus_distance, dof_aperture, dof_max_blur, motion_blur]);
    out[40..44].copy_from_slice(&[vignette, chromatic_aberration, film_grain, grain_time]);
    out[44..48].copy_from_slice(&[contrast, saturation, temperature, tint]);
    out[48..52].copy_from_slice(&[lift[0], lift[1], lift[2], w]);
    out[52..56].copy_from_slice(&[gamma[0], gamma[1], gamma[2], h]);
    out[56..60].copy_from_slice(&[gain[0], gain[1], gain[2], far]);
    out
}

/// Resolution-dependent `Rgba16Float` output texture and view for [`PostFx`].
struct OutputTarget {
    size: [u32; 2],
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Single-pass cinematic HDR post-processing renderer.
#[allow(dead_code)] // Wired into viewport.rs during Phase 2 integration.
pub(crate) struct PostFx {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    linear_sampler: wgpu::Sampler,
    target: Option<OutputTarget>,
}

#[allow(dead_code)] // Wired into viewport.rs during Phase 2 integration.
impl PostFx {
    /// Creates the post-processing render pipeline, uniform buffer, and linear sampler.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-postfx"),
            source: wgpu::ShaderSource::Wgsl(include_str!("postfx.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-postfx"),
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
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-postfx"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-postfx"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("postfx_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("postfx_fs"),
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
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-postfx-params"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-postfx-linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            layout,
            pipeline,
            uniform,
            linear_sampler,
            target: None,
        }
    }

    /// Drops the resolution-dependent `Rgba16Float` output texture (e.g. on viewport resize).
    pub(crate) fn forget(&mut self) {
        self.target = None;
    }

    /// Applies the cinematic post-processing pass over `color_view` and `depth_view`.
    ///
    /// Returns `None` immediately (with zero GPU pass overhead) when `params.post.is_neutral()`
    /// or either dimension is zero. Otherwise allocates/reuses an `Rgba16Float` output target,
    /// records the fullscreen-triangle `postfx_fs` pass, and returns `Some(&output_view)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        params: &PostFxFrameParams,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
    ) -> Option<&wgpu::TextureView> {
        if params.post.is_neutral() || width == 0 || height == 0 {
            return None;
        }

        let size = [width, height];
        let needs_alloc = self.target.as_ref().is_none_or(|t| t.size != size);
        if needs_alloc {
            #[cfg(test)]
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("motion-postfx-output"),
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
            self.target = Some(OutputTarget {
                size,
                texture,
                view,
            });
        }

        let packed = pack_uniform(params, width, height);
        queue.write_buffer(&self.uniform, 0, &bytes(&packed));

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-postfx"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
            ],
        });

        let target = self.target.as_ref().expect("postfx target just allocated");
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-postfx"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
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
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        Some(&target.view)
    }

    #[cfg(test)]
    fn output_texture(&self) -> Option<(&wgpu::Texture, u32, u32)> {
        self.target
            .as_ref()
            .map(|t| (&t.texture, t.size[0], t.size[1]))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{mpsc, Arc, Mutex};

    use glam::Vec3;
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
    fn post_process_neutral_is_identity_and_pack_uniform_sanitizes() {
        assert!(PostProcess::neutral().is_neutral());
        assert!(!PostProcess::cinematic().is_neutral());

        let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let proj = Mat4::perspective_rh(0.8, 1.0, 0.1, 100.0);
        let vp = proj * view;
        let inv_vp = vp.inverse();
        let view_z_row = -view.row(2);

        // 1. Valid values pack cleanly into their exact uniform slots.
        let valid = pack_uniform(
            &PostFxFrameParams {
                post: PostProcess {
                    dof_focus_distance: 4.5,
                    dof_aperture: 0.75,
                    dof_max_blur: 12.0,
                    motion_blur: 0.5,
                    vignette: 0.4,
                    chromatic_aberration: 0.2,
                    film_grain: 0.1,
                    contrast: 1.2,
                    saturation: 0.85,
                    temperature: 0.3,
                    tint: -0.25,
                    lift: [0.05, -0.02, 0.01],
                    gamma: [1.1, 1.0, 0.9],
                    gain: [1.2, 1.05, 0.95],
                    grain_time: 12.5,
                },
                inv_view_proj: inv_vp,
                prev_view_proj: vp,
                view_z_row,
                near: 0.1,
                far: 100.0,
            },
            320,
            180,
        );
        assert!(valid.iter().all(|v| v.is_finite()));
        assert_eq!(&valid[0..16], &inv_vp.to_cols_array());
        assert_eq!(&valid[16..32], &vp.to_cols_array());
        assert_eq!(&valid[32..36], &view_z_row.to_array());
        assert_eq!(&valid[36..40], &[4.5, 0.75, 12.0, 0.5]);
        assert_eq!(&valid[40..44], &[0.4, 0.2, 0.1, 12.5]);
        assert_eq!(&valid[44..48], &[1.2, 0.85, 0.3, -0.25]);
        assert_eq!(&valid[48..52], &[0.05, -0.02, 0.01, 320.0]);
        assert_eq!(&valid[52..56], &[1.1, 1.0, 0.9, 180.0]);
        assert_eq!(&valid[56..60], &[1.2, 1.05, 0.95, 100.0]);

        // 2. Negative / out-of-range values clamp cleanly; zero dimensions become 1.
        let clamped = pack_uniform(
            &PostFxFrameParams {
                post: PostProcess {
                    dof_focus_distance: -10.0,
                    dof_aperture: -2.0,
                    dof_max_blur: -5.0,
                    motion_blur: -1.0,
                    vignette: 5.0,
                    chromatic_aberration: -0.5,
                    film_grain: 9.0,
                    contrast: -3.0,
                    saturation: -0.4,
                    temperature: 4.0,
                    tint: -4.0,
                    lift: [-3.0, 0.0, 3.0],
                    gamma: [-1.0, 0.0, 20.0],
                    gain: [-0.5, 1.0, 10.0],
                    grain_time: -2.5,
                },
                inv_view_proj: inv_vp,
                prev_view_proj: vp,
                view_z_row,
                near: 0.1,
                far: 100.0,
            },
            0,
            0,
        );
        assert!(clamped.iter().all(|v| v.is_finite()));
        assert_eq!(clamped[36], 0.1);
        assert_eq!(clamped[37], 0.0);
        assert_eq!(clamped[38], 0.0);
        assert_eq!(clamped[39], 0.0);
        assert_eq!(clamped[40], 1.0);
        assert_eq!(clamped[41], 0.0);
        assert_eq!(clamped[42], 1.0);
        assert!(clamped[43] >= 0.0 && clamped[43] < 10_000.0);
        assert_eq!(clamped[44], 0.1);
        assert_eq!(clamped[45], 0.0);
        assert_eq!(clamped[46], 1.0);
        assert_eq!(clamped[47], -1.0);
        assert_eq!(&clamped[48..52], &[-1.0, 0.0, 1.0, 1.0]);
        assert_eq!(&clamped[52..56], &[0.05, 0.05, 4.0, 1.0]);
        assert_eq!(&clamped[56..60], &[0.0, 1.0, 4.0, 100.0]);

        // 3. NaNs and infinities fall back to safe defaults and disable depth/velocity effects.
        let nan_mat = Mat4::from_cols_array(&[f32::NAN; 16]);
        let guarded = pack_uniform(
            &PostFxFrameParams {
                post: PostProcess {
                    dof_focus_distance: f32::NAN,
                    dof_aperture: 1.0,
                    dof_max_blur: f32::INFINITY,
                    motion_blur: 1.0,
                    vignette: f32::NAN,
                    chromatic_aberration: f32::NEG_INFINITY,
                    film_grain: f32::NAN,
                    contrast: f32::NAN,
                    saturation: f32::INFINITY,
                    temperature: f32::NAN,
                    tint: f32::NEG_INFINITY,
                    lift: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                    gamma: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                    gain: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                    grain_time: f32::NAN,
                },
                inv_view_proj: nan_mat,
                prev_view_proj: nan_mat,
                view_z_row: Vec4::splat(f32::NAN),
                near: f32::NAN,
                far: f32::NEG_INFINITY,
            },
            64,
            64,
        );
        assert!(guarded.iter().all(|v| v.is_finite()));
        assert_eq!(&guarded[0..16], &Mat4::IDENTITY.to_cols_array());
        assert_eq!(&guarded[16..32], &Mat4::IDENTITY.to_cols_array());
        assert_eq!(&guarded[32..36], &[0.0, 0.0, -1.0, 0.0]);
        assert_eq!(guarded[36], DEFAULT_FOCUS_DIST);
        assert_eq!(guarded[37], 0.0);
        assert_eq!(guarded[38], DEFAULT_MAX_BLUR);
        assert_eq!(guarded[39], 0.0);
        assert_eq!(&guarded[40..44], &[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(&guarded[44..48], &[1.0, 1.0, 0.0, 0.0]);
        assert_eq!(&guarded[48..52], &[0.0, 0.0, 0.0, 64.0]);
        assert_eq!(&guarded[52..56], &[1.0, 1.0, 1.0, 64.0]);
        assert_eq!(&guarded[56..60], &[1.0, 1.0, 1.0, DEFAULT_FAR]);
    }

    struct Capture {
        device: wgpu::Device,
        buffer: wgpu::Buffer,
        width: u32,
        height: u32,
        bytes_per_row: u32,
    }

    #[derive(Clone, Copy)]
    enum TestScene {
        /// Left half: 1px checkerboard at z = -18 (far); right half: 1px checkerboard at z = -3 (in focus).
        DofSplitChecker = 0,
        /// Uniform gray HDR `(0.5, 0.5, 0.5, 0.75)` at z = -5.
        UniformGray = 1,
        /// Uniform pure red HDR `(1.0, 0.0, 0.0, 1.0)` at z = -5.
        PureRed = 2,
        /// Sharp vertical black/white step at `uv.x = 0.5`, depth z = -5.
        VerticalEdge = 3,
    }

    struct SyntheticRun {
        width: u32,
        height: u32,
        scene: TestScene,
        post: PostProcess,
        prev_camera_shift_x: f32,
        forget_before_render: bool,
        rendered: bool,
        capture: Option<Capture>,
    }

    struct PostFxTestEffect {
        postfx: Option<PostFx>,
        shared: Arc<Mutex<SyntheticRun>>,
    }

    /// Renders synthetic HDR color (`Rgba16Float`) + exact perspective depth (`Depth32Float`)
    /// for PostFx verification tests.
    const SYNTHETIC_POSTFX_SCENE_WGSL: &str = r#"
        struct SceneParams {
            proj: mat4x4<f32>,
            cfg: vec4<f32>, // x = mode, y = width, z = height, w = unused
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
            @location(0) color: vec4<f32>,
            @builtin(frag_depth) depth: f32,
        }

        fn depth_for_view_z(z_dist: f32) -> f32 {
            let clip = sc.proj * vec4<f32>(0.0, 0.0, -z_dist, 1.0);
            return clamp(clip.z / clip.w, 0.0, 1.0);
        }

        @fragment
        fn fs(in: VsOut) -> FragOut {
            let mode = i32(round(sc.cfg.x));
            let px = vec2<i32>(floor(in.clip.xy));
            if (mode == 0) {
                // 1px checkerboard: left half at far z = 18.0, right half at focus z = 3.0.
                let checker = f32((px.x + px.y) & 1);
                let z_dist = select(3.0, 18.0, in.uv.x < 0.5);
                return FragOut(vec4<f32>(checker, checker, checker, 1.0), depth_for_view_z(z_dist));
            }
            if (mode == 1) {
                return FragOut(vec4<f32>(0.5, 0.5, 0.5, 0.75), depth_for_view_z(5.0));
            }
            if (mode == 2) {
                return FragOut(vec4<f32>(1.0, 0.0, 0.0, 1.0), depth_for_view_z(5.0));
            }
            let val = select(0.0, 1.0, in.uv.x >= 0.5);
            return FragOut(vec4<f32>(val, val, val, 1.0), depth_for_view_z(5.0));
        }
    "#;

    impl GpuEffect for PostFxTestEffect {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            let mut state = self.shared.lock().unwrap();
            let width = state.width;
            let height = state.height;
            let scene = state.scene;
            let post = state.post;
            let prev_shift_x = state.prev_camera_shift_x;
            let forget_before = state.forget_before_render;

            let postfx = self.postfx.get_or_insert_with(|| PostFx::new(cx.device));
            if forget_before {
                postfx.forget();
            }

            let near = 0.1f32;
            let far = 100.0f32;
            let aspect = width.max(1) as f32 / height.max(1) as f32;
            let view = Mat4::look_at_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
            let prev_view = Mat4::look_at_rh(
                Vec3::new(prev_shift_x, 0.0, 0.0),
                Vec3::new(prev_shift_x, 0.0, -1.0),
                Vec3::Y,
            );
            let proj = Mat4::perspective_rh(0.8, aspect, near, far);
            let view_proj = proj * view;
            let inv_view_proj = view_proj.inverse();
            let prev_view_proj = proj * prev_view;
            let view_z_row = -view.row(2);

            let tex_w = width.max(1);
            let tex_h = height.max(1);
            let make_tex = |label, format| {
                let tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: tex_w,
                        height: tex_h,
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

            let (_color_tex, color_view) =
                make_tex("postfx-test-color", wgpu::TextureFormat::Rgba16Float);
            let (_depth_tex, depth_view) =
                make_tex("postfx-test-depth", wgpu::TextureFormat::Depth32Float);

            let scene_module = cx
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("postfx-test-scene"),
                    source: wgpu::ShaderSource::Wgsl(SYNTHETIC_POSTFX_SCENE_WGSL.into()),
                });
            let scene_layout =
                cx.device
                    .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("postfx-test-scene"),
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
                        label: Some("postfx-test-scene"),
                        bind_group_layouts: &[Some(&scene_layout)],
                        immediate_size: 0,
                    });
            let scene_pipeline =
                cx.device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("postfx-test-scene"),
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
                            targets: &[Some(wgpu::ColorTargetState {
                                format: wgpu::TextureFormat::Rgba16Float,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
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

            let mut scene_data = [0.0f32; 20];
            scene_data[0..16].copy_from_slice(&proj.to_cols_array());
            scene_data[16..20].copy_from_slice(&[
                (scene as u32) as f32,
                tex_w as f32,
                tex_h as f32,
                0.0,
            ]);
            let scene_buf = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("postfx-test-scene-uniform"),
                size: (scene_data.len() * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            cx.queue.write_buffer(&scene_buf, 0, &bytes(&scene_data));
            let scene_bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("postfx-test-scene-bind"),
                layout: &scene_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene_buf.as_entire_binding(),
                }],
            });

            {
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("postfx-test-scene"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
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

            let params = PostFxFrameParams {
                post,
                inv_view_proj,
                prev_view_proj,
                view_z_row,
                near,
                far,
            };
            let output = postfx.render(
                cx.device,
                cx.queue,
                cx.encoder,
                width,
                height,
                &params,
                &color_view,
                &depth_view,
            );
            state.rendered = output.is_some();

            if output.is_some() {
                let (out_tex, out_w, out_h) = postfx
                    .output_texture()
                    .expect("postfx output texture allocated");
                let bytes_per_row = align_256(out_w * 8);
                let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("postfx-test-readback"),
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
    }

    struct PostFxRig {
        app: App,
        gpu: Exporter,
        shared: Arc<Mutex<SyntheticRun>>,
    }

    impl PostFxRig {
        fn new() -> Self {
            let shared = Arc::new(Mutex::new(SyntheticRun {
                width: 64,
                height: 64,
                scene: TestScene::UniformGray,
                post: PostProcess::neutral(),
                prev_camera_shift_x: 0.0,
                forget_before_render: false,
                rendered: false,
                capture: None,
            }));
            let mut app = App::new();
            let world = app.world_mut();
            world.insert_resource(WindowArea::new(16.0, 16.0));
            let mut effects = GpuEffects::new();
            effects.insert(
                1,
                PostFxTestEffect {
                    postfx: None,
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
            Self { app, gpu, shared }
        }

        fn run(
            &mut self,
            scene: TestScene,
            post: PostProcess,
            width: u32,
            height: u32,
            prev_camera_shift_x: f32,
            forget_before_render: bool,
        ) -> Option<(u32, u32, Vec<[f32; 4]>)> {
            {
                let mut state = self.shared.lock().unwrap();
                state.width = width;
                state.height = height;
                state.scene = scene;
                state.post = post;
                state.prev_camera_shift_x = prev_camera_shift_x;
                state.forget_before_render = forget_before_render;
                state.rendered = false;
                state.capture = None;
            }
            self.app.update();
            let frame = rndr_paint::frame(&mut self.app);
            self.gpu
                .render_frame(Some(self.app.world()), &frame, 16, 16, 1.0)
                .expect("headless render_frame succeeded");

            let (rendered, capture) = {
                let mut state = self.shared.lock().unwrap();
                (state.rendered, state.capture.take())
            };
            if !rendered {
                return None;
            }
            let capture = capture.expect("PostFx readback capture populated");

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
            Some((capture.width, capture.height, pixels))
        }
    }

    #[test]
    fn postfx_gpu_neutral_dof_vignette_grading_and_motion_blur() {
        let mut rig = PostFxRig::new();

        // 1. Neutral PostProcess returns None (zero GPU pass overhead), and zero dimensions return None.
        assert!(
            rig.run(
                TestScene::UniformGray,
                PostProcess::neutral(),
                64,
                64,
                0.0,
                false
            )
            .is_none(),
            "expected PostProcess::neutral() to return None from render"
        );
        assert!(
            rig.run(
                TestScene::UniformGray,
                PostProcess::cinematic(),
                0,
                64,
                0.0,
                false
            )
            .is_none(),
            "expected zero width to return None from render"
        );

        // 2. Bokeh Depth of Field:
        //    Left half (z = 18.0, far behind focus = 3.0) checkerboard blurs smoothly toward ~0.5,
        //    while right half (z = 3.0, exact focus plane) remains sharp (0.0 and 1.0).
        let dof_post = PostProcess {
            dof_focus_distance: 3.0,
            dof_aperture: 1.0,
            dof_max_blur: 10.0,
            ..PostProcess::neutral()
        };
        let (w, h, dof_px) = rig
            .run(TestScene::DofSplitChecker, dof_post, 64, 64, 0.0, false)
            .expect("DoF pass rendered");
        assert_eq!((w, h), (64, 64));
        for px in &dof_px {
            assert!(
                px.iter().all(|c| c.is_finite() && *c >= 0.0),
                "non-finite/negative DoF output: {px:?}"
            );
        }

        let px_at = |buf: &[[f32; 4]], x: u32, y: u32| buf[(y * w + x) as usize];

        // Sample interior of far background checkerboard (x in 12..20, y in 28..36).
        let mut bg_min = f32::INFINITY;
        let mut bg_max = f32::NEG_INFINITY;
        let mut bg_sum = 0.0f32;
        let mut bg_count = 0u32;
        for y in 28..36 {
            for x in 12..20 {
                let v = px_at(&dof_px, x, y)[0];
                bg_min = bg_min.min(v);
                bg_max = bg_max.max(v);
                bg_sum += v;
                bg_count += 1;
            }
        }
        let bg_mean = bg_sum / bg_count as f32;
        let bg_contrast = bg_max - bg_min;
        assert!(
            bg_contrast < 0.35 && (bg_mean - 0.5).abs() < 0.15,
            "expected far background checkerboard to blur near 0.5 (contrast={bg_contrast}, mean={bg_mean}, min={bg_min}, max={bg_max})"
        );

        // Sample interior of in-focus foreground checkerboard (x in 44..52, y in 28..36).
        let mut fg_min = f32::INFINITY;
        let mut fg_max = f32::NEG_INFINITY;
        for y in 28..36 {
            for x in 44..52 {
                let v = px_at(&dof_px, x, y)[0];
                fg_min = fg_min.min(v);
                fg_max = fg_max.max(v);
            }
        }
        assert!(
            fg_min < 0.05 && fg_max > 0.95,
            "expected in-focus foreground checkerboard to remain crisp (min={fg_min}, max={fg_max})"
        );

        // 3. Vignette: darkens corners smoothly relative to bright center and preserves alpha.
        let vig_post = PostProcess {
            vignette: 0.8,
            ..PostProcess::neutral()
        };
        let (_, _, vig_px) = rig
            .run(TestScene::UniformGray, vig_post, 64, 64, 0.0, true)
            .expect("vignette pass rendered");
        let center = px_at(&vig_px, 32, 32);
        let tl = px_at(&vig_px, 1, 1);
        let tr = px_at(&vig_px, 62, 1);
        let bl = px_at(&vig_px, 1, 62);
        let br = px_at(&vig_px, 62, 62);
        assert!(
            (center[0] - 0.5).abs() < 0.02,
            "expected vignette center to stay near 0.5, got {center:?}"
        );
        assert!(
            (center[3] - 0.75).abs() < 0.01,
            "expected alpha 0.75 preserved, got {center:?}"
        );
        for (name, corner) in [("TL", tl), ("TR", tr), ("BL", bl), ("BR", br)] {
            assert!(
                corner[0] < center[0] * 0.65,
                "expected {name} corner ({}) significantly darker than center ({})",
                corner[0],
                center[0]
            );
        }

        // 4. Color grading — Saturation = 0.0 desaturates pure red (1, 0, 0) to neutral gray.
        let desat_post = PostProcess {
            saturation: 0.0,
            ..PostProcess::neutral()
        };
        let (_, _, desat_px) = rig
            .run(TestScene::PureRed, desat_post, 64, 64, 0.0, false)
            .expect("desaturation pass rendered");
        let gray = px_at(&desat_px, 32, 32);
        assert!(
            (gray[0] - gray[1]).abs() < 1e-3 && (gray[1] - gray[2]).abs() < 1e-3,
            "expected saturation=0.0 to produce neutral gray, got {gray:?}"
        );
        assert!(
            (gray[0] - 0.2126).abs() < 0.01,
            "expected Rec.709 red luma ~0.2126, got {gray:?}"
        );

        // 5. Color grading — Temperature = 0.8 warms neutral gray so r > g > b.
        let warm_post = PostProcess {
            temperature: 0.8,
            ..PostProcess::neutral()
        };
        let (_, _, warm_px) = rig
            .run(TestScene::UniformGray, warm_post, 64, 64, 0.0, false)
            .expect("temperature pass rendered");
        let warm = px_at(&warm_px, 32, 32);
        assert!(
            warm[0] > warm[1] && warm[1] > warm[2] && warm[0] - warm[2] > 0.15,
            "expected temperature=0.8 to warm gray (r > g > b), got {warm:?}"
        );

        // 6. Camera Motion Blur — zero velocity keeps step edge crisp; horizontal camera shift blurs it.
        let mb_post = PostProcess {
            motion_blur: 1.0,
            ..PostProcess::neutral()
        };
        let (_, _, static_mb_px) = rig
            .run(TestScene::VerticalEdge, mb_post, 64, 64, 0.0, false)
            .expect("static motion blur pass rendered");
        let static_left = px_at(&static_mb_px, 31, 32)[0];
        let static_right = px_at(&static_mb_px, 32, 32)[0];
        assert!(
            static_left < 0.05 && static_right > 0.95,
            "expected zero camera motion to leave edge crisp (left={static_left}, right={static_right})"
        );

        let (_, _, moving_mb_px) = rig
            .run(TestScene::VerticalEdge, mb_post, 64, 64, 0.35, false)
            .expect("moving motion blur pass rendered");
        let moving_left = px_at(&moving_mb_px, 31, 32)[0];
        let moving_right = px_at(&moving_mb_px, 32, 32)[0];
        assert!(
            moving_left > 0.15 && moving_right < 0.85,
            "expected camera motion blur to soften vertical edge (left={moving_left}, right={moving_right})"
        );
    }
}
