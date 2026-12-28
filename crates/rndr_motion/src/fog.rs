//! Exponential height fog, Henyey-Greenstein sun forward in-scattering, and
//! volumetric crepuscular light shafts.
//!
//! Uses fullscreen-triangle fragment passes (no compute shaders or storage textures)
//! so it works identically across Vulkan, Metal, DX12, WebGPU, and WebGL2.
//! Outputs an `Rgba16Float` texture where `.rgb` holds premultiplied linear
//! in-scattered fog and volumetric shafts, and `.a` holds transmittance `T` in `[0, 1]`
//! so downstream HDR compositing is simply `hdr.rgb * fog.a + fog.rgb`.

use std::f32::consts::PI;

use glam::{Mat4, Vec3, Vec4};
use rndr_render::wgpu;

use crate::scene::{Fog, Scene3d};
use crate::shadow::{CascadeSet, CSM_UNIFORM_FLOATS};
use crate::viewport::{bytes, linear};

/// Output and intermediate fog/scattering texture format.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Default Henyey-Greenstein forward-scattering anisotropy parameter (`g`).
pub(crate) const FOG_ANISOTROPY: f32 = 0.65;

/// Maximum ray distance used to accumulate atmospheric haze on sky pixels (`depth >= 0.9999`).
const SKY_MAX_DIST: f32 = 60.0;

/// Maximum raymarch distance for shadowed volumetric crepuscular shafts.
const SHAFT_MAX_DIST: f32 = 48.0;

/// Relative view-depth threshold for edge-preserving separable bilateral filtering.
const BILATERAL_DEPTH_THRESHOLD: f32 = 0.03;

/// Exponent clamp bounds preventing `f32` overflow/underflow at extreme altitudes.
const EXP_MIN: f32 = -60.0;
const EXP_MAX: f32 = 20.0;

/// Total `f32` count of `FogUniforms` in `fog.wgsl`:
/// - `0..16`:   `inv_view_proj: mat4x4<f32>`
/// - `16..48`: 8 × `vec4<f32>` (`view_z_row`, `eye`, `light_dir`, `light_color`,
///   `fog_color`, `height_cfg`, `sizes`, `pass_cfg`)
/// - `48..132`: `csm: CsmData` (84 floats)
///
/// Total = 132 floats = 528 bytes (16-byte aligned).
const FOG_UNIFORM_FLOATS: usize = 16 + 8 * 4 + CSM_UNIFORM_FLOATS;
const FOG_UNIFORM_BYTES: u64 = (FOG_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

/// IEEE-754 binary16 bytes for `(0.0, 0.0, 0.0, 1.0)` (zero in-scatter, full transmittance).
const NEUTRAL_F16_BYTES: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3C];

/// Exact analytical optical depth of exponential height fog along a view ray.
///
/// Integrates `density * exp(-falloff * (eye_y + ray_y * t - base_height))` over
/// `t in [0, dist]`. Matches `height_fog_optical_depth` in `fog.wgsl` identically,
/// using a second-order Taylor series near `falloff * ray_y * dist == 0` for
/// smooth numerical stability across horizontal rays and overflow-free evaluation
/// on steep downward slopes.
#[allow(dead_code)] // Shared CPU/GPU parity helper wired in Wave 3 and tested here.
pub(crate) fn analytical_height_fog_optical_depth(
    eye_y: f32,
    ray_y: f32,
    dist: f32,
    density: f32,
    falloff: f32,
    base_height: f32,
) -> f32 {
    if !eye_y.is_finite()
        || !ray_y.is_finite()
        || !dist.is_finite()
        || !density.is_finite()
        || !falloff.is_finite()
        || !base_height.is_finite()
        || density <= 0.0
        || dist <= 0.0
    {
        return 0.0;
    }

    let f = falloff.max(0.0);
    let b0 = f * (eye_y - base_height);
    let a = f * ray_y;
    let x = a * dist;

    if x.abs() < 1e-3 {
        let peak = (-b0).clamp(EXP_MIN, EXP_MAX).exp();
        return (density * peak * dist * (1.0 - 0.5 * x + (x * x) / 6.0)).max(0.0);
    }

    let b1 = b0 + x;
    let max_exp = (-b0).max(-b1).clamp(EXP_MIN, EXP_MAX);
    (density * max_exp.exp() * (1.0 - (-x.abs()).exp()) / a.abs()).max(0.0)
}

/// Normalized Henyey-Greenstein scattering phase function `P_HG(cos_theta, g)`.
///
/// `cos_theta = dot(ray_dir, light_dir)` equals `+1.0` when looking directly into
/// the sun. Matches `henyey_greenstein` in `fog.wgsl` identically.
#[allow(dead_code)] // Shared CPU/GPU parity helper wired in Wave 3 and tested here.
pub(crate) fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let gc = if g.is_finite() {
        g.clamp(-0.99, 0.99)
    } else {
        0.0
    };
    let ct = if cos_theta.is_finite() {
        cos_theta.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let g2 = gc * gc;
    let denom = (1.0 + g2 - 2.0 * gc * ct).max(1e-4);
    (1.0 - g2) / (4.0 * PI * denom * denom.sqrt())
}

/// Per-frame camera, sun, shadow cascade, and authored fog parameters for [`FogPass`].
#[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FogFrameParams {
    /// Inverse of the camera `projection * view` matrix (NDC clip space -> world space).
    pub inv_view_proj: Mat4,
    /// Negative row 2 of the camera view matrix (`dot(view_z_row, vec4(world, 1.0))` = positive view depth).
    pub view_z_row: Vec4,
    /// Camera eye position in world space.
    pub eye: Vec3,
    /// Unit vector pointing toward the directional sun light.
    pub light_dir: Vec3,
    /// Linear HDR directional sun radiance (colour premultiplied by intensity).
    pub light_color: Vec3,
    /// Linear HDR sky horizon colour used when [`Fog::color`] is `None`.
    pub sky_horizon: Vec3,
    /// Four-cascade shadow map uniform floats (`CsmData`, 84 floats).
    pub csm_floats: [f32; CSM_UNIFORM_FLOATS],
    /// Authored height fog and volumetric light shaft settings.
    pub fog: Fog,
}

impl FogFrameParams {
    /// Builds [`FogFrameParams`] from a [`Scene3d`], active [`Fog`], viewport aspect ratio,
    /// and optional 4-cascade shadow set.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn from_scene(
        scene: &Scene3d,
        fog: Fog,
        aspect: f32,
        cascades: Option<CascadeSet>,
    ) -> Self {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let view = scene.camera.view();
        let proj = scene.camera.projection(aspect);
        let inv_view_proj = (proj * view).inverse();
        let view_z_row = -view.row(2);
        let eye = scene.camera.eye();
        let light_dir = scene.light.toward.normalize_or_zero();
        let light_color = linear(scene.light.color).truncate() * scene.light.intensity.max(0.0);
        let sky_horizon = scene
            .sky
            .map(|sky| linear(sky.horizon).truncate())
            .unwrap_or(Vec3::new(0.45, 0.55, 0.68));
        let csm_floats =
            cascades.map_or_else(CascadeSet::empty_uniform_floats, |c| c.uniform_floats());
        Self {
            inv_view_proj,
            view_z_row,
            eye,
            light_dir,
            light_color,
            sky_horizon,
            csm_floats,
            fog,
        }
    }
}

/// Multi-pass GPU volumetric height fog and crepuscular light shaft renderer.
#[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
pub(crate) struct FogPass {
    eval_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    eval_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    depth_sampler: wgpu::Sampler,
    output_sampler: wgpu::Sampler,
    eval_uniform: wgpu::Buffer,
    blur_h_uniform: wgpu::Buffer,
    blur_v_uniform: wgpu::Buffer,
    neutral_tex: wgpu::Texture,
    neutral_view: wgpu::TextureView,
    neutral_ready: bool,
    active: bool,
    targets: Option<Targets>,
}

struct Targets {
    /// Viewport depth buffer dimensions these targets match.
    depth_size: [u32; 2],
    /// Half-resolution fog target dimensions.
    fog_size: [u32; 2],
    /// Primary ping-pong target (receives Pass 1 eval and Pass 3 vertical blur output).
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    fog_a_tex: wgpu::Texture,
    fog_a_view: wgpu::TextureView,
    /// Secondary ping-pong target (receives Pass 2 horizontal blur output).
    #[expect(dead_code, reason = "texture kept alive for view")]
    fog_b_tex: wgpu::Texture,
    fog_b_view: wgpu::TextureView,
}

impl FogPass {
    /// Creates height fog + volumetric shaft render pipelines, uniform buffers,
    /// samplers, and the 1×1 neutral `(0, 0, 0, 1)` fallback texture.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let source = concat!(
            include_str!("csm.wgsl"),
            "\n",
            include_str!("tonemap.wgsl"),
            "\n",
            include_str!("fog.wgsl"),
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-fog"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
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
        let depth_sampler_entry = entry(
            2,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
        );
        let shadow_entry = entry(
            3,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
        );
        let shadow_sampler_entry = entry(
            4,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
        );
        let fog_src_entry = entry(
            5,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        );

        let eval_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-fog-eval"),
            entries: &[
                uniform_entry,
                depth_entry,
                depth_sampler_entry,
                shadow_entry,
                shadow_sampler_entry,
            ],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-fog-blur"),
            entries: &[
                uniform_entry,
                depth_entry,
                depth_sampler_entry,
                fog_src_entry,
            ],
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

        let eval_pipeline = make_pipeline("motion-fog-eval", &eval_layout, "eval_fs");
        let blur_pipeline = make_pipeline("motion-fog-blur", &blur_layout, "blur_fs");

        let depth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-fog-depth-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let output_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-fog-output-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let make_uniform = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: FOG_UNIFORM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };

        #[cfg(test)]
        let neutral_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC;
        #[cfg(not(test))]
        let neutral_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;

        let (neutral_tex, neutral_view) = create_fog_texture(device, [1, 1], neutral_usage);

        Self {
            eval_layout,
            blur_layout,
            eval_pipeline,
            blur_pipeline,
            depth_sampler,
            output_sampler,
            eval_uniform: make_uniform("motion-fog-eval-params"),
            blur_h_uniform: make_uniform("motion-fog-blur-h-params"),
            blur_v_uniform: make_uniform("motion-fog-blur-v-params"),
            neutral_tex,
            neutral_view,
            neutral_ready: false,
            active: false,
            targets: None,
        }
    }

    /// Uploads `(0.0, 0.0, 0.0, 1.0)` once to the 1×1 neutral `Rgba16Float` texture.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn init_neutral(&mut self, queue: &wgpu::Queue) {
        if self.neutral_ready {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.neutral_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &NEUTRAL_F16_BYTES,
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

    /// Marks fog disabled for the current frame with zero render-pass overhead.
    ///
    /// Ensures the 1×1 neutral `(0.0, 0.0, 0.0, 1.0)` texture is uploaded so
    /// [`Self::view`] and [`Self::neutral_view`] evaluate to an identity composite.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn clear_disabled(&mut self, queue: &wgpu::Queue) {
        self.init_neutral(queue);
        self.active = false;
    }

    /// Drops resolution-dependent intermediate targets when the viewport resizes.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn forget(&mut self) {
        self.targets = None;
        self.active = false;
    }

    /// Evaluates exponential height fog and optional CSM volumetric light shafts.
    ///
    /// When `params.fog.density <= 1e-6` or either viewport dimension is zero, skips
    /// all GPU passes and switches [`Self::view`] to the 1×1 neutral `(0, 0, 0, 1)`
    /// texture. When `shafts > 0.001` and CSM is active, runs a separable 7-tap
    /// depth-aware bilateral blur after the 16-step IGN-jittered raymarch.
    #[allow(dead_code, clippy::too_many_arguments)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        params: &FogFrameParams,
        depth_view: &wgpu::TextureView,
        shadow_view: &wgpu::TextureView,
        shadow_sampler: &wgpu::Sampler,
    ) {
        self.init_neutral(queue);

        if width == 0
            || height == 0
            || !params.fog.density.is_finite()
            || params.fog.density <= 1e-6
        {
            self.active = false;
            return;
        }

        let depth_size = [width, height];
        let needs_alloc = self
            .targets
            .as_ref()
            .is_none_or(|t| t.depth_size != depth_size);
        if needs_alloc {
            let fog_size = [width.div_ceil(2).max(1), height.div_ceil(2).max(1)];
            #[cfg(test)]
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

            let (fog_a_tex, fog_a_view) = create_fog_texture(device, fog_size, usage);
            let (fog_b_tex, fog_b_view) = create_fog_texture(device, fog_size, usage);
            self.targets = Some(Targets {
                depth_size,
                fog_size,
                fog_a_tex,
                fog_a_view,
                fog_b_tex,
                fog_b_view,
            });
        }

        let targets = self.targets.as_ref().expect("targets just allocated");

        let eval_data = pack_uniforms(params, depth_size, targets.fog_size, [0.0, 0.0]);
        queue.write_buffer(&self.eval_uniform, 0, &bytes(&eval_data));

        let eval_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-fog-eval"),
            layout: &self.eval_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.eval_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.depth_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(shadow_sampler),
                },
            ],
        });

        // Pass 1: Evaluate analytical height fog + optional 16-step IGN-jittered shafts.
        run_fullscreen_pass(
            encoder,
            "motion-fog-eval",
            &targets.fog_a_view,
            &self.eval_pipeline,
            &eval_bind,
        );

        let csm_enabled = params.csm_floats[68] > 0.5;
        let has_sun =
            params.light_dir.length_squared() > 0.25 && params.light_color.max_element() > 1e-5;
        let run_blur = params.fog.shafts > 0.001 && csm_enabled && has_sun;

        if run_blur {
            let blur_h_data = pack_uniforms(params, depth_size, targets.fog_size, [1.0, 0.0]);
            let blur_v_data = pack_uniforms(params, depth_size, targets.fog_size, [0.0, 1.0]);
            queue.write_buffer(&self.blur_h_uniform, 0, &bytes(&blur_h_data));
            queue.write_buffer(&self.blur_v_uniform, 0, &bytes(&blur_v_data));

            let make_blur_bind = |label, uniform: &wgpu::Buffer, src: &wgpu::TextureView| {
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
                            resource: wgpu::BindingResource::TextureView(depth_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.depth_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(src),
                        },
                    ],
                })
            };

            let blur_h_bind = make_blur_bind(
                "motion-fog-blur-h",
                &self.blur_h_uniform,
                &targets.fog_a_view,
            );
            let blur_v_bind = make_blur_bind(
                "motion-fog-blur-v",
                &self.blur_v_uniform,
                &targets.fog_b_view,
            );

            // Pass 2: Horizontal depth-aware bilateral blur (fog_a -> fog_b).
            run_fullscreen_pass(
                encoder,
                "motion-fog-blur-h",
                &targets.fog_b_view,
                &self.blur_pipeline,
                &blur_h_bind,
            );
            // Pass 3: Vertical depth-aware bilateral blur (fog_b -> fog_a).
            run_fullscreen_pass(
                encoder,
                "motion-fog-blur-v",
                &targets.fog_a_view,
                &self.blur_pipeline,
                &blur_v_bind,
            );
        }

        self.active = true;
    }

    /// Returns the active `Rgba16Float` fog texture view `(inscatter.rgb, transmittance)`,
    /// or the 1×1 neutral `(0, 0, 0, 1)` view when fog is disabled.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        if self.active {
            if let Some(targets) = &self.targets {
                return &targets.fog_a_view;
            }
        }
        &self.neutral_view
    }

    /// Returns the 1×1 neutral `(0.0, 0.0, 0.0, 1.0)` `Rgba16Float` texture view for
    /// zero-overhead compositing when `Scene3d::fog` is `None`.
    ///
    /// Call [`Self::init_neutral`] or [`Self::clear_disabled`] at least once with the
    /// device queue before sampling this view.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn neutral_view(&self) -> &wgpu::TextureView {
        &self.neutral_view
    }

    /// Returns the bilinear clamped sampler for upsampling [`Self::view`] during compositing.
    #[allow(dead_code)] // Wired into viewport pipelines in Wave 3.
    pub(crate) fn sampler(&self) -> &wgpu::Sampler {
        &self.output_sampler
    }
}

fn create_fog_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-fog"),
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

fn pack_uniforms(
    params: &FogFrameParams,
    depth_size: [u32; 2],
    fog_size: [u32; 2],
    blur_dir: [f32; 2],
) -> [f32; FOG_UNIFORM_FLOATS] {
    let mut out = [0.0_f32; FOG_UNIFORM_FLOATS];
    let fog_rgb = params
        .fog
        .color
        .map(|c| linear(c).truncate())
        .unwrap_or(params.sky_horizon)
        .max(Vec3::ZERO);
    let sun_dir = params.light_dir.normalize_or_zero();
    let sun_rgb = params.light_color.max(Vec3::ZERO);

    out[0..16].copy_from_slice(&params.inv_view_proj.to_cols_array());
    out[16..20].copy_from_slice(&params.view_z_row.to_array());
    out[20..24].copy_from_slice(&params.eye.extend(0.0).to_array());
    out[24..28].copy_from_slice(&[sun_dir.x, sun_dir.y, sun_dir.z, FOG_ANISOTROPY]);
    out[28..32].copy_from_slice(&[
        sun_rgb.x,
        sun_rgb.y,
        sun_rgb.z,
        params.fog.inscattering.max(0.0),
    ]);
    out[32..36].copy_from_slice(&[fog_rgb.x, fog_rgb.y, fog_rgb.z, params.fog.shafts.max(0.0)]);
    out[36..40].copy_from_slice(&[
        params.fog.density.max(0.0),
        params.fog.height_falloff.max(0.0),
        params.fog.base_height,
        SKY_MAX_DIST,
    ]);
    out[40..44].copy_from_slice(&[
        depth_size[0] as f32,
        depth_size[1] as f32,
        fog_size[0] as f32,
        fog_size[1] as f32,
    ]);
    out[44..48].copy_from_slice(&[
        blur_dir[0],
        blur_dir[1],
        BILATERAL_DEPTH_THRESHOLD,
        SHAFT_MAX_DIST,
    ]);
    out[48..48 + CSM_UNIFORM_FLOATS].copy_from_slice(&params.csm_floats);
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
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                }),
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
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
    use rndr_render::{wgpu, EffectContext, Exporter, GpuEffect, GpuEffects};

    use super::*;
    use crate::scene::{Cube, Light, OrbitCamera};
    use crate::shadow::CASCADE_COUNT;

    fn f16_to_f32(bits: u16) -> f32 {
        let sign = u32::from(bits >> 15) << 31;
        let exp = u32::from((bits >> 10) & 0x1F);
        let mant = u32::from(bits & 0x03FF);
        let f32_bits = if exp == 0 {
            if mant == 0 {
                sign
            } else {
                let mut m = mant;
                let mut e: i32 = -14;
                while (m & 0x0400) == 0 {
                    m <<= 1;
                    e -= 1;
                }
                m &= 0x03FF;
                sign | (((e + 127) as u32) << 23) | (m << 13)
            }
        } else if exp == 0x1F {
            sign | (0xFF << 23) | (mant << 13)
        } else {
            sign | ((exp + (127 - 15)) << 23) | (mant << 13)
        };
        f32::from_bits(f32_bits)
    }

    fn readback_rgba16f(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Vec<[f32; 4]> {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = width * 8;
        let padded = unpadded.div_ceil(align) * align;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fog-test-readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fog-test-readback"),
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
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for row in 0..height as usize {
            let row_start = row * padded as usize;
            for col in 0..width as usize {
                let px = row_start + col * 8;
                let r = f16_to_f32(u16::from_le_bytes([mapped[px], mapped[px + 1]]));
                let g = f16_to_f32(u16::from_le_bytes([mapped[px + 2], mapped[px + 3]]));
                let b = f16_to_f32(u16::from_le_bytes([mapped[px + 4], mapped[px + 5]]));
                let a = f16_to_f32(u16::from_le_bytes([mapped[px + 6], mapped[px + 7]]));
                pixels.push([r, g, b, a]);
            }
        }
        drop(mapped);
        buffer.unmap();
        pixels
    }

    #[test]
    fn analytical_height_fog_horizontal_ray_and_continuity() {
        let eye_y = 2.5;
        let dist = 20.0;
        let density = 0.04;
        let falloff = 0.25;
        let base_height = 0.5;

        // Exact horizontal ray (ray_y == 0): density * exp(-falloff * (eye_y - base_height)) * dist.
        let horiz =
            analytical_height_fog_optical_depth(eye_y, 0.0, dist, density, falloff, base_height);
        let expected = density * (-falloff * (eye_y - base_height)).exp() * dist;
        assert!(
            (horiz - expected).abs() < 1e-6,
            "horizontal ray mismatch: got {horiz}, expected {expected}"
        );

        // Smooth continuity as ray_y -> 0 from both positive and negative sides,
        // including right across the |falloff * ray_y * dist| = 1e-3 switchover.
        let epsilons = [1e-6_f32, 1e-5, 1e-4, 1.9e-4, 2.0e-4, 2.1e-4, 1e-3];
        for eps in epsilons {
            let up = analytical_height_fog_optical_depth(
                eye_y,
                eps,
                dist,
                density,
                falloff,
                base_height,
            );
            let down = analytical_height_fog_optical_depth(
                eye_y,
                -eps,
                dist,
                density,
                falloff,
                base_height,
            );
            assert!(up.is_finite() && down.is_finite());
            assert!(
                down > horiz && horiz > up,
                "expected down ({down}) > horiz ({horiz}) > up ({up}) at eps={eps}"
            );
            // Midpoint of symmetric small slopes approaches horizontal value to O(eps^2).
            let mid = 0.5 * (up + down);
            assert!(
                (mid - horiz).abs() < 1e-4,
                "discontinuity near ray_y=0 at eps={eps}: mid={mid}, horiz={horiz}"
            );
        }

        // Verify zero discontinuity right across x = +/- 1e-3 (ray_y = +/- 0.0002 here).
        let below_thresh = analytical_height_fog_optical_depth(
            eye_y,
            0.000199,
            dist,
            density,
            falloff,
            base_height,
        );
        let above_thresh = analytical_height_fog_optical_depth(
            eye_y,
            0.000201,
            dist,
            density,
            falloff,
            base_height,
        );
        assert!(
            (below_thresh - above_thresh).abs() < 1e-5,
            "switchover jump at |x|=1e-3: below={below_thresh}, above={above_thresh}"
        );
    }

    #[test]
    fn analytical_height_fog_slope_base_height_and_edge_cases() {
        let eye_y = 4.0;
        let dist = 15.0;
        let density = 0.035;
        let falloff = 0.22;
        let base_height = 0.0;

        // Steeper downward rays traverse denser lower air than horizontal or upward rays.
        let steep_down =
            analytical_height_fog_optical_depth(eye_y, -0.7, dist, density, falloff, base_height);
        let gentle_down =
            analytical_height_fog_optical_depth(eye_y, -0.2, dist, density, falloff, base_height);
        let flat =
            analytical_height_fog_optical_depth(eye_y, 0.0, dist, density, falloff, base_height);
        let gentle_up =
            analytical_height_fog_optical_depth(eye_y, 0.2, dist, density, falloff, base_height);
        let steep_up =
            analytical_height_fog_optical_depth(eye_y, 0.7, dist, density, falloff, base_height);
        assert!(steep_down > gentle_down);
        assert!(gentle_down > flat);
        assert!(flat > gentle_up);
        assert!(gentle_up > steep_up);
        assert!(steep_up > 0.0);

        // Raising base_height increases fog density at a fixed eye height.
        let low_base = analytical_height_fog_optical_depth(eye_y, 0.1, dist, density, falloff, 0.0);
        let high_base =
            analytical_height_fog_optical_depth(eye_y, 0.1, dist, density, falloff, 3.0);
        assert!(
            high_base > low_base,
            "higher base_height must increase optical depth: low={low_base}, high={high_base}"
        );

        // High altitude decays smoothly toward zero without underflow/NaN.
        let high_alt =
            analytical_height_fog_optical_depth(50.0, 0.2, dist, density, falloff, base_height);
        assert!(high_alt.is_finite() && high_alt >= 0.0 && high_alt < flat * 0.01);

        // Zero density or zero distance yields exact 0.0.
        assert_eq!(
            analytical_height_fog_optical_depth(eye_y, -0.3, dist, 0.0, falloff, base_height),
            0.0
        );
        assert_eq!(
            analytical_height_fog_optical_depth(eye_y, -0.3, 0.0, density, falloff, base_height),
            0.0
        );
        assert_eq!(
            analytical_height_fog_optical_depth(eye_y, -0.3, dist, -0.1, falloff, base_height),
            0.0
        );

        // Zero falloff reduces to uniform exponential fog: density * dist.
        let uniform = analytical_height_fog_optical_depth(eye_y, -0.5, dist, density, 0.0, 10.0);
        assert!((uniform - density * dist).abs() < 1e-6);

        // Extreme downward slope stays finite and positive (no exp overflow).
        let extreme = analytical_height_fog_optical_depth(200.0, -1.0, 500.0, density, 0.5, 0.0);
        assert!(extreme.is_finite() && extreme > 0.0);
    }

    #[test]
    fn henyey_greenstein_phase_ordering_positivity_and_normalization() {
        let g = FOG_ANISOTROPY;
        let forward = henyey_greenstein(1.0, g);
        let oblique = henyey_greenstein(0.5, g);
        let perp = henyey_greenstein(0.0, g);
        let backward = henyey_greenstein(-1.0, g);

        assert!(forward.is_finite() && forward > 0.0);
        assert!(oblique.is_finite() && oblique > 0.0);
        assert!(perp.is_finite() && perp > 0.0);
        assert!(backward.is_finite() && backward > 0.0);

        assert!(
            forward > oblique && oblique > perp && perp > backward,
            "expected forward ({forward}) > oblique ({oblique}) > perp ({perp}) > backward ({backward})"
        );

        // Isotropic scattering (g == 0) is constant 1 / (4*pi).
        let iso = 1.0 / (4.0 * PI);
        for ct in [-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
            assert!((henyey_greenstein(ct, 0.0) - iso).abs() < 1e-6);
        }

        // Numerical integral over the sphere: 2*pi * integral_{-1}^{1} P_HG(u, g) du == 1.0.
        let steps = 2000;
        let du = 2.0 / steps as f32;
        let mut integral = 0.0_f32;
        for i in 0..steps {
            let u = -1.0 + (i as f32 + 0.5) * du;
            let p = henyey_greenstein(u, g);
            assert!(p.is_finite() && p > 0.0);
            integral += 2.0 * PI * p * du;
        }
        assert!(
            (integral - 1.0).abs() < 1e-3,
            "Henyey-Greenstein spherical integral must equal 1.0, got {integral}"
        );

        // Extreme g values stay clamped, positive, and finite.
        for extreme_g in [-1.5_f32, -1.0, 1.0, 1.5, f32::NAN] {
            let p = henyey_greenstein(1.0, extreme_g);
            assert!(p.is_finite() && p > 0.0);
        }
    }

    /// Renders a synthetic split-depth buffer: top half = sky (1.0), bottom-left = near plane
    /// (z = -4.0), bottom-right = far plane (z = -24.0) to exercise sky clamping, distance
    /// attenuation, and depth-aware bilateral edge preservation.
    fn render_synthetic_depth(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        proj: Mat4,
    ) -> wgpu::TextureView {
        const DEPTH_WRITER_WGSL: &str = r#"
            @group(0) @binding(0) var<uniform> proj: mat4x4<f32>;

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
                if (in.uv.y < 0.45) {
                    return 1.0;
                }
                let z_dist = select(24.0, 4.0, in.uv.x < 0.5);
                let clip = proj * vec4<f32>(0.0, 0.0, -z_dist, 1.0);
                return clamp(clip.z / clip.w, 0.0, 1.0);
            }
        "#;

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog-test-depth"),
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
            label: Some("fog-test-depth-writer"),
            source: wgpu::ShaderSource::Wgsl(DEPTH_WRITER_WGSL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog-test-depth-writer"),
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
            label: Some("fog-test-depth-writer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fog-test-depth-writer"),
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

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fog-test-depth-proj"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform, 0, &bytes(&proj.to_cols_array()));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fog-test-depth-bind"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fog-test-depth"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fog-test-depth"),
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

    /// Creates a synthetic 4-layer shadow map array with partial occlusion (left half depth 0.25,
    /// right half depth 1.0) so volumetric shaft marching samples both shadowed and sunlit regions.
    fn render_synthetic_shadow_array(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: u32,
    ) -> (wgpu::TextureView, wgpu::Sampler) {
        const SHADOW_WRITER_WGSL: &str = r#"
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
                return select(1.0, 0.25, in.uv.x < 0.5);
            }
        "#;

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog-test-shadow-array"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: CASCADE_COUNT as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let array_view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            base_array_layer: 0,
            array_layer_count: Some(CASCADE_COUNT as u32),
            ..Default::default()
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fog-test-shadow-writer"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_WRITER_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fog-test-shadow-writer"),
            layout: None,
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

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fog-test-shadow-array"),
        });
        for layer in 0..CASCADE_COUNT as u32 {
            let layer_view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fog-test-shadow-layer"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &layer_view,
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
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fog-test-shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        (array_view, sampler)
    }

    #[test]
    fn gpu_fog_pass_renders_bounded_inscatter_and_transmittance() {
        struct CheckFog(Arc<AtomicBool>);
        impl GpuEffect for CheckFog {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let mut fog_pass = FogPass::new(cx.device);
                let _ = fog_pass.sampler();

                // 1. Disabled/neutral texture must be exact (0, 0, 0, 1).
                fog_pass.clear_disabled(cx.queue);
                let _ = fog_pass.neutral_view();
                let _ = fog_pass.view();
                let neutral = readback_rgba16f(cx.device, cx.queue, &fog_pass.neutral_tex, 1, 1);
                assert_eq!(neutral.len(), 1);
                assert_eq!(neutral[0], [0.0, 0.0, 0.0, 1.0]);

                // 2. Build a realistic scene with camera, directional sun, and 4 shadow cascades.
                let width = 32_u32;
                let height = 32_u32;
                let aspect = width as f32 / height as f32;
                let scene = Scene3d {
                    camera: OrbitCamera::looking(
                        Vec3::new(0.0, 2.0, 0.0),
                        Vec3::new(0.0, 2.0, -10.0),
                    ),
                    light: Light {
                        toward: Vec3::new(0.25, 0.35, -0.9).normalize(),
                        intensity: 2.0,
                        ..Light::default()
                    },
                    cubes: vec![
                        Cube {
                            position: Vec3::new(-3.0, 2.0, -8.0),
                            scale: Vec3::splat(3.0),
                            ..Cube::default()
                        },
                        Cube {
                            position: Vec3::new(5.0, 2.0, -20.0),
                            scale: Vec3::splat(4.0),
                            ..Cube::default()
                        },
                    ],
                    ..Scene3d::default()
                };
                let cascades = scene.shadow_cascades(aspect, 64);
                assert!(cascades.is_some());

                let proj = scene.camera.projection(aspect);
                let depth_view = render_synthetic_depth(cx.device, cx.queue, [width, height], proj);
                let (shadow_view, shadow_sampler) =
                    render_synthetic_shadow_array(cx.device, cx.queue, 64);

                // 3. Render full 3-pass Fog::default() (analytical height fog + 16-step CSM shafts + bilateral blur).
                let params = FogFrameParams::from_scene(&scene, Fog::default(), aspect, cascades);
                let mut encoder =
                    cx.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("fog-test-full"),
                        });
                fog_pass.render(
                    cx.device,
                    cx.queue,
                    &mut encoder,
                    width,
                    height,
                    &params,
                    &depth_view,
                    &shadow_view,
                    &shadow_sampler,
                );
                cx.queue.submit([encoder.finish()]);
                let _ = fog_pass.view();

                let targets = fog_pass.targets.as_ref().expect("targets allocated");
                let [fw, fh] = targets.fog_size;
                assert_eq!([fw, fh], [16, 16]);
                let pixels = readback_rgba16f(cx.device, cx.queue, &targets.fog_a_tex, fw, fh);
                assert_eq!(pixels.len(), (fw * fh) as usize);

                for (idx, px) in pixels.iter().enumerate() {
                    for ch in 0..4 {
                        assert!(
                            px[ch].is_finite(),
                            "pixel {idx} channel {ch} was non-finite: {px:?}"
                        );
                    }
                    assert!(
                        px[0] >= 0.0 && px[1] >= 0.0 && px[2] >= 0.0,
                        "pixel {idx} had negative inscatter: {px:?}"
                    );
                    assert!(
                        (0.0..=1.0).contains(&px[3]),
                        "pixel {idx} had out-of-range transmittance: {px:?}"
                    );
                }

                // Compare near geometry (bottom-left) vs far geometry (bottom-right) vs sky (top).
                let sample_at = |x: u32, y: u32| pixels[(y * fw + x) as usize];
                let near_px = sample_at(3, 12);
                let far_px = sample_at(12, 12);
                let sky_px = sample_at(8, 3);

                assert!(
                    near_px[3] > far_px[3],
                    "near geometry transmittance ({}) should exceed far geometry ({})",
                    near_px[3],
                    far_px[3]
                );
                assert!(
                    far_px[0] + far_px[1] + far_px[2] > near_px[0] + near_px[1] + near_px[2],
                    "far geometry inscatter ({far_px:?}) should exceed near ({near_px:?})"
                );
                assert!(
                    sky_px[0] + sky_px[1] + sky_px[2] > 0.0 && sky_px[3] < 1.0,
                    "sky pixel should accumulate horizon haze and shafts: {sky_px:?}"
                );

                // 4. Render single-pass analytical-only path (shafts == 0.0) and check bounds.
                let analytical_only = Fog {
                    shafts: 0.0,
                    ..Fog::default()
                };
                let params_no_shafts =
                    FogFrameParams::from_scene(&scene, analytical_only, aspect, cascades);
                let mut encoder2 =
                    cx.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("fog-test-analytical"),
                        });
                fog_pass.render(
                    cx.device,
                    cx.queue,
                    &mut encoder2,
                    width,
                    height,
                    &params_no_shafts,
                    &depth_view,
                    &shadow_view,
                    &shadow_sampler,
                );
                cx.queue.submit([encoder2.finish()]);

                let targets2 = fog_pass.targets.as_ref().expect("targets still allocated");
                let pixels2 = readback_rgba16f(cx.device, cx.queue, &targets2.fog_a_tex, fw, fh);
                for (idx, px) in pixels2.iter().enumerate() {
                    assert!(
                        px.iter().all(|v| v.is_finite())
                            && px[0] >= 0.0
                            && px[1] >= 0.0
                            && px[2] >= 0.0
                            && (0.0..=1.0).contains(&px[3]),
                        "analytical-only pixel {idx} invalid: {px:?}"
                    );
                }

                // 5. Verify forget() resets targets cleanly without panicking.
                fog_pass.forget();
                assert!(fog_pass.targets.is_none());

                self.0.store(true, Ordering::SeqCst);
            }
        }

        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckFog(Arc::clone(&validated)));
        world.insert_resource(effects);
        world.spawn((
            Layout {
                width: Size::Fill,
                height: Size::Fill,
                ..Layout::column()
            },
            EffectSlot::new(1),
        ));
        app.update();
        let frame = rndr_paint::frame(&mut app);
        gpu.render_frame(Some(app.world()), &frame, 8, 8, 1.0)
            .expect("headless export should succeed");
        assert!(validated.load(Ordering::SeqCst));
    }
}
