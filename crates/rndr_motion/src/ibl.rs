//! GPU-baked image-based lighting (BRDF LUT, diffuse irradiance, prefiltered specular cubemap)
//! generated from the procedural [`Sky`](crate::Sky) and [`Light`](crate::Light).
//!
//! Uses fullscreen-triangle render passes (no compute shaders) across
//! Vulkan, Metal, DX12, and WebGPU.

use glam::{Vec3, Vec4};
use rndr_render::{wgpu, EffectContext};

use crate::document::{Sky, SkyKind};
use crate::scene::Light;
use crate::viewport::{bytes, linear};

/// Mip levels in the prefiltered GGX specular cubemap.
pub(crate) const SPECULAR_MIPS: u32 = 5;

const BRDF_SIZE: u32 = 128;
const IRRADIANCE_SIZE: u32 = 32;
const PREFILTER_SIZE: u32 = 128;
const CUBE_FACES: u32 = 6;
/// Seven `vec4<f32>` rows in `SkyParams` inside `ibl.wgsl`.
const SKY_FLOATS: usize = 28;
/// 6 irradiance faces + 6 faces * 5 specular mip levels.
const PASS_COUNT: usize = (CUBE_FACES as usize) * (1 + SPECULAR_MIPS as usize);
const PASS_UNIFORM_SIZE: u64 = 16;

/// Holds the BRDF integration LUT and sky-derived IBL cubemaps.
pub(crate) struct Ibl {
    sampler: wgpu::Sampler,
    lut_sampler: wgpu::Sampler,

    brdf_pipeline: wgpu::RenderPipeline,
    irradiance_pipeline: wgpu::RenderPipeline,
    prefilter_pipeline: wgpu::RenderPipeline,

    sky_uniform: wgpu::Buffer,
    sky_bind_group: wgpu::BindGroup,
    pass_bind_group: wgpu::BindGroup,
    pass_stride: u32,

    #[cfg(test)]
    format: wgpu::TextureFormat,
    #[cfg(test)]
    brdf_texture: wgpu::Texture,
    #[cfg(test)]
    irradiance_texture: wgpu::Texture,
    #[cfg(test)]
    prefiltered_texture: wgpu::Texture,

    brdf_view: wgpu::TextureView,
    irradiance_cube: wgpu::TextureView,
    irradiance_faces: [wgpu::TextureView; 6],
    prefiltered_cube: wgpu::TextureView,
    /// Flat `[mip * 6 + face]` array of single-face/single-mip 2D render target views.
    prefiltered_faces: Vec<wgpu::TextureView>,

    brdf_baked: bool,
    /// Bitwise snapshot of the last baked `SkyParams` uniform so unchanged skies skip re-baking.
    cached: Option<[u32; SKY_FLOATS]>,
}

impl Ibl {
    /// Allocate IBL pipelines, textures, and static pass uniforms.
    ///
    /// Uses `Rgba16Float` when `float_target` is true and falls back to `Rgba8Unorm`
    /// on devices without filterable half-float color targets (such as some WebGL2 contexts).
    pub fn new(device: &wgpu::Device, float_target: bool) -> Self {
        let format = if float_target {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-ibl"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let lut_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-ibl-lut"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-ibl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ibl.wgsl").into()),
        });

        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-ibl-sky"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new((SKY_FLOATS * 4) as u64),
                },
                count: None,
            }],
        });

        let pass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-ibl-pass"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(PASS_UNIFORM_SIZE),
                },
                count: None,
            }],
        });

        let brdf_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-ibl-brdf"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let cube_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-ibl-cube"),
            bind_group_layouts: &[Some(&sky_layout), Some(&pass_layout)],
            immediate_size: 0,
        });

        let make_pipeline = |label, layout, fragment| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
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
                        format,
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

        let brdf_pipeline = make_pipeline("motion-ibl-brdf", &brdf_pipeline_layout, "brdf_lut_fs");
        let irradiance_pipeline = make_pipeline(
            "motion-ibl-irradiance",
            &cube_pipeline_layout,
            "irradiance_fs",
        );
        let prefilter_pipeline = make_pipeline(
            "motion-ibl-prefilter",
            &cube_pipeline_layout,
            "prefilter_fs",
        );

        let sky_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-ibl-sky"),
            size: (SKY_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-ibl-sky"),
            layout: &sky_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: sky_uniform.as_entire_binding(),
            }],
        });

        let pass_stride = device
            .limits()
            .min_uniform_buffer_offset_alignment
            .max(PASS_UNIFORM_SIZE as u32);
        let pass_uniforms = create_pass_uniforms(device, pass_stride);
        let pass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-ibl-pass"),
            layout: &pass_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &pass_uniforms,
                    offset: 0,
                    size: wgpu::BufferSize::new(PASS_UNIFORM_SIZE),
                }),
            }],
        });

        let mut usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        if cfg!(test) {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }

        let brdf_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motion-ibl-brdf"),
            size: wgpu::Extent3d {
                width: BRDF_SIZE,
                height: BRDF_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        let brdf_view = brdf_texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-ibl-brdf"),
            dimension: Some(wgpu::TextureViewDimension::D2),
            ..Default::default()
        });

        let irradiance_texture = create_cube_texture(
            device,
            "motion-ibl-irradiance",
            IRRADIANCE_SIZE,
            1,
            format,
            usage,
        );
        let irradiance_cube = irradiance_texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-ibl-irradiance-cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            base_mip_level: 0,
            mip_level_count: Some(1),
            base_array_layer: 0,
            array_layer_count: Some(CUBE_FACES),
            ..Default::default()
        });
        let irradiance_faces =
            std::array::from_fn(|face| face_view(&irradiance_texture, face as u32, 0));

        let prefiltered_texture = create_cube_texture(
            device,
            "motion-ibl-prefiltered",
            PREFILTER_SIZE,
            SPECULAR_MIPS,
            format,
            usage,
        );
        let prefiltered_cube = prefiltered_texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-ibl-prefiltered-cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            base_mip_level: 0,
            mip_level_count: Some(SPECULAR_MIPS),
            base_array_layer: 0,
            array_layer_count: Some(CUBE_FACES),
            ..Default::default()
        });
        let mut prefiltered_faces = Vec::with_capacity((SPECULAR_MIPS * CUBE_FACES) as usize);
        for mip in 0..SPECULAR_MIPS {
            for face in 0..CUBE_FACES {
                prefiltered_faces.push(face_view(&prefiltered_texture, face, mip));
            }
        }

        Self {
            sampler,
            lut_sampler,
            brdf_pipeline,
            irradiance_pipeline,
            prefilter_pipeline,
            sky_uniform,
            sky_bind_group,
            pass_bind_group,
            pass_stride,
            #[cfg(test)]
            format,
            #[cfg(test)]
            brdf_texture,
            #[cfg(test)]
            irradiance_texture,
            #[cfg(test)]
            prefiltered_texture,
            brdf_view,
            irradiance_cube,
            irradiance_faces,
            prefiltered_cube,
            prefiltered_faces,
            brdf_baked: false,
            cached: None,
        }
    }

    /// Bake the static BRDF LUT on first call, and re-bake diffuse irradiance and prefiltered
    /// specular cubemaps whenever `sky` or `light` changes.
    pub fn update(&mut self, cx: &mut EffectContext<'_>, sky: Option<Sky>, light: Light) {
        if !self.brdf_baked {
            self.bake_brdf(cx);
            self.brdf_baked = true;
        }

        let sky_data = pack_sky(sky, light);
        let key = sky_key(&sky_data);
        if self.cached == Some(key) {
            return;
        }

        cx.write_buffer(&self.sky_uniform, 0, &bytes(&sky_data));
        self.bake_irradiance(cx);
        self.bake_prefiltered(cx);
        self.cached = Some(key);
    }

    /// Diffuse irradiance cubemap (`TextureViewDimension::Cube`, `32x32`).
    pub fn irradiance(&self) -> &wgpu::TextureView {
        &self.irradiance_cube
    }

    /// Prefiltered GGX specular cubemap (`TextureViewDimension::Cube`, `128x128`, 5 mips).
    pub fn prefiltered(&self) -> &wgpu::TextureView {
        &self.prefiltered_cube
    }

    /// Split-sum GGX BRDF integration LUT (`TextureViewDimension::D2`, `128x128`).
    pub fn brdf_lut(&self) -> &wgpu::TextureView {
        &self.brdf_view
    }

    /// Trilinear cubemap sampler for irradiance and prefiltered environment maps.
    pub fn sampler(&self) -> &wgpu::Sampler {
        &self.sampler
    }

    /// Clamp-to-edge linear sampler for the 2D BRDF integration LUT.
    pub fn lut_sampler(&self) -> &wgpu::Sampler {
        &self.lut_sampler
    }

    fn bake_brdf(&self, cx: &mut EffectContext<'_>) {
        let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("motion-ibl-brdf"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.brdf_view,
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
        pass.set_pipeline(&self.brdf_pipeline);
        pass.draw(0..3, 0..1);
    }

    fn bake_irradiance(&self, cx: &mut EffectContext<'_>) {
        for (face, view) in self.irradiance_faces.iter().enumerate() {
            let offset = (face as u32) * self.pass_stride;
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-ibl-irradiance"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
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
            pass.set_pipeline(&self.irradiance_pipeline);
            pass.set_bind_group(0, &self.sky_bind_group, &[]);
            pass.set_bind_group(1, &self.pass_bind_group, &[offset]);
            pass.draw(0..3, 0..1);
        }
    }

    fn bake_prefiltered(&self, cx: &mut EffectContext<'_>) {
        for mip in 0..SPECULAR_MIPS {
            for face in 0..CUBE_FACES {
                let idx = (mip * CUBE_FACES + face) as usize;
                let slot = CUBE_FACES + mip * CUBE_FACES + face;
                let offset = slot * self.pass_stride;
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("motion-ibl-prefilter"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.prefiltered_faces[idx],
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
                pass.set_pipeline(&self.prefilter_pipeline);
                pass.set_bind_group(0, &self.sky_bind_group, &[]);
                pass.set_bind_group(1, &self.pass_bind_group, &[offset]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}

fn create_cube_texture(
    device: &wgpu::Device,
    label: &str,
    size: u32,
    mip_level_count: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: CUBE_FACES,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn face_view(texture: &wgpu::Texture, face: u32, mip: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("motion-ibl-face"),
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_mip_level: mip,
        mip_level_count: Some(1),
        base_array_layer: face,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

/// Pack all 36 static `(face, roughness, sample_count)` entries into one dynamic uniform buffer.
fn create_pass_uniforms(device: &wgpu::Device, stride: u32) -> wgpu::Buffer {
    let mut data = vec![0u8; PASS_COUNT * (stride as usize)];
    let write_slot = |buf: &mut [u8], slot: u32, face: u32, roughness: f32, samples: u32| {
        let base = (slot * stride) as usize;
        buf[base..base + 4].copy_from_slice(&face.to_le_bytes());
        buf[base + 4..base + 8].copy_from_slice(&roughness.to_le_bytes());
        buf[base + 8..base + 12].copy_from_slice(&samples.to_le_bytes());
        buf[base + 12..base + 16].copy_from_slice(&0u32.to_le_bytes());
    };

    // Slots 0..6: diffuse irradiance faces.
    for face in 0..CUBE_FACES {
        write_slot(&mut data, face, face, 1.0, 0);
    }
    // Slots 6..36: prefiltered specular (mip, face).
    let max_mip = (SPECULAR_MIPS - 1).max(1) as f32;
    for mip in 0..SPECULAR_MIPS {
        let roughness = mip as f32 / max_mip;
        let samples = match mip {
            0 => 1,
            1 | 2 => 96,
            _ => 160,
        };
        for face in 0..CUBE_FACES {
            let slot = CUBE_FACES + mip * CUBE_FACES + face;
            write_slot(&mut data, slot, face, roughness, samples);
        }
    }

    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("motion-ibl-pass"),
        size: data.len() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: true,
    });
    {
        let mut mapped = buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped IBL pass uniform buffer");
        mapped.copy_from_slice(&data);
    }
    buffer.unmap();
    buffer
}

/// Pack `Sky` and `Light` into the 7 `vec4<f32>` layout expected by `SkyParams` in `ibl.wgsl`.
fn pack_sky(sky: Option<Sky>, light: Light) -> [f32; SKY_FLOATS] {
    let light_dir = light.toward.normalize_or(Vec3::Y);
    let light_rgb = linear(light.color).truncate();
    let light_radiance = light_rgb * light.intensity.max(0.0);

    let rows = match sky {
        None => [
            Vec4::ZERO,
            Vec4::ZERO,
            Vec4::ZERO,
            light_dir.extend(0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
            light_radiance.extend(0.0),
            Vec4::new(light.ambient, 0.0, 0.0, 0.0),
        ],
        Some(sky) => {
            // Match `sky.rs` (`Heavens::of`) parameters so reflections and irradiance agree with the skybox.
            let (stars, base_disc, halo, wide, soon) = match sky.kind {
                SkyKind::Day => (0.0, 5.0, 0.8, 2.0_f32, 4.0),
                SkyKind::Sunset => (0.0, 4.0, 1.7, 3.4_f32, 7.0),
                SkyKind::Night => (1.0, 1.5, 0.5, 2.4_f32, 6.0),
                SkyKind::Space => (1.2, 5.0, 0.25, 1.6_f32, 2.0),
            };
            // Preserve exact Fold sky specular energy for standard intensities (<= 1.2), while
            // scaling the sun disc lobe proportionally for high-dynamic-range outdoor lighting.
            let hdr_sun_boost = 1.0 + (light.intensity - 1.2).clamp(0.0, 4.0) * 0.65;
            let disc = base_disc * hdr_sun_boost;
            let top = linear(sky.top).truncate();
            let horizon = linear(sky.horizon).truncate();
            let ground = linear(sky.ground).truncate();
            let sun_tint = (light_rgb / light_rgb.max_element().max(1e-4))
                * (light.intensity / 0.3).clamp(0.0, 1.0);
            let has_ground = if sky.has_ground() { 1.0 } else { 0.0 };
            let sun_cos = wide.to_radians().cos();

            [
                top.extend(1.0),
                horizon.extend(soon),
                ground.extend(has_ground),
                light_dir.extend(halo),
                sun_tint.extend(sun_cos),
                light_radiance.extend(disc),
                Vec4::new(light.ambient, stars, 0.0, 0.0),
            ]
        }
    };

    let mut floats = [0.0; SKY_FLOATS];
    for (dst, row) in floats.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
        *dst = row.to_array();
    }
    floats
}

/// Bitwise equality key for `SkyParams`, canonicalizing `-0.0` and NaNs.
fn sky_key(floats: &[f32; SKY_FLOATS]) -> [u32; SKY_FLOATS] {
    std::array::from_fn(|i| {
        let v = floats[i];
        if v.is_nan() {
            f32::NAN.to_bits()
        } else {
            (v + 0.0).to_bits()
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{mpsc, Arc, Mutex};

    use rndr_core::{App, EffectSlot, Layout, Size, Viewport as WindowArea};
    use rndr_render::{Exporter, GpuEffect, GpuEffects};

    use super::*;

    /// Decode an IEEE 754 binary16 half-precision float into `f32`.
    fn f16_to_f32(bits: u16) -> f32 {
        let sign = ((bits >> 15) as u32) << 31;
        let exp = ((bits >> 10) & 0x1F) as u32;
        let mant = (bits & 0x03FF) as u32;
        if exp == 0 {
            if mant == 0 {
                f32::from_bits(sign)
            } else {
                // Subnormal: (-1)^sign * 2^-14 * (mant / 2^10)
                let val = (mant as f32) * (2.0_f32).powi(-24);
                if sign != 0 {
                    -val
                } else {
                    val
                }
            }
        } else if exp == 31 {
            // Inf or NaN
            f32::from_bits(sign | 0x7F80_0000 | (mant << 13))
        } else {
            let f_exp = (exp + 112) << 23;
            f32::from_bits(sign | f_exp | (mant << 13))
        }
    }

    fn align_256(n: u32) -> u32 {
        n.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
    }

    #[derive(Clone, Copy)]
    enum ReadTarget {
        BrdfLut,
        IrradianceFace(u32),
        PrefilteredFace { face: u32, mip: u32 },
    }

    struct Capture {
        device: wgpu::Device,
        buffer: wgpu::Buffer,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        format: wgpu::TextureFormat,
    }

    struct SharedHarness {
        float_target: bool,
        sky: Option<Sky>,
        light: Light,
        target: ReadTarget,
        verify_cube_bind: bool,
        update_count: usize,
        last_cache_hit: bool,
        capture: Option<Capture>,
    }

    struct IblProbeEffect {
        ibl: Option<Ibl>,
        shared: Arc<Mutex<SharedHarness>>,
    }

    impl GpuEffect for IblProbeEffect {
        fn draw(&mut self, cx: &mut EffectContext<'_>) {
            let mut state = self.shared.lock().unwrap();
            let float_target = state.float_target && cx.float_color_target();
            let ibl = self
                .ibl
                .get_or_insert_with(|| Ibl::new(cx.device, float_target));

            let prev_cached = ibl.cached;
            ibl.update(cx, state.sky, state.light);
            state.update_count += 1;
            state.last_cache_hit = prev_cached.is_some() && prev_cached == ibl.cached;

            // Exercise all public accessors and verify views/samplers bind cleanly as Cube / D2.
            if state.verify_cube_bind {
                let layout = cx
                    .device
                    .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("ibl-test-sample"),
                        entries: &[
                            wgpu::BindGroupLayoutEntry {
                                binding: 0,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Float {
                                        filterable: true,
                                    },
                                    view_dimension: wgpu::TextureViewDimension::Cube,
                                    multisampled: false,
                                },
                                count: None,
                            },
                            wgpu::BindGroupLayoutEntry {
                                binding: 1,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Float {
                                        filterable: true,
                                    },
                                    view_dimension: wgpu::TextureViewDimension::Cube,
                                    multisampled: false,
                                },
                                count: None,
                            },
                            wgpu::BindGroupLayoutEntry {
                                binding: 2,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Texture {
                                    sample_type: wgpu::TextureSampleType::Float {
                                        filterable: true,
                                    },
                                    view_dimension: wgpu::TextureViewDimension::D2,
                                    multisampled: false,
                                },
                                count: None,
                            },
                            wgpu::BindGroupLayoutEntry {
                                binding: 3,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                                count: None,
                            },
                            wgpu::BindGroupLayoutEntry {
                                binding: 4,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                                count: None,
                            },
                        ],
                    });
                let _bind = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ibl-test-sample"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(ibl.irradiance()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(ibl.prefiltered()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(ibl.brdf_lut()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(ibl.sampler()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(ibl.lut_sampler()),
                        },
                    ],
                });
            }

            let (texture, width, height, layer, mip) = match state.target {
                ReadTarget::BrdfLut => (&ibl.brdf_texture, BRDF_SIZE, BRDF_SIZE, 0, 0),
                ReadTarget::IrradianceFace(face) => (
                    &ibl.irradiance_texture,
                    IRRADIANCE_SIZE,
                    IRRADIANCE_SIZE,
                    face,
                    0,
                ),
                ReadTarget::PrefilteredFace { face, mip } => {
                    let side = (PREFILTER_SIZE >> mip).max(1);
                    (&ibl.prefiltered_texture, side, side, face, mip)
                }
            };

            let bpp = match ibl.format {
                wgpu::TextureFormat::Rgba16Float => 8u32,
                wgpu::TextureFormat::Rgba8Unorm => 4u32,
                other => panic!("unexpected IBL format: {other:?}"),
            };
            let bytes_per_row = align_256(width * bpp);
            let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ibl-test-readback"),
                size: (bytes_per_row as u64) * (height as u64),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            cx.encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            state.capture = Some(Capture {
                device: cx.device.clone(),
                buffer,
                width,
                height,
                bytes_per_row,
                format: ibl.format,
            });
        }
    }

    struct TestRig {
        app: App,
        gpu: Exporter,
        shared: Arc<Mutex<SharedHarness>>,
        _gpu_guard: std::sync::MutexGuard<'static, ()>,
    }

    impl TestRig {
        fn new(float_target: bool) -> Self {
            let gpu_guard = crate::test_gpu_lock();
            let shared = Arc::new(Mutex::new(SharedHarness {
                float_target,
                sky: Some(Sky::new(SkyKind::Day)),
                light: SkyKind::Day.light(),
                target: ReadTarget::BrdfLut,
                verify_cube_bind: true,
                update_count: 0,
                last_cache_hit: false,
                capture: None,
            }));
            let mut app = App::new();
            let world = app.world_mut();
            world.insert_resource(WindowArea::new(16.0, 16.0));
            let mut effects = GpuEffects::new();
            effects.insert(
                1,
                IblProbeEffect {
                    ibl: None,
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

        fn read_rgba(
            &mut self,
            sky: Option<Sky>,
            light: Light,
            target: ReadTarget,
        ) -> Vec<[f32; 4]> {
            {
                let mut state = self.shared.lock().unwrap();
                state.sky = sky;
                state.light = light;
                state.target = target;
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
                .expect("capture populated");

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
                match capture.format {
                    wgpu::TextureFormat::Rgba16Float => {
                        for x in 0..capture.width {
                            let i = (x * 8) as usize;
                            let r = f16_to_f32(u16::from_le_bytes([row[i], row[i + 1]]));
                            let g = f16_to_f32(u16::from_le_bytes([row[i + 2], row[i + 3]]));
                            let b = f16_to_f32(u16::from_le_bytes([row[i + 4], row[i + 5]]));
                            let a = f16_to_f32(u16::from_le_bytes([row[i + 6], row[i + 7]]));
                            pixels.push([r, g, b, a]);
                        }
                    }
                    wgpu::TextureFormat::Rgba8Unorm => {
                        for x in 0..capture.width {
                            let i = (x * 4) as usize;
                            pixels.push([
                                f32::from(row[i]) / 255.0,
                                f32::from(row[i + 1]) / 255.0,
                                f32::from(row[i + 2]) / 255.0,
                                f32::from(row[i + 3]) / 255.0,
                            ]);
                        }
                    }
                    other => panic!("unexpected format: {other:?}"),
                }
            }
            drop(mapped);
            capture.buffer.unmap();
            pixels
        }
    }

    fn average_rgb(pixels: &[[f32; 4]]) -> [f32; 3] {
        let mut sum = [0.0_f64; 3];
        for p in pixels {
            for c in 0..3 {
                assert!(
                    p[c].is_finite() && p[c] >= 0.0,
                    "non-finite/negative pixel: {p:?}"
                );
                sum[c] += f64::from(p[c]);
            }
        }
        let n = pixels.len() as f64;
        [
            (sum[0] / n) as f32,
            (sum[1] / n) as f32,
            (sum[2] / n) as f32,
        ]
    }

    fn luminance(rgb: [f32; 3]) -> f32 {
        0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
    }

    #[test]
    fn brdf_lut_is_finite_bounded_and_energy_conserving() {
        assert_eq!(SPECULAR_MIPS, 5);
        let mut rig = TestRig::new(true);
        let pixels = rig.read_rgba(
            Some(Sky::new(SkyKind::Day)),
            SkyKind::Day.light(),
            ReadTarget::BrdfLut,
        );
        assert_eq!(pixels.len(), (BRDF_SIZE * BRDF_SIZE) as usize);

        for (idx, p) in pixels.iter().enumerate() {
            let scale = p[0];
            let bias = p[1];
            assert!(
                scale.is_finite() && bias.is_finite(),
                "non-finite BRDF LUT texel at {idx}: ({scale}, {bias})"
            );
            assert!(
                (0.0..=1.02).contains(&scale) && (0.0..=1.02).contains(&bias),
                "out-of-range BRDF LUT texel at {idx}: ({scale}, {bias})"
            );
            assert!(
                scale + bias <= 1.05,
                "energy-conservation violated at {idx}: scale={scale}, bias={bias}"
            );
        }

        // Smooth mirror at normal incidence (high NdotV, low roughness): scale ~ 1, bias ~ 0.
        let normal_smooth = pixels[(BRDF_SIZE - 1) as usize];
        assert!(
            normal_smooth[0] > 0.95 && normal_smooth[1] < 0.05,
            "expected normal smooth mirror ~(1, 0), got {normal_smooth:?}"
        );

        // Grazing mirror (low NdotV, low roughness): Fresnel bias dominates, total near 1.
        let grazing_smooth = pixels[2];
        assert!(
            grazing_smooth[1] > 0.6 && (grazing_smooth[0] + grazing_smooth[1]) > 0.9,
            "expected grazing smooth Fresnel bias > 0.6, got {grazing_smooth:?}"
        );
    }

    #[test]
    fn day_and_sunset_irradiance_and_prefiltered_cubemaps_match_sky() {
        let mut rig = TestRig::new(true);

        let day_sky = Some(Sky::new(SkyKind::Day));
        let day_light = SkyKind::Day.light();
        let day_up = average_rgb(&rig.read_rgba(day_sky, day_light, ReadTarget::IrradianceFace(2)));
        assert!(
            !rig.shared.lock().unwrap().last_cache_hit,
            "initial bake should run"
        );

        // Second call with identical sky/light hits the cache.
        let day_down =
            average_rgb(&rig.read_rgba(day_sky, day_light, ReadTarget::IrradianceFace(3)));
        assert!(
            rig.shared.lock().unwrap().last_cache_hit,
            "identical sky/light should hit cache"
        );

        // Day sky: +Y (sky hemisphere) is brighter and bluer than -Y (ground bounce).
        assert!(
            luminance(day_up) > luminance(day_down) * 1.3,
            "expected Day +Y ({day_up:?}) brighter than -Y ({day_down:?})"
        );
        assert!(
            day_up[2] > day_down[2] * 2.0 && (day_up[2] / day_up[0]) > (day_down[2] / day_down[0]),
            "expected Day +Y ({day_up:?}) bluer than -Y ({day_down:?})"
        );

        // Verify prefiltered mip 0 (crisp) and mip 4 (rough) bake finite values.
        let pref_mip0 = average_rgb(&rig.read_rgba(
            day_sky,
            day_light,
            ReadTarget::PrefilteredFace { face: 2, mip: 0 },
        ));
        let pref_mip4 = average_rgb(&rig.read_rgba(
            day_sky,
            day_light,
            ReadTarget::PrefilteredFace {
                face: 2,
                mip: SPECULAR_MIPS - 1,
            },
        ));
        assert!(luminance(pref_mip0) > 0.05 && luminance(pref_mip4) > 0.05);

        // Sunset sky invalidates cache and shifts strongly warm compared to Day.
        let sunset_sky = Some(Sky::new(SkyKind::Sunset));
        let sunset_light = SkyKind::Sunset.light();
        let sunset_up =
            average_rgb(&rig.read_rgba(sunset_sky, sunset_light, ReadTarget::IrradianceFace(2)));
        assert!(
            !rig.shared.lock().unwrap().last_cache_hit,
            "changing sky to Sunset must invalidate cache"
        );
        let sunset_horizon =
            average_rgb(&rig.read_rgba(sunset_sky, sunset_light, ReadTarget::IrradianceFace(4)));
        let day_warmth = day_up[0] / day_up[2].max(1e-4);
        let sunset_up_warmth = sunset_up[0] / sunset_up[2].max(1e-4);
        let sunset_horizon_warmth = sunset_horizon[0] / sunset_horizon[2].max(1e-4);
        assert!(
            sunset_up_warmth > day_warmth * 1.5 && sunset_horizon_warmth > day_warmth * 2.0,
            "expected Sunset (up={sunset_up:?}, +Z={sunset_horizon:?}) warmer than Day ({day_up:?})"
        );

        // Neutral studio fallback (`sky = None`): brighter overhead than floor, near-neutral chroma.
        let studio_light = Light::default();
        let studio_up =
            average_rgb(&rig.read_rgba(None, studio_light, ReadTarget::IrradianceFace(2)));
        let studio_down =
            average_rgb(&rig.read_rgba(None, studio_light, ReadTarget::IrradianceFace(3)));
        assert!(
            luminance(studio_up) > luminance(studio_down) * 1.3,
            "expected studio +Y ({studio_up:?}) brighter than -Y ({studio_down:?})"
        );
    }

    #[test]
    fn unorm8_fallback_validates_and_bakes_cleanly() {
        let mut rig = TestRig::new(false);
        let lut = rig.read_rgba(
            Some(Sky::new(SkyKind::Day)),
            SkyKind::Day.light(),
            ReadTarget::BrdfLut,
        );
        assert_eq!(lut.len(), (BRDF_SIZE * BRDF_SIZE) as usize);
        for p in &lut {
            assert!(p[0] >= 0.0 && p[0] <= 1.0 && p[1] >= 0.0 && p[1] <= 1.0);
            assert!(p[0] + p[1] <= 1.05);
        }
        let day_up = average_rgb(&rig.read_rgba(
            Some(Sky::new(SkyKind::Day)),
            SkyKind::Day.light(),
            ReadTarget::IrradianceFace(2),
        ));
        let day_down = average_rgb(&rig.read_rgba(
            Some(Sky::new(SkyKind::Day)),
            SkyKind::Day.light(),
            ReadTarget::IrradianceFace(3),
        ));
        assert!(luminance(day_up) > luminance(day_down));
        assert!(day_up[2] > day_down[2]);
    }

    #[test]
    fn physical_sky_specular_ibl_captures_crisp_sun_lobe_and_hdr_scaling() {
        let day_sky = Some(Sky::new(SkyKind::Day));
        let mut overhead_light = SkyKind::Day.light();
        overhead_light.toward = Vec3::Y;

        // Standard Fold intensity (1.0) keeps exact base disc radiance (5.0).
        let packed_base = pack_sky(day_sky, overhead_light);
        assert!((packed_base[23] - 5.0).abs() < 1e-5);

        let mut hdr_light = overhead_light;
        hdr_light.intensity = 2.4;
        let packed_hdr = pack_sky(day_sky, hdr_light);
        assert!(
            packed_hdr[23] > packed_base[23] * 1.5,
            "HDR intensity should boost sun disc lobe: base={}, hdr={}",
            packed_base[23],
            packed_hdr[23]
        );

        let mut rig = TestRig::new(true);
        let mip0 = rig.read_rgba(
            day_sky,
            overhead_light,
            ReadTarget::PrefilteredFace { face: 2, mip: 0 },
        );
        let center_idx = ((PREFILTER_SIZE / 2) * PREFILTER_SIZE + (PREFILTER_SIZE / 2)) as usize;
        let center_luma = luminance([
            mip0[center_idx][0],
            mip0[center_idx][1],
            mip0[center_idx][2],
        ]);
        let corner_luma = luminance([mip0[0][0], mip0[0][1], mip0[0][2]]);
        assert!(
            center_luma > corner_luma * 4.0 && center_luma > 2.5,
            "mip 0 should capture a crisp physical sun lobe at zenith (center={center_luma:.3}, corner={corner_luma:.3})"
        );

        let mip4_avg = average_rgb(&rig.read_rgba(
            day_sky,
            overhead_light,
            ReadTarget::PrefilteredFace {
                face: 2,
                mip: SPECULAR_MIPS - 1,
            },
        ));
        assert!(
            center_luma > luminance(mip4_avg) * 2.0,
            "mip 0 sun peak ({center_luma:.3}) must exceed rough mip 4 average ({:.3})",
            luminance(mip4_avg)
        );

        let hdr_mip0 = rig.read_rgba(
            day_sky,
            hdr_light,
            ReadTarget::PrefilteredFace { face: 2, mip: 0 },
        );
        let hdr_center_luma = luminance([
            hdr_mip0[center_idx][0],
            hdr_mip0[center_idx][1],
            hdr_mip0[center_idx][2],
        ]);
        assert!(
            hdr_center_luma > center_luma * 1.4,
            "HDR sun lobe ({hdr_center_luma:.3}) should be brighter than baseline ({center_luma:.3})"
        );
    }
}
