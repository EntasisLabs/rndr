//! Procedural anime GPU VFX overlay pass (`anime_vfx.wgsl`) via [`rndr_render::GpuEffect`].
//!
//! Renders four layered sakuga anime VFX directly over the cutscene target in
//! premultiplied alpha without requiring a backdrop copy:
//! - Procedural GPU radial speedlines with 12fps (on-2s) stepped flicker
//! - Rising turbulent ki / spirit energy aura with cel contour bands
//! - Anamorphic energy beam / slash flare with perpendicular focal lens glint
//! - Expanding plasma shockwave ring with radial spark spikes

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use rndr_render::{wgpu, EffectContext, EffectSite, GpuEffect};

use crate::fx_params::AnimeVfxParams;

/// WGSL shader source for the procedural anime GPU VFX overlay pass.
pub const ANIME_VFX_WGSL: &str = include_str!("anime_vfx.wgsl");

/// Number of `f32` scalars packed into the `VfxUniforms` buffer (9 × `vec4<f32>`).
pub const VFX_UNIFORM_FLOATS: usize = 36;

/// Size in bytes of the 16-byte-aligned `VfxUniforms` uniform buffer (`144` bytes).
pub const VFX_UNIFORM_BYTES: usize = VFX_UNIFORM_FLOATS * std::mem::size_of::<f32>();

/// Thread-safe handle for updating [`AnimeVfxParams`] read by [`AnimeVfxEffect`].
///
/// Clone and share this handle between the cutscene playback/director system
/// and the [`AnimeVfxEffect`] registered inside [`rndr_render::GpuEffects`].
#[derive(Clone, Debug, Default)]
pub struct AnimeVfxHandle {
    params: Arc<Mutex<AnimeVfxParams>>,
}

impl AnimeVfxHandle {
    /// Create a new handle initialized with `params`.
    pub fn new(params: AnimeVfxParams) -> Self {
        Self {
            params: Arc::new(Mutex::new(params)),
        }
    }

    /// Replace the current procedural VFX parameters.
    pub fn set(&self, params: AnimeVfxParams) {
        let mut guard = self
            .params
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = params;
    }

    /// Read a snapshot of the current procedural VFX parameters.
    pub fn get(&self) -> AnimeVfxParams {
        *self
            .params
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

struct CachedPipeline {
    pipeline: wgpu::RenderPipeline,
    #[allow(dead_code)]
    bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// [`GpuEffect`] drawing procedural anime VFX overlays via [`ANIME_VFX_WGSL`].
///
/// Pipelines, bind group layouts, uniform buffers, and bind groups are cached
/// per `(format, sample_count)` pair so steady-state frames perform zero GPU
/// or heap allocations.
pub struct AnimeVfxEffect {
    handle: AnimeVfxHandle,
    pipelines: HashMap<(wgpu::TextureFormat, u32), CachedPipeline>,
}

impl Default for AnimeVfxEffect {
    fn default() -> Self {
        Self::new(AnimeVfxHandle::default())
    }
}

impl fmt::Debug for AnimeVfxEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnimeVfxEffect")
            .field("handle", &self.handle)
            .field("cached_pipelines", &self.pipelines.len())
            .finish()
    }
}

impl AnimeVfxEffect {
    /// Construct a procedural anime VFX effect driven by `handle`.
    pub fn new(handle: AnimeVfxHandle) -> Self {
        Self {
            handle,
            pipelines: HashMap::new(),
        }
    }

    /// Clone the [`AnimeVfxHandle`] controlling this effect.
    pub fn handle(&self) -> AnimeVfxHandle {
        self.handle.clone()
    }
}

impl GpuEffect for AnimeVfxEffect {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let site = cx.site;
        let params = self.handle.get().sanitized();
        if !params.is_active()
            || !cx.can_render(site.format, site.samples)
            || site.rect[2] < 1.0
            || site.rect[3] < 1.0
            || site.size[0] == 0
            || site.size[1] == 0
        {
            return;
        }

        let device = cx.device;
        let cached = self
            .pipelines
            .entry((site.format, site.samples))
            .or_insert_with(|| build_pipeline(device, site.format, site.samples));

        let uniforms = pack_vfx_uniforms(&site, params);
        let bytes = uniforms_to_bytes(&uniforms);
        cx.write_buffer(&cached.uniform_buffer, 0, &bytes);

        let mut pass = cx.begin_pass();
        pass.set_pipeline(&cached.pipeline);
        pass.set_bind_group(0, &cached.bind_group, &[]);
        pass.draw(0..4, 0..1);
    }
}

/// Pack `site` and sanitized `params` into the exact 144-byte (`[f32; 36]`)
/// 16-byte-aligned layout expected by `VfxUniforms` in [`ANIME_VFX_WGSL`].
///
/// Layout (9 × `vec4<f32>`):
/// 0. `rect`: `[rect_x, rect_y, rect_w, rect_h]`
/// 1. `viewport`: `[target_w, target_h, center_u, center_v]`
/// 2. `speed`: `[speedlines_intensity, speedlines_density, speedlines_inner_radius, phase]`
/// 3. `speed_rgba`: `speedlines_rgba`
/// 4. `aura`: `[aura_intensity, aura_radius, ring_intensity, ring_radius]`
/// 5. `aura_primary`: `aura_primary_rgba`
/// 6. `aura_secondary`: `aura_secondary_rgba`
/// 7. `beam`: `[beam_intensity, beam_angle_rad, beam_width, ring_width]`
/// 8. `beam_rgba`: `beam_rgba`
pub fn pack_vfx_uniforms(site: &EffectSite, params: AnimeVfxParams) -> [f32; VFX_UNIFORM_FLOATS] {
    let p = params.sanitized();
    [
        // 0: rect
        site.rect[0],
        site.rect[1],
        site.rect[2],
        site.rect[3],
        // 1: viewport (target size + normalized focal center)
        site.size[0].max(1) as f32,
        site.size[1].max(1) as f32,
        p.center_norm[0],
        p.center_norm[1],
        // 2: speed
        p.speedlines_intensity,
        p.speedlines_density,
        p.speedlines_inner_radius,
        p.phase,
        // 3: speed_rgba
        p.speedlines_rgba[0],
        p.speedlines_rgba[1],
        p.speedlines_rgba[2],
        p.speedlines_rgba[3],
        // 4: aura + ring core scalars
        p.aura_intensity,
        p.aura_radius,
        p.ring_intensity,
        p.ring_radius,
        // 5: aura_primary
        p.aura_primary_rgba[0],
        p.aura_primary_rgba[1],
        p.aura_primary_rgba[2],
        p.aura_primary_rgba[3],
        // 6: aura_secondary
        p.aura_secondary_rgba[0],
        p.aura_secondary_rgba[1],
        p.aura_secondary_rgba[2],
        p.aura_secondary_rgba[3],
        // 7: beam + ring width
        p.beam_intensity,
        p.beam_angle_rad,
        p.beam_width,
        p.ring_width,
        // 8: beam_rgba
        p.beam_rgba[0],
        p.beam_rgba[1],
        p.beam_rgba[2],
        p.beam_rgba[3],
    ]
}

fn uniforms_to_bytes(uniforms: &[f32; VFX_UNIFORM_FLOATS]) -> [u8; VFX_UNIFORM_BYTES] {
    let mut bytes = [0u8; VFX_UNIFORM_BYTES];
    for (index, value) in uniforms.iter().enumerate() {
        let offset = index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn build_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    samples: u32,
) -> CachedPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rndr_animation::anime_vfx"),
        source: wgpu::ShaderSource::Wgsl(ANIME_VFX_WGSL.into()),
    });
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rndr_animation::anime_vfx_bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(VFX_UNIFORM_BYTES as u64),
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("rndr_animation::anime_vfx_layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("rndr_animation::anime_vfx_pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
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
    });
    let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rndr_animation::anime_vfx_uniforms"),
        size: VFX_UNIFORM_BYTES as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rndr_animation::anime_vfx_bg"),
        layout: &bind_group_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform_buffer.as_entire_binding(),
        }],
    });
    CachedPipeline {
        pipeline,
        bind_group_layout,
        uniform_buffer,
        bind_group,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_site() -> EffectSite {
        EffectSite {
            id: 42,
            data: [0.0; 4],
            rect: [12.0, 24.0, 1280.0, 720.0],
            clip: [12, 24, 1280, 720],
            scale: 2.0,
            size: [1920, 1080],
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            samples: 1,
            in_layer: false,
            time: 1.5,
        }
    }

    #[test]
    fn pack_vfx_uniforms_matches_144_byte_aligned_wgsl_layout() {
        assert_eq!(VFX_UNIFORM_BYTES, 144);
        assert!(VFX_UNIFORM_BYTES.is_multiple_of(16));

        let site = sample_site();
        let params = AnimeVfxParams::NONE
            .with_center([0.38, 0.62])
            .with_phase(2.75)
            .with_speedlines(0.70, 88.0, 0.24, [0.95, 0.90, 1.0, 0.85])
            .with_aura(1.15, 0.32, [0.90, 0.98, 1.0, 1.0], [0.14, 0.66, 0.98, 0.92])
            .with_beam(1.30, -0.45, 0.055, [0.40, 0.92, 1.0, 0.96])
            .with_ring(0.95, 0.44, 0.075);

        let packed = pack_vfx_uniforms(&site, params);
        assert_eq!(std::mem::size_of_val(&packed), 144);
        assert_eq!(uniforms_to_bytes(&packed).len(), 144);

        // 0: rect
        assert_eq!(&packed[0..4], &[12.0, 24.0, 1280.0, 720.0]);
        // 1: viewport + center_norm
        assert_eq!(&packed[4..8], &[1920.0, 1080.0, 0.38, 0.62]);
        // 2: speedlines + phase
        assert_eq!(&packed[8..12], &[0.70, 88.0, 0.24, 2.75]);
        // 3: speed_rgba
        assert_eq!(&packed[12..16], &[0.95, 0.90, 1.0, 0.85]);
        // 4: aura + ring
        assert_eq!(&packed[16..20], &[1.15, 0.32, 0.95, 0.44]);
        // 5: aura_primary
        assert_eq!(&packed[20..24], &[0.90, 0.98, 1.0, 1.0]);
        // 6: aura_secondary
        assert_eq!(&packed[24..28], &[0.14, 0.66, 0.98, 0.92]);
        // 7: beam + ring_width
        assert_eq!(&packed[28..32], &[1.30, -0.45, 0.055, 0.075]);
        // 8: beam_rgba
        assert_eq!(&packed[32..36], &[0.40, 0.92, 1.0, 0.96]);
    }

    #[test]
    fn pack_vfx_uniforms_sanitizes_non_finite_inputs() {
        let site = sample_site();
        let dirty = AnimeVfxParams {
            speedlines_intensity: f32::NAN,
            speedlines_density: f32::INFINITY,
            beam_angle_rad: f32::NEG_INFINITY,
            center_norm: [f32::NAN, f32::INFINITY],
            phase: f32::NAN,
            ..AnimeVfxParams::KI_CHARGE
        };
        let packed = pack_vfx_uniforms(&site, dirty);
        assert!(packed.iter().all(|v| v.is_finite()));
        assert_eq!(packed[6], 0.5);
        assert_eq!(packed[7], 0.5);
        assert_eq!(packed[11], 0.0);
        assert_eq!(packed[29], 0.0);
    }

    #[test]
    fn handle_thread_safe_round_trip_and_inactive_skip() {
        let handle = AnimeVfxHandle::default();
        assert!(!handle.get().sanitized().is_active());

        let effect = AnimeVfxEffect::new(handle.clone());
        let shared = effect.handle();

        let worker = std::thread::spawn(move || {
            shared.set(AnimeVfxParams::SHOCKWAVE_BURST.with_phase(1.25));
        });
        worker.join().expect("worker thread should succeed");

        let updated = handle.get().sanitized();
        assert!(updated.is_active());
        assert_eq!(
            updated.ring_intensity,
            AnimeVfxParams::SHOCKWAVE_BURST.ring_intensity
        );
        assert_eq!(updated.phase, 1.25);

        handle.set(AnimeVfxParams::NONE);
        assert!(!handle.get().sanitized().is_active());
    }

    #[test]
    fn wgsl_source_declares_expected_entry_points_and_uniforms() {
        assert!(ANIME_VFX_WGSL.contains("struct VfxUniforms"));
        assert!(ANIME_VFX_WGSL.contains("@group(0) @binding(0) var<uniform> u: VfxUniforms;"));
        assert!(ANIME_VFX_WGSL.contains("fn vs("));
        assert!(ANIME_VFX_WGSL.contains("fn fs("));
    }
}
