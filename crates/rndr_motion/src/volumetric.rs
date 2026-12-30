//! Opt-in volumetric raymarched clouds and animated 3D ground mist pass.
//!
//! Provides GPU-free configuration types ([`VolumetricClouds`], [`GroundMist`],
//! [`VolumetricAtmosphere`]) and exact ray-slab intersection maths unconditionally.
//! When the `viewport` feature is enabled, [`VolumetricPass`] executes a single
//! fullscreen-triangle fragment pass (`volumetric.wgsl`, no compute shaders or
//! storage textures) writing premultiplied linear `(inscatter.rgb, transmittance)`
//! into a full-resolution `Rgba16Float` texture so downstream HDR compositing is
//! `hdr.rgb * vol.a + vol.rgb`.

use serde::{Deserialize, Serialize};

#[cfg(feature = "viewport")]
use glam::{Mat4, Vec3};
#[cfg(feature = "viewport")]
use rndr_render::wgpu;

#[cfg(feature = "viewport")]
use crate::scene::Scene3d;
#[cfg(feature = "viewport")]
use crate::viewport::{bytes, linear};

/// Default maximum world-space cloud raymarch distance for unoccluded sky rays.
#[cfg(feature = "viewport")]
const CLOUD_MAX_DIST: f32 = 450.0;

/// Output texture format for volumetric clouds and ground mist.
#[cfg(feature = "viewport")]
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Total `f32` count of `VolumetricUniforms` in `volumetric.wgsl`:
/// - `0..16`:  `inv_view_proj: mat4x4<f32>`
/// - `16..60`: 11 × `vec4<f32>` (`eye`, `light_dir`, `light_color`, `cloud_cfg_a`,
///   `cloud_cfg_b`, `cloud_ambient`, `cloud_sun`, `mist_cfg_a`, `mist_cfg_b`,
///   `mist_color`, `sizes`)
///
/// Total = 60 floats = 240 bytes (16-byte aligned).
#[cfg(feature = "viewport")]
const VOLUMETRIC_UNIFORM_FLOATS: usize = 16 + 11 * 4;
#[cfg(feature = "viewport")]
const VOLUMETRIC_UNIFORM_BYTES: u64 =
    (VOLUMETRIC_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

#[cfg(feature = "viewport")]
const _: () = assert!(VOLUMETRIC_UNIFORM_BYTES.is_multiple_of(16));

/// Settings for raymarched 3D volumetric cumulus clouds in a horizontal altitude slab.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub struct VolumetricClouds {
    /// Whether volumetric clouds are enabled.
    pub enabled: bool,
    /// Sky cloud coverage in `0.0..=1.0`.
    pub coverage: f32,
    /// Extinction density scale (`>= 0.0`).
    pub density: f32,
    /// World-space Y altitude of the bottom of the cloud slab.
    pub base_altitude: f32,
    /// World-space Y altitude of the top of the cloud slab.
    pub top_altitude: f32,
    /// Horizontal XZ wind advection offset in world units.
    pub wind_offset: [f32; 2],
    /// Spatial frequency of 3D cloud billows.
    pub detail_scale: f32,
    /// Forward Henyey-Greenstein sun rim intensity.
    pub silver_lining: f32,
    /// Linear RGB shaded cloud base color.
    pub ambient_tint: [f32; 3],
    /// Linear RGB sunlit cloud peak tint.
    pub sun_tint: [f32; 3],
}

impl Default for VolumetricClouds {
    fn default() -> Self {
        Self {
            enabled: false,
            coverage: 0.48,
            density: 0.75,
            base_altitude: 45.0,
            top_altitude: 95.0,
            wind_offset: [0.0, 0.0],
            detail_scale: 0.012,
            silver_lining: 0.75,
            ambient_tint: [0.42, 0.50, 0.64],
            sun_tint: [1.15, 1.02, 0.86],
        }
    }
}

/// Settings for animated 3D low-lying valley ground mist.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub struct GroundMist {
    /// Whether low-lying ground mist is enabled.
    pub enabled: bool,
    /// Peak valley mist optical density (`>= 0.0`).
    pub density: f32,
    /// World-space Y floor of the dense mist layer.
    pub base_height: f32,
    /// World-space Y ceiling above which mist fades smoothly to zero.
    pub ceiling_height: f32,
    /// 3D animated wispy pocket contrast in `0.0..=1.0`.
    pub turbulence: f32,
    /// Horizontal XZ mist drift offset in world units.
    pub scroll_offset: [f32; 2],
    /// Linear RGB mist base tint.
    pub color: [f32; 3],
    /// Forward sun scatter strength in mist (`>= 0.0`).
    pub sun_scatter: f32,
    /// Maximum world-space raymarch distance for mist (`>= 0.0`).
    pub max_distance: f32,
}

impl Default for GroundMist {
    fn default() -> Self {
        Self {
            enabled: false,
            density: 0.045,
            base_height: 0.0,
            ceiling_height: 8.5,
            turbulence: 0.65,
            scroll_offset: [0.0, 0.0],
            color: [0.58, 0.65, 0.74],
            sun_scatter: 0.55,
            max_distance: 90.0,
        }
    }
}

/// Combined volumetric cloud and valley ground mist atmosphere settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub struct VolumetricAtmosphere {
    /// Volumetric cumulus cloud slab configuration.
    pub clouds: VolumetricClouds,
    /// Low-lying 3D drifting valley mist configuration.
    pub mist: GroundMist,
}

#[allow(dead_code)]
impl VolumetricAtmosphere {
    /// Returns `true` when either volumetric clouds or ground mist has an active,
    /// positive-density contribution.
    pub fn is_active(&self) -> bool {
        let clouds_active = self.clouds.enabled
            && self.clouds.density.is_finite()
            && self.clouds.density > 1e-5
            && self.clouds.coverage.is_finite()
            && self.clouds.coverage > 1e-4;
        let mist_active =
            self.mist.enabled && self.mist.density.is_finite() && self.mist.density > 1e-5;
        clouds_active || mist_active
    }

    /// Warm amber and gold sunlit cumulus clouds with ground mist disabled.
    pub fn golden_hour_clouds() -> Self {
        Self {
            clouds: VolumetricClouds {
                enabled: true,
                coverage: 0.54,
                density: 0.85,
                base_altitude: 42.0,
                top_altitude: 96.0,
                wind_offset: [0.0, 0.0],
                detail_scale: 0.012,
                silver_lining: 0.95,
                ambient_tint: [0.46, 0.36, 0.44],
                sun_tint: [1.45, 0.96, 0.58],
            },
            mist: GroundMist::default(),
        }
    }

    /// Cool drifting low-lying valley mist with clouds disabled.
    pub fn valley_mist() -> Self {
        Self {
            clouds: VolumetricClouds::default(),
            mist: GroundMist {
                enabled: true,
                density: 0.055,
                base_height: 0.0,
                ceiling_height: 9.5,
                turbulence: 0.72,
                scroll_offset: [0.0, 0.0],
                color: [0.54, 0.64, 0.76],
                sun_scatter: 0.65,
                max_distance: 95.0,
            },
        }
    }

    /// Epic open-world atmosphere with both volumetric sunlit clouds and drifting valley mist.
    pub fn open_world_epic() -> Self {
        Self {
            clouds: VolumetricClouds {
                enabled: true,
                coverage: 0.52,
                density: 0.82,
                base_altitude: 45.0,
                top_altitude: 100.0,
                wind_offset: [0.0, 0.0],
                detail_scale: 0.011,
                silver_lining: 0.85,
                ambient_tint: [0.42, 0.50, 0.66],
                sun_tint: [1.28, 1.06, 0.82],
            },
            mist: GroundMist {
                enabled: true,
                density: 0.042,
                base_height: 0.0,
                ceiling_height: 8.5,
                turbulence: 0.68,
                scroll_offset: [0.0, 0.0],
                color: [0.58, 0.66, 0.76],
                sun_scatter: 0.60,
                max_distance: 95.0,
            },
        }
    }
}

/// Computes the exact positive intersection interval `[t_enter, t_exit]` of a ray
/// starting at height `eye_y` with vertical direction component `ray_y` against the
/// horizontal altitude slab `[base_y, top_y]`, clamped to `[0.0, max_dist]`.
///
/// Returns `None` when any input is non-finite, the slab is invalid (`top_y <= base_y`),
/// `max_dist <= 0.0`, or the ray misses the slab before `max_dist`.
#[allow(dead_code)]
pub fn ray_slab_interval(
    eye_y: f32,
    ray_y: f32,
    base_y: f32,
    top_y: f32,
    max_dist: f32,
) -> Option<(f32, f32)> {
    if !eye_y.is_finite()
        || !ray_y.is_finite()
        || !base_y.is_finite()
        || !top_y.is_finite()
        || !max_dist.is_finite()
        || top_y <= base_y
        || max_dist <= 0.0
    {
        return None;
    }

    if ray_y.abs() < 1e-6 {
        return (eye_y >= base_y && eye_y <= top_y).then_some((0.0, max_dist));
    }

    let inv_y = 1.0 / ray_y;
    let t0 = (base_y - eye_y) * inv_y;
    let t1 = (top_y - eye_y) * inv_y;
    let t_enter = t0.min(t1).max(0.0);
    let t_exit = t0.max(t1).min(max_dist);

    if t_enter.is_finite() && t_exit.is_finite() && t_exit > t_enter {
        Some((t_enter, t_exit))
    } else {
        None
    }
}

#[cfg(feature = "viewport")]
fn sanitize_finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

#[cfg(feature = "viewport")]
fn sanitize_non_negative(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback.max(0.0)
    }
}

#[cfg(feature = "viewport")]
fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(feature = "viewport")]
fn sanitize_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        sanitize_non_negative(rgb[0], 0.0),
        sanitize_non_negative(rgb[1], 0.0),
        sanitize_non_negative(rgb[2], 0.0),
    ]
}

/// Per-frame camera, sun, and volumetric atmosphere inputs for [`VolumetricPass`].
#[cfg(feature = "viewport")]
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) struct VolumetricFrameParams {
    /// Inverse of the camera `projection * view` matrix (NDC clip space -> world space).
    pub inv_view_proj: Mat4,
    /// Camera eye position in world space.
    pub eye: Vec3,
    /// Unit vector pointing toward the directional sun light.
    pub light_dir: Vec3,
    /// Linear HDR directional sun radiance (colour premultiplied by intensity).
    pub light_color: Vec3,
    /// Authored volumetric cloud and ground mist configuration.
    pub atmosphere: VolumetricAtmosphere,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl VolumetricFrameParams {
    /// Builds [`VolumetricFrameParams`] from a [`Scene3d`], [`VolumetricAtmosphere`],
    /// and viewport aspect ratio.
    pub fn from_scene(scene: &Scene3d, atmosphere: VolumetricAtmosphere, aspect: f32) -> Self {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let view = scene.camera.view();
        let proj = scene.camera.projection(aspect);
        let inv_view_proj = (proj * view).inverse();
        let eye = scene.camera.eye();
        let light_dir = scene.light.toward.normalize_or_zero();
        let intensity = sanitize_non_negative(scene.light.intensity, 0.0);
        let light_color = linear(scene.light.color).truncate() * intensity;
        Self {
            inv_view_proj,
            eye,
            light_dir,
            light_color,
            atmosphere,
        }
    }
}

#[cfg(feature = "viewport")]
struct VolumetricTarget {
    size: [u32; 2],
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Single-pass GPU renderer for raymarched volumetric cumulus clouds and 3D ground mist.
#[cfg(feature = "viewport")]
#[allow(dead_code)]
pub(crate) struct VolumetricPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    depth_sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    target: Option<VolumetricTarget>,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl VolumetricPass {
    /// Creates the volumetric cloud & ground mist render pipeline, uniform buffer,
    /// and non-filtering depth sampler.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-volumetric"),
            source: wgpu::ShaderSource::Wgsl(include_str!("volumetric.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-volumetric"),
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
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                ),
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-volumetric"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-volumetric"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vol_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("vol_fs"),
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

        let depth_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-volumetric-depth-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-volumetric-params"),
            size: VOLUMETRIC_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            layout,
            pipeline,
            depth_sampler,
            uniform,
            target: None,
        }
    }

    /// Drops the resolution-dependent output texture when the viewport resizes.
    pub fn forget(&mut self) {
        self.target = None;
    }

    /// Returns the last rendered `Rgba16Float` volumetric texture view, if allocated.
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    /// Renders volumetric cumulus clouds and animated 3D ground mist into a full-resolution
    /// `Rgba16Float` texture storing premultiplied `(inscatter.rgb, transmittance)`.
    ///
    /// Resizes the target automatically when `(width, height)` changes. When the atmosphere
    /// is inactive or either dimension is zero, clears the output to neutral `(0, 0, 0, 1)`.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        depth_1x: &wgpu::TextureView,
        params: &VolumetricFrameParams,
    ) -> &wgpu::TextureView {
        let alloc_size = [width.max(1), height.max(1)];
        let needs_alloc = self.target.as_ref().is_none_or(|t| t.size != alloc_size);
        if needs_alloc {
            #[cfg(test)]
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            #[cfg(not(test))]
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

            let (texture, view) = create_volumetric_texture(device, alloc_size, usage);
            self.target = Some(VolumetricTarget {
                size: alloc_size,
                texture,
                view,
            });
        }

        let target = self.target.as_ref().expect("volumetric target allocated");
        let active = width > 0 && height > 0 && params.atmosphere.is_active();

        let bind_group = if active {
            let uniform_data = pack_uniforms(params, alloc_size);
            queue.write_buffer(&self.uniform, 0, &bytes(&uniform_data));
            Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion-volumetric"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(depth_1x),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.depth_sampler),
                    },
                ],
            }))
        } else {
            None
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-volumetric"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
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
            if let Some(ref bg) = bind_group {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, bg, &[]);
                pass.draw(0..3, 0..1);
            }
        }

        &self
            .target
            .as_ref()
            .expect("volumetric target allocated")
            .view
    }
}

#[cfg(feature = "viewport")]
fn create_volumetric_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-volumetric"),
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

/// Packs [`VolumetricFrameParams`] into the 60-float (240-byte, 16-byte aligned)
/// layout matching `VolumetricUniforms` in `volumetric.wgsl`, sanitizing all non-finite
/// and out-of-range values.
#[cfg(feature = "viewport")]
fn pack_uniforms(
    params: &VolumetricFrameParams,
    size: [u32; 2],
) -> [f32; VOLUMETRIC_UNIFORM_FLOATS] {
    let mut out = [0.0_f32; VOLUMETRIC_UNIFORM_FLOATS];

    let inv_cols = params.inv_view_proj.to_cols_array();
    let inv_safe = if inv_cols.iter().all(|v| v.is_finite()) {
        inv_cols
    } else {
        Mat4::IDENTITY.to_cols_array()
    };

    let eye = [
        sanitize_finite(params.eye.x, 0.0),
        sanitize_finite(params.eye.y, 0.0),
        sanitize_finite(params.eye.z, 0.0),
    ];

    let raw_sun = Vec3::new(
        sanitize_finite(params.light_dir.x, 0.0),
        sanitize_finite(params.light_dir.y, 0.0),
        sanitize_finite(params.light_dir.z, 0.0),
    );
    let sun_dir = raw_sun.normalize_or_zero();
    let sun_valid = if sun_dir.length_squared() > 0.25 {
        1.0
    } else {
        0.0
    };
    let sun_rgb = [
        sanitize_non_negative(params.light_color.x, 0.0),
        sanitize_non_negative(params.light_color.y, 0.0),
        sanitize_non_negative(params.light_color.z, 0.0),
    ];

    let clouds = params.atmosphere.clouds;
    let cloud_coverage = sanitize_unit(clouds.coverage);
    let cloud_density = sanitize_non_negative(clouds.density, 0.0);
    let cloud_detail = sanitize_finite(clouds.detail_scale, 0.012).clamp(1e-5, 10.0);
    let cloud_base = sanitize_finite(clouds.base_altitude, 45.0);
    let cloud_top = sanitize_finite(clouds.top_altitude, 95.0);
    let cloud_wind = [
        sanitize_finite(clouds.wind_offset[0], 0.0),
        sanitize_finite(clouds.wind_offset[1], 0.0),
    ];
    let cloud_ambient = sanitize_rgb(clouds.ambient_tint);
    let cloud_silver = sanitize_non_negative(clouds.silver_lining, 0.0);
    let cloud_sun = sanitize_rgb(clouds.sun_tint);
    let cloud_enabled = if clouds.enabled
        && cloud_density > 1e-5
        && cloud_coverage > 1e-4
        && cloud_top > cloud_base
    {
        1.0
    } else {
        0.0
    };

    let mist = params.atmosphere.mist;
    let mist_density = sanitize_non_negative(mist.density, 0.0);
    let mist_base = sanitize_finite(mist.base_height, 0.0);
    let mist_ceiling = sanitize_finite(mist.ceiling_height, 8.5);
    let mist_turbulence = sanitize_unit(mist.turbulence);
    let mist_sun_scatter = sanitize_non_negative(mist.sun_scatter, 0.0);
    let mist_scroll = [
        sanitize_finite(mist.scroll_offset[0], 0.0),
        sanitize_finite(mist.scroll_offset[1], 0.0),
    ];
    let mist_color = sanitize_rgb(mist.color);
    let mist_max_dist = sanitize_non_negative(mist.max_distance, 0.0);
    let mist_enabled = if mist.enabled
        && mist_density > 1e-5
        && mist_ceiling > mist_base
        && mist_max_dist > 1e-3
    {
        1.0
    } else {
        0.0
    };

    let w = size[0].max(1) as f32;
    let h = size[1].max(1) as f32;

    out[0..16].copy_from_slice(&inv_safe);
    out[16..20].copy_from_slice(&[eye[0], eye[1], eye[2], 0.0]);
    out[20..24].copy_from_slice(&[sun_dir.x, sun_dir.y, sun_dir.z, sun_valid]);
    out[24..28].copy_from_slice(&[sun_rgb[0], sun_rgb[1], sun_rgb[2], 0.0]);
    out[28..32].copy_from_slice(&[cloud_enabled, cloud_coverage, cloud_density, cloud_detail]);
    out[32..36].copy_from_slice(&[cloud_base, cloud_top, cloud_wind[0], cloud_wind[1]]);
    out[36..40].copy_from_slice(&[
        cloud_ambient[0],
        cloud_ambient[1],
        cloud_ambient[2],
        cloud_silver,
    ]);
    out[40..44].copy_from_slice(&[cloud_sun[0], cloud_sun[1], cloud_sun[2], CLOUD_MAX_DIST]);
    out[44..48].copy_from_slice(&[mist_enabled, mist_density, mist_base, mist_ceiling]);
    out[48..52].copy_from_slice(&[
        mist_turbulence,
        mist_sun_scatter,
        mist_scroll[0],
        mist_scroll[1],
    ]);
    out[52..56].copy_from_slice(&[mist_color[0], mist_color[1], mist_color[2], mist_max_dist]);
    out[56..60].copy_from_slice(&[w, h, 1.0 / w, 1.0 / h]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_atmosphere_is_inactive_with_expected_defaults() {
        let atm = VolumetricAtmosphere::default();
        assert!(!atm.is_active());
        assert!(!atm.clouds.enabled);
        assert!(!atm.mist.enabled);

        assert_eq!(atm.clouds.coverage, 0.48);
        assert_eq!(atm.clouds.density, 0.75);
        assert_eq!(atm.clouds.base_altitude, 45.0);
        assert_eq!(atm.clouds.top_altitude, 95.0);
        assert_eq!(atm.clouds.wind_offset, [0.0, 0.0]);
        assert_eq!(atm.clouds.detail_scale, 0.012);
        assert_eq!(atm.clouds.silver_lining, 0.75);
        assert_eq!(atm.clouds.ambient_tint, [0.42, 0.50, 0.64]);
        assert_eq!(atm.clouds.sun_tint, [1.15, 1.02, 0.86]);

        assert_eq!(atm.mist.density, 0.045);
        assert_eq!(atm.mist.base_height, 0.0);
        assert_eq!(atm.mist.ceiling_height, 8.5);
        assert_eq!(atm.mist.turbulence, 0.65);
        assert_eq!(atm.mist.scroll_offset, [0.0, 0.0]);
        assert_eq!(atm.mist.color, [0.58, 0.65, 0.74]);
        assert_eq!(atm.mist.sun_scatter, 0.55);
        assert_eq!(atm.mist.max_distance, 90.0);

        // Enabled with zero density or zero coverage must remain inactive.
        let zero_cloud = VolumetricAtmosphere {
            clouds: VolumetricClouds {
                enabled: true,
                coverage: 0.0,
                ..VolumetricClouds::default()
            },
            mist: GroundMist {
                enabled: true,
                density: 0.0,
                ..GroundMist::default()
            },
        };
        assert!(!zero_cloud.is_active());
    }

    #[test]
    fn presets_configure_expected_layers_and_palettes() {
        let golden = VolumetricAtmosphere::golden_hour_clouds();
        assert!(golden.is_active());
        assert!(golden.clouds.enabled);
        assert!(!golden.mist.enabled);
        assert!(golden.clouds.top_altitude > golden.clouds.base_altitude);
        assert!(golden.clouds.sun_tint[0] > golden.clouds.sun_tint[2]);

        let valley = VolumetricAtmosphere::valley_mist();
        assert!(valley.is_active());
        assert!(!valley.clouds.enabled);
        assert!(valley.mist.enabled);
        assert!(valley.mist.ceiling_height > valley.mist.base_height);
        assert!(valley.mist.color[2] > valley.mist.color[0]);

        let epic = VolumetricAtmosphere::open_world_epic();
        assert!(epic.is_active());
        assert!(epic.clouds.enabled);
        assert!(epic.mist.enabled);
        assert!(epic.clouds.top_altitude > epic.clouds.base_altitude);
        assert!(epic.mist.ceiling_height > epic.mist.base_height);
    }

    #[test]
    fn ray_slab_interval_handles_hit_miss_inside_horizontal_and_occlusion() {
        // Below slab looking up: exact entry and exit.
        let (enter, exit) = ray_slab_interval(0.0, 0.5, 45.0, 95.0, 450.0).unwrap();
        assert!((enter - 90.0).abs() < 1e-4);
        assert!((exit - 190.0).abs() < 1e-4);

        // Below slab looking down: misses completely.
        assert_eq!(ray_slab_interval(0.0, -0.5, 45.0, 95.0, 450.0), None);

        // Above slab looking down: enters top first, exits bottom.
        let (enter, exit) = ray_slab_interval(120.0, -0.5, 45.0, 95.0, 450.0).unwrap();
        assert!((enter - 50.0).abs() < 1e-4);
        assert!((exit - 150.0).abs() < 1e-4);

        // Inside slab looking up: starts at t = 0.0 and exits at top.
        let (enter, exit) = ray_slab_interval(60.0, 0.5, 45.0, 95.0, 450.0).unwrap();
        assert!((enter - 0.0).abs() < 1e-4);
        assert!((exit - 70.0).abs() < 1e-4);

        // Horizontal ray inside slab: spans full [0, max_dist].
        let (enter, exit) = ray_slab_interval(50.0, 0.0, 45.0, 95.0, 120.0).unwrap();
        assert_eq!(enter, 0.0);
        assert_eq!(exit, 120.0);

        // Horizontal ray outside slab: misses.
        assert_eq!(ray_slab_interval(10.0, 0.0, 45.0, 95.0, 120.0), None);
        assert_eq!(ray_slab_interval(120.0, 0.0, 45.0, 95.0, 120.0), None);

        // Geometry occlusion before slab entry: completely occluded.
        assert_eq!(ray_slab_interval(0.0, 0.5, 45.0, 95.0, 50.0), None);

        // Geometry occlusion inside slab: clamped to scene distance.
        let (enter, exit) = ray_slab_interval(0.0, 0.5, 45.0, 95.0, 130.0).unwrap();
        assert!((enter - 90.0).abs() < 1e-4);
        assert!((exit - 130.0).abs() < 1e-4);

        // Invalid slabs and non-finite inputs return None.
        assert_eq!(ray_slab_interval(0.0, 0.5, 95.0, 45.0, 450.0), None);
        assert_eq!(ray_slab_interval(0.0, 0.5, 50.0, 50.0, 450.0), None);
        assert_eq!(ray_slab_interval(0.0, 0.5, 45.0, 95.0, 0.0), None);
        assert_eq!(ray_slab_interval(f32::NAN, 0.5, 45.0, 95.0, 450.0), None);
        assert_eq!(
            ray_slab_interval(0.0, f32::INFINITY, 45.0, 95.0, 450.0),
            None
        );
    }

    #[test]
    fn atmosphere_serde_json_round_trip_and_defaults() {
        let mut original = VolumetricAtmosphere::open_world_epic();
        original.clouds.wind_offset = [14.5, -7.25];
        original.mist.scroll_offset = [-3.5, 9.0];

        let json = serde_json::to_string(&original).expect("serialize atmosphere");
        let decoded: VolumetricAtmosphere =
            serde_json::from_str(&json).expect("deserialize atmosphere");
        assert_eq!(decoded, original);

        // Empty JSON object falls back cleanly via #[serde(default)].
        let from_empty: VolumetricAtmosphere =
            serde_json::from_str("{}").expect("deserialize empty object");
        assert_eq!(from_empty, VolumetricAtmosphere::default());
        assert!(!from_empty.is_active());

        // Partial override preserves other defaults.
        let partial: VolumetricAtmosphere =
            serde_json::from_str(r#"{"clouds":{"enabled":true,"coverage":0.7}}"#)
                .expect("deserialize partial object");
        assert!(partial.clouds.enabled);
        assert_eq!(partial.clouds.coverage, 0.7);
        assert_eq!(partial.clouds.base_altitude, 45.0);
        assert!(!partial.mist.enabled);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn uniform_packing_alignment_float_count_and_layout() {
        assert_eq!(VOLUMETRIC_UNIFORM_FLOATS, 60);
        assert_eq!(VOLUMETRIC_UNIFORM_BYTES, 240);
        assert_eq!(VOLUMETRIC_UNIFORM_BYTES % 16, 0);

        let atmosphere = VolumetricAtmosphere::open_world_epic();
        let params = VolumetricFrameParams {
            inv_view_proj: Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)),
            eye: Vec3::new(4.0, 5.0, 6.0),
            light_dir: Vec3::new(0.0, 3.0, 4.0),
            light_color: Vec3::new(2.0, 1.5, 1.0),
            atmosphere,
        };
        let packed = pack_uniforms(&params, [1280, 720]);
        assert_eq!(packed.len(), VOLUMETRIC_UNIFORM_FLOATS);
        assert!(packed.iter().all(|v| v.is_finite()));

        // Eye and normalized sun direction.
        assert_eq!(&packed[16..19], &[4.0, 5.0, 6.0]);
        assert!((packed[21] - 0.6).abs() < 1e-5);
        assert!((packed[22] - 0.8).abs() < 1e-5);
        assert_eq!(packed[23], 1.0);
        assert_eq!(&packed[24..27], &[2.0, 1.5, 1.0]);

        // Cloud & mist enable flags and viewport sizes.
        assert_eq!(packed[28], 1.0);
        assert_eq!(packed[29], atmosphere.clouds.coverage);
        assert_eq!(packed[32], atmosphere.clouds.base_altitude);
        assert_eq!(packed[33], atmosphere.clouds.top_altitude);
        assert_eq!(packed[43], CLOUD_MAX_DIST);
        assert_eq!(packed[44], 1.0);
        assert_eq!(packed[45], atmosphere.mist.density);
        assert_eq!(packed[55], atmosphere.mist.max_distance);
        assert_eq!(packed[56], 1280.0);
        assert_eq!(packed[57], 720.0);
        assert!((packed[58] - 1.0 / 1280.0).abs() < 1e-7);
        assert!((packed[59] - 1.0 / 720.0).abs() < 1e-7);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn nan_and_negative_inputs_are_sanitized_safely() {
        let mut bad_atm = VolumetricAtmosphere {
            clouds: VolumetricClouds {
                enabled: true,
                coverage: f32::NAN,
                density: -5.0,
                base_altitude: f32::INFINITY,
                top_altitude: f32::NEG_INFINITY,
                wind_offset: [f32::NAN, f32::INFINITY],
                detail_scale: -2.0,
                silver_lining: f32::NAN,
                ambient_tint: [-1.0, f32::NAN, f32::INFINITY],
                sun_tint: [-0.5, -2.0, f32::NAN],
            },
            mist: GroundMist {
                enabled: true,
                density: f32::NAN,
                base_height: f32::NAN,
                ceiling_height: -4.0,
                turbulence: 5.0,
                scroll_offset: [f32::NEG_INFINITY, f32::NAN],
                color: [-3.0, f32::NAN, 1.2],
                sun_scatter: -1.0,
                max_distance: -10.0,
            },
        };
        assert!(!bad_atm.is_active());

        let params = VolumetricFrameParams {
            inv_view_proj: Mat4::from_cols_array(&[f32::NAN; 16]),
            eye: Vec3::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY),
            light_dir: Vec3::new(f32::NAN, 0.0, 0.0),
            light_color: Vec3::new(-4.0, f32::NAN, 2.0),
            atmosphere: bad_atm,
        };
        let packed = pack_uniforms(&params, [0, 0]);
        assert!(
            packed.iter().all(|v| v.is_finite()),
            "every packed uniform float must be finite"
        );
        // Invalid clouds & mist must be forced disabled.
        assert_eq!(packed[28], 0.0);
        assert_eq!(packed[44], 0.0);
        // Non-negative fields must remain >= 0.0.
        assert!(packed[24] >= 0.0 && packed[25] >= 0.0 && packed[26] >= 0.0);
        assert!(packed[29] >= 0.0 && packed[30] >= 0.0 && packed[31] > 0.0);
        assert!(packed[36] >= 0.0 && packed[37] >= 0.0 && packed[38] >= 0.0 && packed[39] >= 0.0);
        assert!(packed[40] >= 0.0 && packed[41] >= 0.0 && packed[42] >= 0.0);
        assert!(packed[45] >= 0.0 && packed[48] <= 1.0 && packed[49] >= 0.0);
        assert!(packed[52] >= 0.0 && packed[53] >= 0.0 && packed[54] >= 0.0 && packed[55] >= 0.0);
        // Zero viewport dimensions clamp safely to 1x1.
        assert_eq!(packed[56], 1.0);
        assert_eq!(packed[57], 1.0);

        // Inverted slab disables the layer even with positive density and coverage.
        bad_atm.clouds = VolumetricClouds {
            enabled: true,
            base_altitude: 80.0,
            top_altitude: 40.0,
            ..VolumetricClouds::default()
        };
        bad_atm.mist = GroundMist {
            enabled: true,
            base_height: 12.0,
            ceiling_height: 4.0,
            ..GroundMist::default()
        };
        let inverted = pack_uniforms(
            &VolumetricFrameParams {
                inv_view_proj: Mat4::IDENTITY,
                eye: Vec3::ZERO,
                light_dir: Vec3::Y,
                light_color: Vec3::ONE,
                atmosphere: bad_atm,
            },
            [64, 64],
        );
        assert_eq!(inverted[28], 0.0);
        assert_eq!(inverted[44], 0.0);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn frame_params_from_scene_handles_invalid_aspect_and_light() {
        let mut scene = Scene3d::default();
        scene.light.toward = Vec3::new(0.0, 3.0, 4.0);
        scene.light.intensity = 2.0;

        let params = VolumetricFrameParams::from_scene(
            &scene,
            VolumetricAtmosphere::golden_hour_clouds(),
            f32::NAN,
        );
        assert!(params
            .inv_view_proj
            .to_cols_array()
            .iter()
            .all(|v| v.is_finite()));
        assert!((params.light_dir.length() - 1.0).abs() < 1e-5);
        assert!(params.light_color.min_element() >= 0.0);
        assert!(params.atmosphere.clouds.enabled);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn gpu_volumetric_pass_renders_clouds_mist_and_resizes_cleanly() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects};

        use crate::scene::{Light, OrbitCamera};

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
                label: Some("volumetric-test-readback"),
                size: u64::from(padded * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("volumetric-test-readback"),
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
                let row_bytes = &mapped[row_start..row_start + (width as usize) * 8];
                let (chunks, _) = row_bytes.as_chunks::<8>();
                for px in chunks {
                    let r = f16_to_f32(u16::from_le_bytes([px[0], px[1]]));
                    let g = f16_to_f32(u16::from_le_bytes([px[2], px[3]]));
                    let b = f16_to_f32(u16::from_le_bytes([px[4], px[5]]));
                    let a = f16_to_f32(u16::from_le_bytes([px[6], px[7]]));
                    pixels.push([r, g, b, a]);
                }
            }
            drop(mapped);
            buffer.unmap();
            pixels
        }

        fn make_sky_depth(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            size: [u32; 2],
        ) -> wgpu::TextureView {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("volumetric-test-depth"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("volumetric-test-depth-clear"),
            });
            {
                let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("volumetric-test-depth-clear"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &view,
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
            }
            queue.submit([enc.finish()]);
            view
        }

        struct CheckVolumetric(Arc<AtomicBool>);
        impl GpuEffect for CheckVolumetric {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let mut pass = VolumetricPass::new(cx.device);
                assert!(pass.view().is_none());

                let depth = make_sky_depth(cx.device, cx.queue, [16, 16]);
                let scene = Scene3d {
                    camera: OrbitCamera::looking(
                        Vec3::new(0.0, 2.0, 0.0),
                        Vec3::new(0.0, 5.0, -10.0),
                    ),
                    light: Light {
                        toward: Vec3::new(0.25, 0.45, -0.85).normalize(),
                        intensity: 2.2,
                        ..Light::default()
                    },
                    ..Scene3d::default()
                };

                // 1. Inactive atmosphere clears cleanly to neutral (0, 0, 0, 1).
                let inactive_params =
                    VolumetricFrameParams::from_scene(&scene, VolumetricAtmosphere::default(), 1.0);
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    16,
                    16,
                    &depth,
                    &inactive_params,
                );
                cx.queue.submit([enc.finish()]);
                assert!(pass.view().is_some());
                let neutral_px = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    16,
                    16,
                );
                assert!(neutral_px.iter().all(|p| *p == [0.0, 0.0, 0.0, 1.0]));

                // 2. Open-world epic (clouds + mist) produces finite non-negative inscatter
                //    and valid transmittance in [0, 1], with visible attenuation < 1.0.
                let epic_params = VolumetricFrameParams::from_scene(
                    &scene,
                    VolumetricAtmosphere::open_world_epic(),
                    1.0,
                );
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(cx.device, cx.queue, &mut enc, 16, 16, &depth, &epic_params);
                cx.queue.submit([enc.finish()]);
                let epic_px = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    16,
                    16,
                );
                let mut any_attenuated = false;
                let mut any_inscatter = false;
                for [r, g, b, a] in epic_px {
                    assert!(r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite());
                    assert!(r >= 0.0 && g >= 0.0 && b >= 0.0);
                    assert!((0.0..=1.0).contains(&a));
                    if a < 0.99 {
                        any_attenuated = true;
                    }
                    if r + g + b > 0.01 {
                        any_inscatter = true;
                    }
                }
                assert!(any_attenuated, "expected visible cloud/mist attenuation");
                assert!(any_inscatter, "expected visible cloud/mist inscatter");

                // 3. Resize reallocates cleanly and forget() releases the target.
                let depth_resized = make_sky_depth(cx.device, cx.queue, [24, 12]);
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    24,
                    12,
                    &depth_resized,
                    &epic_params,
                );
                cx.queue.submit([enc.finish()]);
                assert_eq!(pass.target.as_ref().unwrap().size, [24, 12]);

                pass.forget();
                assert!(pass.view().is_none());

                self.0.store(true, Ordering::SeqCst);
            }
        }

        let _gpu_guard = crate::test_gpu_lock();
        let mut gpu = match Exporter::new() {
            Ok(gpu) => gpu,
            Err(_) => return,
        };
        let validated = Arc::new(AtomicBool::new(false));
        let mut app = App::new();
        let world = app.world_mut();
        world.insert_resource(WindowArea::new(8.0, 8.0));
        let mut effects = GpuEffects::new();
        effects.insert(1, CheckVolumetric(Arc::clone(&validated)));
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
