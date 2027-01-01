//! Draws a [`Scene3d`] at an effect slot, on the window's own device.

mod sphere;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::{Mat4, Vec4};
use rndr_core::{Color, Rect};
use rndr_paint::Scene;
use rndr_render::{wgpu, EffectContext, GpuEffect, ScenePainter};

use crate::bloom::Bloom;
use crate::decals::{DecalFrameParams, DecalPass, WorldDecal};
use crate::document::Look;
use crate::fog::{FogFrameParams, FogPass, FOG_ANISOTROPY, SKY_MAX_DIST};
use crate::form::{Form, VERTEX_FLOATS};
use crate::gtao::Gtao;
use crate::ibl::Ibl;
use crate::lamps::{casters, Casts, LampMaps, Plan, Task};
use crate::lightmap::LightmapGpu;
use crate::lights::{choose_lights, pack_lights, LIGHTS_UNIFORM_FLOATS};
use crate::paint3d::PaintCanvas3d;
use crate::postfx::{PostFx, PostFxFrameParams};
use crate::probes::{choose_probes, pack_probes, PROBES_UNIFORM_FLOATS};
use crate::rndr_fold::{lamp_masks, Views, Visibility};
use crate::scene::{Cube, Face, Floor, Scene3d, Shape, TonemapMode, ViewMode};
use crate::shadow::{CascadeSet, CASCADE_COUNT, CSM_UNIFORM_FLOATS};
use crate::skin::{ResidentSkinStats, SkinView, Skins};
use crate::sky;
use crate::ssr::{Ssr, SsrParams};
use crate::taa::{
    apply_projection_jitter, halton_jitter_ndc, halton_jitter_pixels, TaaFrameParams, TaaPass,
};
use crate::terrain::TerrainGpu;
use crate::vegetation::{VegetationGpu, VegetationResidencyStats};
use crate::volumetric::{VolumetricFrameParams, VolumetricPass};
use crate::water::{WaterFrameParams, WaterPass};

pub(crate) const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Screen-space motion vector texture format (`curr_uv - prev_uv`).
const VELOCITY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// `VelocityFrame` uniform size: curr_jittered_vp(16) + curr_unjittered_vp(16)
/// + prev_unjittered_vp(16) + eye(4) = 52 floats.
const VELOCITY_FRAME_FLOATS: usize = 52;
/// `VelFaceIn` instance size: curr_place(16) + prev_place(16) + meta(4) = 36 floats.
const VELOCITY_FACE_FLOATS: usize = 36;
/// Clear sentinel written to uncovered velocity pixels (matches `NO_VELOCITY_SENTINEL` in `taa.wgsl`).
const VELOCITY_CLEAR_SENTINEL: f64 = 100.0;
/// Four columns, a normal with a [`Part`], a colour, a look, and PBR params.
const FACE_FLOATS: usize = 32;
/// Maximum texels per side of each shadow cascade map.
const SHADOW_SIZE: u32 = 2048;
/// `Frame` uniform size: view_proj(16) + view_z_row(4) + eye(4) + light(4) + light_color(4)
/// + CsmData(84) + render_cfg(4) + sky(36) + height_fog(12) + quality_cfg(4) = 172 floats.
const FRAME_FLOATS: usize = 32 + CSM_UNIFORM_FLOATS + 4 + sky::FLOATS + 12 + 4;
/// `Placed` uniform size: rect(4) + size(4) + post(4) = 12 floats.
const PLACED_FLOATS: usize = 12;
/// `PassView` uniform size: view_projection(16) + eye(4) = 20 floats.
pub(crate) const PASS_VIEW_FLOATS: usize = 20;

/// A scene the app changes and a [`Viewport`] draws.
pub type SharedScene = Arc<Mutex<Scene3d>>;

/// Draws a scene into its slot, over whatever is beneath.
///
/// Register it in [`GpuEffects`](rndr_render::GpuEffects) and put an
/// [`EffectSlot`](rndr_core::EffectSlot) with the same id where it should
/// show. It renders HDR physically based lighting with GPU-baked Sky IBL,
/// multi-light PBR (point/spot/area) with shadows, 4-cascade stabilized shadow maps,
/// horizon-based GTAO, screen-space reflections, exponential height fog &
/// volumetric light shafts, procedural/sculpted terrain & instanced foliage,
/// 3D PBR painted surfaces, Karis-averaged bloom, AgX filmic tone mapping,
/// and viewport inspection modes.
///
/// Give each viewport one slot. Two views of a scene are two viewports.
pub struct Viewport {
    scene: SharedScene,
    gpu: Option<Gpu>,
    canvases: HashMap<(usize, Face), Painted>,
    surfaces: HashMap<(usize, Face), UploadedSurface>,
}

/// A piece of a shape that has a canvas of its own. The numbers and the counts
/// match `spot` in `viewport.wgsl`, which makes the vertices.
#[derive(Clone, Copy)]
enum Part {
    /// A side of a cube.
    Square,
    /// A plane, seen from both sides.
    Sheet,
    /// The ends of a cylinder.
    Top,
    Bottom,
    /// Round a cylinder.
    Side,
    Ball,
    /// A face of a shape that someone made, which has vertices of its own.
    Made,
}

impl Part {
    fn of(shape: &Shape) -> Vec<(Face, Self)> {
        let own: &[_] = match shape {
            Shape::Cube => &[
                (Face::Front, Self::Square),
                (Face::Back, Self::Square),
                (Face::Right, Self::Square),
                (Face::Left, Self::Square),
                (Face::Top, Self::Square),
                (Face::Bottom, Self::Square),
            ],
            Shape::Sphere => &[(Face::Front, Self::Ball)],
            Shape::Cylinder => &[
                (Face::Front, Self::Side),
                (Face::Top, Self::Top),
                (Face::Bottom, Self::Bottom),
            ],
            Shape::Plane => &[(Face::Top, Self::Sheet)],
            Shape::Made(form) => {
                let faces = form.mesh().faces();
                return faces.map(|face| (face, Self::Made)).collect();
            }
            Shape::Bone => &[],
        };
        own.to_vec()
    }

    fn vertices(self) -> u32 {
        match self {
            Self::Square | Self::Sheet => 6,
            Self::Top | Self::Bottom => 128 * 3,
            Self::Side => 128 * 6,
            Self::Ball => sphere::COUNT,
            Self::Made => 0,
        }
    }

    /// What `FaceIn` in `viewport.wgsl` reads.
    fn instance(self, face: Face, cube: &Cube) -> impl Iterator<Item = f32> {
        let model = cube.model();
        let [right, up, out] = face.axes();
        let place = match self {
            Self::Square | Self::Sheet => {
                model * Mat4::from_cols(right.extend(0.0), up.extend(0.0), out.extend(0.0), Vec4::W)
            }
            _ => model,
        };
        let normals = model.inverse().transpose();
        let normal = normals.transform_vector3(out).normalize_or_zero();
        let normal = normal.extend(f32::from(self as u8)).to_array();
        let color = linear(cube.color).to_array();
        let pbr = [
            cube.look.metallic,
            cube.look.effective_roughness(),
            cube.look.clearcoat,
            0.0,
        ];
        place
            .to_cols_array()
            .into_iter()
            .chain(normal)
            .chain(color)
            .chain(look_of(cube.look))
            .chain(pbr)
    }

    /// What `VelFaceIn` in `velocity.wgsl` reads: current + previous transforms and part id.
    fn velocity_instance(
        self,
        face: Face,
        curr_model: Mat4,
        prev_model: Mat4,
    ) -> impl Iterator<Item = f32> {
        let [right, up, out] = face.axes();
        let face_frame =
            Mat4::from_cols(right.extend(0.0), up.extend(0.0), out.extend(0.0), Vec4::W);
        let place_of = |model: Mat4| match self {
            Self::Square | Self::Sheet => model * face_frame,
            _ => model,
        };
        let curr_place = place_of(curr_model);
        let prev_place = place_of(prev_model);
        let meta = [f32::from(self as u8), 0.0, 0.0, 0.0];
        curr_place
            .to_cols_array()
            .into_iter()
            .chain(prev_place.to_cols_array())
            .chain(meta)
    }
}

/// `FaceIn.look` in `viewport.wgsl`.
pub(crate) fn look_of(look: Look) -> [f32; 4] {
    let opacity = if is_clear(look) { look.opacity } else { 1.0 };
    [opacity, look.glow, look.shine, 0.0]
}

/// Whether something else shows through it.
pub(crate) fn is_clear(look: Look) -> bool {
    look.opacity < 0.995
}

/// Whether there is nothing left to see of it.
pub(crate) fn is_gone(look: Look) -> bool {
    look.opacity < 0.004
}

/// The shapes that someone made.
struct Made {
    faces: wgpu::RenderPipeline,
    clear_faces: wgpu::RenderPipeline,
    clear_faces_1x: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    thin_shadow: wgpu::RenderPipeline,
    gbuf: wgpu::RenderPipeline,
    loaded: Vec<(Arc<Form>, wgpu::Buffer)>,
}

impl Made {
    fn load(&mut self, cx: &EffectContext<'_>, scene: &Scene3d) {
        let forms = scene.cubes.iter().filter_map(|cube| match &cube.shape {
            Shape::Made(form) => Some(form),
            _ => None,
        });
        let used = |form: &Arc<Form>| forms.clone().any(|f| Arc::ptr_eq(f, form));
        self.loaded.retain(|(form, _)| used(form));
        for form in forms {
            if self.find(form).is_none() {
                let vertices = bytes(&form.mesh().floats());
                let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("motion-made"),
                    size: vertices.len() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                cx.queue.write_buffer(&buffer, 0, &vertices);
                self.loaded.push((Arc::clone(form), buffer));
            }
        }
    }

    fn find(&self, form: &Arc<Form>) -> Option<usize> {
        self.loaded
            .iter()
            .position(|(own, _)| Arc::ptr_eq(own, form))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FacePass {
    Depth,
    Material,
    Opaque,
}

/// A run of parts with the same draw and pass membership.
struct Drawn {
    lamps: u64,
    visible: Visibility,
    indexed_sphere: bool,
    instances: std::ops::Range<u32>,
    vertices: std::ops::Range<u32>,
    form: Option<usize>,
    canvas: Option<wgpu::BindGroup>,
    is_clear: bool,
}

impl Drawn {
    fn can_extend(&self, count: u32, visible: Visibility, lamps: u64) -> bool {
        self.visible == visible
            && self.lamps == lamps
            && !self.is_clear
            && self.canvas.is_none()
            && self.form.is_none()
            && self.vertices == (0..count)
    }
}

fn canvas_binding(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    view: &wgpu::TextureView,
    mr_view: &wgpu::TextureView,
    normal_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("motion-canvas"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(mr_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(normal_view),
            },
        ],
    })
}

struct Painted {
    painter: ScenePainter,
    source: Option<(Arc<Scene>, [f32; 2], f32)>,
}

struct SkyPipelines {
    ground: wgpu::RenderPipeline,
    ground_depth: wgpu::RenderPipeline,
    ground_gbuf: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
}

/// Cached GPU texture set for a 3D PBR painted surface face ([`PaintCanvas3d`]).
struct UploadedSurface {
    canvas: Arc<PaintCanvas3d>,
    revision: u64,
    srgb: bool,
    albedo: wgpu::TextureView,
    mr: wgpu::TextureView,
    normal: wgpu::TextureView,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum BloomSource {
    #[default]
    Resolved,
    Composed,
    Decals,
    Water,
    Taa,
    PostFx,
}

struct Gpu {
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    float_target: bool,
    target_format: wgpu::TextureFormat,
    target_samples: u32,
    format: wgpu::TextureFormat,
    samples: u32,
    layouts: Layouts,
    bare_faces: wgpu::RenderPipeline,
    faces: wgpu::RenderPipeline,
    clear_faces: wgpu::RenderPipeline,
    clear_faces_1x: wgpu::RenderPipeline,
    gbuf_faces: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    grid_depth: wgpu::RenderPipeline,
    sky_gpu: Option<SkyPipelines>,
    sparks: Option<wgpu::RenderPipeline>,
    sparks_1x: Option<wgpu::RenderPipeline>,
    sparks_depth: Option<wgpu::RenderPipeline>,
    composite_hdr: wgpu::RenderPipeline,
    bloom: Option<Bloom>,
    bloom_source: BloomSource,
    ibl: Option<Ibl>,
    gtao: Option<Gtao>,
    ssr: Option<Ssr>,
    fog: Option<FogPass>,
    volumetric: Option<VolumetricPass>,
    decals: Option<DecalPass>,
    water: Option<WaterPass>,
    taa: Option<TaaPass>,
    taa_frame: u32,
    velocity: Option<VelocityPass>,
    prev_cube_models: Vec<Mat4>,
    postfx: Option<PostFx>,
    prev_view_proj: Option<Mat4>,
    terrain: Option<TerrainGpu>,
    vegetation: Option<VegetationGpu>,
    lightmap: LightmapGpu,
    place: wgpu::RenderPipeline,
    canvas_sampler: wgpu::Sampler,
    bare_canvas: wgpu::BindGroup,
    sphere_indices: Option<wgpu::Buffer>,
    picture_sampler: wgpu::Sampler,
    frame_uniform: wgpu::Buffer,
    lights_uniform: wgpu::Buffer,
    probes_uniform: wgpu::Buffer,
    place_uniform: wgpu::Buffer,
    /// Per-cascade shadow uniforms (0..4) and camera depth-prepass uniform (index 4).
    pass_views: [PassUniform; CASCADE_COUNT + 1],
    shadow: wgpu::RenderPipeline,
    thin_shadow: wgpu::RenderPipeline,
    shadow_sampler: wgpu::Sampler,
    shadow_array: ShadowArray,
    lamps: LampMaps,
    skins: Option<Skins>,
    made: Option<Made>,
    blank: wgpu::TextureView,
    white: wgpu::TextureView,
    neutral_fog: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    blank_cube: wgpu::TextureView,
    picture: Option<Picture>,
}

struct VelocityTargets {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

/// Lazily initialized per-object and per-bone screen-space velocity pass for Halton TAA.
struct VelocityPass {
    shader: wgpu::ShaderModule,
    frame_layout: wgpu::BindGroupLayout,
    frame_uniform: wgpu::Buffer,
    frame_bind: wgpu::BindGroup,
    faces: wgpu::RenderPipeline,
    made: wgpu::RenderPipeline,
    terrain: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    targets: Option<VelocityTargets>,
}

impl VelocityPass {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-velocity"),
            source: wgpu::ShaderSource::Wgsl(include_str!("velocity.wgsl").into()),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion-velocity-frame"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let frame_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-velocity-frame"),
            size: (VELOCITY_FRAME_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-velocity-frame"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform.as_entire_binding(),
            }],
        });

        let face_attrs = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x4,
            2 => Float32x4,
            3 => Float32x4,
            4 => Float32x4,
            5 => Float32x4,
            6 => Float32x4,
            7 => Float32x4,
            8 => Float32x4,
        ];
        let face_instances = wgpu::VertexBufferLayout {
            array_stride: (VELOCITY_FACE_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &face_attrs,
        };
        let made_attrs = wgpu::vertex_attr_array![9 => Float32x3];
        let made_corners = wgpu::VertexBufferLayout {
            array_stride: (VERTEX_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &made_attrs,
        };
        let terrain_attrs = wgpu::vertex_attr_array![0 => Float32x3];
        let terrain_vertices = wgpu::VertexBufferLayout {
            array_stride: TerrainGpu::VERTEX_STRIDE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &terrain_attrs,
        };
        let groups = [&frame_layout];
        let faces = velocity_pipeline(
            device,
            &shader,
            ["face_velocity_vs", "velocity_fs"],
            &groups,
            &[Some(face_instances.clone())],
        );
        let made = velocity_pipeline(
            device,
            &shader,
            ["made_velocity_vs", "velocity_fs"],
            &groups,
            &[Some(face_instances), Some(made_corners)],
        );
        let terrain = velocity_pipeline(
            device,
            &shader,
            ["terrain_velocity_vs", "velocity_fs"],
            &groups,
            &[Some(terrain_vertices)],
        );
        let ground = velocity_pipeline(
            device,
            &shader,
            ["ground_velocity_vs", "velocity_fs"],
            &groups,
            &[],
        );
        Self {
            shader,
            frame_layout,
            frame_uniform,
            frame_bind,
            faces,
            made,
            terrain,
            ground,
            targets: None,
        }
    }

    fn fit(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let color = texture(
            device,
            size,
            VELOCITY_FORMAT,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = texture(
            device,
            size,
            DEPTH,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        self.targets = Some(VelocityTargets { size, color, depth });
    }

    fn forget(&mut self) {
        self.targets = None;
    }

    fn color_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|t| &t.color)
    }
}

struct PassUniform {
    buffer: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// Four-layer `texture_depth_2d_array` for directional cascaded shadow maps.
struct ShadowArray {
    size: u32,
    array_view: wgpu::TextureView,
    layer_views: [wgpu::TextureView; CASCADE_COUNT],
}

struct Picture {
    size: [u32; 2],
    multisampled: Option<wgpu::TextureView>,
    resolved: wgpu::TextureView,
    /// Single-sample HDR composite target holding opaque + SSR + Fog + clear + sparks.
    composed: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// Underlying texture handle for `depth_1x` (copied to TAA previous-frame depth).
    depth_1x_tex: wgpu::Texture,
    /// Single-sample depth buffer rendered for GTAO, SSR, and volumetric fog.
    depth_1x: wgpu::TextureView,
    /// Single-sample world-normal + roughness G-buffer (`Rgba8Unorm`) for SSR.
    normal_roughness_1x: wgpu::TextureView,
    /// Single-sample linear F0 + metallic G-buffer (`Rgba8Unorm`) for material-weighted SSR.
    f0_1x: wgpu::TextureView,
}

impl Viewport {
    /// A view of `scene`.
    pub fn new(scene: SharedScene) -> Self {
        Self {
            scene,
            gpu: None,
            canvases: HashMap::new(),
            surfaces: HashMap::new(),
        }
    }

    /// Live GPU residency telemetry for cached skinned [`Model`](crate::Model) uploads.
    pub fn resident_skin_stats(&self) -> ResidentSkinStats {
        self.gpu
            .as_ref()
            .and_then(|gpu| gpu.skins.as_ref())
            .map_or_else(ResidentSkinStats::default, Skins::resident_stats)
    }

    /// Live RNDR Fold culling, LOD distribution, and GPU residency telemetry for instanced vegetation.
    pub fn vegetation_residency_stats(&self) -> VegetationResidencyStats {
        self.gpu
            .as_ref()
            .and_then(|gpu| gpu.vegetation.as_ref())
            .map_or_else(VegetationResidencyStats::default, VegetationGpu::stats)
    }

    /// Repaint the canvases that changed and drop those that are gone.
    fn paint_canvases(&mut self, cx: &EffectContext<'_>, scene: &Scene3d, fresh_device: bool) {
        self.canvases.retain(|(cube, face), _| {
            scene
                .cubes
                .get(*cube)
                .is_some_and(|c| c.canvases.contains_key(face))
        });
        for (index, cube) in scene.cubes.iter().enumerate() {
            for (face, canvas) in &cube.canvases {
                let painted = self
                    .canvases
                    .entry((index, *face))
                    .or_insert_with(|| Painted {
                        painter: ScenePainter::new(),
                        source: None,
                    });
                let current = !fresh_device
                    && painted.source.as_ref().is_some_and(|(shown, size, scale)| {
                        Arc::ptr_eq(shown, &canvas.scene)
                            && *size == canvas.size
                            && *scale == canvas.scale
                    });
                if current {
                    continue;
                }
                let rect = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: canvas.size[0],
                    h: canvas.size[1],
                };
                let drawn = painted
                    .painter
                    .paint(cx, &canvas.scene, rect, canvas.scale)
                    .is_some();
                painted.source =
                    drawn.then(|| (Arc::clone(&canvas.scene), canvas.size, canvas.scale));
            }
        }
    }

    /// Upload 3D PBR painted textures that changed and drop those that are gone.
    fn upload_surfaces(&mut self, cx: &EffectContext<'_>, scene: &Scene3d, fresh_device: bool) {
        self.surfaces.retain(|(cube, face), _| {
            scene
                .cubes
                .get(*cube)
                .is_some_and(|c| c.surface_paint.contains_key(face))
        });
        let stored_linear =
            cx.site.format.is_srgb() || cx.site.format == wgpu::TextureFormat::Rgba16Float;
        for (index, cube) in scene.cubes.iter().enumerate() {
            for (face, canvas) in &cube.surface_paint {
                let rev = canvas.revision();
                let current = !fresh_device
                    && self.surfaces.get(&(index, *face)).is_some_and(|u| {
                        Arc::ptr_eq(&u.canvas, canvas)
                            && u.revision == rev
                            && u.srgb == stored_linear
                    });
                if current {
                    continue;
                }
                let uploaded = upload_paint_canvas(cx.device, cx.queue, canvas, stored_linear);
                self.surfaces.insert(
                    (index, *face),
                    UploadedSurface {
                        canvas: Arc::clone(canvas),
                        revision: rev,
                        srgb: stored_linear,
                        albedo: uploaded.0,
                        mr: uploaded.1,
                        normal: uploaded.2,
                    },
                );
            }
        }
    }
}

impl GpuEffect for Viewport {
    fn draw(&mut self, cx: &mut EffectContext<'_>) {
        let site = cx.site;
        let limit = cx.device.limits().max_texture_dimension_2d;
        let size = [site.rect[2], site.rect[3]].map(|v| (v.round() as u32).min(limit));
        if size.contains(&0) || site.clip[2] == 0 || site.clip[3] == 0 {
            return;
        }
        let shared = Arc::clone(&self.scene);
        let scene = shared.lock().unwrap_or_else(|poison| poison.into_inner());
        let fresh = self.gpu.as_ref().is_none_or(|gpu| {
            gpu.device != *cx.device
                || gpu.target_format != site.format
                || gpu.target_samples != site.samples
        });
        if fresh {
            self.gpu = Some(Gpu::new(cx));
        }
        self.paint_canvases(cx, &scene, fresh);
        self.upload_surfaces(cx, &scene, fresh);
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        gpu.fit(size);
        let needs_ibl = scene.sky.is_some()
            || !scene.skins.is_empty()
            || scene
                .cubes
                .iter()
                .any(|c| c.look.metallic > 0.01 || c.look.shine > 0.01 || c.look.clearcoat > 0.01);
        if needs_ibl {
            let ibl = gpu
                .ibl
                .get_or_insert_with(|| Ibl::new(cx.device, gpu.float_target));
            ibl.update(cx, scene.sky, scene.light);
        }

        let aspect = size[0] as f32 / size[1] as f32;
        let most = SHADOW_SIZE.min(limit);
        let cascades = scene.shadow_cascades(aspect, most);
        if let Some(csm) = cascades.filter(|c| c.resolution != gpu.shadow_array.size) {
            gpu.shadow_array = create_shadow_array(&gpu.device, csm.resolution);
        }
        gpu.write_uniforms(cx, &scene, size, cascades);
        gpu.lightmap
            .update(cx.device, cx.queue, scene.lightmap.as_ref());
        let has_made = scene
            .cubes
            .iter()
            .any(|c| matches!(c.shape, Shape::Made(_)));
        if has_made {
            let made = gpu.made.get_or_insert_with(|| {
                Made::new(
                    &gpu.device,
                    &gpu.shader,
                    &gpu.layouts,
                    (gpu.format, gpu.samples),
                )
            });
            made.load(cx, &scene);
        } else if let Some(made) = &mut gpu.made {
            made.load(cx, &scene);
        }
        if let Some(terrain) = &scene.terrain {
            let terrain_gpu = gpu.terrain.get_or_insert_with(|| {
                TerrainGpu::new(
                    &gpu.device,
                    &gpu.layouts.shaded,
                    &gpu.layouts.frame,
                    gpu.format,
                    gpu.samples,
                    &gpu.shader,
                )
            });
            terrain_gpu.update(cx.device, cx.queue, terrain);
        }
        let lamps = gpu.prepare_lamps(cx, &scene);
        let maps = (cascades, lamps);
        let composed = gpu.draw_scene(cx, &scene, &self.canvases, &self.surfaces, maps, aspect);
        gpu.place(cx, &scene, aspect, composed);
    }
}

impl Made {
    fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layouts: &Layouts,
        target: (wgpu::TextureFormat, u32),
    ) -> Self {
        let instances = face_instance_layout();
        let corners = wgpu::VertexBufferLayout {
            array_stride: (VERTEX_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                7 => Float32x3, 8 => Float32x3, 9 => Float32x3
            ],
        };
        let buffers = [Some(instances), Some(corners)];
        let on_faces = [&layouts.shaded, &layouts.picture];
        let shadow_groups = [&layouts.frame];
        let gbuf_groups = [&layouts.frame, &layouts.picture];
        Self {
            faces: pipeline(
                device,
                shader,
                ["made_vs", "face_fs"],
                &on_faces,
                &buffers,
                target,
                Depth::Solid,
            ),
            clear_faces: pipeline(
                device,
                shader,
                ["made_vs", "face_fs"],
                &on_faces,
                &buffers,
                target,
                Depth::Clear,
            ),
            clear_faces_1x: pipeline(
                device,
                shader,
                ["made_vs", "face_fs"],
                &on_faces,
                &buffers,
                (target.0, 1),
                Depth::Clear,
            ),
            shadow: shadow_pipeline(
                device,
                shader,
                ("made_shadow_vs", None),
                &shadow_groups,
                &buffers,
            ),
            thin_shadow: shadow_pipeline(
                device,
                shader,
                ("made_thin_vs", Some("thin_fs")),
                &shadow_groups,
                &buffers,
            ),
            gbuf: gbuf_pipeline(
                device,
                shader,
                ["gbuf_made_vs", "gbuf_face_fs"],
                &gbuf_groups,
                &buffers,
            ),
            loaded: Vec::new(),
        }
    }
}

const FACE_ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
    3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
    6 => Float32x4, 10 => Float32x4
];

fn face_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: (FACE_FLOATS * 4) as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &FACE_ATTRS,
    }
}

impl Gpu {
    fn new(cx: &EffectContext<'_>) -> Self {
        let device = cx.device;
        let site = cx.site;
        let float_target = cx.float_color_target();
        let format = if float_target {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        };
        let samples = if cx.can_render(format, 4) && cx.can_render(DEPTH, 4) {
            4
        } else {
            1
        };
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("motion-viewport"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("csm.wgsl"),
                    include_str!("tonemap.wgsl"),
                    include_str!("lights.wgsl"),
                    include_str!("lamps.wgsl"),
                    include_str!("probes.wgsl"),
                    include_str!("lightmap.wgsl"),
                    include_str!("viewport.wgsl"),
                    include_str!("sky.wgsl"),
                    include_str!("terrain.wgsl"),
                    include_str!("vegetation.wgsl"),
                )
                .into(),
            ),
        });
        let layouts = Layouts::new(device);
        let instances = [Some(face_instance_layout())];
        let shadow_groups = [&layouts.frame];
        let gbuf_face_groups = [&layouts.frame, &layouts.picture];
        let shadow = shadow_pipeline(
            device,
            &shader,
            ("shadow_vs", None),
            &shadow_groups,
            &instances,
        );
        let thin_shadow = shadow_pipeline(
            device,
            &shader,
            ("thin_vs", Some("thin_fs")),
            &shadow_groups,
            &instances,
        );
        let gbuf_faces = gbuf_pipeline(
            device,
            &shader,
            ["gbuf_face_vs", "gbuf_face_fs"],
            &gbuf_face_groups,
            &instances,
        );
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let target = (format, samples);
        let draw = |entries, groups: &[_], buffers: &[_], depth| {
            pipeline(device, &shader, entries, groups, buffers, target, depth)
        };
        let shaded = [&layouts.shaded];
        let on_faces = [&layouts.shaded, &layouts.picture];
        let face = ["face_vs", "face_fs"];
        let bare_faces = draw(
            ["face_vs", "bare_face_fs"],
            &shaded,
            &instances,
            Depth::Solid,
        );
        let faces = draw(face, &on_faces, &instances, Depth::Solid);
        let clear_faces = draw(face, &on_faces, &instances, Depth::Clear);
        let clear_faces_1x = pipeline(
            device,
            &shader,
            face,
            &on_faces,
            &instances,
            (format, 1),
            Depth::Clear,
        );
        let grid = draw(["grid_vs", "grid_fs"], &shaded, &[], Depth::Veil);
        let grid_depth = shadow_pipeline(
            device,
            &shader,
            ("grid_vs", Some("grid_depth_fs")),
            &shaded,
            &[],
        );
        let composite_hdr = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion-composite-hdr"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("composite_hdr_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("composite_hdr_fs"),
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
        });
        let place = pipeline(
            device,
            &shader,
            ["place_vs", "place_fs"],
            &[],
            &[],
            (site.format, site.samples),
            Depth::None,
        );
        let uniform = |size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("motion-viewport"),
                size: (size * 4) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame_uniform = uniform(FRAME_FLOATS);
        let lights_uniform = uniform(LIGHTS_UNIFORM_FLOATS);
        let probes_uniform = uniform(PROBES_UNIFORM_FLOATS);
        let pass_views = std::array::from_fn(|_| {
            let buffer = uniform(PASS_VIEW_FLOATS);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion-pass-view"),
                layout: &layouts.frame,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            PassUniform { buffer, bind }
        });
        let shadow_array = create_shadow_array(device, 1);
        let sampler = |anisotropy_clamp| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("motion-viewport"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                anisotropy_clamp,
                ..Default::default()
            })
        };
        let blank = upload_rgba8_1x1(
            device,
            cx.queue,
            [0, 0, 0, 0],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let white = upload_rgba8_1x1(
            device,
            cx.queue,
            [255, 255, 255, 255],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let neutral_fog = upload_rgba8_1x1(
            device,
            cx.queue,
            [0, 0, 0, 255],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let flat_normal = upload_rgba8_1x1(
            device,
            cx.queue,
            [128, 128, 255, 255],
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let cube_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motion-blank-cube"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let blank_cube = cube_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-blank-cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            base_mip_level: 0,
            mip_level_count: Some(1),
            base_array_layer: 0,
            array_layer_count: Some(6),
            ..Default::default()
        });
        let canvas_sampler = sampler(16);
        let bare_canvas = canvas_binding(
            device,
            &layouts.picture,
            &canvas_sampler,
            &blank,
            &blank,
            &flat_normal,
        );
        Self {
            device: device.clone(),
            shader,
            float_target,
            target_format: site.format,
            target_samples: site.samples,
            format,
            samples,
            pass_views,
            shadow_sampler,
            shadow,
            thin_shadow,
            shadow_array,
            lamps: LampMaps::new(device, &layouts.frame),
            skins: None,
            made: None,
            bare_faces,
            faces,
            clear_faces,
            clear_faces_1x,
            gbuf_faces,
            grid,
            grid_depth,
            sky_gpu: None,
            sparks: None,
            sparks_1x: None,
            sparks_depth: None,
            composite_hdr,
            bloom: None,
            bloom_source: BloomSource::Resolved,
            ibl: None,
            gtao: None,
            ssr: None,
            fog: None,
            volumetric: None,
            decals: None,
            water: None,
            taa: None,
            taa_frame: 0,
            velocity: None,
            prev_cube_models: Vec::new(),
            postfx: None,
            prev_view_proj: None,
            terrain: None,
            vegetation: None,
            lightmap: LightmapGpu::new(device, cx.queue),
            layouts,
            place,
            canvas_sampler,
            bare_canvas,
            sphere_indices: None,
            picture_sampler: sampler(1),
            frame_uniform,
            lights_uniform,
            probes_uniform,
            place_uniform: uniform(PLACED_FLOATS),
            blank,
            white,
            neutral_fog,
            flat_normal,
            blank_cube,
            picture: None,
        }
    }

    fn fit(&mut self, size: [u32; 2]) {
        if self.picture.as_ref().is_some_and(|p| p.size == size) {
            return;
        }
        if let Some(bloom) = &mut self.bloom {
            bloom.forget();
        }
        if let Some(gtao) = &mut self.gtao {
            gtao.forget();
        }
        if let Some(ssr) = &mut self.ssr {
            ssr.forget();
        }
        if let Some(fog) = &mut self.fog {
            fog.forget();
        }
        if let Some(volumetric) = &mut self.volumetric {
            volumetric.forget();
        }
        if let Some(decals) = &mut self.decals {
            decals.forget();
        }
        if let Some(water) = &mut self.water {
            water.forget();
        }
        if let Some(taa) = &mut self.taa {
            taa.forget();
        }
        if let Some(velocity) = &mut self.velocity {
            velocity.forget();
        }
        self.prev_cube_models.clear();
        self.taa_frame = 0;
        if let Some(postfx) = &mut self.postfx {
            postfx.forget();
        }
        self.prev_view_proj = None;
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let depth_1x_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motion-viewport"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: attachment
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_1x = depth_1x_tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.picture = Some(Picture {
            size,
            multisampled: (self.samples > 1)
                .then(|| texture(&self.device, size, self.format, self.samples, attachment)),
            resolved: texture(
                &self.device,
                size,
                self.format,
                1,
                attachment | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            composed: texture(
                &self.device,
                size,
                self.format,
                1,
                attachment | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            depth: texture(&self.device, size, DEPTH, self.samples, attachment),
            depth_1x_tex,
            depth_1x,
            normal_roughness_1x: texture(
                &self.device,
                size,
                wgpu::TextureFormat::Rgba8Unorm,
                1,
                attachment | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            f0_1x: texture(
                &self.device,
                size,
                wgpu::TextureFormat::Rgba8Unorm,
                1,
                attachment | wgpu::TextureUsages::TEXTURE_BINDING,
            ),
        });
    }

    fn write_uniforms(
        &self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        size: [u32; 2],
        cascades: Option<CascadeSet>,
    ) {
        let site = cx.site;
        let aspect = size[0] as f32 / size[1] as f32;
        let view = scene.camera.view();
        let lit_mode = matches!(
            scene.view_mode,
            ViewMode::Lit | ViewMode::Wireframe | ViewMode::Cascades
        );
        let base_proj = scene.camera.projection(aspect);
        let proj = if let Some(taa_cfg) = scene.taa.filter(|t| t.enabled && lit_mode) {
            let jitter_ndc =
                halton_jitter_ndc(self.taa_frame, size[0], size[1], taa_cfg.jitter_scale);
            apply_projection_jitter(base_proj, jitter_ndc)
        } else {
            base_proj
        };
        let view_proj = proj * view;
        // Negative row 2 of right-handed view matrix gives positive view-space depth.
        let view_z_row = -view.row(2);
        let eye = scene.camera.eye();
        let light = scene.light;
        let color = linear(light.color) * light.intensity;
        let stored_linear =
            site.format.is_srgb() || site.format == wgpu::TextureFormat::Rgba16Float;
        let encoded = f32::from(u8::from(!stored_linear));
        let mut frame = Vec::with_capacity(FRAME_FLOATS);
        frame.extend(view_proj.to_cols_array());
        frame.extend(view_z_row.to_array());
        let lines = f32::from(u8::from(scene.floor == Floor::Grid));
        frame.extend(eye.extend(lines).to_array());
        frame.extend(
            light
                .toward
                .normalize_or_zero()
                .extend(light.ambient)
                .to_array(),
        );
        frame.extend([color.x, color.y, color.z, encoded]);
        let csm_floats =
            cascades.map_or_else(CascadeSet::empty_uniform_floats, |c| c.uniform_floats());
        frame.extend(csm_floats);
        let ao_strength = scene.ao_strength.clamp(0.0, 1.0);
        frame.extend([
            size[0] as f32,
            size[1] as f32,
            ao_strength,
            scene.view_mode.as_u32() as f32,
        ]);
        frame.extend(scene.air(aspect));
        if let Some(fog_cfg) = scene.fog.filter(|_| lit_mode) {
            let sky_horizon = scene
                .sky
                .map(|sky| linear(sky.horizon).truncate())
                .unwrap_or(glam::Vec3::new(0.45, 0.55, 0.68));
            let fog_rgb = fog_cfg
                .color
                .map(|c| linear(c).truncate())
                .unwrap_or(sky_horizon);
            let density = if fog_cfg.density.is_finite() {
                fog_cfg.density.max(0.0)
            } else {
                0.0
            };
            let falloff = if fog_cfg.height_falloff.is_finite() {
                fog_cfg.height_falloff.max(0.0)
            } else {
                0.0
            };
            let base_height = if fog_cfg.base_height.is_finite() {
                fog_cfg.base_height
            } else {
                0.0
            };
            let inscattering = if fog_cfg.inscattering.is_finite() {
                fog_cfg.inscattering.max(0.0)
            } else {
                0.0
            };
            frame.extend([density, falloff, base_height, SKY_MAX_DIST]);
            frame.extend([fog_rgb.x, fog_rgb.y, fog_rgb.z, inscattering]);
            frame.extend([
                color.x.max(0.0),
                color.y.max(0.0),
                color.z.max(0.0),
                FOG_ANISOTROPY,
            ]);
        } else {
            frame.extend([0.0; 12]);
        }
        let soft_penumbra = if scene.soft_penumbra.is_finite() {
            scene.soft_penumbra.clamp(0.0, 4.0)
        } else {
            0.0
        };
        let contact_shadow_strength = if scene.contact_shadow_strength.is_finite() {
            scene.contact_shadow_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        frame.extend([soft_penumbra, contact_shadow_strength, 0.0, 0.0]);
        cx.write_buffer(&self.frame_uniform, 0, &bytes(&frame));
        let chosen_probes = choose_probes(&scene.probes, scene.camera.target);
        cx.write_buffer(
            &self.probes_uniform,
            0,
            &bytes(&pack_probes(&chosen_probes)),
        );

        // Write per-cascade matrices into slots 0..4 and camera view_proj into slot 4.
        // `eye.w` carries `encoded` so `gbuf_face_fs` decodes sRGB canvases identically to `face_fs`.
        let eye_arr = eye.extend(encoded).to_array();
        if let Some(csm) = cascades {
            for (i, cascade) in csm.cascades.iter().enumerate() {
                let mut data = Vec::with_capacity(PASS_VIEW_FLOATS);
                data.extend(cascade.matrix.to_cols_array());
                data.extend(eye_arr);
                cx.write_buffer(&self.pass_views[i].buffer, 0, &bytes(&data));
            }
        }
        let mut cam_pass = Vec::with_capacity(PASS_VIEW_FLOATS);
        cam_pass.extend(view_proj.to_cols_array());
        cam_pass.extend(eye_arr);
        cx.write_buffer(&self.pass_views[CASCADE_COUNT].buffer, 0, &bytes(&cam_pass));

        let mut placed = site.rect.to_vec();
        let bright = if scene.tonemap != TonemapMode::PreserveSdr {
            2.0
        } else {
            match (scene.is_bright(), scene.sky.is_some()) {
                (false, _) => 0.0,
                (true, false) => 1.0,
                (true, true) => 2.0,
            }
        };
        placed.extend([site.size[0] as f32, site.size[1] as f32, encoded, bright]);
        placed.extend([
            scene.exposure,
            scene.view_mode.as_u32() as f32,
            scene.tonemap.as_f32(),
            0.0,
        ]);
        cx.write_buffer(&self.place_uniform, 0, &bytes(&placed));
    }

    /// Choose the lights, and say which shadows of theirs have to be drawn.
    fn prepare_lamps(&mut self, cx: &mut EffectContext<'_>, scene: &Scene3d) -> Vec<Task> {
        let chosen = choose_lights(&scene.lights, scene.camera.target);
        cx.write_buffer(&self.lights_uniform, 0, &bytes(&pack_lights(&chosen)));
        let plan = Plan::new(&scene.lights, &chosen);
        let casters = if plan.is_empty() {
            Vec::new()
        } else {
            casters(scene, self.terrain.as_ref().map_or(0, TerrainGpu::looks))
        };
        self.lamps.prepare(cx, scene, &plan, &casters)
    }

    fn ensure_sky_pipelines(&mut self) {
        if self.sky_gpu.is_some() {
            return;
        }
        let target = (self.format, self.samples);
        let shaded = [&self.layouts.shaded];
        let shadow_groups = [&self.layouts.frame];
        let ground = pipeline(
            &self.device,
            &self.shader,
            ["grid_vs", "ground_fs"],
            &shaded,
            &[],
            target,
            Depth::Beneath,
        );
        let ground_depth = shadow_pipeline(
            &self.device,
            &self.shader,
            ("ground_depth_vs", None),
            &shadow_groups,
            &[],
        );
        let sky = pipeline(
            &self.device,
            &self.shader,
            ["sky_vs", "sky_fs"],
            &shaded,
            &[],
            target,
            Depth::Clear,
        );
        let ground_gbuf = gbuf_pipeline(
            &self.device,
            &self.shader,
            ["gbuf_ground_vs", "gbuf_ground_fs"],
            &shadow_groups,
            &[],
        );
        self.sky_gpu = Some(SkyPipelines {
            ground,
            ground_depth,
            ground_gbuf,
            sky,
        });
    }

    fn ensure_sparks_pipeline(&mut self) {
        if self.sparks.is_some() {
            return;
        }
        let specks = wgpu::VertexBufferLayout {
            array_stride: (sky::SPARK_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4
            ],
        };
        self.sparks = Some(pipeline(
            &self.device,
            &self.shader,
            ["spark_vs", "spark_fs"],
            &[&self.layouts.shaded],
            &[Some(specks.clone())],
            (self.format, self.samples),
            Depth::Clear,
        ));
        self.sparks_1x = Some(pipeline(
            &self.device,
            &self.shader,
            ["spark_vs", "spark_fs"],
            &[&self.layouts.shaded],
            &[Some(specks.clone())],
            (self.format, 1),
            Depth::Clear,
        ));
        self.sparks_depth = Some(shadow_pipeline(
            &self.device,
            &self.shader,
            ("spark_vs", Some("spark_depth_fs")),
            &[&self.layouts.shaded],
            &[Some(specks)],
        ));
    }

    fn draw_scene(
        &mut self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        canvases: &HashMap<(usize, Face), Painted>,
        surfaces: &HashMap<(usize, Face), UploadedSurface>,
        (cascades, lamps): (Option<CascadeSet>, Vec<Task>),
        aspect: f32,
    ) -> bool {
        if scene.sky.is_some() {
            self.ensure_sky_pipelines();
        }
        let Some(picture) = &self.picture else {
            return false;
        };
        let picture_size = picture.size;
        let lit_mode = matches!(
            scene.view_mode,
            ViewMode::Lit | ViewMode::Wireframe | ViewMode::Cascades
        );
        let taa_active = lit_mode && scene.taa.is_some_and(|t| t.enabled);
        let mut instances = Vec::with_capacity(scene.cubes.len() * 6 * FACE_FLOATS);
        let mut vel_instances = if taa_active {
            Vec::with_capacity(scene.cubes.len() * 6 * VELOCITY_FACE_FLOATS)
        } else {
            Vec::new()
        };
        let can_use_prev_cubes =
            taa_active && !scene.camera_cut && self.prev_cube_models.len() == scene.cubes.len();
        let mut parts: Vec<Drawn> = Vec::new();
        let masks = lamp_masks(&lamps, scene.cubes.len());
        let views = Views::new(scene.camera.view_projection(aspect), cascades.as_ref());
        if !scene.skins.is_empty() {
            let skins = self.skins.get_or_insert_with(|| {
                Skins::new(
                    &self.device,
                    &self.shader,
                    &self.layouts,
                    (self.format, self.samples),
                )
            });
            skins.load(cx, &self.layouts, scene, &views);
        } else if let Some(skins) = &mut self.skins {
            skins.load(cx, &self.layouts, scene, &views);
        }
        let mut has_faces = false;
        let eye = scene.camera.eye();
        let mut clear: Vec<(f32, Clear)> = Vec::new();
        for (index, cube) in scene.cubes.iter().enumerate() {
            if is_gone(cube.look) {
                continue;
            }
            let is_clear = is_clear(cube.look);
            let own = Part::of(&cube.shape);
            has_faces |= !own.is_empty();
            let visible = views.visibility(cube);
            let lamp_mask = masks.get(index).copied().unwrap_or_default();
            if !visible.any() && lamp_mask == 0 {
                continue;
            }
            if is_clear && visible.camera {
                let all = parts.len()..parts.len() + own.len();
                clear.push((cube.position.distance(eye), Clear::Parts(all)));
            }
            let curr_model = if taa_active {
                cube.model()
            } else {
                Mat4::IDENTITY
            };
            let prev_model = if can_use_prev_cubes {
                self.prev_cube_models[index]
            } else {
                curr_model
            };
            for (face, part) in own {
                let instance = (instances.len() / FACE_FLOATS) as u32;
                instances.extend(part.instance(face, cube));
                if taa_active {
                    vel_instances.extend(part.velocity_instance(face, curr_model, prev_model));
                }
                let surface = surfaces.get(&(index, face));
                let view = canvases
                    .get(&(index, face))
                    .filter(|painted| painted.source.is_some())
                    .and_then(|painted| painted.painter.view())
                    .or_else(|| surface.map(|s| &s.albedo));
                // Part kind and material constants are already instance data.
                // Consecutive bare shapes with equal draw ranges share one call.
                // Clear ranges stay per object for the back-to-front pass.
                if !is_clear && view.is_none() && !matches!(part, Part::Made) {
                    if let Some(last) = parts
                        .last_mut()
                        .filter(|last| last.can_extend(part.vertices(), visible, lamp_mask))
                    {
                        last.instances.end += 1;
                        continue;
                    }
                }
                let bind = view.map(|view| {
                    canvas_binding(
                        &self.device,
                        &self.layouts.picture,
                        &self.canvas_sampler,
                        view,
                        surface.map_or(&self.blank, |s| &s.mr),
                        surface.map_or(&self.flat_normal, |s| &s.normal),
                    )
                });
                let made = match &cube.shape {
                    Shape::Made(form) => self
                        .made
                        .as_ref()
                        .and_then(|m| form.mesh().vertices_of(face).zip(m.find(form))),
                    _ => None,
                };
                let indexed_sphere =
                    matches!(part, Part::Ball) && scene.view_mode != ViewMode::Wireframe;
                if indexed_sphere && self.sphere_indices.is_none() {
                    self.sphere_indices = Some(sphere::upload(&self.device));
                }
                parts.push(Drawn {
                    lamps: lamp_mask,
                    visible,
                    indexed_sphere,
                    instances: instance..instance + 1,
                    vertices: made
                        .as_ref()
                        .map_or(0..part.vertices(), |(own, _)| own.clone()),
                    form: made.map(|(_, form)| form),
                    canvas: bind,
                    is_clear,
                });
            }
        }
        let instances = bytes(&instances);
        let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("motion-faces"),
            size: instances.len().max(4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        cx.queue.write_buffer(&buffer, 0, &instances);

        let has_terrain = scene.terrain.is_some();
        let has_vegetation = match (&scene.terrain, &scene.vegetation) {
            (Some(terrain), Some(veg)) if veg.is_active() => {
                let veg_gpu = self.vegetation.get_or_insert_with(|| {
                    VegetationGpu::new(
                        &self.device,
                        &self.layouts.shaded,
                        &self.layouts.frame,
                        self.format,
                        self.samples,
                        &self.shader,
                    )
                });
                veg_gpu.update(cx.device, cx.queue, terrain, veg, &views, eye);
                true
            }
            _ => false,
        };

        // Pass 1: Render active shadow cascade layers.
        if let Some(csm) = cascades {
            for layer in 0..csm.active {
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("motion-csm-shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_array.layer_views[layer],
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
                let cascade_bind = &self.pass_views[layer].bind;
                pass.set_bind_group(0, cascade_bind, &[]);
                pass.set_vertex_buffer(0, buffer.slice(..));
                let made_shadow = self.made.as_ref().map(|m| &m.shadow);
                let made_thin = self.made.as_ref().map(|m| &m.thin_shadow);
                for (pipelines, thin) in [
                    ((&self.shadow, made_shadow), false),
                    ((&self.thin_shadow, made_thin), true),
                ] {
                    let such = (0..parts.len()).filter(|at| {
                        parts[*at].is_clear == thin && parts[*at].visible.casts(layer)
                    });
                    self.draw_parts(&mut pass, pipelines, &parts, such, FacePass::Depth);
                }
                if let Some(skins) = &self.skins {
                    skins.draw_shadows(&mut pass, cascade_bind, SkinView::Cascade(layer), |_| true);
                }
                if has_terrain {
                    if let Some(terrain) = &self.terrain {
                        terrain.draw_depth(&mut pass, cascade_bind);
                    }
                }
                if has_vegetation {
                    if let Some(veg) = &self.vegetation {
                        veg.draw_shadow(&mut pass, cascade_bind, Some(layer));
                    }
                }
            }
        }

        // Pass 1b: What is in the way of lamps, where that has changed.
        for Task { layer, what } in lamps {
            let (view, bind) = self.lamps.target(layer);
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-lamp-shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view,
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
            pass.set_bind_group(0, bind, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            let made_shadow = self.made.as_ref().map(|m| &m.shadow);
            let made_thin = self.made.as_ref().map(|m| &m.thin_shadow);
            for (pipelines, thin) in [
                ((&self.shadow, made_shadow), false),
                ((&self.thin_shadow, made_thin), true),
            ] {
                let such = (0..parts.len()).filter(|at| {
                    let part = &parts[*at];
                    part.is_clear == thin && part.lamps & (1u64 << layer) != 0
                });
                self.draw_parts(&mut pass, pipelines, &parts, such, FacePass::Depth);
            }
            if let Some(skins) = &self.skins {
                skins.draw_shadows(&mut pass, bind, SkinView::Lamp, |at| {
                    what.contains(&Casts::Skin(at))
                });
            }
            if let Some(terrain) = &self.terrain {
                if what.contains(&Casts::Terrain) {
                    terrain.draw_depth(&mut pass, bind);
                }
            }
            if has_vegetation && what.contains(&Casts::Terrain) {
                if let Some(veg) = &self.vegetation {
                    veg.draw_shadow(&mut pass, bind, None);
                }
            }
        }

        // Pass 2: 1x depth (and normal/roughness + F0 G-buffer when SSR is active) + GTAO / SSCS.
        let has_geom = has_faces || !scene.skins.is_empty() || has_terrain || has_vegetation;
        let contact_strength = if scene.contact_shadow_strength.is_finite() {
            scene.contact_shadow_strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ao_active = has_geom
            && (scene.ao_strength > 0.001
                || contact_strength > 0.001
                || scene.view_mode == ViewMode::AmbientOcclusion);
        let ssr_active = lit_mode && scene.ssr_strength > 0.001;
        let fog_active = lit_mode && scene.fog.is_some();
        let vol_active = lit_mode && scene.volumetrics.is_some_and(|v| v.is_active());
        let decals_active = lit_mode && scene.decals.iter().any(WorldDecal::is_active);
        let water_active = lit_mode && scene.water.is_some_and(|w| w.is_active());
        let use_composite = ssr_active || fog_active || vol_active;
        let post_needs_depth = lit_mode
            && (scene.post.dof_aperture.abs() > 1e-4
                || scene.post.motion_blur.abs() > 1e-4
                || taa_active);
        let need_depth_1x =
            ao_active || use_composite || post_needs_depth || decals_active || water_active;
        let ao_strength = if scene.view_mode == ViewMode::AmbientOcclusion {
            scene.ao_strength.max(1.0)
        } else {
            scene.ao_strength.clamp(0.0, 1.0)
        };
        let has_ground = scene
            .sky
            .is_some_and(|s| s.has_ground() && eye.y > 0.0 && scene.floor != Floor::None);
        if ssr_active {
            let pic = self.picture.as_ref().unwrap();
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-gbuf-prepass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &pic.normal_roughness_1x,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.5,
                                g: 0.5,
                                b: 1.0,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &pic.f0_1x,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.04,
                                g: 0.04,
                                b: 0.04,
                                a: 0.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &pic.depth_1x,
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
            let cam_bind = &self.pass_views[CASCADE_COUNT].bind;
            pass.set_bind_group(0, cam_bind, &[]);
            if !parts.is_empty() {
                pass.set_vertex_buffer(0, buffer.slice(..));
                let solid =
                    (0..parts.len()).filter(|at| parts[*at].visible.camera && !parts[*at].is_clear);
                let made_gbuf = self.made.as_ref().map(|m| &m.gbuf);
                self.draw_parts(
                    &mut pass,
                    (&self.gbuf_faces, made_gbuf),
                    &parts,
                    solid,
                    FacePass::Material,
                );
            }
            if let Some(skins) = &self.skins {
                skins.draw_gbuf(&mut pass, cam_bind);
            }
            if has_terrain {
                if let Some(terrain) = &self.terrain {
                    terrain.draw_gbuf(&mut pass, cam_bind);
                }
            }
            if has_vegetation {
                if let Some(veg) = &self.vegetation {
                    veg.draw_gbuf(&mut pass, cam_bind);
                }
            }
            if has_ground {
                if let Some(sky_gpu) = &self.sky_gpu {
                    pass.set_pipeline(&sky_gpu.ground_gbuf);
                    pass.set_bind_group(0, cam_bind, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        } else if need_depth_1x {
            let depth_1x = &self.picture.as_ref().unwrap().depth_1x;
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-depth-prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_1x,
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
            let cam_bind = &self.pass_views[CASCADE_COUNT].bind;
            pass.set_bind_group(0, cam_bind, &[]);
            if !parts.is_empty() {
                pass.set_vertex_buffer(0, buffer.slice(..));
                let solid =
                    (0..parts.len()).filter(|at| parts[*at].visible.camera && !parts[*at].is_clear);
                let made_shadow = self.made.as_ref().map(|m| &m.shadow);
                self.draw_parts(
                    &mut pass,
                    (&self.shadow, made_shadow),
                    &parts,
                    solid,
                    FacePass::Depth,
                );
            }
            if let Some(skins) = &self.skins {
                skins.draw_depth_prepass(&mut pass, cam_bind);
            }
            if has_terrain {
                if let Some(terrain) = &self.terrain {
                    terrain.draw_depth(&mut pass, cam_bind);
                }
            }
            if has_vegetation {
                if let Some(veg) = &self.vegetation {
                    veg.draw_shadow(&mut pass, cam_bind, None);
                }
            }
            if has_ground {
                if let Some(sky_gpu) = &self.sky_gpu {
                    pass.set_pipeline(&sky_gpu.ground_depth);
                    pass.set_bind_group(0, cam_bind, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        }
        let gtao_view = if ao_active {
            let proj = scene.camera.projection(aspect);
            let inv_proj = proj.inverse();
            let light_view = if contact_strength > 0.001 && scene.light.intensity > 0.0 {
                let toward = scene.light.toward.normalize_or_zero();
                if toward.length_squared() > 0.25 {
                    let lv = scene
                        .camera
                        .view()
                        .transform_vector3(toward)
                        .normalize_or_zero();
                    [lv.x, lv.y, lv.z, contact_strength]
                } else {
                    [0.0; 4]
                }
            } else {
                [0.0; 4]
            };
            let depth_1x = &self.picture.as_ref().unwrap().depth_1x;
            let gtao = self.gtao.get_or_insert_with(|| Gtao::new(&self.device));
            gtao.draw(
                cx,
                depth_1x,
                picture_size,
                proj,
                inv_proj,
                ao_strength,
                light_view,
            )
        } else {
            &self.white
        };

        let (ibl_irrad, ibl_pref, ibl_lut, ibl_samp, ibl_lut_samp) = match &self.ibl {
            Some(ibl) => (
                ibl.irradiance(),
                ibl.prefiltered(),
                ibl.brdf_lut(),
                ibl.sampler(),
                ibl.lut_sampler(),
            ),
            None => (
                &self.blank_cube,
                &self.blank_cube,
                &self.white,
                &self.picture_sampler,
                &self.picture_sampler,
            ),
        };

        let shaded_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-shaded-frame"),
            layout: &self.layouts.shaded,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.frame_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.shadow_array.array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(ibl_irrad),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(ibl_pref),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(ibl_lut),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(ibl_samp),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(ibl_lut_samp),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(gtao_view),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(&self.picture_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: self.lights_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(self.lamps.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: self.lamps.uniform().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: self.probes_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 14,
                    resource: self.lightmap.uniform().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 15,
                    resource: wgpu::BindingResource::TextureView(self.lightmap.irrad_ao_view()),
                },
                wgpu::BindGroupEntry {
                    binding: 16,
                    resource: wgpu::BindingResource::TextureView(self.lightmap.dir_view()),
                },
            ],
        });

        let sparks = scene.spark_instances();
        let count = (sparks.len() / sky::SPARK_FLOATS) as u32;
        if count > 0 {
            self.ensure_sparks_pipeline();
        }
        let sparks = (count > 0).then(|| {
            let sparks = bytes(&sparks);
            let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("motion-sparks"),
                size: sparks.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            cx.queue.write_buffer(&buffer, 0, &sparks);
            buffer
        });

        if let Some(skins) = &self.skins {
            let skin_clear = skins.clear().map(|at| {
                let middle = skins.middle(at);
                (middle.distance(eye), Clear::Skin(at))
            });
            clear.extend(skin_clear);
        }
        clear.sort_by(|a, b| b.0.total_cmp(&a.0));

        // Pass 3: Main HDR PBR scene pass (opaque + sky + floor grid; also clear/sparks when
        // neither SSR nor height fog requires an intermediate HDR composite pass).
        {
            let picture = self.picture.as_ref().unwrap();
            let (view, resolve_target) = match &picture.multisampled {
                Some(view) => (view, Some(&picture.resolved)),
                None => (&picture.resolved, None),
            };
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &picture.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &shaded_bind, &[]);
            if !parts.is_empty() {
                pass.set_vertex_buffer(0, buffer.slice(..));
                let solid =
                    (0..parts.len()).filter(|at| parts[*at].visible.camera && !parts[*at].is_clear);
                let made_faces = self.made.as_ref().map(|m| &m.faces);
                self.draw_parts(
                    &mut pass,
                    (&self.faces, made_faces),
                    &parts,
                    solid,
                    FacePass::Opaque,
                );
            }
            if let Some(skins) = &self.skins {
                skins.draw(&mut pass);
            }
            if has_terrain {
                if let Some(terrain) = &self.terrain {
                    terrain.draw_shaded(&mut pass, &shaded_bind);
                }
            }
            if has_vegetation {
                if let Some(veg) = &self.vegetation {
                    veg.draw_shaded(&mut pass, &shaded_bind);
                }
            }
            if let Some(sky) = &scene.sky {
                let on_ground = sky.has_ground() && eye.y > 0.0 && scene.floor != Floor::None;
                if let Some(sky_gpu) = &self.sky_gpu {
                    if on_ground {
                        pass.set_pipeline(&sky_gpu.ground);
                        pass.draw(0..6, 0..1);
                    }
                    pass.set_pipeline(&sky_gpu.sky);
                    pass.draw(0..3, 0..1);
                }
                if !on_ground {
                    self.draw_grid(&mut pass, scene.floor);
                }
            } else {
                self.draw_grid(&mut pass, scene.floor);
            }

            if !use_composite {
                for (_, thing) in &clear {
                    match thing {
                        Clear::Skin(at) => {
                            if let Some(skins) = &self.skins {
                                skins.draw_clear(&mut pass, *at);
                            }
                        }
                        Clear::Parts(all) => {
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            let made_clear = self.made.as_ref().map(|m| &m.clear_faces);
                            self.draw_parts(
                                &mut pass,
                                (&self.clear_faces, made_clear),
                                &parts,
                                all.clone(),
                                FacePass::Material,
                            );
                        }
                    }
                }
                if let (Some(sparks_buf), Some(sparks_pipe)) = (&sparks, &self.sparks) {
                    pass.set_pipeline(sparks_pipe);
                    pass.set_vertex_buffer(0, sparks_buf.slice(..));
                    pass.draw(0..6, 0..count);
                }
            }
        }

        if use_composite {
            // Pass 4a: Screen-space reflections (SSR) over opaque HDR + 1x G-buffer.
            let [w, h] = picture_size;
            if ssr_active {
                let picture = self.picture.as_ref().unwrap();
                let view = scene.camera.view();
                let view_proj = scene.camera.projection(aspect) * view;
                let params = SsrParams {
                    view_proj,
                    inv_view_proj: view_proj.inverse(),
                    view,
                    eye,
                    strength: scene.ssr_strength.clamp(0.0, 1.0),
                    ..SsrParams::default()
                };
                let ssr = self.ssr.get_or_insert_with(|| Ssr::new(&self.device));
                ssr.render(
                    cx.device,
                    cx.queue,
                    cx.encoder,
                    w,
                    h,
                    &params,
                    &picture.resolved,
                    &picture.depth_1x,
                    &picture.normal_roughness_1x,
                    &picture.f0_1x,
                );
            }

            // Pass 4b: Exponential height fog & volumetric light shafts over opaque 1x depth.
            if fog_active {
                if let Some(fog_cfg) = scene.fog {
                    let picture = self.picture.as_ref().unwrap();
                    let params = FogFrameParams::from_scene(scene, fog_cfg, aspect, cascades);
                    let fog = self.fog.get_or_insert_with(|| {
                        let mut f = FogPass::new(&self.device);
                        f.init_neutral(cx.queue);
                        f
                    });
                    fog.render(
                        cx.device,
                        cx.queue,
                        cx.encoder,
                        w,
                        h,
                        &params,
                        &picture.depth_1x,
                        &self.shadow_array.array_view,
                        &self.shadow_sampler,
                    );
                }
            }

            // Pass 4b.5: Opt-in 3D raymarched volumetric clouds & drifting ground mist.
            if vol_active {
                if let Some(vol_cfg) = scene.volumetrics {
                    let picture = self.picture.as_ref().unwrap();
                    let params = VolumetricFrameParams::from_scene(scene, vol_cfg, aspect);
                    let volumetric = self
                        .volumetric
                        .get_or_insert_with(|| VolumetricPass::new(&self.device));
                    volumetric.render(
                        cx.device,
                        cx.queue,
                        cx.encoder,
                        w,
                        h,
                        &picture.depth_1x,
                        &params,
                    );
                }
            }

            // Pass 4c: Composite opaque HDR + SSR + volumetric height fog + volumetric clouds/mist into `picture.composed`.
            {
                let picture = self.picture.as_ref().unwrap();
                let ssr_view = if ssr_active {
                    self.ssr.as_ref().map_or(&self.blank, Ssr::view)
                } else {
                    &self.blank
                };
                let fog_view = if fog_active {
                    self.fog.as_ref().map_or(&self.neutral_fog, FogPass::view)
                } else {
                    &self.neutral_fog
                };
                let vol_view = if vol_active {
                    self.volumetric
                        .as_ref()
                        .and_then(VolumetricPass::view)
                        .unwrap_or(&self.neutral_fog)
                } else {
                    &self.neutral_fog
                };
                let comp_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("motion-composite-hdr"),
                    layout: &self.composite_hdr.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&picture.resolved),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.picture_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(ssr_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(fog_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::TextureView(vol_view),
                        },
                    ],
                });
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("motion-composite-hdr"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &picture.composed,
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
                pass.set_pipeline(&self.composite_hdr);
                pass.set_bind_group(0, &comp_bind, &[]);
                pass.draw(0..3, 0..1);
            }

            // Pass 4d: Draw transparent surfaces and sparks on top of `picture.composed` using
            // `picture.depth_1x`, so they are never overwritten by background SSR or sky fog and
            // receive analytical height fog at their own world distance.
            if !clear.is_empty() || sparks.is_some() {
                let picture = self.picture.as_ref().unwrap();
                let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("motion-clear-1x"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &picture.composed,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &picture.depth_1x,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_bind_group(0, &shaded_bind, &[]);
                for (_, thing) in &clear {
                    match thing {
                        Clear::Skin(at) => {
                            if let Some(skins) = &self.skins {
                                skins.draw_clear_1x(&mut pass, *at);
                            }
                        }
                        Clear::Parts(all) => {
                            pass.set_vertex_buffer(0, buffer.slice(..));
                            let made_clear = self.made.as_ref().map(|m| &m.clear_faces_1x);
                            self.draw_parts(
                                &mut pass,
                                (&self.clear_faces_1x, made_clear),
                                &parts,
                                all.clone(),
                                FacePass::Material,
                            );
                        }
                    }
                }
                if let (Some(sparks_buf), Some(sparks_pipe)) = (&sparks, &self.sparks_1x) {
                    pass.set_pipeline(sparks_pipe);
                    pass.set_vertex_buffer(0, sparks_buf.slice(..));
                    pass.draw(0..6, 0..count);
                }
            }
        }

        // Pass 4e: Supplement `picture.depth_1x` with floor grid, clear geometry, and sparks
        // after GTAO/SSR/Fog have finished reading opaque depth, so DoF and motion blur see
        // real depth for focused grid lines, glass, and particles instead of treating them as sky.
        let need_grid_depth = !has_ground && scene.floor != Floor::None;
        if post_needs_depth && (need_grid_depth || !clear.is_empty() || sparks.is_some()) {
            let depth_1x = &self.picture.as_ref().unwrap().depth_1x;
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-post-depth-supplement"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_1x,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if need_grid_depth {
                pass.set_pipeline(&self.grid_depth);
                pass.set_bind_group(0, &shaded_bind, &[]);
                pass.draw(0..6, 0..1);
            }
            if !clear.is_empty() {
                let cam_bind = &self.pass_views[CASCADE_COUNT].bind;
                pass.set_bind_group(0, cam_bind, &[]);
                if !parts.is_empty() {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    let clear_parts = (0..parts.len())
                        .filter(|at| parts[*at].visible.camera && parts[*at].is_clear);
                    let made_shadow = self.made.as_ref().map(|m| &m.shadow);
                    self.draw_parts(
                        &mut pass,
                        (&self.shadow, made_shadow),
                        &parts,
                        clear_parts,
                        FacePass::Depth,
                    );
                }
                if let Some(skins) = &self.skins {
                    skins.draw_clear_depth_prepass(&mut pass, cam_bind);
                }
            }
            if let (Some(sparks_buf), Some(sparks_pipe)) = (&sparks, &self.sparks_depth) {
                pass.set_pipeline(sparks_pipe);
                pass.set_bind_group(0, &shaded_bind, &[]);
                pass.set_vertex_buffer(0, sparks_buf.slice(..));
                pass.draw(0..6, 0..count);
            }
        }

        // Pass 4f: Per-object & per-bone screen-space velocity (`Rg16Float`) for Halton TAA.
        // Skipped entirely when TAA is disabled so default RNDR Fold pays zero overhead.
        if let Some(taa_cfg) = scene.taa.filter(|t| t.enabled && lit_mode) {
            let base_proj = scene.camera.projection(aspect);
            let view = scene.camera.view();
            let curr_unjittered_vp = base_proj * view;
            let jitter_ndc = halton_jitter_ndc(
                self.taa_frame,
                picture_size[0],
                picture_size[1],
                taa_cfg.jitter_scale,
            );
            let curr_jittered_vp = apply_projection_jitter(base_proj, jitter_ndc) * view;
            let prev_unjittered_vp = if scene.camera_cut {
                curr_unjittered_vp
            } else {
                self.prev_view_proj.unwrap_or(curr_unjittered_vp)
            };
            let vel = self
                .velocity
                .get_or_insert_with(|| VelocityPass::new(&self.device));
            vel.fit(&self.device, picture_size);
            if let Some(skins) = &mut self.skins {
                skins.ensure_velocity(&self.device, &vel.shader, &vel.frame_layout, &self.layouts);
            }
            let mut vel_frame_data = Vec::with_capacity(VELOCITY_FRAME_FLOATS);
            vel_frame_data.extend(curr_jittered_vp.to_cols_array());
            vel_frame_data.extend(curr_unjittered_vp.to_cols_array());
            vel_frame_data.extend(prev_unjittered_vp.to_cols_array());
            vel_frame_data.extend(eye.extend(0.0).to_array());
            cx.write_buffer(&vel.frame_uniform, 0, &bytes(&vel_frame_data));

            let vel_buffer = (!vel_instances.is_empty()).then(|| {
                let raw = bytes(&vel_instances);
                let buf = cx.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("motion-vel-faces"),
                    size: raw.len().max(4) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                cx.queue.write_buffer(&buf, 0, &raw);
                buf
            });

            if let Some(vel) = &self.velocity {
                if let Some(targets) = &vel.targets {
                    let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("motion-velocity"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &targets.color,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color {
                                    r: VELOCITY_CLEAR_SENTINEL,
                                    g: VELOCITY_CLEAR_SENTINEL,
                                    b: 0.0,
                                    a: 0.0,
                                }),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &targets.depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    if let Some(vel_buf) = &vel_buffer {
                        pass.set_bind_group(0, &vel.frame_bind, &[]);
                        pass.set_vertex_buffer(0, vel_buf.slice(..));
                        let solid = (0..parts.len())
                            .filter(|at| parts[*at].visible.camera && !parts[*at].is_clear);
                        self.draw_parts(
                            &mut pass,
                            (&vel.faces, Some(&vel.made)),
                            &parts,
                            solid,
                            FacePass::Depth,
                        );
                    }
                    if let Some(skins) = &self.skins {
                        skins.draw_velocity(&mut pass, &vel.frame_bind);
                    }
                    if has_terrain {
                        if let Some(terrain) = &self.terrain {
                            terrain.draw_velocity_with(&mut pass, &vel.terrain, &vel.frame_bind);
                        }
                    }
                    if has_ground {
                        pass.set_pipeline(&vel.ground);
                        pass.set_bind_group(0, &vel.frame_bind, &[]);
                        pass.draw(0..6, 0..1);
                    }
                }
            }
            self.prev_cube_models = scene.cubes.iter().map(Cube::model).collect();
        } else {
            self.prev_cube_models.clear();
        }

        use_composite
    }

    fn draw_parts(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: (&wgpu::RenderPipeline, Option<&wgpu::RenderPipeline>),
        parts: &[Drawn],
        those: impl Iterator<Item = usize>,
        kind: FacePass,
    ) {
        let mut last = None;
        for at in those {
            let part = &parts[at];
            let made = part.form.is_some();
            let bare = kind == FacePass::Opaque && !made && part.canvas.is_none();
            if last != Some((made, bare)) {
                let pipe = if bare {
                    &self.bare_faces
                } else if made {
                    let Some(m) = pipelines.1 else { continue };
                    m
                } else {
                    pipelines.0
                };
                pass.set_pipeline(pipe);
                last = Some((made, bare));
            }
            if let (Some(form), Some(made_gpu)) = (part.form, &self.made) {
                pass.set_vertex_buffer(1, made_gpu.loaded[form].1.slice(..));
            }
            if kind != FacePass::Depth && !bare {
                pass.set_bind_group(1, part.canvas.as_ref().unwrap_or(&self.bare_canvas), &[]);
            }
            if let Some(indices) = self.sphere_indices.as_ref().filter(|_| part.indexed_sphere) {
                pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.draw_indexed(part.vertices.clone(), 0, part.instances.clone());
            } else {
                pass.draw(part.vertices.clone(), part.instances.clone());
            }
        }
    }

    fn draw_grid(&self, pass: &mut wgpu::RenderPass<'_>, floor: Floor) {
        if floor != Floor::None {
            pass.set_pipeline(&self.grid);
            pass.draw(0..6, 0..1);
        }
    }

    fn place(
        &mut self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        aspect: f32,
        use_composed: bool,
    ) {
        let Some(picture) = &self.picture else {
            return;
        };
        let hdr_source = if use_composed {
            &picture.composed
        } else {
            &picture.resolved
        };
        let lit_mode = matches!(
            scene.view_mode,
            ViewMode::Lit | ViewMode::Wireframe | ViewMode::Cascades
        );
        let [w, h] = picture.size;

        // Pass 5a: Opt-in Halton Temporal Anti-Aliasing (TAA) resolves jittered HDR + depth_1x
        // + screen-space velocity against history via depth disocclusion & YCoCg variance clipping.
        let view = scene.camera.view();
        let view_proj = scene.camera.projection(aspect) * view;
        let had_prev_view = self.prev_view_proj.is_some();
        let prev_view_proj = if scene.camera_cut {
            view_proj
        } else {
            self.prev_view_proj.unwrap_or(view_proj)
        };
        self.prev_view_proj = Some(view_proj);
        let decal_time = scene
            .water
            .map(|w| w.time)
            .or_else(|| scene.vegetation.as_ref().map(|v| v.wind_time))
            .unwrap_or(0.0);
        let (decal_source, decal_source_kind) =
            if lit_mode && scene.decals.iter().any(WorldDecal::is_active) {
                let params = DecalFrameParams::from_scene(scene, aspect, decal_time);
                let decals = self
                    .decals
                    .get_or_insert_with(|| DecalPass::new(&self.device));
                let out = decals.render(
                    cx.device,
                    cx.queue,
                    cx.encoder,
                    w,
                    h,
                    hdr_source,
                    &picture.depth_1x,
                    &scene.decals,
                    &params,
                );
                (out, BloomSource::Decals)
            } else {
                if let Some(decals) = &mut self.decals {
                    decals.forget();
                }
                (
                    hdr_source,
                    if use_composed {
                        BloomSource::Composed
                    } else {
                        BloomSource::Resolved
                    },
                )
            };
        let (water_source, base_source_kind) =
            if let Some(water_cfg) = scene.water.filter(|w| w.is_active() && lit_mode) {
                let params = WaterFrameParams::from_scene(scene, water_cfg, aspect);
                let water = self
                    .water
                    .get_or_insert_with(|| WaterPass::new(&self.device));
                let out = water.render(
                    cx.device,
                    cx.queue,
                    cx.encoder,
                    w,
                    h,
                    decal_source,
                    &picture.depth_1x,
                    &params,
                );
                (out, BloomSource::Water)
            } else {
                if let Some(water) = &mut self.water {
                    water.forget();
                }
                (decal_source, decal_source_kind)
            };
        let (taa_view, taa_source_kind) =
            if let Some(taa_cfg) = scene.taa.filter(|t| t.enabled && lit_mode) {
                let jitter_px = halton_jitter_pixels(self.taa_frame, taa_cfg.jitter_scale);
                let jitter_uv = [
                    jitter_px[0] / w.max(1) as f32,
                    jitter_px[1] / h.max(1) as f32,
                ];
                let taa = self.taa.get_or_insert_with(|| TaaPass::new(&self.device));
                let has_history = !scene.camera_cut && had_prev_view && taa.has_history();
                let params = TaaFrameParams {
                    inv_view_proj: view_proj.inverse(),
                    prev_view_proj,
                    jitter_uv,
                    blend_factor: taa_cfg.blend_factor,
                    variance_gamma: taa_cfg.variance_gamma,
                    has_history,
                };
                let velocity_view = self
                    .velocity
                    .as_ref()
                    .and_then(VelocityPass::color_view)
                    .unwrap_or(&self.blank);
                let resolved = taa.render(
                    cx.device,
                    cx.queue,
                    cx.encoder,
                    w,
                    h,
                    water_source,
                    &picture.depth_1x,
                    &picture.depth_1x_tex,
                    velocity_view,
                    &params,
                );
                self.taa_frame = self.taa_frame.wrapping_add(1);
                (resolved, BloomSource::Taa)
            } else {
                if let Some(taa) = &mut self.taa {
                    if taa.has_history() {
                        taa.forget();
                    }
                }
                self.taa_frame = 0;
                (water_source, base_source_kind)
            };

        // Pass 5b: Cinematic PostFX (Bokeh DoF, motion blur, lens vignette/CA, color grading)
        // runs on the composited (and optionally TAA-resolved) HDR image before bloom.
        let (near, far) = scene.camera.near_far();
        let (graded_view, source_kind) = if lit_mode && !scene.post.is_neutral() {
            let post_params = PostFxFrameParams {
                post: scene.post,
                inv_view_proj: view_proj.inverse(),
                prev_view_proj,
                view_z_row: -view.row(2),
                near,
                far,
            };
            let postfx = self.postfx.get_or_insert_with(|| PostFx::new(&self.device));
            match postfx.render(
                cx.device,
                cx.queue,
                cx.encoder,
                w,
                h,
                &post_params,
                taa_view,
                &picture.depth_1x,
            ) {
                Some(view) => (view, BloomSource::PostFx),
                None => (taa_view, taa_source_kind),
            }
        } else {
            (taa_view, taa_source_kind)
        };

        if self.bloom_source != source_kind {
            if let Some(bloom) = &mut self.bloom {
                bloom.forget();
            }
            self.bloom_source = source_kind;
        }
        let bright = scene.is_bright();
        let spilled = if bright && self.float_target {
            let bloom = self.bloom.get_or_insert_with(|| Bloom::new(&self.device));
            bloom.draw(cx, graded_view, picture.size)
        } else {
            &self.blank
        };
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-place"),
            layout: &self.place.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.place_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(graded_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.picture_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(spilled),
                },
            ],
        });
        let mut pass = cx.begin_pass();
        pass.set_pipeline(&self.place);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..6, 0..1);
    }
}

enum Clear {
    Parts(std::ops::Range<usize>),
    Skin(usize),
}

/// Shared bind group layouts across viewport and skinning pipelines.
pub(crate) struct Layouts {
    /// `PassView` alone, for shadow cascades and the 1x depth/G-buffer prepass.
    pub frame: wgpu::BindGroupLayout,
    /// `Frame`, 4-cascade shadow array, Sky IBL cubemaps + BRDF LUT, GTAO, and local lights.
    pub shaded: wgpu::BindGroupLayout,
    /// A 2D canvas or 3D PBR painted texture set on a shape face.
    pub picture: wgpu::BindGroupLayout,
    /// Full PBR material textures (base, metallic-roughness, normal, AO, emissive) + uniform.
    pub pbr_material: wgpu::BindGroupLayout,
    /// Skeletal bone pose matrices.
    pub pose: wgpu::BindGroupLayout,
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let layout = |label, kinds: &[(wgpu::ShaderStages, wgpu::BindingType)]| {
            let entries: Vec<_> = (0u32..)
                .zip(kinds)
                .map(|(binding, (visibility, ty))| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: *visibility,
                    ty: *ty,
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let tex_2d = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let tex_2d_array = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        };
        let tex_cube = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::Cube,
            multisampled: false,
        };
        let (vertex, fragment) = (wgpu::ShaderStages::VERTEX, wgpu::ShaderStages::FRAGMENT);
        let uniform_vf = (
            wgpu::ShaderStages::VERTEX_FRAGMENT,
            buffer(wgpu::BufferBindingType::Uniform),
        );
        let uniform_f = (fragment, buffer(wgpu::BufferBindingType::Uniform));
        let depth_arr = (fragment, tex_2d_array(wgpu::TextureSampleType::Depth));
        let compares = (
            fragment,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
        );
        let float_f = wgpu::TextureSampleType::Float { filterable: true };
        let color_2d = (fragment, tex_2d(float_f));
        let color_cube = (fragment, tex_cube(float_f));
        let filters = (
            fragment,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        );
        let bones = (
            vertex,
            buffer(wgpu::BufferBindingType::Storage { read_only: true }),
        );
        Self {
            frame: layout("motion-pass-view", &[uniform_vf]),
            shaded: layout(
                "motion-shaded",
                &[
                    uniform_vf, // 0: Frame
                    depth_arr,  // 1: shadow_map (2d_array)
                    compares,   // 2: shadow_sampler
                    color_cube, // 3: ibl_irradiance
                    color_cube, // 4: ibl_prefiltered
                    color_2d,   // 5: ibl_brdf_lut
                    filters,    // 6: ibl_sampler
                    filters,    // 7: ibl_lut_sampler
                    color_2d,   // 8: gtao_map
                    filters,    // 9: gtao_sampler
                    uniform_f,  // 10: local_lights
                    depth_arr,  // 11: lamp_maps (2d_array)
                    uniform_f,  // 12: lamp_shadows
                    uniform_f,  // 13: local_probes
                    uniform_f,  // 14: scene_lightmap
                    color_2d,   // 15: lightmap_irrad_ao
                    color_2d,   // 16: lightmap_dir
                ],
            ),
            picture: layout(
                "motion-picture",
                &[
                    color_2d, // 0: canvas / painted albedo
                    filters,  // 1: canvas_sampler
                    color_2d, // 2: paint_mr (metallic-roughness override)
                    color_2d, // 3: paint_normal (tangent-space normal map)
                ],
            ),
            pbr_material: layout(
                "motion-pbr-material",
                &[
                    color_2d,  // 0: base color
                    color_2d,  // 1: metallic-roughness
                    color_2d,  // 2: normal map
                    color_2d,  // 3: occlusion map
                    color_2d,  // 4: emissive map
                    filters,   // 5: sampler
                    uniform_f, // 6: SkinMaterial uniform
                    color_2d,  // 7: baked height / displacement map
                ],
            ),
            pose: layout("motion-pose", &[bones]),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Depth {
    None,
    Solid,
    Beneath,
    Veil,
    Clear,
    Unseen,
}

impl Depth {
    fn state(self) -> Option<wgpu::DepthStencilState> {
        let compare = if self == Self::Clear {
            wgpu::CompareFunction::LessEqual
        } else {
            wgpu::CompareFunction::Less
        };
        (self != Self::None).then(|| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(!matches!(self, Self::Veil | Self::Clear)),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: if self == Self::Beneath { 64 } else { 0 },
                slope_scale: if self == Self::Beneath { 2.0 } else { 0.0 },
                clamp: 0.0,
            },
        })
    }
}

fn pipeline_layout(
    device: &wgpu::Device,
    groups: &[&wgpu::BindGroupLayout],
) -> Option<wgpu::PipelineLayout> {
    let groups: Vec<_> = groups.iter().copied().map(Some).collect();
    (!groups.is_empty()).then(|| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion-viewport"),
            bind_group_layouts: &groups,
            immediate_size: 0,
        })
    })
}

pub(crate) fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    groups: &[&wgpu::BindGroupLayout],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    (format, samples): (wgpu::TextureFormat, u32),
    depth: Depth,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: pipeline_layout(device, groups).as_ref(),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: if depth == Depth::Unseen {
                    wgpu::ColorWrites::empty()
                } else {
                    wgpu::ColorWrites::ALL
                },
            })],
        }),
        primitive: Default::default(),
        depth_stencil: depth.state(),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        cache: None,
    })
}

fn create_shadow_array(device: &wgpu::Device, size: u32) -> ShadowArray {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-csm-array"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: CASCADE_COUNT as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH,
        usage,
        view_formats: &[],
    });
    let array_view = tex.create_view(&wgpu::TextureViewDescriptor {
        label: Some("motion-csm-array-view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        base_array_layer: 0,
        array_layer_count: Some(CASCADE_COUNT as u32),
        ..Default::default()
    });
    let layer_views = std::array::from_fn(|layer| {
        tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("motion-csm-layer"),
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: layer as u32,
            array_layer_count: Some(1),
            ..Default::default()
        })
    });
    ShadowArray {
        size,
        array_view,
        layer_views,
    }
}

pub(crate) fn shadow_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    (vertex, fragment): (&str, Option<&str>),
    groups: &[&wgpu::BindGroupLayout],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: pipeline_layout(device, groups).as_ref(),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: fragment.map(|entry| wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: Default::default(),
        depth_stencil: Depth::Solid.state(),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub(crate) fn gbuf_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    groups: &[&wgpu::BindGroupLayout],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    let target = Some(wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba8Unorm,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: pipeline_layout(device, groups).as_ref(),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[target.clone(), target],
        }),
        primitive: Default::default(),
        depth_stencil: Depth::Solid.state(),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

pub(crate) fn velocity_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    groups: &[&wgpu::BindGroupLayout],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    let target = Some(wgpu::ColorTargetState {
        format: VELOCITY_FORMAT,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: pipeline_layout(device, groups).as_ref(),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[target],
        }),
        primitive: Default::default(),
        depth_stencil: Depth::Solid.state(),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn upload_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    data: &[u8],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-paint3d"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn upload_rgba8_1x1(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: [u8; 4],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    upload_rgba8(device, queue, 1, 1, &rgba, format)
}

fn srgb_u8_to_linear(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_u8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Premultiply straight-alpha sRGB `PaintCanvas3d` albedo in linear light so
/// `face_fs` (`texel.rgb + color * (1 - texel.a)`) blends transparent strokes accurately.
fn premultiply_srgb_albedo(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    for px in src.as_chunks::<4>().0 {
        let a = f32::from(px[3]) / 255.0;
        if px[3] == 255 {
            out.extend_from_slice(px);
        } else if px[3] == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            out.push(linear_to_srgb_u8(srgb_u8_to_linear(px[0]) * a));
            out.push(linear_to_srgb_u8(srgb_u8_to_linear(px[1]) * a));
            out.push(linear_to_srgb_u8(srgb_u8_to_linear(px[2]) * a));
            out.push(px[3]);
        }
    }
    out
}

/// Downscale an RGBA8 texture to `(dst_w, dst_h)` when exceeding device texture limits.
fn downscale_rgba8(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    for y in 0..dst_h {
        let sy = ((u64::from(y) * u64::from(src_h)) / u64::from(dst_h)).min(u64::from(src_h - 1))
            as usize;
        for x in 0..dst_w {
            let sx = ((u64::from(x) * u64::from(src_w)) / u64::from(dst_w))
                .min(u64::from(src_w - 1)) as usize;
            let si = (sy * src_w as usize + sx) * 4;
            let di = (y as usize * dst_w as usize + x as usize) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    out
}

fn upload_paint_canvas(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    canvas: &PaintCanvas3d,
    stored_linear: bool,
) -> (wgpu::TextureView, wgpu::TextureView, wgpu::TextureView) {
    let src_w = canvas.width().max(1);
    let src_h = canvas.height().max(1);
    let limit = device.limits().max_texture_dimension_2d.max(1);
    let w = src_w.min(limit);
    let h = src_h.min(limit);
    let albedo_fmt = if stored_linear {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let normals_full = canvas.bake_normal_map();
    let (albedo_raw, mr_raw, normal_raw) = if w != src_w || h != src_h {
        (
            premultiply_srgb_albedo(&downscale_rgba8(canvas.albedo_rgba8(), src_w, src_h, w, h)),
            downscale_rgba8(canvas.metallic_roughness_rgba8(), src_w, src_h, w, h),
            downscale_rgba8(&normals_full, src_w, src_h, w, h),
        )
    } else {
        (
            premultiply_srgb_albedo(canvas.albedo_rgba8()),
            canvas.metallic_roughness_rgba8().to_vec(),
            normals_full,
        )
    };
    let albedo = upload_rgba8(device, queue, w, h, &albedo_raw, albedo_fmt);
    let mr = upload_rgba8(
        device,
        queue,
        w,
        h,
        &mr_raw,
        wgpu::TextureFormat::Rgba8Unorm,
    );
    let normal = upload_rgba8(
        device,
        queue,
        w,
        h,
        &normal_raw,
        wgpu::TextureFormat::Rgba8Unorm,
    );
    (albedo, mr, normal)
}

pub(crate) fn texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
    samples: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("motion-viewport"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// Authored colours are sRGB. Light adds up in linear.
pub(crate) fn linear(color: Color) -> Vec4 {
    let decode = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    Vec4::new(decode(color.r), decode(color.g), decode(color.b), color.a)
}

pub(crate) fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
