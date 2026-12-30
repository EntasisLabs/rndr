//! World-space deferred PBR decals and CRPG tactical ground indicators.
//!
//! Provides GPU-free decal data types ([`DecalKind`], [`WorldDecal`]) and pure CPU
//! projection/uniform-packing helpers ([`decal_local_coords`], [`pack_decals_uniform`])
//! unconditionally.
//! When the `viewport` feature is enabled, [`DecalPass`] executes a single
//! fullscreen-triangle fragment pass (`decals.wgsl`, no compute shaders or storage
//! textures) reading the opaque `Rgba16Float` HDR scene target and resolved
//! `Depth32Float` buffer and compositing up to [`MAX_WORLD_DECALS`] oriented
//! bounding-box decals into an owned `Rgba16Float` HDR target.

use std::cmp::Reverse;

use glam::{Mat4, Quat, Vec3};
use rndr_core::Color;
use serde::{Deserialize, Serialize};

#[cfg(feature = "viewport")]
use rndr_render::wgpu;

#[cfg(feature = "viewport")]
use crate::scene::Scene3d;
#[cfg(feature = "viewport")]
use crate::viewport::{bytes, linear};

/// Maximum number of active world-space decals evaluated in a single GPU pass.
pub const MAX_WORLD_DECALS: usize = 64;

/// Number of `f32` scalars packed per GPU decal (`6 × vec4<f32>` = 96 bytes):
/// - `0..16`: `inv_model: mat4x4<f32>` (world-to-decal-local matrix mapping OBB to `[-1, 1]^3`)
/// - `16..20`: `color_opacity: vec4<f32>` (`rgb` = linear albedo/ring tint, `a` = opacity `[0, 1]`)
/// - `20..24`: `params: vec4<f32>` (`x` = `kind_id`, `y` = `edge_softness`, `z` = `ring_width_or_roughness`, `w` = `phase_or_seed`)
pub const DECAL_GPU_FLOATS: usize = 24;

/// Number of `f32` scalars in the uniform header (`7 × vec4<f32>` = 112 bytes):
/// - `0..16`: `inv_view_proj: mat4x4<f32>`
/// - `16..20`: `eye_time: vec4<f32>` (`xyz` = camera eye, `w` = animation time)
/// - `20..24`: `sun_dir_count: vec4<f32>` (`xyz` = unit sun direction, `w` = active decal count)
/// - `24..28`: `sun_color_ambient: vec4<f32>` (`rgb` = linear sun color × intensity, `a` = ambient)
pub const DECAL_HEADER_FLOATS: usize = 28;

/// Total `f32` count of `DecalsUniform` in `decals.wgsl` (`1564` floats = `6256` bytes).
pub const DECALS_UNIFORM_FLOATS: usize = DECAL_HEADER_FLOATS + MAX_WORLD_DECALS * DECAL_GPU_FLOATS;

const _: () = assert!((DECAL_HEADER_FLOATS * std::mem::size_of::<f32>()).is_multiple_of(16));
const _: () = assert!((DECAL_GPU_FLOATS * std::mem::size_of::<f32>()).is_multiple_of(16));
const _: () = assert!((DECALS_UNIFORM_FLOATS * std::mem::size_of::<f32>()).is_multiple_of(16));

/// Output HDR texture format for [`DecalPass`].
#[cfg(feature = "viewport")]
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Uniform buffer byte size matching `DecalsUniform` in `decals.wgsl`.
#[cfg(feature = "viewport")]
const DECALS_UNIFORM_BYTES: u64 = (DECALS_UNIFORM_FLOATS * std::mem::size_of::<f32>()) as u64;

/// Minimum opacity threshold below which a [`WorldDecal`] is skipped as inactive.
const MIN_ACTIVE_OPACITY: f32 = 0.002;

/// Minimum positive OBB half-extent along any local axis.
const MIN_HALF_EXTENT: f32 = 1e-4;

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

/// Decode an authored sRGB [`Color`] into linear RGB (matching `viewport::linear`).
fn srgb_to_linear_rgb(color: Color) -> [f32; 3] {
    let decode = |c: f32| {
        let c = sanitize_clamped(c, 0.0, 0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [decode(color.r), decode(color.g), decode(color.b)]
}

/// Procedural surface or tactical ground-indicator pattern projected by a [`WorldDecal`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecalKind {
    /// Organic earthy brown-ochre mud or soil patch with speckled FBM edges.
    #[default]
    Dirt,
    /// Velvety emerald-olive moss creep with organic irregular colony lobes.
    Moss,
    /// Scuffed stone or wood traffic wear with directional dusty abrasion streaks.
    Wear,
    /// Voronoi fracture cracks and weathered dark masonry crevices.
    CrackedStone,
    /// Glossy damp rainwater or seawater puddle darkening the ground with sky/sun specular glints.
    Puddle,
    /// Crisp CRPG character ground selection ring with outer contrast halo and `+Z` facing notch.
    SelectionRing,
    /// Crisp CRPG click-to-move waypoint ring with animated inner pip and four cardinal ticks.
    MoveMarker,
    /// Readable CRPG area-of-effect or interaction boundary with translucent fill and dashed ring.
    AreaIndicator,
}

impl DecalKind {
    /// Numeric shader identifier matching `KIND_*` constants in `decals.wgsl`.
    pub fn as_u32(self) -> u32 {
        match self {
            Self::Dirt => 0,
            Self::Moss => 1,
            Self::Wear => 2,
            Self::CrackedStone => 3,
            Self::Puddle => 4,
            Self::SelectionRing => 5,
            Self::MoveMarker => 6,
            Self::AreaIndicator => 7,
        }
    }
}

/// An oriented world-space deferred decal projected onto scene geometry inside its OBB.
///
/// The decal volume is an oriented bounding box centered at [`Self::position`],
/// oriented by [`Self::rotation`] (identity projects downward onto the XZ ground
/// plane along local `-Y`), with half-sizes [`Self::half_extents`] in world units.
/// Higher [`Self::priority`] values composite on top of lower-priority decals.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldDecal {
    /// World-space center of the projection oriented bounding box.
    pub position: Vec3,
    /// Orientation of the projection box; identity projects downward onto XZ ground.
    pub rotation: Quat,
    /// Half-sizes `(hx, hy, hz)` of the projection box in world units.
    pub half_extents: Vec3,
    /// Procedural weathering or CRPG tactical indicator style.
    pub kind: DecalKind,
    /// Authored sRGB albedo or tactical ring tint colour.
    #[serde(with = "crate::document::color")]
    pub color: Color,
    /// Master opacity in `0.0..=1.0` (`<= 0.002` disables the decal).
    pub opacity: f32,
    /// Edge transition softness in `0.02..=1.0`.
    pub edge_softness: f32,
    /// Normalized ring thickness (`0.02..=0.45`) for tactical rings, or roughness/wetness control for environmental decals.
    pub ring_width: f32,
    /// Animation pulse phase offset or deterministic procedural noise seed.
    pub phase: f32,
    /// Draw-order priority; higher values blend on top when decals overlap.
    pub priority: i32,
}

impl Default for WorldDecal {
    fn default() -> Self {
        Self::dirt(Vec3::ZERO, Vec3::new(1.5, 1.0, 1.5))
    }
}

impl WorldDecal {
    /// Creates an earthy mud/soil [`DecalKind::Dirt`] patch centered at `position`.
    pub fn dirt(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents,
            kind: DecalKind::Dirt,
            color: Color::rgb(0.32, 0.24, 0.16), // design-lint: default 3D dirt decal soil albedo
            opacity: 0.78,
            edge_softness: 0.35,
            ring_width: 0.75,
            phase: 0.0,
            priority: 0,
        }
    }

    /// Creates a velvety [`DecalKind::Moss`] colony patch centered at `position`.
    pub fn moss(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents,
            kind: DecalKind::Moss,
            color: Color::rgb(0.20, 0.34, 0.14), // design-lint: default 3D moss decal foliage albedo
            opacity: 0.82,
            edge_softness: 0.30,
            ring_width: 0.80,
            phase: 0.0,
            priority: 5,
        }
    }

    /// Creates a directional scuffed [`DecalKind::Wear`] abrasion patch centered at `position`.
    pub fn wear(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents,
            kind: DecalKind::Wear,
            color: Color::rgb(0.62, 0.58, 0.51), // design-lint: default 3D traffic wear dust albedo
            opacity: 0.58,
            edge_softness: 0.40,
            ring_width: 0.70,
            phase: 0.0,
            priority: 2,
        }
    }

    /// Creates a weathered Voronoi [`DecalKind::CrackedStone`] fracture patch centered at `position`.
    pub fn cracked_stone(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents,
            kind: DecalKind::CrackedStone,
            color: Color::rgb(0.14, 0.13, 0.12), // design-lint: default 3D cracked stone crevice tint
            opacity: 0.85,
            edge_softness: 0.25,
            ring_width: 0.85,
            phase: 0.0,
            priority: 3,
        }
    }

    /// Creates a glossy rainwater [`DecalKind::Puddle`] decal centered at `position`.
    pub fn puddle(position: Vec3, half_extents: Vec3) -> Self {
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents,
            kind: DecalKind::Puddle,
            color: Color::rgb(0.38, 0.48, 0.56), // design-lint: default 3D puddle reflection sky tint
            opacity: 0.88,
            edge_softness: 0.32,
            ring_width: 0.08,
            phase: 0.0,
            priority: 10,
        }
    }

    /// Creates a crisp CRPG [`DecalKind::SelectionRing`] projected onto sloped ground at `position`.
    ///
    /// Uses a generous vertical projection height (`1.8` world units) so the ring conforms
    /// cleanly across uneven terrain, steps, and cobblestones without vertical clipping.
    pub fn selection_ring(position: Vec3, radius: f32, color: Color) -> Self {
        let r = if radius.is_finite() {
            radius.max(0.05)
        } else {
            0.75
        };
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(r, 1.8, r),
            kind: DecalKind::SelectionRing,
            color,
            opacity: 0.96,
            edge_softness: 0.08,
            ring_width: 0.10,
            phase: 0.0,
            priority: 100,
        }
    }

    /// Creates an animated CRPG click-to-move [`DecalKind::MoveMarker`] at `position`.
    pub fn move_marker(position: Vec3, radius: f32, color: Color) -> Self {
        let r = if radius.is_finite() {
            radius.max(0.05)
        } else {
            0.65
        };
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(r, 1.8, r),
            kind: DecalKind::MoveMarker,
            color,
            opacity: 0.95,
            edge_softness: 0.08,
            ring_width: 0.09,
            phase: 0.0,
            priority: 110,
        }
    }

    /// Creates a translucent CRPG spell or aura [`DecalKind::AreaIndicator`] at `position`.
    pub fn area_indicator(position: Vec3, radius: f32, color: Color) -> Self {
        let r = if radius.is_finite() {
            radius.max(0.05)
        } else {
            2.5
        };
        Self {
            position,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(r, 2.2, r),
            kind: DecalKind::AreaIndicator,
            color,
            opacity: 0.90,
            edge_softness: 0.10,
            ring_width: 0.07,
            phase: 0.0,
            priority: 90,
        }
    }

    /// Returns a copy with an updated tint colour.
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Returns a copy with an updated OBB orientation.
    pub fn with_rotation(mut self, rotation: Quat) -> Self {
        self.rotation = rotation;
        self
    }

    /// Returns a copy with an updated opacity.
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Returns a copy with an updated draw-order priority.
    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Returns a copy with an updated animation phase or procedural noise seed.
    pub fn with_phase(mut self, phase: f32) -> Self {
        self.phase = phase;
        self
    }

    /// Returns a copy with an updated edge softness.
    pub fn with_edge_softness(mut self, edge_softness: f32) -> Self {
        self.edge_softness = edge_softness;
        self
    }

    /// Returns a copy with an updated ring thickness or roughness/wetness control.
    pub fn with_ring_width(mut self, ring_width: f32) -> Self {
        self.ring_width = ring_width;
        self
    }

    /// Computes the world-to-decal-local matrix mapping the OBB to `[-1, 1]^3`.
    ///
    /// Returns `None` if position, orientation, or extents are non-finite or degenerate.
    pub fn inverse_model(&self) -> Option<Mat4> {
        if !self.position.is_finite()
            || !self.half_extents.is_finite()
            || !self.rotation.is_finite()
        {
            return None;
        }
        if self.half_extents.x <= MIN_HALF_EXTENT
            || self.half_extents.y <= MIN_HALF_EXTENT
            || self.half_extents.z <= MIN_HALF_EXTENT
        {
            return None;
        }
        if self.rotation.length_squared() <= 1e-8 {
            return None;
        }

        let rot = self.rotation.normalize();
        let inv_scale = Vec3::new(
            1.0 / self.half_extents.x,
            1.0 / self.half_extents.y,
            1.0 / self.half_extents.z,
        );
        let inv = Mat4::from_scale(inv_scale)
            * Mat4::from_quat(rot.conjugate())
            * Mat4::from_translation(-self.position);
        inv.is_finite().then_some(inv)
    }

    /// Returns `true` when this decal has visible opacity (`> 0.002`) and a valid projection box.
    pub fn is_active(&self) -> bool {
        self.opacity.is_finite()
            && self.opacity > MIN_ACTIVE_OPACITY
            && self.inverse_model().is_some()
    }
}

/// Projects a world-space point into a [`WorldDecal`]'s local `[-1, 1]^3` coordinates.
///
/// Returns `Some(local)` if `world` is finite and lies inside the decal's oriented
/// bounding box, or `None` if outside or if the decal transform is degenerate.
pub fn decal_local_coords(decal: &WorldDecal, world: Vec3) -> Option<Vec3> {
    if !world.is_finite() {
        return None;
    }
    let inv = decal.inverse_model()?;
    let local = inv.transform_point3(world);
    if local.is_finite() && local.x.abs() <= 1.0 && local.y.abs() <= 1.0 && local.z.abs() <= 1.0 {
        Some(local)
    } else {
        None
    }
}

/// Packs frame uniforms and up to [`MAX_WORLD_DECALS`] active decals into the exact
/// [`DECALS_UNIFORM_FLOATS`] `f32` layout expected by `decals.wgsl`.
///
/// Inactive or degenerate decals are filtered out. When more than [`MAX_WORLD_DECALS`]
/// active decals are supplied, the highest-priority decals (breaking ties by nearest
/// distance to `eye`) are retained. Retained decals are sorted by `(priority, index)`
/// ascending so higher-priority decals composite on top during fragment evaluation.
pub fn pack_decals_uniform(
    decals: &[WorldDecal],
    inv_view_proj: Mat4,
    eye: Vec3,
    sun_dir: Vec3,
    sun_color: Vec3,
    ambient: f32,
    time: f32,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; DECALS_UNIFORM_FLOATS];

    let safe_eye = Vec3::new(
        sanitize_finite(eye.x, 0.0),
        sanitize_finite(eye.y, 0.0),
        sanitize_finite(eye.z, 0.0),
    );

    struct Candidate<'a> {
        index: usize,
        decal: &'a WorldDecal,
        inv_model: Mat4,
        dist_sq: f32,
    }

    let mut active: Vec<Candidate<'_>> = decals
        .iter()
        .enumerate()
        .filter_map(|(index, decal)| {
            if !decal.opacity.is_finite() || decal.opacity <= MIN_ACTIVE_OPACITY {
                return None;
            }
            let inv_model = decal.inverse_model()?;
            let dist_sq = decal.position.distance_squared(safe_eye);
            let dist_sq = if dist_sq.is_finite() {
                dist_sq
            } else {
                f32::MAX
            };
            Some(Candidate {
                index,
                decal,
                inv_model,
                dist_sq,
            })
        })
        .collect();

    // When over the GPU cap, keep the highest-priority decals, preferring nearest to `eye`.
    if active.len() > MAX_WORLD_DECALS {
        active.sort_by(|a, b| {
            Reverse(a.decal.priority)
                .cmp(&Reverse(b.decal.priority))
                .then_with(|| a.dist_sq.total_cmp(&b.dist_sq))
                .then_with(|| a.index.cmp(&b.index))
        });
        active.truncate(MAX_WORLD_DECALS);
    }

    // Sort retained decals ascending by `(priority, index)` so higher priority draws on top.
    active.sort_by_key(|c| (c.decal.priority, c.index));

    // Header 0..16: inv_view_proj.
    let inv_vp_cols = if inv_view_proj.is_finite() {
        inv_view_proj.to_cols_array()
    } else {
        Mat4::IDENTITY.to_cols_array()
    };
    out[0..16].copy_from_slice(&inv_vp_cols);

    // Header 16..20: eye_time.
    out[16] = safe_eye.x;
    out[17] = safe_eye.y;
    out[18] = safe_eye.z;
    out[19] = sanitize_finite(time, 0.0);

    // Header 20..24: sun_dir_count.
    let safe_sun_dir = if sun_dir.is_finite() {
        sun_dir.normalize_or_zero()
    } else {
        Vec3::ZERO
    };
    out[20] = safe_sun_dir.x;
    out[21] = safe_sun_dir.y;
    out[22] = safe_sun_dir.z;
    out[23] = active.len() as f32;

    // Header 24..28: sun_color_ambient.
    out[24] = sanitize_clamped(sun_color.x, 0.0, 0.0, 100.0);
    out[25] = sanitize_clamped(sun_color.y, 0.0, 0.0, 100.0);
    out[26] = sanitize_clamped(sun_color.z, 0.0, 0.0, 100.0);
    out[27] = sanitize_clamped(ambient, 0.25, 0.0, 4.0);

    // Decal items 28..DECALS_UNIFORM_FLOATS.
    for (slot, cand) in active.iter().enumerate() {
        let base = DECAL_HEADER_FLOATS + slot * DECAL_GPU_FLOATS;
        out[base..base + 16].copy_from_slice(&cand.inv_model.to_cols_array());

        let rgb = srgb_to_linear_rgb(cand.decal.color);
        out[base + 16] = rgb[0];
        out[base + 17] = rgb[1];
        out[base + 18] = rgb[2];
        out[base + 19] = sanitize_clamped(cand.decal.opacity, 0.0, 0.0, 1.0);

        out[base + 20] = cand.decal.kind.as_u32() as f32;
        out[base + 21] = sanitize_clamped(cand.decal.edge_softness, 0.20, 0.02, 1.0);
        out[base + 22] = sanitize_clamped(cand.decal.ring_width, 0.12, 0.02, 1.0);
        out[base + 23] = sanitize_finite(cand.decal.phase, 0.0);
    }

    out
}

/// Per-frame camera, lighting, and animation parameters for [`DecalPass`].
#[cfg(feature = "viewport")]
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) struct DecalFrameParams {
    /// Inverse of the camera `projection * view` matrix (NDC clip space -> world space).
    pub inv_view_proj: Mat4,
    /// Camera eye position in world space.
    pub eye: Vec3,
    /// Normalized direction pointing toward the key directional sun light.
    pub sun_dir: Vec3,
    /// Linear HDR directional sun radiance (`color * intensity`).
    pub sun_color: Vec3,
    /// Scene ambient light factor.
    pub ambient: f32,
    /// Animation clock in seconds driving subtle ring pulses and puddle ripples.
    pub time: f32,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl DecalFrameParams {
    /// Builds [`DecalFrameParams`] from a [`Scene3d`], viewport aspect ratio, and animation clock.
    ///
    /// Uses `scene.camera.view_projection(aspect).inverse()`, supporting both perspective
    /// and orthographic [`OrbitCamera`](crate::scene::OrbitCamera) projections seamlessly.
    pub(crate) fn from_scene(scene: &Scene3d, aspect: f32, time: f32) -> Self {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        let inv_view_proj = scene.camera.view_projection(aspect).inverse();
        let eye = scene.camera.eye();
        let sun_dir = scene.light.toward.normalize_or_zero();
        let intensity = if scene.light.intensity.is_finite() {
            scene.light.intensity.max(0.0)
        } else {
            0.0
        };
        let sun_color = linear(scene.light.color).truncate() * intensity;
        let ambient = if scene.light.ambient.is_finite() {
            scene.light.ambient.max(0.0)
        } else {
            0.25
        };
        let time = sanitize_finite(time, 0.0);
        Self {
            inv_view_proj,
            eye,
            sun_dir,
            sun_color,
            ambient,
            time,
        }
    }
}

#[cfg(feature = "viewport")]
struct DecalTarget {
    size: [u32; 2],
    #[cfg_attr(not(test), expect(dead_code, reason = "texture kept alive for view"))]
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// Fullscreen-triangle `Rgba16Float` deferred PBR decal and CRPG ground-ring pass.
///
/// Reads the opaque HDR scene target and resolved `Depth32Float` buffer, projects
/// active [`WorldDecal`] volumes onto world surfaces via `inv_view_proj`, and writes
/// the composited HDR scene into an owned `Rgba16Float` output texture.
#[cfg(feature = "viewport")]
#[allow(dead_code)]
pub(crate) struct DecalPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    linear_sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    target: Option<DecalTarget>,
}

#[cfg(feature = "viewport")]
#[allow(dead_code)]
impl DecalPass {
    /// Creates the deferred decal render pipeline, uniform buffer, and linear sampler.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-decals"),
            source: wgpu::ShaderSource::Wgsl(include_str!("decals.wgsl").into()),
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-decals"),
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
            label: Some("motion-decals"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-decals"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("decal_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("decal_fs"),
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
            label: Some("motion-decals-linear-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-decals-params"),
            size: DECALS_UNIFORM_BYTES,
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

    /// Releases the resolution-dependent output texture on resize or pass disable.
    pub(crate) fn forget(&mut self) {
        self.target = None;
    }

    /// Returns the last rendered `Rgba16Float` decal-composited texture view, if allocated.
    pub(crate) fn view(&self) -> Option<&wgpu::TextureView> {
        self.target.as_ref().map(|t| &t.view)
    }

    /// Renders deferred decals over `source_hdr` into an owned `Rgba16Float` target.
    ///
    /// Reallocates the target automatically when `(width, height)` changes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        source_hdr: &wgpu::TextureView,
        depth_1x: &wgpu::TextureView,
        decals: &[WorldDecal],
        params: &DecalFrameParams,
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

            let (texture, view) = create_decal_texture(device, alloc_size, usage);
            self.target = Some(DecalTarget {
                size: alloc_size,
                texture,
                view,
            });
        }

        let target = self.target.as_ref().expect("decal target allocated");
        let uniform_data = pack_decals_uniform(
            decals,
            params.inv_view_proj,
            params.eye,
            params.sun_dir,
            params.sun_color,
            params.ambient,
            params.time,
        );
        queue.write_buffer(&self.uniform, 0, &bytes(&uniform_data));

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-decals"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source_hdr),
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
                label: Some("motion-decals"),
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

        &self.target.as_ref().expect("decal target allocated").view
    }
}

#[cfg(feature = "viewport")]
fn create_decal_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-decals"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decal_kind_ids_match_shader_constants() {
        let kinds = [
            (DecalKind::Dirt, 0),
            (DecalKind::Moss, 1),
            (DecalKind::Wear, 2),
            (DecalKind::CrackedStone, 3),
            (DecalKind::Puddle, 4),
            (DecalKind::SelectionRing, 5),
            (DecalKind::MoveMarker, 6),
            (DecalKind::AreaIndicator, 7),
        ];
        for (kind, expected) in kinds {
            assert_eq!(kind.as_u32(), expected);
        }
    }

    #[test]
    fn decal_local_coords_handles_rotated_scaled_obb() {
        let yaw = std::f32::consts::FRAC_PI_4;
        let center = Vec3::new(3.0, 1.0, -2.0);
        let half = Vec3::new(2.0, 0.5, 4.0);
        let rot = Quat::from_rotation_y(yaw);
        let decal = WorldDecal::dirt(center, half).with_rotation(rot);

        // Center maps to exact origin in local OBB space.
        let local_center = decal_local_coords(&decal, center).expect("center is inside OBB");
        assert!(local_center.length() < 1e-5);

        // Known rotated interior point: local (0.5, -0.5, 0.75).
        let expected_local = Vec3::new(0.5, -0.5, 0.75);
        let world_in = center + rot * (expected_local * half);
        let got = decal_local_coords(&decal, world_in).expect("rotated interior point accepted");
        assert!(
            (got - expected_local).length() < 1e-4,
            "expected {expected_local:?}, got {got:?}"
        );

        // Point just outside along rotated local +Z (local z = 1.05).
        let world_out_z = center + rot * (Vec3::new(0.0, 0.0, 1.05) * half);
        assert!(decal_local_coords(&decal, world_out_z).is_none());

        // Point outside vertically (local y = 1.2).
        let world_out_y = center + Vec3::new(0.0, 0.6, 0.0);
        assert!(decal_local_coords(&decal, world_out_y).is_none());

        // Non-finite world point or degenerate decal returns None.
        assert!(decal_local_coords(&decal, Vec3::NAN).is_none());
        let degenerate = WorldDecal::dirt(center, Vec3::new(0.0, 1.0, 1.0));
        assert!(!degenerate.is_active());
        assert!(decal_local_coords(&degenerate, center).is_none());
    }

    #[test]
    fn pack_decals_uniform_sorts_filters_and_caps() {
        let inactive_zero_opacity = WorldDecal::dirt(Vec3::ZERO, Vec3::ONE).with_opacity(0.001);
        let degenerate_extents = WorldDecal::moss(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0));
        let degenerate_quat = WorldDecal::wear(Vec3::ZERO, Vec3::ONE)
            .with_rotation(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0));
        let low = WorldDecal::dirt(Vec3::new(1.0, 0.0, 0.0), Vec3::ONE)
            .with_priority(1)
            .with_phase(11.0);
        let mid_first = WorldDecal::moss(Vec3::new(2.0, 0.0, 0.0), Vec3::ONE)
            .with_priority(10)
            .with_phase(21.0);
        let mid_second = WorldDecal::puddle(Vec3::new(3.0, 0.0, 0.0), Vec3::ONE)
            .with_priority(10)
            .with_phase(22.0);
        let high = WorldDecal::selection_ring(Vec3::ZERO, 1.0, Color::rgb(0.2, 0.9, 0.3))
            .with_priority(100)
            .with_phase(31.0);

        let list = [
            high,
            inactive_zero_opacity,
            mid_first,
            degenerate_extents,
            low,
            degenerate_quat,
            mid_second,
        ];
        let packed = pack_decals_uniform(
            &list,
            Mat4::IDENTITY,
            Vec3::new(0.0, 5.0, 5.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.5, 1.4, 1.2),
            0.3,
            2.5,
        );
        assert_eq!(packed.len(), DECALS_UNIFORM_FLOATS);
        assert_eq!(packed[19], 2.5);
        assert_eq!(packed[23] as usize, 4);
        assert!((packed[27] - 0.3).abs() < 1e-6);

        // Verify ascending (priority, index) order: low (11), mid_first (21), mid_second (22), high (31).
        let slot_phase = |slot: usize| packed[DECAL_HEADER_FLOATS + slot * DECAL_GPU_FLOATS + 23];
        let slot_kind =
            |slot: usize| packed[DECAL_HEADER_FLOATS + slot * DECAL_GPU_FLOATS + 20] as u32;
        assert_eq!(slot_phase(0), 11.0);
        assert_eq!(slot_kind(0), DecalKind::Dirt.as_u32());
        assert_eq!(slot_phase(1), 21.0);
        assert_eq!(slot_kind(1), DecalKind::Moss.as_u32());
        assert_eq!(slot_phase(2), 22.0);
        assert_eq!(slot_kind(2), DecalKind::Puddle.as_u32());
        assert_eq!(slot_phase(3), 31.0);
        assert_eq!(slot_kind(3), DecalKind::SelectionRing.as_u32());

        // Exceeding MAX_WORLD_DECALS retains highest priority and nearest to `eye`,
        // then orders retained decals ascending by priority so top priority draws last.
        let eye = Vec3::ZERO;
        let mut crowd = Vec::new();
        // 70 low-priority decals at distances 1..=70.
        for i in 1..=70_u32 {
            crowd.push(
                WorldDecal::dirt(Vec3::new(i as f32, 0.0, 0.0), Vec3::ONE)
                    .with_priority(0)
                    .with_phase(i as f32),
            );
        }
        // 4 high-priority decals placed far away (dist = 500) must still be kept!
        for i in 0..4_u32 {
            crowd.push(
                WorldDecal::selection_ring(
                    Vec3::new(500.0 + i as f32, 0.0, 0.0),
                    1.0,
                    Color::rgb(0.1, 0.8, 1.0),
                )
                .with_priority(50)
                .with_phase(1000.0 + i as f32),
            );
        }
        let capped =
            pack_decals_uniform(&crowd, Mat4::IDENTITY, eye, Vec3::Y, Vec3::ONE, 0.25, 0.0);
        assert_eq!(capped[23] as usize, MAX_WORLD_DECALS);

        // First 60 slots must be the 60 nearest priority-0 decals (phases 1..=60).
        for slot in 0..60 {
            let ph = capped[DECAL_HEADER_FLOATS + slot * DECAL_GPU_FLOATS + 23];
            assert_eq!(ph, (slot + 1) as f32);
        }
        // Final 4 slots must be the 4 priority-50 decals so they composite ON TOP.
        for i in 0..4 {
            let ph = capped[DECAL_HEADER_FLOATS + (60 + i) * DECAL_GPU_FLOATS + 23];
            assert_eq!(ph, 1000.0 + i as f32);
        }
    }

    #[test]
    fn world_decal_serde_round_trip() {
        let original =
            WorldDecal::selection_ring(Vec3::new(4.5, 0.25, -3.0), 1.2, Color::rgb(0.2, 0.9, 0.4))
                .with_rotation(Quat::from_rotation_y(0.75))
                .with_phase(1.5);
        assert!(original.half_extents.y >= 1.5);

        let json = serde_json::to_string(&original).expect("serialize WorldDecal");
        let restored: WorldDecal = serde_json::from_str(&json).expect("deserialize WorldDecal");
        assert_eq!(restored, original);
    }

    #[cfg(feature = "viewport")]
    #[test]
    fn gpu_decal_pass_renders_selection_ring_dirt_and_preserves_sky() {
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
                label: Some("decal-test-readback"),
                size: u64::from(padded * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("decal-test-readback"),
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

        // Renders a sloped stone/sand slab `y = 0.20 * x` covering `x, z in [-5, 5]`
        // against a distinct sky clear colour so top rows contain `depth = 1.0` sky pixels.
        fn make_sloped_ground(
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            size: [u32; 2],
            view_proj: Mat4,
            ground_rgb: [f32; 3],
            sky_rgb: [f32; 3],
        ) -> (wgpu::TextureView, wgpu::TextureView) {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("decal-test-ground"),
                source: wgpu::ShaderSource::Wgsl(
                    r#"
struct GroundU {
    view_proj: mat4x4<f32>,
    ground_color: vec4<f32>,
}
@group(0) @binding(0) var<uniform> g: GroundU;

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pts = array<vec2<f32>, 6>(
        vec2<f32>(-5.5, -5.5),
        vec2<f32>( 5.5, -5.5),
        vec2<f32>( 5.5,  5.5),
        vec2<f32>(-5.5, -5.5),
        vec2<f32>( 5.5,  5.5),
        vec2<f32>(-5.5,  5.5),
    );
    let xz = pts[idx];
    let world = vec3<f32>(xz.x, 0.20 * xz.x, xz.y);
    return g.view_proj * vec4<f32>(world, 1.0);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    return g.ground_color;
}
"#
                    .into(),
                ),
            });

            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("decal-test-ground"),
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
                label: Some("decal-test-ground"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("decal-test-ground"),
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
            u_floats[16..20].copy_from_slice(&[ground_rgb[0], ground_rgb[1], ground_rgb[2], 1.0]);
            let u_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("decal-test-ground-u"),
                size: 80,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&u_buf, 0, &bytes(&u_floats));

            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("decal-test-ground"),
                layout: &bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: u_buf.as_entire_binding(),
                }],
            });

            let color_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("decal-test-hdr"),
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
                label: Some("decal-test-depth"),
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
                label: Some("decal-test-ground"),
            });
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("decal-test-ground"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: f64::from(sky_rgb[0]),
                                g: f64::from(sky_rgb[1]),
                                b: f64::from(sky_rgb[2]),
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
                (0.01..=0.99).contains(&u) && (0.01..=0.99).contains(&v),
                "projected point {world:?} outside viewport: uv=({u}, {v})"
            );
            let px = (u * width as f32).floor() as usize;
            let py = (v * height as f32).floor() as usize;
            (px.min(width as usize - 1), py.min(height as usize - 1))
        }

        struct CheckDecals(Arc<AtomicBool>);
        impl GpuEffect for CheckDecals {
            fn draw(&mut self, cx: &mut EffectContext<'_>) {
                let mut pass = DecalPass::new(cx.device);
                assert!(pass.view().is_none());

                let w = 96_u32;
                let h = 96_u32;
                let ground_rgb = [0.60_f32, 0.58, 0.54];
                let sky_rgb = [0.15_f32, 0.35, 0.72];

                let scene = Scene3d {
                    camera: OrbitCamera::looking(
                        Vec3::new(0.0, 5.5, 11.0),
                        Vec3::new(0.0, 0.8, 0.0),
                    ),
                    light: Light {
                        toward: Vec3::new(0.3, 0.85, 0.45).normalize(),
                        intensity: 1.6,
                        ambient: 0.30,
                        ..Light::default()
                    },
                    ..Scene3d::default()
                };

                let vp = scene.camera.view_projection(1.0);
                let params = DecalFrameParams::from_scene(&scene, 1.0, 0.0);
                let (source_hdr, depth_1x) =
                    make_sloped_ground(cx.device, cx.queue, [w, h], vp, ground_rgb, sky_rgb);

                // Place a vivid green SelectionRing centered at (-1.5, -0.30, 0.0)
                // and a dark earthy Dirt decal centered at (2.0, 0.40, 0.0).
                let ring_center = Vec3::new(-1.5, -0.30, 0.0);
                let ring_radius = 1.6;
                let ring = WorldDecal::selection_ring(
                    ring_center,
                    ring_radius,
                    Color::rgb(0.15, 0.95, 0.25),
                )
                .with_ring_width(0.14);

                let dirt_center = Vec3::new(2.0, 0.40, 0.0);
                let dirt = WorldDecal::dirt(dirt_center, Vec3::new(1.5, 1.5, 1.5))
                    .with_opacity(0.95)
                    .with_color(Color::rgb(0.22, 0.12, 0.06));

                let decals = [dirt, ring];

                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    w,
                    h,
                    &source_hdr,
                    &depth_1x,
                    &decals,
                    &params,
                );
                cx.queue.submit([enc.finish()]);
                assert!(pass.view().is_some());

                let pixels = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    w,
                    h,
                );
                for [r, g, b, a] in &pixels {
                    assert!(
                        r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite(),
                        "every decal output pixel must be finite"
                    );
                }

                // 1. Sky pixel at top row (`y = 0`, `depth = 1.0`) is completely untouched.
                let sky_px = pixels[(w as usize) / 2];
                assert!(
                    (sky_px[0] - sky_rgb[0]).abs() < 0.005
                        && (sky_px[1] - sky_rgb[1]).abs() < 0.005
                        && (sky_px[2] - sky_rgb[2]).abs() < 0.005,
                    "sky pixel must pass through untouched: got {sky_px:?}, expected {sky_rgb:?}"
                );

                // 2. SelectionRing band at `r_mid = 1.0 - 0.07 - 0.14 = 0.79` shows vivid green lift!
                let ring_pt = Vec3::new(
                    ring_center.x,
                    0.20 * ring_center.x,
                    ring_center.z + ring_radius * 0.79,
                );
                let (rx, ry) = project_px(vp, ring_pt, w, h);
                let ring_px = pixels[ry * w as usize + rx];
                assert!(
                    ring_px[1] > ground_rgb[1] + 0.18 && ring_px[1] > ring_px[0] * 2.0,
                    "SelectionRing perimeter must show crisp green ring band: got {ring_px:?}"
                );

                // 3. Dirt decal center darkens & warms the pale stone ground.
                let (dx, dy) = project_px(vp, dirt_center, w, h);
                let dirt_px = pixels[dy * w as usize + dx];
                let dirt_luma = dirt_px[0] + dirt_px[1] + dirt_px[2];
                let ground_luma = ground_rgb[0] + ground_rgb[1] + ground_rgb[2];
                assert!(
                    dirt_luma < ground_luma * 0.85,
                    "Dirt decal must visibly darken pale ground: dirt={dirt_px:?}, ground={ground_rgb:?}"
                );

                // 4. Bare ground outside both decal OBBs passes through untouched.
                let bare_pt = Vec3::new(0.0, 0.0, 3.8);
                let (bx, by) = project_px(vp, bare_pt, w, h);
                let bare_px = pixels[by * w as usize + bx];
                assert!(
                    (bare_px[0] - ground_rgb[0]).abs() < 0.005
                        && (bare_px[1] - ground_rgb[1]).abs() < 0.005
                        && (bare_px[2] - ground_rgb[2]).abs() < 0.005,
                    "bare ground outside decals must be untouched: got {bare_px:?}"
                );

                // 5. Orthographic OrbitCamera also reconstructs world position cleanly.
                let mut ortho_scene = scene.clone();
                ortho_scene.camera.ortho_height = Some(10.0);
                let ortho_vp = ortho_scene.camera.view_projection(1.0);
                let ortho_params = DecalFrameParams::from_scene(&ortho_scene, 1.0, 0.5);
                let (ortho_hdr, ortho_depth) = make_sloped_ground(
                    cx.device,
                    cx.queue,
                    [64, 64],
                    ortho_vp,
                    ground_rgb,
                    sky_rgb,
                );
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    64,
                    64,
                    &ortho_hdr,
                    &ortho_depth,
                    &decals,
                    &ortho_params,
                );
                cx.queue.submit([enc.finish()]);
                assert_eq!(pass.target.as_ref().unwrap().size, [64, 64]);

                let ortho_px = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    64,
                    64,
                );
                let (orx, ory) = project_px(ortho_vp, ring_pt, 64, 64);
                let ortho_ring = ortho_px[ory * 64 + orx];
                assert!(
                    ortho_ring[1] > ortho_ring[0] * 1.8 && ortho_ring[1] > ground_rgb[1] + 0.12,
                    "SelectionRing must render crisply under orthographic camera: got {ortho_ring:?}"
                );

                // 6. Exercise all 8 DecalKind branches + priority overlap (Moss, Wear, CrackedStone,
                //    Puddle, MoveMarker, AreaIndicator) and verify finite non-negative HDR output
                //    and higher-priority compositing on top.
                let all_kinds = [
                    WorldDecal::moss(Vec3::new(-3.0, -0.60, 2.0), Vec3::new(1.0, 1.2, 1.0)),
                    WorldDecal::wear(Vec3::new(-1.0, -0.20, 2.0), Vec3::new(1.0, 1.2, 1.0)),
                    WorldDecal::cracked_stone(Vec3::new(1.0, 0.20, 2.0), Vec3::new(1.0, 1.2, 1.0)),
                    WorldDecal::puddle(Vec3::new(3.0, 0.60, 2.0), Vec3::new(1.1, 1.2, 1.1)),
                    WorldDecal::move_marker(
                        Vec3::new(-2.0, -0.40, -2.0),
                        1.0,
                        Color::rgb(0.25, 0.85, 1.0),
                    ),
                    // Overlapping AreaIndicator (low priority) and SelectionRing (high priority).
                    WorldDecal::area_indicator(
                        Vec3::new(2.0, 0.40, -2.0),
                        1.4,
                        Color::rgb(0.20, 0.30, 0.95),
                    )
                    .with_priority(50),
                    WorldDecal::selection_ring(
                        Vec3::new(2.0, 0.40, -2.0),
                        1.4,
                        Color::rgb(0.95, 0.15, 0.15),
                    )
                    .with_ring_width(0.16)
                    .with_priority(200),
                ];
                let mut enc = cx.device.create_command_encoder(&Default::default());
                let _ = pass.render(
                    cx.device,
                    cx.queue,
                    &mut enc,
                    w,
                    h,
                    &source_hdr,
                    &depth_1x,
                    &all_kinds,
                    &params,
                );
                cx.queue.submit([enc.finish()]);
                let all_px = readback_rgba16f(
                    cx.device,
                    cx.queue,
                    &pass.target.as_ref().unwrap().texture,
                    w,
                    h,
                );
                for [r, g, b, a] in &all_px {
                    assert!(
                        r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite(),
                        "all 8 DecalKind branches must produce finite HDR output"
                    );
                    assert!(*r >= 0.0 && *g >= 0.0 && *b >= 0.0);
                }
                // High-priority red SelectionRing perimeter overrides blue AreaIndicator beneath.
                let overlap_ring_pt = Vec3::new(2.0, 0.40, -2.0 + 1.4 * 0.78);
                let (ox, oy) = project_px(vp, overlap_ring_pt, w, h);
                let overlap_px = all_px[oy * w as usize + ox];
                assert!(
                    overlap_px[0] > overlap_px[2] * 1.5,
                    "higher-priority red ring must composite over lower-priority blue AoE: {overlap_px:?}"
                );

                // 7. forget() releases the target cleanly.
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
        effects.insert(1, CheckDecals(Arc::clone(&validated)));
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
