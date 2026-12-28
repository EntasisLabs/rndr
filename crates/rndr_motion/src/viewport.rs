//! Draws a [`Scene3d`] at an effect slot, on the window's own device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::{Mat4, Vec4};
use rndr_core::{Color, Rect};
use rndr_paint::Scene;
use rndr_render::{wgpu, EffectContext, GpuEffect, ScenePainter};

use crate::bloom::Bloom;
use crate::document::Look;
use crate::form::{Form, VERTEX_FLOATS};
use crate::scene::{Cube, Face, Floor, Scene3d, Shape};
use crate::shadow::ShadowView;
use crate::skin::Skins;
use crate::sky;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Four columns, a normal with a [`Part`], a colour, and a look.
const FACE_FLOATS: usize = 28;
/// Most texels along each side of the shadow map.
const SHADOW_SIZE: u32 = 2048;
/// Two matrices, four vectors, and the sky.
const FRAME_FLOATS: usize = 48 + sky::FLOATS;

/// A scene the app changes and a [`Viewport`] draws.
pub type SharedScene = Arc<Mutex<Scene3d>>;

/// Draws a scene into its slot, over whatever is beneath.
///
/// Register it in [`GpuEffects`](rndr_render::GpuEffects) and put an
/// [`EffectSlot`](rndr_core::EffectSlot) with the same id where it should
/// show. It has its own depth buffer and draws multisampled when the device
/// can, then places the finished picture in the slot. The light casts shadows
/// from shape to shape, and onto the floor when the scene has one.
///
/// Under a sky the floor goes on to the horizon. What is brighter than white, such
/// as the sun and what glows, spills over a little, where the device can keep
/// numbers that large. Elsewhere, as with WebGL2, it is only bright.
///
/// What is see-through is drawn after everything solid, the farthest first, and its
/// shadow is lighter.
///
/// Give each viewport one slot. Two views of a scene are two viewports.
pub struct Viewport {
    scene: SharedScene,
    gpu: Option<Gpu>,
    canvases: HashMap<(usize, Face), Painted>,
}

/// A piece of a shape that has a canvas of its own. The numbers and the counts
/// match `spot` in viewport.wgsl, which makes the vertices.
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
                return form
                    .faces()
                    .iter()
                    .map(|face| (*face, Self::Made))
                    .collect();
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
            Self::Ball => 128 * 64 * 6,
            // The shape has them.
            Self::Made => 0,
        }
    }

    /// What `FaceIn` in viewport.wgsl reads.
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
        place
            .to_cols_array()
            .into_iter()
            .chain(normal)
            .chain(color)
            .chain(look_of(cube.look))
    }
}

/// `FaceIn.look` in viewport.wgsl.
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
    shadow: wgpu::RenderPipeline,
    thin_shadow: wgpu::RenderPipeline,
    /// The vertices of each form in the scene.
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

/// A part as it is drawn.
struct Drawn {
    vertices: std::ops::Range<u32>,
    /// Which of [`Made::loaded`] has its vertices. The shader makes those of others.
    form: Option<usize>,
    canvas: wgpu::BindGroup,
    is_clear: bool,
}

struct Painted {
    painter: ScenePainter,
    /// What the texture shows. Held so its address can't be reused.
    source: Option<(Arc<Scene>, [f32; 2], f32)>,
}

struct Gpu {
    device: wgpu::Device,
    target_format: wgpu::TextureFormat,
    target_samples: u32,
    /// Format and sample count of the 3D picture.
    format: wgpu::TextureFormat,
    samples: u32,
    layouts: Layouts,
    faces: wgpu::RenderPipeline,
    clear_faces: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    ground: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    sparks: wgpu::RenderPipeline,
    /// `None` when the picture can't be brighter than white.
    bloom: Option<Bloom>,
    place: wgpu::RenderPipeline,
    canvas_sampler: wgpu::Sampler,
    picture_sampler: wgpu::Sampler,
    frame_uniform: wgpu::Buffer,
    place_uniform: wgpu::Buffer,
    /// Draws depth from the light.
    shadow: wgpu::RenderPipeline,
    /// The same for what is see-through.
    thin_shadow: wgpu::RenderPipeline,
    shadow_sampler: wgpu::Sampler,
    shadow_frame: wgpu::BindGroup,
    shadow_map: ShadowMap,
    skins: Skins,
    made: Made,
    /// Stands in on a face with no canvas.
    blank: wgpu::TextureView,
    picture: Option<Picture>,
}

/// Depth from the light, and what reads it.
struct ShadowMap {
    size: u32,
    view: wgpu::TextureView,
    frame: wgpu::BindGroup,
}

struct Picture {
    size: [u32; 2],
    multisampled: Option<wgpu::TextureView>,
    resolved: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Viewport {
    /// A view of `scene`.
    pub fn new(scene: SharedScene) -> Self {
        Self {
            scene,
            gpu: None,
            canvases: HashMap::new(),
        }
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
        // The scene is plain data, so a panic elsewhere can't leave it broken.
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
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        gpu.fit(size);
        let most = SHADOW_SIZE.min(limit);
        let shadow = scene.shadow_view(most);
        if let Some(shadow) = shadow.filter(|s| s.resolution != gpu.shadow_map.size) {
            gpu.shadow_map = gpu.shadow_map(shadow.resolution);
        }
        gpu.write_uniforms(cx, &scene, size, shadow);
        gpu.skins.load(cx, &gpu.layouts, &scene);
        gpu.made.load(cx, &scene);
        gpu.draw_scene(cx, &scene, &self.canvases, shadow.is_some());
        gpu.place(cx, scene.is_bright());
    }
}

impl Gpu {
    fn new(cx: &EffectContext<'_>) -> Self {
        let device = cx.device;
        let site = cx.site;
        // Lighting adds up in linear light. Half float keeps it from banding.
        let format = if cx.float_color_target() {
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
                concat!(include_str!("viewport.wgsl"), include_str!("sky.wgsl")).into(),
            ),
        });
        let instances = wgpu::VertexBufferLayout {
            array_stride: (FACE_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
                3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
            ],
        };
        let corners = wgpu::VertexBufferLayout {
            array_stride: (VERTEX_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                7 => Float32x3, 8 => Float32x3, 9 => Float32x3
            ],
        };
        let specks = wgpu::VertexBufferLayout {
            array_stride: (sky::SPARK_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4
            ],
        };
        let layouts = Layouts::new(device);
        let instances = [Some(instances)];
        let made = [instances[0].clone(), Some(corners)];
        let shadow = |vertex, fragment, buffers: &[_]| {
            let layouts = [&layouts.frame];
            shadow_pipeline(device, &shader, (vertex, fragment), &layouts, buffers)
        };
        let made_shadow = shadow("made_shadow_vs", None, &made);
        let made_thin_shadow = shadow("made_thin_vs", Some("thin_fs"), &made);
        let thin_shadow = shadow("thin_vs", Some("thin_fs"), &instances);
        let shadow = shadow("shadow_vs", None, &instances);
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
        let faces = draw(face, &on_faces, &instances, Depth::Solid);
        let clear_faces = draw(face, &on_faces, &instances, Depth::Clear);
        let made_face = ["made_vs", "face_fs"];
        let made = Made {
            faces: draw(made_face, &on_faces, &made, Depth::Solid),
            clear_faces: draw(made_face, &on_faces, &made, Depth::Clear),
            shadow: made_shadow,
            thin_shadow: made_thin_shadow,
            loaded: Vec::new(),
        };
        let grid = draw(["grid_vs", "grid_fs"], &shaded, &[], Depth::Veil);
        let ground = draw(["grid_vs", "ground_fs"], &shaded, &[], Depth::Beneath);
        let sky = draw(["sky_vs", "sky_fs"], &shaded, &[], Depth::Clear);
        let sparks = draw(
            ["spark_vs", "spark_fs"],
            &shaded,
            &[Some(specks)],
            Depth::Clear,
        );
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
        let shadow_frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-frame"),
            layout: &layouts.frame,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform.as_entire_binding(),
            }],
        });
        // Until something casts a shadow, any size will do.
        let skins = Skins::new(device, &shader, &layouts, target);
        let shadow_map = shadow_map(device, 1, &layouts, &frame_uniform, &shadow_sampler);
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
        Self {
            device: device.clone(),
            target_format: site.format,
            target_samples: site.samples,
            format,
            samples,
            shadow_frame,
            shadow_sampler,
            shadow,
            thin_shadow,
            shadow_map,
            skins,
            made,
            faces,
            clear_faces,
            grid,
            ground,
            sky,
            sparks,
            bloom: cx.float_color_target().then(|| Bloom::new(device)),
            layouts,
            place,
            // Keeps text readable on a face seen edge-on.
            canvas_sampler: sampler(16),
            picture_sampler: sampler(1),
            frame_uniform,
            place_uniform: uniform(8),
            // Zeroed by wgpu, so it is transparent.
            blank: texture(
                device,
                [1, 1],
                wgpu::TextureFormat::Rgba8Unorm,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING,
            ),
            picture: None,
        }
    }

    fn shadow_map(&self, size: u32) -> ShadowMap {
        shadow_map(
            &self.device,
            size,
            &self.layouts,
            &self.frame_uniform,
            &self.shadow_sampler,
        )
    }

    fn fit(&mut self, size: [u32; 2]) {
        if self.picture.as_ref().is_some_and(|p| p.size == size) {
            return;
        }
        if let Some(bloom) = &mut self.bloom {
            bloom.forget();
        }
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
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
            depth: texture(&self.device, size, DEPTH, self.samples, attachment),
        });
    }

    fn write_uniforms(
        &self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        size: [u32; 2],
        shadow: Option<ShadowView>,
    ) {
        let site = cx.site;
        let aspect = size[0] as f32 / size[1] as f32;
        let light = scene.light;
        let color = linear(light.color) * light.intensity;
        let stored_linear =
            site.format.is_srgb() || site.format == wgpu::TextureFormat::Rgba16Float;
        let encoded = f32::from(u8::from(!stored_linear));
        let mut frame = Vec::with_capacity(FRAME_FLOATS);
        frame.extend(scene.camera.view_projection(aspect).to_cols_array());
        let lines = f32::from(u8::from(scene.floor == Floor::Grid));
        frame.extend(scene.camera.eye().extend(lines).to_array());
        frame.extend(
            light
                .toward
                .normalize_or_zero()
                .extend(light.ambient)
                .to_array(),
        );
        frame.extend([color.x, color.y, color.z, encoded]);
        let matrix = shadow.map_or(Mat4::IDENTITY, |s| s.matrix);
        frame.extend(matrix.to_cols_array());
        frame.extend(shadow.map_or([0.0; 4], |s| {
            [1.0, s.apart / s.resolution as f32, s.texel, s.slope]
        }));
        frame.extend(scene.air(aspect));
        cx.write_buffer(&self.frame_uniform, 0, &bytes(&frame));
        let mut placed = site.rect.to_vec();
        let bright = match (scene.is_bright(), scene.sky.is_some()) {
            (false, _) => 0.0,
            (true, false) => 1.0,
            (true, true) => 2.0,
        };
        placed.extend([site.size[0] as f32, site.size[1] as f32, encoded, bright]);
        cx.write_buffer(&self.place_uniform, 0, &bytes(&placed));
    }

    fn draw_scene(
        &self,
        cx: &mut EffectContext<'_>,
        scene: &Scene3d,
        canvases: &HashMap<(usize, Face), Painted>,
        shadows: bool,
    ) {
        let Some(picture) = &self.picture else {
            return;
        };
        let mut instances = Vec::with_capacity(scene.cubes.len() * 6 * FACE_FLOATS);
        let mut parts = Vec::with_capacity(scene.cubes.len() * 6);
        let eye = scene.camera.eye();
        // See-through things, with how far away they are.
        let mut clear: Vec<(f32, Clear)> = Vec::new();
        for (index, cube) in scene.cubes.iter().enumerate() {
            if is_gone(cube.look) {
                continue;
            }
            let is_clear = is_clear(cube.look);
            let own = Part::of(&cube.shape);
            if is_clear {
                let all = parts.len()..parts.len() + own.len();
                clear.push((cube.position.distance(eye), Clear::Parts(all)));
            }
            for (face, part) in own {
                instances.extend(part.instance(face, cube));
                let view = canvases
                    .get(&(index, face))
                    .filter(|painted| painted.source.is_some())
                    .and_then(|painted| painted.painter.view())
                    .unwrap_or(&self.blank);
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("motion-canvas"),
                    layout: &self.layouts.picture,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.canvas_sampler),
                        },
                    ],
                });
                let made = match &cube.shape {
                    Shape::Made(form) => form.mesh().vertices_of(face).zip(self.made.find(form)),
                    _ => None,
                };
                parts.push(Drawn {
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
        if shadows {
            let mut pass = cx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("motion-shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_map.view,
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
            pass.set_bind_group(0, &self.shadow_frame, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            for (pipelines, thin) in [
                ([&self.shadow, &self.made.shadow], false),
                ([&self.thin_shadow, &self.made.thin_shadow], true),
            ] {
                let such = (0..parts.len()).filter(|at| parts[*at].is_clear == thin);
                self.draw_parts(&mut pass, pipelines, &parts, such, false);
            }
            self.skins.draw_shadows(&mut pass, &self.shadow_frame);
        }
        let (view, resolve_target) = match &picture.multisampled {
            Some(view) => (view, Some(&picture.resolved)),
            None => (&picture.resolved, None),
        };
        let sparks = scene.spark_instances();
        let count = (sparks.len() / sky::SPARK_FLOATS) as u32;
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
        // Every pipeline here that reads the frame reads it from the same place.
        pass.set_bind_group(0, &self.shadow_map.frame, &[]);
        if !parts.is_empty() {
            pass.set_vertex_buffer(0, buffer.slice(..));
            let solid = (0..parts.len()).filter(|at| !parts[*at].is_clear);
            let pipelines = [&self.faces, &self.made.faces];
            self.draw_parts(&mut pass, pipelines, &parts, solid, true);
        }
        self.skins.draw(&mut pass);
        if let Some(sky) = &scene.sky {
            let on_ground = sky.has_ground() && eye.y > 0.0 && scene.floor != Floor::None;
            if on_ground {
                pass.set_pipeline(&self.ground);
                pass.draw(0..6, 0..1);
            }
            pass.set_pipeline(&self.sky);
            pass.draw(0..3, 0..1);
            if !on_ground {
                self.draw_grid(&mut pass, scene.floor);
            }
        } else {
            self.draw_grid(&mut pass, scene.floor);
        }

        let skins = self.skins.clear().map(|at| {
            let middle = self.skins.middle(at);
            (middle.distance(eye), Clear::Skin(at))
        });
        clear.extend(skins);
        clear.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, thing) in clear {
            match thing {
                Clear::Skin(at) => self.skins.draw_clear(&mut pass, at),
                Clear::Parts(all) => {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    let pipelines = [&self.clear_faces, &self.made.clear_faces];
                    self.draw_parts(&mut pass, pipelines, &parts, all, true);
                }
            }
        }
        if let Some(sparks) = &sparks {
            pass.set_pipeline(&self.sparks);
            pass.set_vertex_buffer(0, sparks.slice(..));
            pass.draw(0..6, 0..count);
        }
    }

    /// Draw `those` of `parts`, whose instances are bound. The first pipeline is for
    /// what the shader makes the vertices of, and the second for forms.
    fn draw_parts(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: [&wgpu::RenderPipeline; 2],
        parts: &[Drawn],
        those: impl Iterator<Item = usize>,
        painted: bool,
    ) {
        let mut last = None;
        for at in those {
            let part = &parts[at];
            let made = part.form.is_some();
            if last != Some(made) {
                pass.set_pipeline(pipelines[usize::from(made)]);
                last = Some(made);
            }
            if let Some(form) = part.form {
                pass.set_vertex_buffer(1, self.made.loaded[form].1.slice(..));
            }
            if painted {
                pass.set_bind_group(1, &part.canvas, &[]);
            }
            pass.draw(part.vertices.clone(), at as u32..at as u32 + 1);
        }
    }

    fn draw_grid(&self, pass: &mut wgpu::RenderPass<'_>, floor: Floor) {
        if floor != Floor::None {
            pass.set_pipeline(&self.grid);
            pass.draw(0..6, 0..1);
        }
    }

    fn place(&mut self, cx: &mut EffectContext<'_>, bright: bool) {
        let Some(picture) = &self.picture else {
            return;
        };
        let bloom = self.bloom.as_mut().filter(|_| bright);
        let spilled = match bloom {
            Some(bloom) => bloom.draw(cx, &picture.resolved, picture.size),
            None => &self.blank,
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
                    resource: wgpu::BindingResource::TextureView(&picture.resolved),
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

/// Something see-through: a run of parts of shapes, or a model.
enum Clear {
    Parts(std::ops::Range<usize>),
    Skin(usize),
}

/// What the pipelines read. They share these, so that what is bound for one is
/// there for the next.
pub(crate) struct Layouts {
    /// `Frame` alone, for drawing the shadow map.
    pub frame: wgpu::BindGroupLayout,
    /// `Frame` and the shadow map.
    pub shaded: wgpu::BindGroupLayout,
    /// A picture on a surface.
    pub picture: wgpu::BindGroupLayout,
    /// Where the bones of a model are.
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
        let picture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let (vertex, fragment) = (wgpu::ShaderStages::VERTEX, wgpu::ShaderStages::FRAGMENT);
        let frame = (
            wgpu::ShaderStages::VERTEX_FRAGMENT,
            buffer(wgpu::BufferBindingType::Uniform),
        );
        let map = (fragment, picture(wgpu::TextureSampleType::Depth));
        let compares = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison);
        let color = picture(wgpu::TextureSampleType::Float { filterable: true });
        let filters = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let bones = buffer(wgpu::BufferBindingType::Storage { read_only: true });
        Self {
            frame: layout("motion-frame", &[frame]),
            shaded: layout("motion-shaded", &[frame, map, (fragment, compares)]),
            picture: layout("motion-picture", &[(fragment, color), (fragment, filters)]),
            pose: layout("motion-pose", &[(vertex, bones)]),
        }
    }
}

/// What a pipeline does with the depth buffer.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Depth {
    /// It has none.
    None,
    /// Hides what is behind it.
    Solid,
    /// The same, but gives way to anything that is just as far.
    Beneath,
    /// Lies on what is behind it.
    Veil,
    /// The same, and shows where something is just as far.
    Clear,
    /// Hides what is behind it, without being seen.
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
                // Enough for a tile that lies level with it, made of other triangles.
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

/// Without `groups`, what it reads follows from the shader.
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

/// An empty map, bound for the pipelines that shade.
fn shadow_map(
    device: &wgpu::Device,
    size: u32,
    layouts: &Layouts,
    frame: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> ShadowMap {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let view = texture(device, [size; 2], DEPTH, 1, usage);
    let frame = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("motion-frame"),
        layout: &layouts.shaded,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });
    ShadowMap { size, view, frame }
}

/// Depth alone, as the light sees it. The fragment entry leaves holes in it.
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
