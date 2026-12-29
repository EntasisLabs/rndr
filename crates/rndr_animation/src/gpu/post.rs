//! Full-frame anime GPU post-processing pass (`anime_post.wgsl`).
//!
//! [`AnimePostEffect`] implements [`rndr_render::GpuEffect`] and composites a
//! single-pass anime post-FX chain over the rendered cutscene backdrop:
//! expanding shockwave ring refraction, radial zoom blur, radial chromatic
//! aberration, 12-tap dual-ring halation bloom, 45° manga screen-tone halftone
//! dots, high-contrast impact invert, theatrical vignette, and deterministic
//! 35mm cel grain.
//!
//! When [`AnimePostParams::is_active`] is `false`, [`GpuEffect::draw`]
//! returns immediately with zero GPU render-pass cost.

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use rndr_render::{wgpu, EffectContext, EffectSite, GpuEffect};

use crate::fx_params::AnimePostParams;

/// Embedded WGSL source for the full-frame anime post-processing shader.
pub const ANIME_POST_WGSL: &str = include_str!("anime_post.wgsl");

/// Number of `f32` scalars packed into the `PostUniforms` uniform block (`6 × vec4<f32>`).
pub const POST_UNIFORM_FLOATS: usize = 24;

/// Byte length of the 16-byte-aligned `PostUniforms` uniform buffer (`96` bytes).
pub const POST_UNIFORM_BYTES: usize = POST_UNIFORM_FLOATS * std::mem::size_of::<f32>();

/// Thread-safe handle sharing live [`AnimePostParams`] with an [`AnimePostEffect`].
#[derive(Clone, Debug)]
pub struct AnimePostHandle {
    inner: Arc<Mutex<AnimePostParams>>,
}

impl Default for AnimePostHandle {
    fn default() -> Self {
        Self::new(AnimePostParams::CLEAN)
    }
}

impl AnimePostHandle {
    /// Construct a handle initialized with `params`.
    pub fn new(params: AnimePostParams) -> Self {
        Self {
            inner: Arc::new(Mutex::new(params)),
        }
    }

    /// Replace the active [`AnimePostParams`] read on the next GPU draw.
    pub fn set(&self, params: AnimePostParams) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = params;
    }

    /// Snapshot the current [`AnimePostParams`].
    pub fn get(&self) -> AnimePostParams {
        *self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Pack [`EffectSite`] geometry and sanitized [`AnimePostParams`] into the exact
/// 96-byte (`6 × vec4<f32>`) `PostUniforms` layout expected by [`ANIME_POST_WGSL`].
pub fn pack_post_uniforms(site: &EffectSite, params: AnimePostParams) -> [f32; 24] {
    let p = params.sanitized();
    let scale = if site.scale.is_finite() && site.scale > 0.0 {
        site.scale
    } else {
        1.0
    };
    [
        // u.rect: (rect_x, rect_y, rect_w, rect_h)
        site.rect[0],
        site.rect[1],
        site.rect[2],
        site.rect[3],
        // u.target: (target_w, target_h, scale, radial_blur_samples)
        site.size[0] as f32,
        site.size[1] as f32,
        scale,
        p.radial_blur_samples as f32,
        // u.focal_blur: (focal_u, focal_v, radial_blur_strength, chromatic_strength)
        p.focal_point_norm[0],
        p.focal_point_norm[1],
        p.radial_blur_strength,
        p.chromatic_strength,
        // u.shock_bloom: (shockwave_radius, shockwave_width, shockwave_strength, bloom_threshold)
        p.shockwave_radius,
        p.shockwave_width,
        p.shockwave_strength,
        p.bloom_threshold,
        // u.style: (bloom_intensity, halftone_strength, halftone_scale, impact_invert)
        p.bloom_intensity,
        p.halftone_strength,
        p.halftone_scale,
        p.impact_invert,
        // u.film: (vignette, grain, grain_phase, unused)
        p.vignette,
        p.grain,
        p.grain_phase,
        0.0,
    ]
}

struct CachedPipeline {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
}

impl CachedPipeline {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rndr-animation-anime-post"),
            source: wgpu::ShaderSource::Wgsl(ANIME_POST_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rndr-animation-anime-post-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(POST_UNIFORM_BYTES as u64),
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

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rndr-animation-anime-post-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rndr-animation-anime-post-pipeline"),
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
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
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
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rndr-animation-anime-post-uniforms"),
            size: POST_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rndr-animation-anime-post-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        Self {
            pipeline,
            bind_group_layout,
            uniform_buffer,
            sampler,
        }
    }
}

/// [`GpuEffect`] executing [`ANIME_POST_WGSL`] over a cutscene's backdrop slot.
///
/// Pipelines, uniform buffers, and linear clamp samplers are cached per
/// `(TextureFormat, sample_count)` pair so steady-state frames perform zero
/// pipeline or buffer allocations.
pub struct AnimePostEffect {
    handle: AnimePostHandle,
    pipelines: HashMap<(wgpu::TextureFormat, u32), CachedPipeline>,
}

impl Default for AnimePostEffect {
    fn default() -> Self {
        Self::new(AnimePostHandle::default())
    }
}

impl fmt::Debug for AnimePostEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnimePostEffect")
            .field("handle", &self.handle)
            .field("cached_pipelines", &self.pipelines.len())
            .finish()
    }
}

impl AnimePostEffect {
    /// Construct an anime post-processing effect driven by `handle`.
    pub fn new(handle: AnimePostHandle) -> Self {
        Self {
            handle,
            pipelines: HashMap::new(),
        }
    }

    /// Construct an [`AnimePostEffect`] together with a fresh [`AnimePostHandle`]
    /// initialized to `params`.
    pub fn with_params(params: AnimePostParams) -> (Self, AnimePostHandle) {
        let handle = AnimePostHandle::new(params);
        (Self::new(handle.clone()), handle)
    }

    /// Borrow the shared [`AnimePostHandle`] driving this effect.
    #[inline]
    pub fn handle(&self) -> &AnimePostHandle {
        &self.handle
    }
}

impl GpuEffect for AnimePostEffect {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let params = self.handle.get().sanitized();
        let site = cx.site;
        if !params.is_active()
            || !cx.can_render(site.format, site.samples)
            || site.rect[2] < 1.0
            || site.rect[3] < 1.0
        {
            return;
        }
        let Some(backdrop) = cx.backdrop().cloned() else {
            return;
        };

        let key = (site.format, site.samples);
        let cached = self
            .pipelines
            .entry(key)
            .or_insert_with(|| CachedPipeline::new(cx.device, site.format, site.samples));

        let uniforms = pack_post_uniforms(&site, params);
        let mut bytes = [0u8; POST_UNIFORM_BYTES];
        for (dst, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(uniforms.iter()) {
            *dst = value.to_le_bytes();
        }
        cx.write_buffer(&cached.uniform_buffer, 0, &bytes);

        let bind_group = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rndr-animation-anime-post-bg"),
            layout: &cached.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cached.uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&backdrop),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&cached.sampler),
                },
            ],
        });

        let mut pass = cx.begin_pass();
        pass.set_pipeline(&cached.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..4, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_site() -> EffectSite {
        EffectSite {
            id: 42,
            data: [0.0; 4],
            rect: [16.0, 24.0, 640.0, 360.0],
            clip: [16, 24, 640, 360],
            scale: 2.0,
            size: [1280, 720],
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            samples: 1,
            in_layer: false,
            time: 1.5,
        }
    }

    #[test]
    fn pack_post_uniforms_is_96_bytes_16_byte_aligned_and_maps_all_fields() {
        assert_eq!(POST_UNIFORM_BYTES, 96);
        assert_eq!(POST_UNIFORM_BYTES % 16, 0);
        assert_eq!(std::mem::size_of::<[f32; 24]>(), POST_UNIFORM_BYTES);

        let mut params = AnimePostParams::CLEAN
            .with_focal_point([0.35, 0.65])
            .with_radial_blur(0.55)
            .with_chromatic(0.40)
            .with_shockwave(0.48, 0.12, 0.85)
            .with_bloom(0.60, 1.25)
            .with_halftone(0.70, 5.5)
            .with_impact_invert(0.90)
            .with_vignette(0.32)
            .with_grain(0.15);
        params.radial_blur_samples = 18;
        params.grain_phase = 7.0;

        let site = sample_site();
        let u = pack_post_uniforms(&site, params);

        // u.rect
        assert_eq!(&u[0..4], &[16.0, 24.0, 640.0, 360.0]);
        // u.target
        assert_eq!(&u[4..8], &[1280.0, 720.0, 2.0, 18.0]);
        // u.focal_blur
        assert_eq!(&u[8..12], &[0.35, 0.65, 0.55, 0.40]);
        // u.shock_bloom
        assert_eq!(&u[12..16], &[0.48, 0.12, 0.85, 0.60]);
        // u.style
        assert_eq!(&u[16..20], &[1.25, 0.70, 5.5, 0.90]);
        // u.film
        assert_eq!(&u[20..24], &[0.32, 0.15, 7.0, 0.0]);
    }

    #[test]
    fn pack_post_uniforms_sanitizes_invalid_scale_and_out_of_range_params() {
        let mut site = sample_site();
        site.scale = f32::NAN;

        let mut params = AnimePostParams::CLEAN;
        params.radial_blur_samples = 99;
        params.radial_blur_strength = 4.0;
        params.halftone_scale = 0.5;
        params.grain_phase = f32::INFINITY;

        let u = pack_post_uniforms(&site, params);
        assert_eq!(u[6], 1.0); // non-finite scale falls back to 1.0
        assert_eq!(u[7], 24.0); // samples clamped to 4..=24
        assert_eq!(u[10], 1.0); // radial_blur_strength clamped to 0..=1
        assert_eq!(u[18], 2.0); // halftone_scale clamped to 2..=48
        assert_eq!(u[22], 0.0); // non-finite grain_phase falls back to 0.0
    }

    #[test]
    fn handle_round_trips_across_threads_and_detects_inactive_clean_state() {
        let (effect, handle) = AnimePostEffect::with_params(AnimePostParams::CLEAN);
        assert!(!effect.handle().get().sanitized().is_active());

        let writer = handle.clone();
        let target = AnimePostParams::IMPACT_SHOCKWAVE.with_focal_point([0.25, 0.75]);
        std::thread::spawn(move || {
            writer.set(target);
        })
        .join()
        .expect("writer thread should succeed");

        let observed = effect.handle().get();
        assert_eq!(observed, target);
        assert!(observed.sanitized().is_active());

        handle.set(AnimePostParams::CLEAN);
        assert!(!effect.handle().get().sanitized().is_active());
    }

    #[test]
    fn embedded_wgsl_contains_expected_entry_points_and_bindings() {
        assert!(ANIME_POST_WGSL.contains("struct PostUniforms"));
        assert!(ANIME_POST_WGSL.contains("@binding(0) var<uniform> u: PostUniforms"));
        assert!(ANIME_POST_WGSL.contains("@binding(1) var back_tex: texture_2d<f32>"));
        assert!(ANIME_POST_WGSL.contains("@binding(2) var back_samp: sampler"));
        assert!(ANIME_POST_WGSL.contains("fn vs("));
        assert!(ANIME_POST_WGSL.contains("fn fs("));
    }
}
