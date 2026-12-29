//! 3D-to-anime cel/toon shading and Sobel ink-outline pass (`anime_cel3d.wgsl`).
//!
//! [`AnimeCel3dEffect`] implements [`rndr_render::GpuEffect`] and transforms a
//! rendered 3D viewport backdrop into stylized anime imagery via quantized cel
//! luminance bands, color-keyed shadows and sunlit highlights, chroma
//! saturation punch, 3×3 Sobel color+luminance ink outlines, and backlit
//! silhouette rim highlights.
//!
//! When [`Cel3dParams::is_active`] is `false`, [`GpuEffect::draw`] returns
//! immediately with zero GPU render-pass cost.

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use rndr_render::{wgpu, EffectContext, EffectSite, GpuEffect};

use crate::fx_params::Cel3dParams;

/// Embedded WGSL source for the 3D-to-anime cel/toon shading and Sobel ink-outline shader.
pub const ANIME_CEL3D_WGSL: &str = include_str!("anime_cel3d.wgsl");

/// Number of `f32` scalars packed into the `Cel3dUniforms` uniform block (`7 × vec4<f32>`).
pub const CEL3D_UNIFORM_FLOATS: usize = 28;

/// Byte length of the 16-byte-aligned `Cel3dUniforms` uniform buffer (`112` bytes).
pub const CEL3D_UNIFORM_BYTES: usize = 112;

/// Thread-safe handle sharing live [`Cel3dParams`] with an [`AnimeCel3dEffect`].
#[derive(Clone, Debug)]
pub struct AnimeCel3dHandle {
    inner: Arc<Mutex<Cel3dParams>>,
}

impl Default for AnimeCel3dHandle {
    fn default() -> Self {
        Self::new(Cel3dParams::default())
    }
}

impl AnimeCel3dHandle {
    /// Construct a handle initialized with `params`.
    pub fn new(params: Cel3dParams) -> Self {
        Self {
            inner: Arc::new(Mutex::new(params)),
        }
    }

    /// Replace the active [`Cel3dParams`] read on the next GPU draw.
    pub fn set(&self, params: Cel3dParams) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = params;
    }

    /// Snapshot the current [`Cel3dParams`].
    pub fn get(&self) -> Cel3dParams {
        *self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// Pack [`EffectSite`] geometry and sanitized [`Cel3dParams`] into the exact
/// 112-byte (`7 × vec4<f32>`) `Cel3dUniforms` layout expected by [`ANIME_CEL3D_WGSL`].
pub fn pack_cel3d_uniforms(site: &EffectSite, params: Cel3dParams) -> [f32; 28] {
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
        // u.viewport: (target_w, target_h, scale, strength)
        site.size[0] as f32,
        site.size[1] as f32,
        scale,
        p.strength,
        // u.toon: (toon_bands, band_softness, rim_boost, saturation_boost)
        p.toon_bands,
        p.band_softness,
        p.rim_boost,
        p.saturation_boost,
        // u.ink: (ink_strength, ink_threshold, ink_thickness, unused)
        p.ink_strength,
        p.ink_threshold,
        p.ink_thickness,
        0.0,
        // u.ink_rgba
        p.ink_rgba[0],
        p.ink_rgba[1],
        p.ink_rgba[2],
        p.ink_rgba[3],
        // u.shadow_tint_rgba
        p.shadow_tint_rgba[0],
        p.shadow_tint_rgba[1],
        p.shadow_tint_rgba[2],
        p.shadow_tint_rgba[3],
        // u.highlight_tint_rgba
        p.highlight_tint_rgba[0],
        p.highlight_tint_rgba[1],
        p.highlight_tint_rgba[2],
        p.highlight_tint_rgba[3],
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
            label: Some("rndr-animation-anime-cel3d"),
            source: wgpu::ShaderSource::Wgsl(ANIME_CEL3D_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rndr-animation-anime-cel3d-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(CEL3D_UNIFORM_BYTES as u64),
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
            label: Some("rndr-animation-anime-cel3d-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rndr-animation-anime-cel3d-pipeline"),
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
            label: Some("rndr-animation-anime-cel3d-uniforms"),
            size: CEL3D_UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("rndr-animation-anime-cel3d-sampler"),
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

/// [`GpuEffect`] executing [`ANIME_CEL3D_WGSL`] over a 3D viewport's backdrop slot.
///
/// Pipelines, bind group layouts, uniform buffers, and linear clamp samplers are
/// cached per `(TextureFormat, sample_count)` pair so steady-state frames
/// perform zero pipeline or buffer allocations.
pub struct AnimeCel3dEffect {
    handle: AnimeCel3dHandle,
    pipelines: HashMap<(wgpu::TextureFormat, u32), CachedPipeline>,
}

impl Default for AnimeCel3dEffect {
    fn default() -> Self {
        Self::new(AnimeCel3dHandle::default())
    }
}

impl fmt::Debug for AnimeCel3dEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnimeCel3dEffect")
            .field("handle", &self.handle)
            .field("cached_pipelines", &self.pipelines.len())
            .finish()
    }
}

impl AnimeCel3dEffect {
    /// Construct a cel-3D toon shading effect driven by `handle`.
    pub fn new(handle: AnimeCel3dHandle) -> Self {
        Self {
            handle,
            pipelines: HashMap::new(),
        }
    }

    /// Construct an [`AnimeCel3dEffect`] together with a fresh [`AnimeCel3dHandle`]
    /// initialized to `params`.
    pub fn with_params(params: Cel3dParams) -> (Self, AnimeCel3dHandle) {
        let handle = AnimeCel3dHandle::new(params);
        (Self::new(handle.clone()), handle)
    }

    /// Borrow the shared [`AnimeCel3dHandle`] driving this effect.
    #[inline]
    pub fn handle(&self) -> &AnimeCel3dHandle {
        &self.handle
    }
}

impl GpuEffect for AnimeCel3dEffect {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let params = self.handle.get().sanitized();
        let site = cx.site;
        if !params.is_active()
            || !cx.can_render(site.format, site.samples)
            || !site.rect[2].is_finite()
            || !site.rect[3].is_finite()
            || site.rect[2] < 1.0
            || site.rect[3] < 1.0
            || site.size[0] == 0
            || site.size[1] == 0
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

        let uniforms = pack_cel3d_uniforms(&site, params);
        let mut bytes = [0u8; CEL3D_UNIFORM_BYTES];
        for (dst, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(uniforms.iter()) {
            *dst = value.to_le_bytes();
        }
        cx.write_buffer(&cached.uniform_buffer, 0, &bytes);

        let bind_group = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rndr-animation-anime-cel3d-bg"),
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
            id: 77,
            data: [0.0; 4],
            rect: [32.0, 48.0, 960.0, 540.0],
            clip: [32, 48, 960, 540],
            scale: 2.0,
            size: [1920, 1080],
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            samples: 1,
            in_layer: false,
            time: 2.25,
        }
    }

    #[test]
    fn pack_cel3d_uniforms_is_112_bytes_16_byte_aligned_and_maps_guilty_anime() {
        assert_eq!(CEL3D_UNIFORM_FLOATS, 28);
        assert_eq!(CEL3D_UNIFORM_BYTES, 112);
        assert_eq!(CEL3D_UNIFORM_BYTES % 16, 0);
        assert_eq!(
            CEL3D_UNIFORM_FLOATS * std::mem::size_of::<f32>(),
            CEL3D_UNIFORM_BYTES
        );
        assert_eq!(std::mem::size_of::<[f32; 28]>(), CEL3D_UNIFORM_BYTES);

        let site = sample_site();
        let p = Cel3dParams::GUILTY_ANIME;
        let u = pack_cel3d_uniforms(&site, p);

        // u.rect
        assert_eq!(&u[0..4], &[32.0, 48.0, 960.0, 540.0]);
        // u.viewport
        assert_eq!(&u[4..8], &[1920.0, 1080.0, 2.0, p.strength]);
        // u.toon
        assert_eq!(
            &u[8..12],
            &[
                p.toon_bands,
                p.band_softness,
                p.rim_boost,
                p.saturation_boost
            ]
        );
        // u.ink
        assert_eq!(
            &u[12..16],
            &[p.ink_strength, p.ink_threshold, p.ink_thickness, 0.0]
        );
        // u.ink_rgba
        assert_eq!(&u[16..20], &p.ink_rgba);
        // u.shadow_tint_rgba
        assert_eq!(&u[20..24], &p.shadow_tint_rgba);
        // u.highlight_tint_rgba
        assert_eq!(&u[24..28], &p.highlight_tint_rgba);
    }

    #[test]
    fn pack_cel3d_uniforms_maps_noir_manga_preset() {
        let site = sample_site();
        let p = Cel3dParams::NOIR_MANGA;
        let u = pack_cel3d_uniforms(&site, p);

        assert_eq!(&u[4..8], &[1920.0, 1080.0, 2.0, 1.0]);
        assert_eq!(&u[8..12], &[3.0, 0.03, 0.65, 0.55]);
        assert_eq!(&u[12..16], &[0.98, 0.10, 1.75, 0.0]);
        assert_eq!(&u[16..20], &[0.02, 0.02, 0.04, 1.0]);
        assert_eq!(&u[20..24], &[0.08, 0.06, 0.16, 0.50]);
        assert_eq!(&u[24..28], &[1.0, 0.98, 0.96, 0.30]);
    }

    #[test]
    fn pack_cel3d_uniforms_sanitizes_non_finite_and_out_of_range_values() {
        let mut site = sample_site();
        site.scale = f32::NAN;

        let params = Cel3dParams {
            strength: f32::INFINITY,
            toon_bands: f32::NAN,
            band_softness: -5.0,
            ink_strength: 3.5,
            ink_threshold: f32::NEG_INFINITY,
            ink_thickness: 12.0,
            ink_rgba: [f32::NAN, -0.5, 2.5, f32::INFINITY],
            shadow_tint_rgba: [-1.0, 0.5, f32::NAN, 4.0],
            highlight_tint_rgba: [2.0, f32::NEG_INFINITY, 0.25, -0.1],
            rim_boost: 9.0,
            saturation_boost: f32::NAN,
        };

        let u = pack_cel3d_uniforms(&site, params);
        assert!(u.iter().all(|v| v.is_finite()));
        assert_eq!(u[6], 1.0); // non-finite scale falls back to 1.0
        assert_eq!(u[7], 0.0); // non-finite strength falls back via clamp01 to 0.0
        assert_eq!(u[8], 4.0); // non-finite toon_bands falls back to 4.0
        assert_eq!(u[9], 0.01); // band_softness clamped to 0.01..=0.45
        assert_eq!(u[10], 1.5); // rim_boost clamped to 0.0..=1.5
        assert_eq!(u[11], 1.0); // non-finite saturation_boost falls back to 1.0
        assert_eq!(u[12], 1.0); // ink_strength clamped to 0.0..=1.0
        assert_eq!(u[13], 0.14); // non-finite ink_threshold falls back to 0.14
        assert_eq!(u[14], 4.0); // ink_thickness clamped to 0.5..=4.0
        assert_eq!(&u[16..20], &[0.0, 0.0, 1.0, 0.0]);
        assert_eq!(&u[20..24], &[0.0, 0.5, 0.0, 1.0]);
        assert_eq!(&u[24..28], &[1.0, 0.0, 0.25, 0.0]);
    }

    #[test]
    fn handle_round_trips_across_threads_and_detects_off_state() {
        let (effect, handle) = AnimeCel3dEffect::with_params(Cel3dParams::OFF);
        assert!(!effect.handle().get().sanitized().is_active());

        let writer = handle.clone();
        let next = Cel3dParams::NOIR_MANGA.with_ink(0.92, 0.11, 1.6);
        std::thread::spawn(move || {
            writer.set(next);
        })
        .join()
        .expect("writer thread should succeed");

        let observed = effect.handle().get();
        assert_eq!(observed, next);
        assert!(observed.sanitized().is_active());

        handle.set(Cel3dParams::OFF);
        assert!(!effect.handle().get().sanitized().is_active());
    }

    #[test]
    fn embedded_wgsl_contains_expected_entry_points_and_bindings() {
        assert!(ANIME_CEL3D_WGSL.contains("struct Cel3dUniforms"));
        assert!(ANIME_CEL3D_WGSL.contains("viewport: vec4<f32>"));
        assert!(!ANIME_CEL3D_WGSL.contains("target: vec4<f32>"));
        assert!(ANIME_CEL3D_WGSL.contains("@binding(0) var<uniform> u: Cel3dUniforms"));
        assert!(ANIME_CEL3D_WGSL.contains("@binding(1) var back_tex: texture_2d<f32>"));
        assert!(ANIME_CEL3D_WGSL.contains("@binding(2) var back_samp: sampler"));
        assert!(ANIME_CEL3D_WGSL.contains("fn vs("));
        assert!(ANIME_CEL3D_WGSL.contains("fn fs("));
    }
}
