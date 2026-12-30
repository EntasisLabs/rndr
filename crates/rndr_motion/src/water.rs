//! Production water surface configuration and depth-based HDR water rendering pass.
//!
//! Provides GPU-free configuration types ([`WaterSurface`]) and pure CPU optical
//! maths ([`beer_lambert_transmittance`], [`schlick_fresnel`], [`wet_sand_factor`],
//! [`shoreline_foam_mask`]) unconditionally.
//! When the `viewport` feature is enabled, [`WaterPass`] executes a single
//! fullscreen-triangle fragment pass (`water.wgsl`, no compute shaders or storage
//! textures) reading the pre-water `Rgba16Float` HDR target and `Depth32Float` buffer
//! and outputting the water-composited `Rgba16Float` HDR scene.

use serde::{Deserialize, Serialize};

#[cfg(feature = "viewport")]
use glam::{Mat4, Vec3};
#[cfg(feature = "viewport")]
use rndr_render::wgpu;

#[cfg(feature = "viewport")]
use crate::scene::Scene3d;
#[cfg(feature = "viewport")]
use crate::viewport::{bytes, linear};

/// Output HDR texture format for [`WaterPass`].
#[cfg(feature = "viewport")]
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Total `f32` count of `WaterUniform` in `water.wgsl`:
/// - `0..16`:  `inv_view_proj: mat4x4<f32>`
/// - `16..32`: `view_proj: mat4x4<f32>`
/// - `32..80`: 12 × `vec4<f32>` (`eye_level`, `bounds`, `sun_dir_valid`,
///   `sun_color_time`, `sky_zenith_enabled`, `sky_horizon_f0`, `shallow_rough`,
///   `deep_refract`, `absorption_amp`, `wave_caustics`, `foam_wet`, `sizes`)
///
/// Total = 80 floats = 320 bytes (16-byte aligned).
#[cfg(feature = "viewport")]
const WATER_UNIFORM_FLOATS: usize = 32 + 12 * 4;
#[cfg(feature = "viewport")]
const WATER_UNIFORM_BYTES: u64 = (WATER_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

#[cfg(feature = "viewport")]
const _: () = assert!(WATER_UNIFORM_BYTES.is_multiple_of(16));

/// Sanitize a scalar float, replacing NaN/infinity with `fallback`.
fn sanitize_finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

/// Sanitize and clamp a scalar float, replacing NaN/infinity with `fallback`.
fn sanitize_clamped(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

/// Sanitize a linear RGB triplet into `[0.0, max_channel]`.
fn sanitize_rgb(rgb: [f32; 3], fallback: [f32; 3], max_channel: f32) -> [f32; 3] {
    [
        sanitize_clamped(rgb[0], fallback[0], 0.0, max_channel),
        sanitize_clamped(rgb[1], fallback[1], 0.0, max_channel),
        sanitize_clamped(rgb[2], fallback[2], 0.0, max_channel),
    ]
}

/// Cubic Hermite smoothstep matching WGSL `smoothstep(edge0, edge1, x)`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if !span.is_finite() || span <= 1e-7 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Production HDR water surface configuration.
///
/// Describes a horizontal water basin at world elevation [`Self::level`] bounded
/// on XZ by `[bounds_min, bounds_max]` with Beer-Lambert depth absorption,
/// animated multi-directional wave normals, Fresnel sky reflection and GGX sun
/// glitter, submerged Voronoi caustics, shoreline/emergent-rock foam, and
/// above-waterline wet sand darkening.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
pub struct WaterSurface {
    /// Whether the water surface pass is active.
    pub enabled: bool,
    /// World-space Y elevation of the horizontal water plane.
    pub level: f32,
    /// Minimum world-space XZ corner of the water basin footprint.
    pub bounds_min: [f32; 2],
    /// Maximum world-space XZ corner of the water basin footprint.
    pub bounds_max: [f32; 2],
    /// Animation clock in seconds driving waves, caustics, and shoreline foam wash.
    pub time: f32,
    /// Wave normal perturbation strength in `0.0..=1.0`.
    pub wave_amplitude: f32,
    /// Spatial wave frequency in cycles per meter (`0.05..=4.0`).
    pub wave_frequency: f32,
    /// Wave and caustic scroll speed multiplier (`0.0..=5.0`).
    pub wave_speed: f32,
    /// Linear RGB shallow-water scatter tint.
    pub shallow_color: [f32; 3],
    /// Linear RGB deep-water scatter tint.
    pub deep_color: [f32; 3],
    /// Beer-Lambert extinction coefficients per meter for `[R, G, B]`.
    ///
    /// Higher red absorption (`R > G > B`) creates realistic turquoise shallows
    /// transitioning smoothly into deep cerulean-sapphire water.
    pub absorption: [f32; 3],
    /// Submerged Voronoi caustic radiance intensity (`0.0..=3.0`).
    pub caustics_intensity: f32,
    /// Spatial frequency scale for submerged Voronoi caustics (`0.1..=4.0`).
    pub caustics_scale: f32,
    /// Water depth threshold in meters for shoreline and emergent-object contact foam (`0.0..=3.0`).
    pub foam_width: f32,
    /// Shoreline and wave-crest foam brightness/opacity multiplier (`0.0..=2.0`).
    pub foam_intensity: f32,
    /// Height above [`Self::level`] in meters darkened as damp/wet sand (`0.0..=2.0`).
    pub wet_band_height: f32,
    /// Albedo multiplier applied right at the water's edge (`0.25..=1.0`).
    pub wet_darkening: f32,
    /// Screen-space UV refraction distortion scale (`0.0..=0.08`).
    pub refraction_strength: f32,
    /// Base Schlick Fresnel reflectance `F0` at normal incidence (`0.01..=0.25`).
    pub fresnel_f0: f32,
    /// Water surface micro-roughness controlling GGX sun specular glitter (`0.02..=0.5`).
    pub roughness: f32,
}

impl Default for WaterSurface {
    fn default() -> Self {
        Self {
            enabled: true,
            level: 0.0,
            bounds_min: [-64.0, -64.0],
            bounds_max: [64.0, 64.0],
            time: 0.0,
            wave_amplitude: 0.22,
            wave_frequency: 0.55,
            wave_speed: 0.85,
            shallow_color: [0.06, 0.56, 0.58],
            deep_color: [0.01, 0.10, 0.24],
            absorption: [0.78, 0.22, 0.11],
            caustics_intensity: 0.85,
            caustics_scale: 0.75,
            foam_width: 0.55,
            foam_intensity: 0.95,
            wet_band_height: 0.45,
            wet_darkening: 0.54,
            refraction_strength: 0.022,
            fresnel_f0: 0.02,
            roughness: 0.06,
        }
    }
}

#[allow(dead_code)]
impl WaterSurface {
    /// Sunlit tropical coastal cove preset with luminous emerald-turquoise shallows,
    /// rich deep cerulean ocean, lively Voronoi caustics, lacy shoreline foam, and
    /// a clearly darkened wet-sand beach rim.
    pub fn tropical_cove(level: f32) -> Self {
        Self {
            enabled: true,
            level,
            bounds_min: [-64.0, -64.0],
            bounds_max: [64.0, 64.0],
            time: 0.0,
            wave_amplitude: 0.24,
            wave_frequency: 0.58,
            wave_speed: 0.90,
            shallow_color: [0.05, 0.62, 0.60],
            deep_color: [0.01, 0.11, 0.26],
            absorption: [0.76, 0.19, 0.09],
            caustics_intensity: 1.05,
            caustics_scale: 0.80,
            foam_width: 0.60,
            foam_intensity: 1.05,
            wet_band_height: 0.50,
            wet_darkening: 0.52,
            refraction_strength: 0.024,
            fresnel_f0: 0.02,
            roughness: 0.055,
        }
    }

    /// Clear cool emerald-blue alpine mountain lake preset with gentle ripples
    /// and crisp shoreline clarity.
    pub fn alpine_lake(level: f32) -> Self {
        Self {
            enabled: true,
            level,
            bounds_min: [-64.0, -64.0],
            bounds_max: [64.0, 64.0],
            time: 0.0,
            wave_amplitude: 0.14,
            wave_frequency: 0.42,
            wave_speed: 0.55,
            shallow_color: [0.04, 0.34, 0.44],
            deep_color: [0.008, 0.06, 0.16],
            absorption: [0.68, 0.26, 0.14],
            caustics_intensity: 0.60,
            caustics_scale: 0.65,
            foam_width: 0.35,
            foam_intensity: 0.65,
            wet_band_height: 0.30,
            wet_darkening: 0.58,
            refraction_strength: 0.016,
            fresnel_f0: 0.02,
            roughness: 0.045,
        }
    }

    /// Returns a copy of this configuration with all numeric parameters clamped
    /// to safe valid ranges, non-finite values replaced with finite defaults,
    /// and XZ bounds ordered so `bounds_min <= bounds_max`.
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let min_x = sanitize_finite(self.bounds_min[0], d.bounds_min[0]);
        let min_z = sanitize_finite(self.bounds_min[1], d.bounds_min[1]);
        let max_x = sanitize_finite(self.bounds_max[0], d.bounds_max[0]);
        let max_z = sanitize_finite(self.bounds_max[1], d.bounds_max[1]);

        Self {
            enabled: self.enabled,
            level: sanitize_finite(self.level, d.level),
            bounds_min: [min_x.min(max_x), min_z.min(max_z)],
            bounds_max: [min_x.max(max_x), min_z.max(max_z)],
            time: sanitize_finite(self.time, d.time),
            wave_amplitude: sanitize_clamped(self.wave_amplitude, d.wave_amplitude, 0.0, 1.0),
            wave_frequency: sanitize_clamped(self.wave_frequency, d.wave_frequency, 0.05, 4.0),
            wave_speed: sanitize_clamped(self.wave_speed, d.wave_speed, 0.0, 5.0),
            shallow_color: sanitize_rgb(self.shallow_color, d.shallow_color, 4.0),
            deep_color: sanitize_rgb(self.deep_color, d.deep_color, 4.0),
            absorption: sanitize_rgb(self.absorption, d.absorption, 20.0),
            caustics_intensity: sanitize_clamped(
                self.caustics_intensity,
                d.caustics_intensity,
                0.0,
                3.0,
            ),
            caustics_scale: sanitize_clamped(self.caustics_scale, d.caustics_scale, 0.1, 4.0),
            foam_width: sanitize_clamped(self.foam_width, d.foam_width, 0.0, 3.0),
            foam_intensity: sanitize_clamped(self.foam_intensity, d.foam_intensity, 0.0, 2.0),
            wet_band_height: sanitize_clamped(self.wet_band_height, d.wet_band_height, 0.0, 2.0),
            wet_darkening: sanitize_clamped(self.wet_darkening, d.wet_darkening, 0.25, 1.0),
            refraction_strength: sanitize_clamped(
                self.refraction_strength,
                d.refraction_strength,
                0.0,
                0.08,
            ),
            fresnel_f0: sanitize_clamped(self.fresnel_f0, d.fresnel_f0, 0.01, 0.25),
            roughness: sanitize_clamped(self.roughness, d.roughness, 0.02, 0.5),
        }
    }

    /// Returns `true` when water is enabled and covers a positive-area XZ footprint.
    pub fn is_active(&self) -> bool {
        let s = self.sanitized();
        s.enabled && s.bounds_max[0] > s.bounds_min[0] && s.bounds_max[1] > s.bounds_min[1]
    }
}

/// Evaluates Beer-Lambert spectral transmittance `exp(-absorption * distance)` per RGB channel.
///
/// Non-positive or non-finite distances yield `[1.0, 1.0, 1.0]`. Negative or non-finite
/// absorption coefficients are treated as `0.0`.
#[allow(dead_code)]
pub fn beer_lambert_transmittance(absorption: [f32; 3], distance: f32) -> [f32; 3] {
    if !distance.is_finite() || distance <= 0.0 {
        return [1.0, 1.0, 1.0];
    }
    let d = distance.min(100.0);
    [
        (-sanitize_clamped(absorption[0], 0.0, 0.0, 50.0) * d)
            .exp()
            .clamp(0.0, 1.0),
        (-sanitize_clamped(absorption[1], 0.0, 0.0, 50.0) * d)
            .exp()
            .clamp(0.0, 1.0),
        (-sanitize_clamped(absorption[2], 0.0, 0.0, 50.0) * d)
            .exp()
            .clamp(0.0, 1.0),
    ]
}

/// Evaluates Schlick's Fresnel reflectance approximation `f0 + (1 - f0) * (1 - cos_theta)^5`.
///
/// `cos_theta` is clamped to `[0.0, 1.0]` (non-finite defaults to `1.0`) and `f0` is
/// clamped to `[0.0, 1.0]` (non-finite defaults to `0.02`).
#[allow(dead_code)]
pub fn schlick_fresnel(cos_theta: f32, f0: f32) -> f32 {
    let c = sanitize_clamped(cos_theta, 1.0, 0.0, 1.0);
    let base = sanitize_clamped(f0, 0.02, 0.0, 1.0);
    let one_minus = 1.0 - c;
    let p2 = one_minus * one_minus;
    let p5 = p2 * p2 * one_minus;
    (base + (1.0 - base) * p5).clamp(0.0, 1.0)
}

/// Evaluates the smooth wet-sand albedo darkening multiplier in `[wet_darkening, 1.0]`.
///
/// Returns `wet_darkening` at or below `water_level`, smoothly interpolates via cubic
/// Hermite `smoothstep` across `water_level .. water_level + wet_band_height`, and
/// returns `1.0` (dry, untouched) at or above `water_level + wet_band_height`.
#[allow(dead_code)]
pub fn wet_sand_factor(
    world_y: f32,
    water_level: f32,
    wet_band_height: f32,
    wet_darkening: f32,
) -> f32 {
    if !world_y.is_finite()
        || !water_level.is_finite()
        || !wet_band_height.is_finite()
        || !wet_darkening.is_finite()
        || wet_band_height <= 1e-6
    {
        return 1.0;
    }
    let darkening = wet_darkening.clamp(0.25, 1.0);
    let s = smoothstep(0.0, wet_band_height, world_y - water_level);
    darkening + (1.0 - darkening) * s
}

/// Evaluates the base shoreline and emergent-object contact foam envelope in `[0.0, 1.0]`.
///
/// Peaks at `1.0` right at `water_depth == 0.0`, falls smoothly to `0.0` at
/// `water_depth >= foam_width`, and returns `0.0` for negative, non-finite, or
/// zero-width inputs.
#[allow(dead_code)]
pub fn shoreline_foam_mask(water_depth: f32, foam_width: f32) -> f32 {
    if !water_depth.is_finite()
        || !foam_width.is_finite()
        || foam_width <= 1e-6
        || water_depth < 0.0
        || water_depth >= foam_width
    {
        return 0.0;
    }
    (1.0 - smoothstep(0.0, foam_width, water_depth)).clamp(0.0, 1.0)
}

/// Per-frame camera, sun, sky, and water surface parameters for [`WaterPass`].
#[cfg(feature = "viewport")]
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) struct WaterFrameParams {
    /// Inverse of the camera `projection * view` matrix (NDC clip space -> world space).
    pub inv_view_proj: Mat4,
    /// Camera `projection * view` matrix (world space -> NDC clip space).
    pub view_proj: Mat4,
    /// Camera eye position in world space.
    pub eye: Vec3,
    /// Normalized direction pointing toward the directional sun light.
    pub sun_dir: Vec3,
    /// Linear HDR directional sun radiance (colour premultiplied by intensity).
    pub sun_color: [f32; 3],
    /// Linear RGB overhead sky zenith colour used for Fresnel reflections.
    pub sky_zenith: [f32; 3],
    /// Linear RGB sky horizon colour used for Fresnel reflections.
    pub sky_horizon: [f32; 3],
    /// Authored water surface configuration.
    pub water: WaterSurface,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl WaterFrameParams {
    /// Builds [`WaterFrameParams`] from a [`Scene3d`], [`WaterSurface`], and viewport aspect ratio.
    pub(crate) fn from_scene(scene: &Scene3d, water: WaterSurface, aspect: f32) -> Self {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let view = scene.camera.view();
        let proj = scene.camera.projection(aspect);
        let view_proj = proj * view;
        let inv_view_proj = view_proj.inverse();
        let eye = scene.camera.eye();
        let sun_dir = scene.light.toward.normalize_or_zero();
        let intensity = if scene.light.intensity.is_finite() {
            scene.light.intensity.max(0.0)
        } else {
            0.0
        };
        let sun_color = (linear(scene.light.color).truncate() * intensity).to_array();
        let sky_zenith = scene
            .sky
            .map(|sky| linear(sky.top).truncate().to_array())
            .unwrap_or([0.10, 0.28, 0.62]);
        let sky_horizon = scene
            .sky
            .map(|sky| linear(sky.horizon).truncate().to_array())
            .unwrap_or([0.58, 0.76, 0.90]);
        Self {
            inv_view_proj,
            view_proj,
            eye,
            sun_dir,
            sun_color,
            sky_zenith,
            sky_horizon,
            water,
        }
    }
}

#[cfg(feature = "viewport")]
struct WaterTarget {
    size: [u32; 2],
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Fullscreen-triangle `Rgba16Float` HDR water rendering pass.
///
/// Reads the pre-water opaque HDR color buffer and resolved `Depth32Float` buffer,
/// composites wet sand shoreline darkening, refracted Beer-Lambert depth absorption,
/// submerged Voronoi caustics, Fresnel sky reflection, GGX sun glitter, and shoreline
/// foam into its owned `Rgba16Float` output texture.
#[cfg(feature = "viewport")]
#[allow(dead_code)]
pub(crate) struct WaterPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    linear_sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    target: Option<WaterTarget>,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl WaterPass {
    /// Creates the HDR water render pipeline, uniform buffer, and linear refraction sampler.
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-water"),
            source: wgpu::ShaderSource::Wgsl(include_str!("water.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-water"),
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
            label: Some("motion-water"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-water"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("water_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("water_fs"),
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

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-water-linear-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-water-params"),
            size: WATER_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            layout,
            pipeline,
            linear_sampler,
            uniform,
            target: None,
        }
    }

    /// Drops the resolution-dependent output texture when the viewport resizes.
    pub fn forget(&mut self) {
        self.target = None;
    }

    /// Returns the last rendered `Rgba16Float` water-composited HDR texture view, if allocated.
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    /// Renders the water-composited HDR output into an owned `Rgba16Float` target.
    ///
    /// Resizes automatically when `(width, height)` changes. When `params.water` is
    /// disabled, passes `opaque_hdr` through cleanly untouched.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        opaque_hdr: &wgpu::TextureView,
        depth_1x: &wgpu::TextureView,
        params: &WaterFrameParams,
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

            let (texture, view) = create_water_texture(device, alloc_size, usage);
            self.target = Some(WaterTarget {
                size: alloc_size,
                texture,
                view,
            });
        }

        let target = self.target.as_ref().expect("water target allocated");
        let uniform_data = pack_uniforms(params, alloc_size);
        queue.write_buffer(&self.uniform, 0, &bytes(&uniform_data));

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-water"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(opaque_hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth_1x),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
                },
            ],
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-water"),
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

        &self.target.as_ref().expect("water target allocated").view
    }
}

#[cfg(feature = "viewport")]
fn create_water_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-water"),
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

/// Packs [`WaterFrameParams`] into the 80-float (320-byte, 16-byte aligned)
/// layout matching `WaterUniform` in `water.wgsl`, sanitizing all non-finite
/// and out-of-range inputs.
#[cfg(feature = "viewport")]
fn pack_uniforms(params: &WaterFrameParams, size: [u32; 2]) -> [f32; WATER_UNIFORM_FLOATS] {
    let mut out = [0.0_f32; WATER_UNIFORM_FLOATS];

    let inv_safe = if params.inv_view_proj.is_finite() {
        params.inv_view_proj.to_cols_array()
    } else {
        Mat4::IDENTITY.to_cols_array()
    };
    let vp_safe = if params.view_proj.is_finite() {
        params.view_proj.to_cols_array()
    } else {
        Mat4::IDENTITY.to_cols_array()
    };

    let eye = [
        sanitize_finite(params.eye.x, 0.0),
        sanitize_finite(params.eye.y, 0.0),
        sanitize_finite(params.eye.z, 0.0),
    ];

    let raw_sun = Vec3::new(
        sanitize_finite(params.sun_dir.x, 0.0),
        sanitize_finite(params.sun_dir.y, 0.0),
        sanitize_finite(params.sun_dir.z, 0.0),
    );
    let sun_dir = raw_sun.normalize_or_zero();
    let sun_valid = if sun_dir.length_squared() > 0.25 {
        1.0
    } else {
        0.0
    };
    let sun_color = sanitize_rgb(params.sun_color, [0.0, 0.0, 0.0], 100.0);
    let sky_zenith = sanitize_rgb(params.sky_zenith, [0.10, 0.28, 0.62], 100.0);
    let sky_horizon = sanitize_rgb(params.sky_horizon, [0.58, 0.76, 0.90], 100.0);

    let water = params.water.sanitized();
    let enabled_flag = if water.is_active() { 1.0 } else { 0.0 };

    let w = size[0].max(1) as f32;
    let h = size[1].max(1) as f32;

    out[0..16].copy_from_slice(&inv_safe);
    out[16..32].copy_from_slice(&vp_safe);
    out[32..36].copy_from_slice(&[eye[0], eye[1], eye[2], water.level]);
    out[36..40].copy_from_slice(&[
        water.bounds_min[0],
        water.bounds_min[1],
        water.bounds_max[0],
        water.bounds_max[1],
    ]);
    out[40..44].copy_from_slice(&[sun_dir.x, sun_dir.y, sun_dir.z, sun_valid]);
    out[44..48].copy_from_slice(&[sun_color[0], sun_color[1], sun_color[2], water.time]);
    out[48..52].copy_from_slice(&[sky_zenith[0], sky_zenith[1], sky_zenith[2], enabled_flag]);
    out[52..56].copy_from_slice(&[
        sky_horizon[0],
        sky_horizon[1],
        sky_horizon[2],
        water.fresnel_f0,
    ]);
    out[56..60].copy_from_slice(&[
        water.shallow_color[0],
        water.shallow_color[1],
        water.shallow_color[2],
        water.roughness,
    ]);
    out[60..64].copy_from_slice(&[
        water.deep_color[0],
        water.deep_color[1],
        water.deep_color[2],
        water.refraction_strength,
    ]);
    out[64..68].copy_from_slice(&[
        water.absorption[0],
        water.absorption[1],
        water.absorption[2],
        water.wave_amplitude,
    ]);
    out[68..72].copy_from_slice(&[
        water.wave_frequency,
        water.wave_speed,
        water.caustics_intensity,
        water.caustics_scale,
    ]);
    out[72..76].copy_from_slice(&[
        water.foam_width,
        water.foam_intensity,
        water.wet_band_height,
        water.wet_darkening,
    ]);
    out[76..80].copy_from_slice(&[w, h, 1.0 / w, 1.0 / h]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_surface_defaults_and_presets() {
        let def = WaterSurface::default();
        assert!(def.enabled);
        assert!(def.is_active());
        assert_eq!(def.level, 0.0);
        assert_eq!(def.bounds_min, [-64.0, -64.0]);
        assert_eq!(def.bounds_max, [64.0, 64.0]);
        assert_eq!(def.time, 0.0);
        assert_eq!(def.wave_amplitude, 0.22);
        assert_eq!(def.wave_frequency, 0.55);
        assert_eq!(def.wave_speed, 0.85);
        assert_eq!(def.shallow_color, [0.06, 0.56, 0.58]);
        assert_eq!(def.deep_color, [0.01, 0.10, 0.24]);
        assert_eq!(def.absorption, [0.78, 0.22, 0.11]);
        assert_eq!(def.caustics_intensity, 0.85);
        assert_eq!(def.caustics_scale, 0.75);
        assert_eq!(def.foam_width, 0.55);
        assert_eq!(def.foam_intensity, 0.95);
        assert_eq!(def.wet_band_height, 0.45);
        assert_eq!(def.wet_darkening, 0.54);
        assert_eq!(def.refraction_strength, 0.022);
        assert_eq!(def.fresnel_f0, 0.02);
        assert_eq!(def.roughness, 0.06);

        let cove = WaterSurface::tropical_cove(1.25);
        assert!(cove.is_active());
        assert_eq!(cove.level, 1.25);
        // Emerald-turquoise shallows and cerulean depths.
        assert!(cove.shallow_color[1] > cove.shallow_color[0]);
        assert!(cove.shallow_color[2] > cove.shallow_color[0]);
        assert!(cove.deep_color[2] > cove.deep_color[1]);
        assert!(cove.absorption[0] > cove.absorption[1]);
        assert!(cove.absorption[1] > cove.absorption[2]);

        let alpine = WaterSurface::alpine_lake(-2.5);
        assert!(alpine.is_active());
        assert_eq!(alpine.level, -2.5);
        assert!(alpine.wave_amplitude < cove.wave_amplitude);
        assert!(alpine.caustics_intensity < cove.caustics_intensity);
        assert!(alpine.deep_color[2] > alpine.deep_color[0]);
    }

    #[test]
    fn water_surface_serde_json_round_trip_and_partial_defaults() {
        let mut cove = WaterSurface::tropical_cove(0.75);
        cove.time = 4.25;
        cove.bounds_min = [-24.0, -32.0];
        cove.bounds_max = [28.0, 40.0];

        let json = serde_json::to_string(&cove).expect("serialize WaterSurface");
        let decoded: WaterSurface = serde_json::from_str(&json).expect("deserialize WaterSurface");
        assert_eq!(decoded, cove);

        let empty: WaterSurface = serde_json::from_str("{}").expect("empty object defaults");
        assert_eq!(empty, WaterSurface::default());

        let partial: WaterSurface =
            serde_json::from_str(r#"{"level":2.5,"foam_width":0.9,"enabled":false}"#)
                .expect("partial object defaults");
        assert!(!partial.enabled);
        assert!(!partial.is_active());
        assert_eq!(partial.level, 2.5);
        assert_eq!(partial.foam_width, 0.9);
        assert_eq!(partial.absorption, WaterSurface::default().absorption);
    }

    #[test]
    fn water_surface_sanitized_clamps_and_replaces_non_finite() {
        let dirty = WaterSurface {
            enabled: true,
            level: f32::NAN,
            bounds_min: [30.0, f32::INFINITY],
            bounds_max: [-10.0, f32::NEG_INFINITY],
            time: f32::INFINITY,
            wave_amplitude: 4.5,
            wave_frequency: -2.0,
            wave_speed: f32::NAN,
            shallow_color: [-1.0, f32::NAN, 99.0],
            deep_color: [f32::NEG_INFINITY, -0.5, 0.2],
            absorption: [-3.0, f32::NAN, 500.0],
            caustics_intensity: 12.0,
            caustics_scale: 0.0,
            foam_width: -1.0,
            foam_intensity: f32::NAN,
            wet_band_height: 8.0,
            wet_darkening: 0.05,
            refraction_strength: 0.9,
            fresnel_f0: -0.5,
            roughness: 5.0,
        };

        let clean = dirty.sanitized();
        let def = WaterSurface::default();

        assert_eq!(clean.level, def.level);
        assert_eq!(clean.time, def.time);
        assert_eq!(clean.bounds_min[0], -10.0);
        assert_eq!(clean.bounds_max[0], 30.0);
        assert_eq!(clean.bounds_min[1], def.bounds_min[1]);
        assert_eq!(clean.bounds_max[1], def.bounds_max[1]);
        assert_eq!(clean.wave_amplitude, 1.0);
        assert_eq!(clean.wave_frequency, 0.05);
        assert_eq!(clean.wave_speed, def.wave_speed);
        assert_eq!(clean.shallow_color[0], 0.0);
        assert_eq!(clean.shallow_color[1], def.shallow_color[1]);
        assert_eq!(clean.shallow_color[2], 4.0);
        assert_eq!(clean.deep_color[0], def.deep_color[0]);
        assert_eq!(clean.deep_color[1], 0.0);
        assert_eq!(clean.deep_color[2], 0.2);
        assert_eq!(clean.absorption[0], 0.0);
        assert_eq!(clean.absorption[1], def.absorption[1]);
        assert_eq!(clean.absorption[2], 20.0);
        assert_eq!(clean.caustics_intensity, 3.0);
        assert_eq!(clean.caustics_scale, 0.1);
        assert_eq!(clean.foam_width, 0.0);
        assert_eq!(clean.foam_intensity, def.foam_intensity);
        assert_eq!(clean.wet_band_height, 2.0);
        assert_eq!(clean.wet_darkening, 0.25);
        assert_eq!(clean.refraction_strength, 0.08);
        assert_eq!(clean.fresnel_f0, 0.01);
        assert_eq!(clean.roughness, 0.5);
    }

    #[test]
    fn cpu_water_math_beer_lambert_fresnel_wet_sand_and_foam() {
        let abs = WaterSurface::default().absorption;
        assert_eq!(beer_lambert_transmittance(abs, 0.0), [1.0, 1.0, 1.0]);
        assert_eq!(beer_lambert_transmittance(abs, -3.0), [1.0, 1.0, 1.0]);
        assert_eq!(beer_lambert_transmittance(abs, f32::NAN), [1.0, 1.0, 1.0]);

        let t_shallow = beer_lambert_transmittance(abs, 1.0);
        let t_deep = beer_lambert_transmittance(abs, 4.0);
        // Red absorbs faster than green, which absorbs faster than blue.
        assert!(t_shallow[0] < t_shallow[1] && t_shallow[1] < t_shallow[2]);
        assert!(t_deep[0] < t_deep[1] && t_deep[1] < t_deep[2]);
        // Deeper column attenuates every channel strictly more.
        for ch in 0..3 {
            assert!(t_deep[ch] < t_shallow[ch]);
            assert!((0.0..=1.0).contains(&t_deep[ch]));
        }

        // Schlick Fresnel: normal incidence == F0, grazing == 1.0, monotonic.
        assert!((schlick_fresnel(1.0, 0.02) - 0.02).abs() < 1e-6);
        assert!((schlick_fresnel(0.0, 0.02) - 1.0).abs() < 1e-6);
        let f_mid = schlick_fresnel(0.3, 0.02);
        assert!(f_mid > 0.02 && f_mid < 1.0);
        assert!(schlick_fresnel(0.1, 0.02) > f_mid);
        assert!(schlick_fresnel(f32::NAN, f32::NAN).is_finite());

        // Wet sand darkening: darkest at waterline, smooth midpoint, dry at/above band.
        let edge = wet_sand_factor(0.0, 0.0, 0.5, 0.54);
        let mid = wet_sand_factor(0.25, 0.0, 0.5, 0.54);
        let dry = wet_sand_factor(0.5, 0.0, 0.5, 0.54);
        let high = wet_sand_factor(2.0, 0.0, 0.5, 0.54);
        assert!((edge - 0.54).abs() < 1e-6);
        assert!((mid - 0.77).abs() < 1e-6);
        assert!((dry - 1.0).abs() < 1e-6);
        assert!((high - 1.0).abs() < 1e-6);
        assert_eq!(wet_sand_factor(0.1, 0.0, 0.0, 0.54), 1.0);
        assert_eq!(wet_sand_factor(f32::NAN, 0.0, 0.5, 0.54), 1.0);

        // Shoreline foam mask: 1.0 at contact, monotonic decay, 0.0 past foam_width.
        let foam_0 = shoreline_foam_mask(0.0, 0.6);
        let foam_mid = shoreline_foam_mask(0.3, 0.6);
        let foam_out = shoreline_foam_mask(0.6, 0.6);
        assert!((foam_0 - 1.0).abs() < 1e-6);
        assert!((foam_mid - 0.5).abs() < 1e-6);
        assert_eq!(foam_out, 0.0);
        assert_eq!(shoreline_foam_mask(-0.1, 0.6), 0.0);
        assert_eq!(shoreline_foam_mask(0.1, 0.0), 0.0);
        assert_eq!(shoreline_foam_mask(f32::NAN, 0.6), 0.0);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn water_uniform_packing_alignment_and_layout() {
        assert_eq!(WATER_UNIFORM_FLOATS, 80);
        assert_eq!(WATER_UNIFORM_BYTES, 320);
        assert_eq!(WATER_UNIFORM_BYTES % 16, 0);

        let mut water = WaterSurface::tropical_cove(0.5);
        water.time = 2.25;
        let params = WaterFrameParams {
            inv_view_proj: Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)),
            view_proj: Mat4::from_translation(Vec3::new(-1.0, -2.0, -3.0)),
            eye: Vec3::new(4.0, 8.0, 12.0),
            sun_dir: Vec3::new(0.0, 3.0, 4.0),
            sun_color: [2.2, 2.0, 1.7],
            sky_zenith: [0.12, 0.30, 0.68],
            sky_horizon: [0.62, 0.78, 0.92],
            water,
        };
        let packed = pack_uniforms(&params, [1280, 720]);
        assert_eq!(packed.len(), WATER_UNIFORM_FLOATS);
        assert!(packed.iter().all(|v| v.is_finite()));

        assert_eq!(&packed[32..36], &[4.0, 8.0, 12.0, 0.5]);
        assert_eq!(&packed[36..40], &[-64.0, -64.0, 64.0, 64.0]);
        assert!((packed[41] - 0.6).abs() < 1e-5);
        assert!((packed[42] - 0.8).abs() < 1e-5);
        assert_eq!(packed[43], 1.0);
        assert_eq!(&packed[44..48], &[2.2, 2.0, 1.7, 2.25]);
        assert_eq!(packed[51], 1.0);
        assert_eq!(packed[55], water.fresnel_f0);
        assert_eq!(packed[59], water.roughness);
        assert_eq!(packed[63], water.refraction_strength);
        assert_eq!(packed[67], water.wave_amplitude);
        assert_eq!(
            &packed[68..72],
            &[
                water.wave_frequency,
                water.wave_speed,
                water.caustics_intensity,
                water.caustics_scale,
            ]
        );
        assert_eq!(
            &packed[72..76],
            &[
                water.foam_width,
                water.foam_intensity,
                water.wet_band_height,
                water.wet_darkening,
            ]
        );
        assert_eq!(packed[76], 1280.0);
        assert_eq!(packed[77], 720.0);
        assert!((packed[78] - 1.0 / 1280.0).abs() < 1e-7);
        assert!((packed[79] - 1.0 / 720.0).abs() < 1e-7);

        // Non-finite matrices and fields sanitize cleanly without panicking.
        let bad = WaterFrameParams {
            inv_view_proj: Mat4::from_cols_array(&[f32::NAN; 16]),
            view_proj: Mat4::from_cols_array(&[f32::INFINITY; 16]),
            eye: Vec3::new(f32::NAN, f32::INFINITY, f32::NEG_INFINITY),
            sun_dir: Vec3::new(f32::NAN, 0.0, 0.0),
            sun_color: [-2.0, f32::NAN, f32::INFINITY],
            sky_zenith: [f32::NAN; 3],
            sky_horizon: [-1.0; 3],
            water: WaterSurface {
                enabled: false,
                ..WaterSurface::default()
            },
        };
        let packed_bad = pack_uniforms(&bad, [0, 0]);
        assert!(packed_bad.iter().all(|v| v.is_finite()));
        assert_eq!(packed_bad[43], 0.0);
        assert_eq!(packed_bad[51], 0.0);
        assert_eq!(packed_bad[76], 1.0);
        assert_eq!(packed_bad[77], 1.0);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn water_frame_params_from_scene_handles_invalid_aspect_and_sky() {
        let mut scene = Scene3d::default();
        scene.light.toward = Vec3::new(0.0, 3.0, 4.0);
        scene.light.intensity = 2.0;
        scene.sky = Some(crate::document::Sky::default());

        let params =
            WaterFrameParams::from_scene(&scene, WaterSurface::tropical_cove(0.0), f32::NAN);
        assert!(params.inv_view_proj.is_finite());
        assert!(params.view_proj.is_finite());
        assert!((params.sun_dir.length() - 1.0).abs() < 1e-5);
        assert!(params.sun_color.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(params.sky_zenith[2] > params.sky_zenith[0]);
        assert!(params.sky_horizon.iter().all(|v| v.is_finite() && *v > 0.0));
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn gpu_water_pass_renders_absorption_foam_caustics_and_wet_sand() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
        use rndr_render::{EffectContext, Exporter, GpuEffect, GpuEffects};

        use crate::document::Sky;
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
                label: Some("water-test-readback"),
                size: u64::from(padded * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("water-test-readback"),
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

        // Renders a synthetic sloped sandy beach plane `y = -0.65 * x` into
        // `(opaque_hdr: Rgba16Float, depth_1x: Depth32Float)` using exact perspective depth.
        fn make_sloped_beach(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            size: [u32; 2],
            view_proj: Mat4,
            sand_rgb: [f32; 3],
        ) -> (wgpu::TextureView, wgpu::TextureView) {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("water-test-beach"),
                source: wgpu::ShaderSource::Wgsl(
                    r#"
struct BeachU {
    view_proj: mat4x4<f32>,
    sand_color: vec4<f32>,
}
@group(0) @binding(0) var<uniform> b: BeachU;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pts = array<vec2<f32>, 6>(
        vec2<f32>(-24.0, -24.0),
        vec2<f32>( 24.0, -24.0),
        vec2<f32>( 24.0,  24.0),
        vec2<f32>(-24.0, -24.0),
        vec2<f32>( 24.0,  24.0),
        vec2<f32>(-24.0,  24.0),
    );
    let xz = pts[idx];
    let world = vec3<f32>(xz.x, -0.65 * xz.x, xz.y);
    return b.view_proj * vec4<f32>(world, 1.0);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    return b.sand_color;
}
"#
                    .into(),
                ),
            });

            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("water-test-beach"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water-test-beach"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("water-test-beach"),
                layout: Some(&pl),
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
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });

            let mut u_floats = [0.0_f32; 20];
            u_floats[0..16].copy_from_slice(&view_proj.to_cols_array());
            u_floats[16..20].copy_from_slice(&[sand_rgb[0], sand_rgb[1], sand_rgb[2], 1.0]);
            let u_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("water-test-beach-u"),
                size: 80,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&u_buf, 0, &bytes(&u_floats));

            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water-test-beach"),
                layout: &bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: u_buf.as_entire_binding(),
                }],
            });

            let color_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water-test-opaque-hdr"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water-test-depth"),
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
            let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("water-test-beach"),
            });
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("water-test-beach"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.2,
                                g: 0.4,
                                b: 0.7,
                                a: 1.0,
                            }),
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
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.draw(0..6, 0..1);
            }
            queue.submit([enc.finish()]);
            (color_view, depth_view)
        }

        fn project_px(view_proj: Mat4, world: Vec3, width: u32, height: u32) -> (usize, usize) {
            let clip = view_proj * world.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            let u = ndc.x * 0.5 + 0.5;
            let v = 0.5 - ndc.y * 0.5;
            assert!(
                (0.02..=0.98).contains(&u) && (0.02..=0.98).contains(&v),
                "projected point {world:?} outside viewport: uv=({u}, {v})"
            );
            let px = (u * width as f32).floor() as usize;
            let py = (v * height as f32).floor() as usize;
            (px.min(width as usize - 1), py.min(height as usize - 1))
        }

        struct CheckWater(Arc<AtomicBool>);
        impl GpuEffect for CheckWater {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let mut pass = WaterPass::new(cx.device);
                assert!(pass.view().is_none());

                let w = 64_u32;
                let h = 64_u32;
                let sand_rgb = [0.56_f32, 0.46, 0.34];
                let scene = Scene3d {
                    camera: OrbitCamera::looking(
                        Vec3::new(0.0, 12.0, 18.0),
                        Vec3::new(0.0, -1.0, 0.0),
                    ),
                    light: Light {
                        toward: Vec3::new(0.25, 0.80, 0.54).normalize(),
                        intensity: 2.2,
                        ..Light::default()
                    },
                    sky: Some(Sky::default()),
                    ..Scene3d::default()
                };

                let mut water_t0 = WaterSurface::tropical_cove(0.0);
                water_t0.bounds_min = [-32.0, -32.0];
                water_t0.bounds_max = [32.0, 32.0];
                water_t0.time = 0.0;

                let params_t0 = WaterFrameParams::from_scene(&scene, water_t0, 1.0);
                let (opaque_hdr, depth_1x) =
                    make_sloped_beach(cx.device, cx.queue, [w, h], params_t0.view_proj, sand_rgb);

                // Render at t = 0.0
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    w,
                    h,
                    &opaque_hdr,
                    &depth_1x,
                    &params_t0,
                );
                cx.queue.submit([enc.finish()]);
                assert!(pass.view().is_some());

                let px_t0 = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    w,
                    h,
                );

                for [r, g, b, a] in &px_t0 {
                    assert!(
                        r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite(),
                        "every water output channel must be finite"
                    );
                    assert!(*r >= 0.0 && *g >= 0.0 && *b >= 0.0);
                }

                let sample = |pixels: &[[f32; 4]], world_x: f32| -> [f32; 4] {
                    let world = Vec3::new(world_x, -0.65 * world_x, 0.0);
                    let (px, py) = project_px(params_t0.view_proj, world, w, h);
                    pixels[py * w as usize + px]
                };

                // 1. Exposed dry sand high on the beach (y = +3.25m) is untouched.
                let dry = sample(&px_t0, -5.0);
                assert!(
                    (dry[0] - sand_rgb[0]).abs() < 0.01
                        && (dry[1] - sand_rgb[1]).abs() < 0.01
                        && (dry[2] - sand_rgb[2]).abs() < 0.01,
                    "dry sand should pass through untouched: got {dry:?}, expected {sand_rgb:?}"
                );

                // 2. Wet sand band just above waterline (y = +0.16m) is visibly darker than dry sand.
                let wet = sample(&px_t0, -0.25);
                let dry_luma = dry[0] + dry[1] + dry[2];
                let wet_luma = wet[0] + wet[1] + wet[2];
                assert!(
                    wet_luma < dry_luma * 0.85,
                    "wet sand ({wet:?}, luma={wet_luma}) must be visibly darker than dry sand ({dry:?}, luma={dry_luma})"
                );

                // 3. Shoreline contact band (depth = 0.13m < foam_width = 0.60m) shows bright white foam lift,
                //    and the outer surf lace (depth ~ 0.36m) varies organically along the shoreline.
                let foam = sample(&px_t0, 0.20);
                let foam_luma = foam[0] + foam[1] + foam[2];
                assert!(
                    foam_luma > wet_luma * 1.35 && foam[2] > sand_rgb[2] * 1.4,
                    "shoreline foam ({foam:?}) must show bright white foam lift over wet sand ({wet:?})"
                );
                let mut lace_min = f32::INFINITY;
                let mut lace_max = f32::NEG_INFINITY;
                for iz in -5..=5 {
                    let world = Vec3::new(0.55, -0.65 * 0.55, iz as f32 * 0.85);
                    let (px, py) = project_px(params_t0.view_proj, world, w, h);
                    let c = px_t0[py * w as usize + px];
                    let luma = c[0] + c[1] + c[2];
                    lace_min = lace_min.min(luma);
                    lace_max = lace_max.max(luma);
                }
                assert!(
                    (lace_max - lace_min) > 0.08,
                    "lacy surf foam should exhibit organic perforated variation along shoreline: min={lace_min}, max={lace_max}"
                );

                // 4. Shallow water (depth ~ 1.4m) is bright emerald-turquoise (G and B > R),
                //    while deep water (depth ~ 4.2m) shifts darker cerulean-blue
                //    (monotonically absorbing red then green!).
                let shallow = sample(&px_t0, 2.2);
                let deep = sample(&px_t0, 6.5);
                assert!(
                    shallow[1] > shallow[0] && shallow[2] > shallow[0],
                    "shallow water must be emerald-turquoise (G & B > R): {shallow:?}"
                );
                assert!(
                    deep[0] < shallow[0] && deep[1] < shallow[1],
                    "deep water must absorb red and green relative to shallow: shallow={shallow:?}, deep={deep:?}"
                );
                assert!(
                    deep[2] > deep[1] && deep[1] > deep[0],
                    "deep water must shift to cerulean-blue (B > G > R): {deep:?}"
                );

                // 5. Advancing time visibly animates wave/caustic pixels (t = 0.0 vs t = 1.5).
                let mut water_t1 = water_t0;
                water_t1.time = 1.5;
                let params_t1 = WaterFrameParams::from_scene(&scene, water_t1, 1.0);
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    w,
                    h,
                    &opaque_hdr,
                    &depth_1x,
                    &params_t1,
                );
                cx.queue.submit([enc.finish()]);
                let px_t1 = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    w,
                    h,
                );

                let max_water_delta = px_t0
                    .iter()
                    .zip(px_t1.iter())
                    .map(|(a, b)| {
                        (a[0] - b[0])
                            .abs()
                            .max((a[1] - b[1]).abs())
                            .max((a[2] - b[2]).abs())
                    })
                    .fold(0.0_f32, f32::max);
                assert!(
                    max_water_delta > 0.02,
                    "advancing time must visibly animate waves/caustics: max_delta={max_water_delta}"
                );

                // Disabled water passes through opaque sand untouched everywhere.
                let mut water_off = water_t0;
                water_off.enabled = false;
                let params_off = WaterFrameParams::from_scene(&scene, water_off, 1.0);
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    w,
                    h,
                    &opaque_hdr,
                    &depth_1x,
                    &params_off,
                );
                cx.queue.submit([enc.finish()]);
                let px_off = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    w,
                    h,
                );
                let deep_off = sample(&px_off, 6.5);
                assert!(
                    (deep_off[0] - sand_rgb[0]).abs() < 0.01
                        && (deep_off[1] - sand_rgb[1]).abs() < 0.01
                        && (deep_off[2] - sand_rgb[2]).abs() < 0.01,
                    "disabled water must pass through opaque HDR untouched: {deep_off:?}"
                );

                // Resize reallocates cleanly and forget() releases target.
                let (opaque_r, depth_r) =
                    make_sloped_beach(cx.device, cx.queue, [48, 32], params_t0.view_proj, sand_rgb);
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device, cx.queue, &mut enc, 48, 32, &opaque_r, &depth_r, &params_t0,
                );
                cx.queue.submit([enc.finish()]);
                assert_eq!(pass.target.as_ref().unwrap().size, [48, 32]);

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
        effects.insert(1, CheckWater(Arc::clone(&validated)));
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
