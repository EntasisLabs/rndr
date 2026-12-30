//! Opt-in Halton Temporal Anti-Aliasing (TAA) pass for `Viewport`.
//!
//! Provides GPU-free Halton sub-pixel jitter math and configuration unconditionally,
//! plus the fullscreen-triangle `Rgba16Float` ping-pong TAA resolve pass behind
//! the `viewport` feature.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

#[cfg(feature = "viewport")]
use rndr_render::wgpu;

#[cfg(feature = "viewport")]
use crate::viewport::bytes;

/// Number of Halton sequence phases cycled before the sub-pixel jitter pattern repeats.
#[allow(dead_code)]
pub const TAA_HALTON_PHASES: u32 = 16;

/// Default fraction of the current frame blended into accumulated history.
const DEFAULT_BLEND_FACTOR: f32 = 0.12;
/// Minimum allowed blend factor (prevents history lock-up).
const MIN_BLEND_FACTOR: f32 = 0.02;
/// Maximum allowed blend factor (`1.0` uses the current frame only).
const MAX_BLEND_FACTOR: f32 = 1.0;

/// Default YCoCg neighborhood variance-clipping AABB sigma multiplier.
const DEFAULT_VARIANCE_GAMMA: f32 = 1.25;
/// Minimum allowed variance-clipping sigma multiplier.
const MIN_VARIANCE_GAMMA: f32 = 0.5;
/// Maximum allowed variance-clipping sigma multiplier.
const MAX_VARIANCE_GAMMA: f32 = 3.0;

/// Default sub-pixel Halton camera jitter scale.
const DEFAULT_JITTER_SCALE: f32 = 1.0;
/// Minimum allowed jitter scale (`0.0` disables camera jitter).
const MIN_JITTER_SCALE: f32 = 0.0;
/// Maximum allowed jitter scale.
const MAX_JITTER_SCALE: f32 = 1.5;

/// Total `f32` count of `TaaUniform` in `taa.wgsl`:
/// - `0..16`:  `inv_view_proj: mat4x4<f32>`
/// - `16..32`: `prev_view_proj: mat4x4<f32>`
/// - `32..36`: `params_a: vec4<f32>` (`width`, `height`, `blend_factor`, `variance_gamma`)
/// - `36..40`: `params_b: vec4<f32>` (`has_history_flag`, `jitter_uv.x`, `jitter_uv.y`, `0.0`)
///
/// Total = 40 floats = 160 bytes (16-byte aligned).
#[allow(dead_code)]
const TAA_UNIFORM_FLOATS: usize = 40;
#[allow(dead_code)]
const TAA_UNIFORM_BYTES: u64 = (TAA_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

/// Output and history HDR texture format for TAA ping-pong targets.
#[cfg(feature = "viewport")]
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Sanitize and clamp a scalar float, falling back to `default` for NaN/infinity.
fn finite_clamp(v: f32, default: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

/// Configuration for opt-in Halton Temporal Anti-Aliasing (TAA).
///
/// Stored on [`Scene3d`](crate::Scene3d) as `Option<TaaConfig>` (defaulting to `None`),
/// so `Some(TaaConfig::default())` enables TAA with balanced defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub struct TaaConfig {
    /// Whether temporal anti-aliasing is enabled.
    pub enabled: bool,
    /// Fraction of the current frame blended into history (`0.02..=1.0`).
    ///
    /// Lower values smooth sub-pixel aliasing further at the cost of slower convergence;
    /// `1.0` keeps only the current frame.
    pub blend_factor: f32,
    /// YCoCg neighborhood variance-clipping AABB sigma multiplier (`0.5..=3.0`).
    ///
    /// Tighter values reject ghosting more aggressively; wider values keep more history.
    pub variance_gamma: f32,
    /// Sub-pixel Halton camera jitter scale (`0.0..=1.5`).
    pub jitter_scale: f32,
}

impl Default for TaaConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            blend_factor: DEFAULT_BLEND_FACTOR,
            variance_gamma: DEFAULT_VARIANCE_GAMMA,
            jitter_scale: DEFAULT_JITTER_SCALE,
        }
    }
}

impl TaaConfig {
    /// Returns a copy of this configuration with all numeric parameters clamped
    /// to their valid ranges and non-finite values replaced with defaults.
    #[allow(dead_code)]
    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            blend_factor: finite_clamp(
                self.blend_factor,
                DEFAULT_BLEND_FACTOR,
                MIN_BLEND_FACTOR,
                MAX_BLEND_FACTOR,
            ),
            variance_gamma: finite_clamp(
                self.variance_gamma,
                DEFAULT_VARIANCE_GAMMA,
                MIN_VARIANCE_GAMMA,
                MAX_VARIANCE_GAMMA,
            ),
            jitter_scale: finite_clamp(
                self.jitter_scale,
                DEFAULT_JITTER_SCALE,
                MIN_JITTER_SCALE,
                MAX_JITTER_SCALE,
            ),
        }
    }
}

/// Deterministic 1-based radical-inverse Halton sequence value in `[0.0, 1.0)`.
///
/// Returns `0.0` when `base < 2` or `index == 0`.
#[allow(dead_code)]
pub fn halton(index: u32, base: u32) -> f32 {
    if base < 2 || index == 0 {
        return 0.0;
    }
    let mut i = index;
    let mut f = 1.0_f64;
    let mut r = 0.0_f64;
    let b = f64::from(base);
    while i > 0 {
        f /= b;
        r += f * f64::from(i % base);
        i /= base;
    }
    let value = r as f32;
    if value >= 1.0 {
        f32::from_bits(1.0_f32.to_bits() - 1)
    } else {
        value
    }
}

/// Sub-pixel 2D Halton jitter offset in pixels for `frame_index`.
///
/// Cycles through [`TAA_HALTON_PHASES`] (16) phases using base 2 for X and base 3 for Y:
/// `(halton(phase, 2) - 0.5, halton(phase, 3) - 0.5) * clamped_scale`,
/// where `phase = (frame_index % TAA_HALTON_PHASES) + 1` and `scale` is clamped to `0.0..=1.5`
/// (non-finite scales evaluate to `0.0`).
#[allow(dead_code)]
pub fn halton_jitter_pixels(frame_index: u32, scale: f32) -> [f32; 2] {
    let clamped_scale = if scale.is_finite() {
        scale.clamp(MIN_JITTER_SCALE, MAX_JITTER_SCALE)
    } else {
        0.0
    };
    if clamped_scale == 0.0 {
        return [0.0, 0.0];
    }
    let phase = (frame_index % TAA_HALTON_PHASES) + 1;
    [
        (halton(phase, 2) - 0.5) * clamped_scale,
        (halton(phase, 3) - 0.5) * clamped_scale,
    ]
}

/// Sub-pixel 2D Halton jitter offset in normalized device coordinates (NDC) for a
/// viewport of `width` × `height` pixels.
///
/// Maps pixel offsets `[jx, jy]` to `[2.0 * jx / width.max(1), -2.0 * jy / height.max(1)]`,
/// accounting for NDC +Y pointing up while pixel/UV +Y points down.
#[allow(dead_code)]
pub fn halton_jitter_ndc(frame_index: u32, width: u32, height: u32, scale: f32) -> [f32; 2] {
    let [jx, jy] = halton_jitter_pixels(frame_index, scale);
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let ndc_x = if jx == 0.0 { 0.0 } else { 2.0 * jx / w };
    let ndc_y = if jy == 0.0 { 0.0 } else { -2.0 * jy / h };
    [ndc_x, ndc_y]
}

/// Applies an NDC-space sub-pixel jitter shift `(+jitter_ndc[0], +jitter_ndc[1])` to a
/// projection matrix (such as right-handed `glam::Mat4::perspective_rh`).
///
/// Non-finite jitter components are treated as `0.0`. Depth (`ndc.z`) is preserved unchanged.
#[allow(dead_code)]
pub fn apply_projection_jitter(proj: Mat4, jitter_ndc: [f32; 2]) -> Mat4 {
    let jx = if jitter_ndc[0].is_finite() {
        jitter_ndc[0]
    } else {
        0.0
    };
    let jy = if jitter_ndc[1].is_finite() {
        jitter_ndc[1]
    } else {
        0.0
    };
    Mat4::from_translation(Vec3::new(jx, jy, 0.0)) * proj
}

/// Per-frame unjittered camera reprojection matrices and blend controls for [`TaaPass`].
#[cfg(feature = "viewport")]
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub(crate) struct TaaFrameParams {
    /// Inverse of the current frame's unjittered `projection * view` matrix.
    pub inv_view_proj: Mat4,
    /// Previous frame's unjittered `projection * view` matrix.
    pub prev_view_proj: Mat4,
    /// Current frame's sub-pixel jitter in UV units (`[jx / width, jy / height]`).
    pub jitter_uv: [f32; 2],
    /// Fraction of the current frame blended into history (`0.02..=1.0`).
    pub blend_factor: f32,
    /// YCoCg neighborhood variance-clipping AABB sigma multiplier (`0.5..=3.0`).
    pub variance_gamma: f32,
    /// Whether the caller considers accumulated history valid (set `false` on camera cuts).
    pub has_history: bool,
}

#[cfg(feature = "viewport")]
impl Default for TaaFrameParams {
    fn default() -> Self {
        let defaults = TaaConfig::default();
        Self {
            inv_view_proj: Mat4::IDENTITY,
            prev_view_proj: Mat4::IDENTITY,
            jitter_uv: [0.0, 0.0],
            blend_factor: defaults.blend_factor,
            variance_gamma: defaults.variance_gamma,
            has_history: false,
        }
    }
}

/// Sanitize and pack [`TaaFrameParams`] into the 40-float uniform layout matching `taa.wgsl`.
#[cfg(feature = "viewport")]
fn pack_uniform(
    params: &TaaFrameParams,
    width: u32,
    height: u32,
    pass_has_history: bool,
) -> [f32; TAA_UNIFORM_FLOATS] {
    let inv_ok = params.inv_view_proj.is_finite();
    let prev_ok = params.prev_view_proj.is_finite();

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

    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let blend_factor = finite_clamp(
        params.blend_factor,
        DEFAULT_BLEND_FACTOR,
        MIN_BLEND_FACTOR,
        MAX_BLEND_FACTOR,
    );
    let variance_gamma = finite_clamp(
        params.variance_gamma,
        DEFAULT_VARIANCE_GAMMA,
        MIN_VARIANCE_GAMMA,
        MAX_VARIANCE_GAMMA,
    );

    let use_history = pass_has_history && params.has_history && inv_ok && prev_ok;
    let has_history_flag = if use_history { 1.0 } else { 0.0 };
    let jitter_u = finite_clamp(params.jitter_uv[0], 0.0, -1.0, 1.0);
    let jitter_v = finite_clamp(params.jitter_uv[1], 0.0, -1.0, 1.0);

    let mut out = [0.0f32; TAA_UNIFORM_FLOATS];
    out[0..16].copy_from_slice(&inv_view_proj.to_cols_array());
    out[16..32].copy_from_slice(&prev_view_proj.to_cols_array());
    out[32..36].copy_from_slice(&[w, h, blend_factor, variance_gamma]);
    out[36..40].copy_from_slice(&[has_history_flag, jitter_u, jitter_v, 0.0]);
    out
}

/// Resolution-dependent ping-pong `Rgba16Float` history and previous-frame depth textures for [`TaaPass`].
#[cfg(feature = "viewport")]
struct HistoryTargets {
    size: [u32; 2],
    #[cfg_attr(not(test), expect(dead_code, reason = "textures kept alive for views"))]
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    prev_depth: wgpu::Texture,
    prev_depth_view: wgpu::TextureView,
}

#[cfg(feature = "viewport")]
fn create_history_targets(device: &wgpu::Device, size: [u32; 2]) -> HistoryTargets {
    #[cfg(test)]
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC;
    #[cfg(not(test))]
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

    let make_tex = |label| {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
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
    };

    let (tex_a, view_a) = make_tex("motion-taa-history-a");
    let (tex_b, view_b) = make_tex("motion-taa-history-b");
    let prev_depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-taa-prev-depth"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let prev_depth_view = prev_depth.create_view(&wgpu::TextureViewDescriptor::default());
    HistoryTargets {
        size,
        textures: [tex_a, tex_b],
        views: [view_a, view_b],
        prev_depth,
        prev_depth_view,
    }
}

/// Fullscreen-triangle ping-pong Halton Temporal Anti-Aliasing renderer.
#[cfg(feature = "viewport")]
#[allow(dead_code)]
pub(crate) struct TaaPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    linear_sampler: wgpu::Sampler,
    targets: Option<HistoryTargets>,
    active: usize,
    has_valid_history: bool,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl TaaPass {
    /// Creates the TAA resolve pipeline, uniform buffer, and linear history sampler.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-taa"),
            source: wgpu::ShaderSource::Wgsl(include_str!("taa.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-taa"),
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
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    4,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    5,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    6,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-taa"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-taa"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("taa_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("taa_fs"),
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
            label: Some("motion-taa-params"),
            size: TAA_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-taa-linear"),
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
            targets: None,
            active: 0,
            has_valid_history: false,
        }
    }

    /// Drops the ping-pong history targets and resets history validity.
    pub fn forget(&mut self) {
        self.targets = None;
        self.active = 0;
        self.has_valid_history = false;
    }

    /// Returns `true` when at least one resolved HDR frame is cached in history.
    pub fn has_history(&self) -> bool {
        self.has_valid_history && self.targets.is_some()
    }

    /// Returns the most recently resolved HDR output texture view, if available.
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        if self.has_valid_history {
            self.targets.as_ref().map(|t| &t.views[self.active])
        } else {
            None
        }
    }

    /// Resolves `current_hdr` against the previous ping-pong history buffer using
    /// per-object/per-bone `velocity_tex`, `depth_1x` disocclusion rejection, and
    /// 3×3 YCoCg variance clipping, then copies `depth_1x_tex` into previous-frame depth.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        current_hdr: &wgpu::TextureView,
        depth_1x: &wgpu::TextureView,
        depth_1x_tex: &wgpu::Texture,
        velocity_tex: &wgpu::TextureView,
        params: &TaaFrameParams,
    ) -> &wgpu::TextureView {
        let w = width.max(1);
        let h = height.max(1);
        let size = [w, h];

        let resized = self.targets.as_ref().is_none_or(|t| t.size != size);
        if resized {
            self.targets = Some(create_history_targets(device, size));
            self.active = 0;
            self.has_valid_history = false;
        }

        let packed = pack_uniform(params, w, h, self.has_valid_history);
        queue.write_buffer(&self.uniform, 0, &bytes(&packed));

        let read_idx = self.active;
        let write_idx = 1 - self.active;
        let targets = self
            .targets
            .as_ref()
            .expect("taa history targets just allocated");

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-taa"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(current_hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&targets.views[read_idx]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(depth_1x),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(velocity_tex),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&targets.prev_depth_view),
                },
            ],
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-taa"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.views[write_idx],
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

        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: depth_1x_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &targets.prev_depth,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        self.active = write_idx;
        self.has_valid_history = true;
        &self
            .targets
            .as_ref()
            .expect("taa history targets allocated")
            .views[self.active]
    }

    #[cfg(test)]
    fn active_texture(&self) -> Option<(&wgpu::Texture, u32, u32)> {
        if self.has_valid_history {
            self.targets
                .as_ref()
                .map(|t| (&t.textures[self.active], t.size[0], t.size[1]))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halton_sequence_values_and_range() {
        // Invalid base or zero index must return 0.0.
        assert_eq!(halton(0, 2), 0.0);
        assert_eq!(halton(0, 3), 0.0);
        assert_eq!(halton(1, 0), 0.0);
        assert_eq!(halton(1, 1), 0.0);

        // Known exact base-2 radical inverses.
        let expected_base2 = [
            (1, 0.5),
            (2, 0.25),
            (3, 0.75),
            (4, 0.125),
            (5, 0.625),
            (6, 0.375),
            (7, 0.875),
            (8, 0.0625),
        ];
        for (idx, expected) in expected_base2 {
            assert!(
                (halton(idx, 2) - expected).abs() < 1e-6,
                "halton({idx}, 2) = {}, expected {expected}",
                halton(idx, 2)
            );
        }

        // Known base-3 radical inverses.
        let expected_base3 = [
            (1, 1.0 / 3.0),
            (2, 2.0 / 3.0),
            (3, 1.0 / 9.0),
            (4, 4.0 / 9.0),
            (5, 7.0 / 9.0),
            (6, 2.0 / 9.0),
        ];
        for (idx, expected) in expected_base3 {
            assert!(
                (halton(idx, 3) - expected).abs() < 1e-6,
                "halton({idx}, 3) = {}, expected {expected}",
                halton(idx, 3)
            );
        }

        // Every value across 1..=256 in bases 2 and 3 lies strictly in [0.0, 1.0).
        for idx in 1..=256 {
            for base in [2, 3, 5] {
                let v = halton(idx, base);
                assert!(
                    v.is_finite() && (0.0..1.0).contains(&v),
                    "halton({idx}, {base}) = {v} out of [0.0, 1.0)"
                );
            }
        }
    }

    #[test]
    fn halton_jitter_16_phase_coverage_and_zero_scale() {
        let mut samples = Vec::with_capacity(TAA_HALTON_PHASES as usize);
        for frame in 0..TAA_HALTON_PHASES {
            let [jx, jy] = halton_jitter_pixels(frame, 1.0);
            assert!(
                (-0.5..=0.5).contains(&jx) && (-0.5..=0.5).contains(&jy),
                "frame {frame} jitter [{jx}, {jy}] out of [-0.5, 0.5]"
            );
            // Must cycle identically after TAA_HALTON_PHASES frames.
            assert_eq!(
                halton_jitter_pixels(frame + TAA_HALTON_PHASES, 1.0),
                [jx, jy]
            );
            // Zero, negative, and NaN scales must disable jitter cleanly.
            assert_eq!(halton_jitter_pixels(frame, 0.0), [0.0, 0.0]);
            assert_eq!(halton_jitter_pixels(frame, -2.0), [0.0, 0.0]);
            assert_eq!(halton_jitter_pixels(frame, f32::NAN), [0.0, 0.0]);
            // Scale above 1.5 clamps to 1.5.
            let max_scaled = halton_jitter_pixels(frame, 5.0);
            assert_eq!(max_scaled, halton_jitter_pixels(frame, 1.5));
            samples.push([jx, jy]);
        }

        // All 16 phases must be distinct 2D points spanning all 4 sub-pixel quadrants.
        for i in 0..samples.len() {
            for j in (i + 1)..samples.len() {
                let d = (samples[i][0] - samples[j][0]).hypot(samples[i][1] - samples[j][1]);
                assert!(d > 1e-4, "phases {i} and {j} collided: {:?}", samples[i]);
            }
        }
        assert!(samples.iter().any(|p| p[0] < 0.0 && p[1] < 0.0));
        assert!(samples.iter().any(|p| p[0] < 0.0 && p[1] > 0.0));
        assert!(samples.iter().any(|p| p[0] > 0.0 && p[1] < 0.0));
        assert!(samples.iter().any(|p| p[0] > 0.0 && p[1] > 0.0));

        // Verify NDC conversion sign and zero-dimension clamp.
        let [jx, jy] = halton_jitter_pixels(1, 1.0);
        let ndc = halton_jitter_ndc(1, 800, 600, 1.0);
        assert!((ndc[0] - 2.0 * jx / 800.0).abs() < 1e-7);
        assert!((ndc[1] - (-2.0 * jy / 600.0)).abs() < 1e-7);
        let zero_dim = halton_jitter_ndc(1, 0, 0, 1.0);
        assert!(zero_dim[0].is_finite() && zero_dim[1].is_finite());
        assert_eq!(halton_jitter_ndc(1, 800, 600, 0.0), [0.0, 0.0]);
    }

    #[test]
    fn apply_projection_jitter_shifts_ndc_exact() {
        let proj = Mat4::perspective_rh(0.7, 16.0 / 9.0, 0.05, 200.0);
        let [jx, jy] = [0.0025_f32, -0.00375_f32];
        let jittered = apply_projection_jitter(proj, [jx, jy]);

        // Projecting a center-axis point (0, 0, -5) must land at exact NDC (jx, jy).
        let center = Vec3::new(0.0, 0.0, -5.0);
        let clip_un = proj * center.extend(1.0);
        let ndc_un = clip_un.truncate() / clip_un.w;
        let clip_jit = jittered * center.extend(1.0);
        let ndc_jit = clip_jit.truncate() / clip_jit.w;

        assert!(
            (ndc_jit.x - jx).abs() < 1e-5,
            "expected ndc.x == {jx}, got {}",
            ndc_jit.x
        );
        assert!(
            (ndc_jit.y - jy).abs() < 1e-5,
            "expected ndc.y == {jy}, got {}",
            ndc_jit.y
        );
        assert!(
            (ndc_jit.z - ndc_un.z).abs() < 1e-6,
            "depth must be preserved across jitter"
        );

        // Off-center points must shift by the exact same (+jx, +jy) in NDC.
        let off_center = Vec3::new(1.35, -0.85, -7.2);
        let off_un = proj * off_center.extend(1.0);
        let off_ndc_un = off_un.truncate() / off_un.w;
        let off_jit = jittered * off_center.extend(1.0);
        let off_ndc_jit = off_jit.truncate() / off_jit.w;
        assert!((off_ndc_jit.x - (off_ndc_un.x + jx)).abs() < 1e-5);
        assert!((off_ndc_jit.y - (off_ndc_un.y + jy)).abs() < 1e-5);
        assert!((off_ndc_jit.z - off_ndc_un.z).abs() < 1e-6);

        // Non-finite jitter components fall back to zero shift.
        assert_eq!(
            apply_projection_jitter(proj, [f32::NAN, f32::INFINITY]),
            proj
        );
    }

    #[test]
    fn taa_config_serde_round_trip_and_sanitization() {
        let def = TaaConfig::default();
        assert!(def.enabled);
        assert_eq!(def.blend_factor, 0.12);
        assert_eq!(def.variance_gamma, 1.25);
        assert_eq!(def.jitter_scale, 1.0);

        // Full serde round-trip.
        let custom = TaaConfig {
            enabled: false,
            blend_factor: 0.25,
            variance_gamma: 1.8,
            jitter_scale: 0.75,
        };
        let json = serde_json::to_string(&custom).expect("serialize TaaConfig");
        let back: TaaConfig = serde_json::from_str(&json).expect("deserialize TaaConfig");
        assert_eq!(back, custom);

        // Missing fields fill from `#[serde(default)]`.
        let from_empty: TaaConfig = serde_json::from_str("{}").expect("empty object");
        assert_eq!(from_empty, def);

        // Out-of-range and non-finite values sanitize into legal bounds.
        let clamped_low = TaaConfig {
            enabled: true,
            blend_factor: -1.0,
            variance_gamma: 0.1,
            jitter_scale: -0.5,
        }
        .sanitized();
        assert_eq!(clamped_low.blend_factor, MIN_BLEND_FACTOR);
        assert_eq!(clamped_low.variance_gamma, MIN_VARIANCE_GAMMA);
        assert_eq!(clamped_low.jitter_scale, MIN_JITTER_SCALE);

        let clamped_high = TaaConfig {
            enabled: true,
            blend_factor: 5.0,
            variance_gamma: 9.0,
            jitter_scale: 3.0,
        }
        .sanitized();
        assert_eq!(clamped_high.blend_factor, MAX_BLEND_FACTOR);
        assert_eq!(clamped_high.variance_gamma, MAX_VARIANCE_GAMMA);
        assert_eq!(clamped_high.jitter_scale, MAX_JITTER_SCALE);

        let nan_sanitized = TaaConfig {
            enabled: false,
            blend_factor: f32::NAN,
            variance_gamma: f32::INFINITY,
            jitter_scale: f32::NEG_INFINITY,
        }
        .sanitized();
        assert!(!nan_sanitized.enabled);
        assert_eq!(nan_sanitized.blend_factor, DEFAULT_BLEND_FACTOR);
        assert_eq!(nan_sanitized.variance_gamma, DEFAULT_VARIANCE_GAMMA);
        assert_eq!(nan_sanitized.jitter_scale, DEFAULT_JITTER_SCALE);
    }

    #[test]
    fn taa_uniform_layout_size_and_16_byte_alignment() {
        assert_eq!(TAA_UNIFORM_FLOATS, 40);
        assert_eq!(TAA_UNIFORM_BYTES, 160);
        assert_eq!(TAA_UNIFORM_BYTES % 16, 0);

        #[cfg(feature = "viewport")]
        {
            let view = Mat4::look_at_rh(Vec3::new(0.0, 1.0, 4.0), Vec3::ZERO, Vec3::Y);
            let proj = Mat4::perspective_rh(0.7, 1.5, 0.05, 200.0);
            let vp = proj * view;
            let inv_vp = vp.inverse();

            let packed = pack_uniform(
                &TaaFrameParams {
                    inv_view_proj: inv_vp,
                    prev_view_proj: vp,
                    jitter_uv: [0.001, -0.002],
                    blend_factor: 0.15,
                    variance_gamma: 1.5,
                    has_history: true,
                },
                640,
                360,
                true,
            );
            assert_eq!(std::mem::size_of_val(&packed) as u64, TAA_UNIFORM_BYTES);
            assert_eq!(&packed[0..16], &inv_vp.to_cols_array());
            assert_eq!(&packed[16..32], &vp.to_cols_array());
            assert_eq!(&packed[32..36], &[640.0, 360.0, 0.15, 1.5]);
            assert_eq!(&packed[36..40], &[1.0, 0.001, -0.002, 0.0]);

            // When pass has no history yet, flag must be 0.0 even if caller passed true.
            let no_pass_hist = pack_uniform(
                &TaaFrameParams {
                    inv_view_proj: inv_vp,
                    prev_view_proj: vp,
                    has_history: true,
                    ..TaaFrameParams::default()
                },
                640,
                360,
                false,
            );
            assert_eq!(no_pass_hist[36], 0.0);

            // Non-finite matrices invalidate history and fall back to identity.
            let nan_mat = Mat4::from_cols_array(&[f32::NAN; 16]);
            let guarded = pack_uniform(
                &TaaFrameParams {
                    inv_view_proj: nan_mat,
                    prev_view_proj: vp,
                    jitter_uv: [f32::NAN, f32::INFINITY],
                    blend_factor: f32::NAN,
                    variance_gamma: -4.0,
                    has_history: true,
                },
                0,
                0,
                true,
            );
            assert!(guarded.iter().all(|v| v.is_finite()));
            assert_eq!(&guarded[0..16], &Mat4::IDENTITY.to_cols_array());
            assert_eq!(guarded[32], 1.0);
            assert_eq!(guarded[33], 1.0);
            assert_eq!(guarded[34], DEFAULT_BLEND_FACTOR);
            assert_eq!(guarded[35], MIN_VARIANCE_GAMMA);
            assert_eq!(guarded[36], 0.0);
            assert_eq!(guarded[37], 0.0);
            assert_eq!(guarded[38], 0.0);
            assert_eq!(guarded[39], 0.0);
        }
    }

    #[cfg(feature = "viewport")]
    mod gpu_tests {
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

        fn f32_to_f16(value: f32) -> u16 {
            let bits = value.to_bits();
            let sign = ((bits >> 16) & 0x8000) as u16;
            let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
            let frac = (bits >> 13) & 0x3ff;
            if exp <= 0 {
                sign
            } else if exp >= 31 {
                sign | 0x7c00
            } else {
                sign | ((exp as u16) << 10) | (frac as u16)
            }
        }

        struct Capture {
            device: wgpu::Device,
            buffer: wgpu::Buffer,
            width: u32,
            height: u32,
            bytes_per_row: u32,
        }

        impl Capture {
            fn read_at(&self, x: u32, y: u32) -> [f32; 4] {
                let slice = self.buffer.slice(..);
                let (tx, rx) = mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
                let _ = self.device.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
                rx.recv()
                    .expect("map_async callback")
                    .expect("map staging buffer");
                let data = slice.get_mapped_range().expect("mapped range");
                let row_start = (y * self.bytes_per_row) as usize;
                let row = &data[row_start..row_start + (self.width * 8) as usize];
                let (pixels, _) = row.as_chunks::<8>();
                let px = pixels[x as usize];
                let rgba = [
                    f16_to_f32(u16::from_le_bytes([px[0], px[1]])),
                    f16_to_f32(u16::from_le_bytes([px[2], px[3]])),
                    f16_to_f32(u16::from_le_bytes([px[4], px[5]])),
                    f16_to_f32(u16::from_le_bytes([px[6], px[7]])),
                ];
                drop(data);
                self.buffer.unmap();
                rgba
            }

            fn read_center(&self) -> [f32; 4] {
                self.read_at(self.width / 2, self.height / 2)
            }
        }

        struct RunState {
            width: u32,
            height: u32,
            fill_rgba: [f32; 4],
            right_half_rgba: Option<[f32; 4]>,
            checker_alt: Option<[f32; 4]>,
            velocity_uv: [f32; 2],
            depth_clear: f32,
            params: TaaFrameParams,
            forget_after: bool,
            has_history_after: bool,
            had_view_after: bool,
            capture: Option<Capture>,
        }

        struct TaaTestEffect {
            pass: Option<TaaPass>,
            state: Arc<Mutex<RunState>>,
        }

        impl GpuEffect for TaaTestEffect {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let mut st = self.state.lock().expect("lock run state");
                let pass = self.pass.get_or_insert_with(|| TaaPass::new(cx.device));

                let w = st.width;
                let h = st.height;
                let color_tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("taa-test-color"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let mut pixels = Vec::with_capacity((w * h * 8) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let base = match st.right_half_rgba {
                            Some(rhs) if x >= w / 2 => rhs,
                            _ => st.fill_rgba,
                        };
                        let c = match st.checker_alt {
                            Some(alt) if (x + y) % 2 == 1 => alt,
                            _ => base,
                        };
                        for ch in c {
                            pixels.extend_from_slice(&f32_to_f16(ch).to_le_bytes());
                        }
                    }
                }
                cx.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &color_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &pixels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 8),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

                let velocity_tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("taa-test-velocity"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rg16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let mut vel_bytes = Vec::with_capacity((w * h * 4) as usize);
                let vx = f32_to_f16(st.velocity_uv[0]).to_le_bytes();
                let vy = f32_to_f16(st.velocity_uv[1]).to_le_bytes();
                for _ in 0..(w * h) {
                    vel_bytes.extend_from_slice(&vx);
                    vel_bytes.extend_from_slice(&vy);
                }
                cx.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &velocity_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &vel_bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(w * 4),
                        rows_per_image: Some(h),
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                let velocity_view =
                    velocity_tex.create_view(&wgpu::TextureViewDescriptor::default());

                let depth_tex = cx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("taa-test-depth"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
                {
                    let _clear = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("taa-test-depth-clear"),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(st.depth_clear),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                }

                let _resolved_view = pass.render(
                    cx.device,
                    cx.queue,
                    cx.encoder,
                    w,
                    h,
                    &color_view,
                    &depth_view,
                    &depth_tex,
                    &velocity_view,
                    &st.params,
                );

                let (out_tex, out_w, out_h) = pass
                    .active_texture()
                    .expect("taa active texture after render");
                let bpr = align_256(out_w * 8);
                let staging = cx.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("taa-test-readback"),
                    size: u64::from(bpr) * u64::from(out_h),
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
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(bpr),
                            rows_per_image: Some(out_h),
                        },
                    },
                    wgpu::Extent3d {
                        width: out_w,
                        height: out_h,
                        depth_or_array_layers: 1,
                    },
                );
                st.capture = Some(Capture {
                    device: cx.device.clone(),
                    buffer: staging,
                    width: out_w,
                    height: out_h,
                    bytes_per_row: bpr,
                });

                if st.forget_after {
                    pass.forget();
                }
                st.has_history_after = pass.has_history();
                st.had_view_after = pass.view().is_some();
            }
        }

        fn make_test_app(state: Arc<Mutex<RunState>>) -> App {
            let mut app = App::new();
            let world = app.world_mut();
            world.insert_resource(WindowArea::new(16.0, 16.0));
            let mut effects = GpuEffects::new();
            effects.insert(1, TaaTestEffect { pass: None, state });
            world.insert_resource(effects);
            world.spawn((
                Layout {
                    width: Size::Fill,
                    height: Size::Fill,
                    ..Layout::column()
                },
                EffectSlot::new(1),
            ));
            app
        }

        #[test]
        fn taa_pass_gpu_history_variance_clip_resize_and_forget() {
            let _gpu_guard = crate::test_gpu_lock();
            let Ok(mut gpu) = Exporter::new() else {
                return;
            };
            let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, Vec3::Y);
            let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
            let vp = proj * view;
            let inv_vp = vp.inverse();

            let state = Arc::new(Mutex::new(RunState {
                width: 16,
                height: 16,
                fill_rgba: [0.8, 0.2, 0.1, 1.0],
                right_half_rgba: None,
                checker_alt: None,
                velocity_uv: [0.0, 0.0],
                depth_clear: 0.5,
                params: TaaFrameParams {
                    inv_view_proj: inv_vp,
                    prev_view_proj: vp,
                    jitter_uv: [0.0, 0.0],
                    blend_factor: 0.2,
                    variance_gamma: 1.25,
                    has_history: true,
                },
                forget_after: false,
                has_history_after: false,
                had_view_after: false,
                capture: None,
            }));

            let mut app = make_test_app(Arc::clone(&state));

            let run_frame = |app: &mut App, gpu: &mut Exporter| {
                app.update();
                let frame = rndr_paint::frame(app);
                gpu.render_frame(Some(app.world()), &frame, 16, 16, 1.0)
                    .expect("headless render_frame succeeded");
            };

            // Frame 1: no history yet -> passes current HDR color through directly.
            run_frame(&mut app, &mut gpu);
            let px1 = {
                let mut st = state.lock().expect("lock");
                assert!(st.has_history_after);
                assert!(st.had_view_after);
                st.capture.take().expect("capture frame 1").read_center()
            };
            assert!((px1[0] - 0.8).abs() < 0.01, "frame 1 red = {}", px1[0]);
            assert!((px1[1] - 0.2).abs() < 0.01, "frame 1 green = {}", px1[1]);
            assert!((px1[2] - 0.1).abs() < 0.01, "frame 1 blue = {}", px1[2]);

            // Frame 2: checkerboard current frame (center is 0.2, neighbors alternate 0.2 and 0.9)
            // so 3x3 variance AABB admits the 0.8 red history and blends temporally toward history.
            {
                let mut st = state.lock().expect("lock");
                st.fill_rgba = [0.2, 0.2, 0.1, 1.0];
                st.checker_alt = Some([0.9, 0.2, 0.1, 1.0]);
            }
            run_frame(&mut app, &mut gpu);
            let px2 = {
                let mut st = state.lock().expect("lock");
                st.capture.take().expect("capture frame 2").read_center()
            };
            assert!(
                px2[0] > 0.45 && px2[0] < 0.78,
                "frame 2 should temporally blend history (0.8) with current (0.2), got {}",
                px2[0]
            );

            // Frame 3: uniform sudden color change (0.1, 0.9, 0.3) -> zero 3x3 variance clips
            // stale history cleanly to current color (anti-ghosting).
            {
                let mut st = state.lock().expect("lock");
                st.fill_rgba = [0.1, 0.9, 0.3, 1.0];
                st.checker_alt = None;
            }
            run_frame(&mut app, &mut gpu);
            let px3 = {
                let mut st = state.lock().expect("lock");
                st.capture.take().expect("capture frame 3").read_center()
            };
            assert!(
                (px3[0] - 0.1).abs() < 0.01,
                "variance clip red = {}",
                px3[0]
            );
            assert!(
                (px3[1] - 0.9).abs() < 0.01,
                "variance clip green = {}",
                px3[1]
            );

            // Frame 4: resize to 32x32 invalidates history and outputs current cleanly;
            // then `forget()` drops targets and resets `has_history()` / `view()`.
            {
                let mut st = state.lock().expect("lock");
                st.width = 32;
                st.height = 32;
                st.fill_rgba = [0.3, 0.4, 0.5, 1.0];
                st.forget_after = true;
            }
            run_frame(&mut app, &mut gpu);
            let px4 = {
                let mut st = state.lock().expect("lock");
                assert!(!st.has_history_after);
                assert!(!st.had_view_after);
                st.capture.take().expect("capture frame 4").read_center()
            };
            assert!((px4[0] - 0.3).abs() < 0.01, "resize red = {}", px4[0]);
            assert!((px4[1] - 0.4).abs() < 0.01, "resize green = {}", px4[1]);
            assert!((px4[2] - 0.5).abs() < 0.01, "resize blue = {}", px4[2]);
        }

        #[test]
        fn taa_pass_gpu_velocity_reprojection_and_disocclusion_rejection() {
            let _gpu_guard = crate::test_gpu_lock();
            let Ok(mut gpu) = Exporter::new() else {
                return;
            };
            let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.0), Vec3::ZERO, Vec3::Y);
            let proj = Mat4::perspective_rh(0.7, 1.0, 0.1, 100.0);
            let vp = proj * view;
            let inv_vp = vp.inverse();

            let state = Arc::new(Mutex::new(RunState {
                width: 16,
                height: 16,
                // Frame 1: left half bright red, right half deep blue at depth 0.5.
                fill_rgba: [0.9, 0.1, 0.1, 1.0],
                right_half_rgba: Some([0.1, 0.1, 0.9, 1.0]),
                checker_alt: None,
                velocity_uv: [0.0, 0.0],
                depth_clear: 0.5,
                params: TaaFrameParams {
                    inv_view_proj: inv_vp,
                    prev_view_proj: vp,
                    jitter_uv: [0.0, 0.0],
                    blend_factor: 0.15,
                    variance_gamma: 1.5,
                    has_history: true,
                },
                forget_after: false,
                has_history_after: false,
                had_view_after: false,
                capture: None,
            }));

            let mut app = make_test_app(Arc::clone(&state));
            let run_frame = |app: &mut App, gpu: &mut Exporter| {
                app.update();
                let frame = rndr_paint::frame(app);
                gpu.render_frame(Some(app.world()), &frame, 16, 16, 1.0)
                    .expect("headless render_frame succeeded");
            };

            // Frame 1 seeds history (x < 8 red, x >= 8 blue) and prev_depth = 0.5.
            run_frame(&mut app, &mut gpu);
            let _ = state.lock().expect("lock").capture.take();

            // Frame 2: non-zero velocity (+4px right = +0.25 UV). Pixel (10, 8) was blue on
            // frame 1, so camera-only reprojection would pull blue; velocity reprojects to (6, 8)
            // which was bright red on frame 1! Checkerboard AABB allows red history to blend in.
            {
                let mut st = state.lock().expect("lock");
                st.fill_rgba = [0.2, 0.1, 0.1, 1.0];
                st.right_half_rgba = None;
                st.checker_alt = Some([0.9, 0.1, 0.1, 1.0]);
                st.velocity_uv = [4.0 / 16.0, 0.0];
                st.depth_clear = 0.5;
            }
            run_frame(&mut app, &mut gpu);
            let px_vel = {
                let mut st = state.lock().expect("lock");
                st.capture.take().expect("capture vel frame").read_at(10, 8)
            };
            assert!(
                px_vel[0] > 0.50 && px_vel[2] < 0.25,
                "velocity (+4px) must reproject red history from x=6 into x=10, got {px_vel:?}"
            );

            // Frame 3: place a close crimson foreground at depth 0.2 to seed prev_depth = 0.2.
            {
                let mut st = state.lock().expect("lock");
                st.fill_rgba = [0.95, 0.05, 0.05, 1.0];
                st.checker_alt = None;
                st.velocity_uv = [0.0, 0.0];
                st.depth_clear = 0.2;
            }
            run_frame(&mut app, &mut gpu);
            let _ = state.lock().expect("lock").capture.take();

            // Frame 4: foreground moves away leaving far background (depth = 0.95) with wide
            // 3x3 variance that would admit crimson if disocclusion were not rejected!
            // Depth disocclusion (prev_depth 0.2 << curr_depth 0.95) must output 100% current.
            {
                let mut st = state.lock().expect("lock");
                st.fill_rgba = [0.15, 0.65, 0.20, 1.0];
                st.checker_alt = Some([0.90, 0.65, 0.20, 1.0]);
                st.velocity_uv = [0.0, 0.0];
                st.depth_clear = 0.95;
            }
            run_frame(&mut app, &mut gpu);
            let px_disocc = {
                let mut st = state.lock().expect("lock");
                st.capture
                    .take()
                    .expect("capture disocclusion frame")
                    .read_center()
            };
            assert!(
                (px_disocc[0] - 0.15).abs() < 0.01 && (px_disocc[1] - 0.65).abs() < 0.01,
                "depth disocclusion must immediately reject stale crimson history, got {px_disocc:?}"
            );
        }
    }
}
