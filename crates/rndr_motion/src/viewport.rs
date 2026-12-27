//! Draws a [`Scene3d`] at an effect slot, on the window's own device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::{Mat4, Vec4};
use rndr_core::{Color, Rect};
use rndr_paint::Scene;
use rndr_render::{wgpu, EffectContext, GpuEffect, ScenePainter};

use crate::scene::{Cube, Face, Floor, Scene3d, Shape};
use crate::shadow::ShadowView;
use crate::skin::Skins;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Four columns, a normal with a [`Part`], and a colour.
const FACE_FLOATS: usize = 24;
/// Most texels along each side of the shadow map.
const SHADOW_SIZE: u32 = 2048;
/// Two matrices and four vectors.
const FRAME_FLOATS: usize = 48;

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
}

impl Part {
    fn of(shape: Shape) -> &'static [(Face, Self)] {
        match shape {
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
            Shape::Bone => &[],
        }
    }

    fn vertices(self) -> u32 {
        match self {
            Self::Square | Self::Sheet => 6,
            Self::Top | Self::Bottom => 128 * 3,
            Self::Side => 128 * 6,
            Self::Ball => 128 * 64 * 6,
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
        place.to_cols_array().into_iter().chain(normal).chain(color)
    }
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
    faces: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    place: wgpu::RenderPipeline,
    canvas_sampler: wgpu::Sampler,
    picture_sampler: wgpu::Sampler,
    frame_uniform: wgpu::Buffer,
    place_uniform: wgpu::Buffer,
    /// Draws depth from the light.
    shadow: wgpu::RenderPipeline,
    shadow_sampler: wgpu::Sampler,
    shadow_frame: wgpu::BindGroup,
    shadow_map: ShadowMap,
    skins: Skins,
    /// Stands in on a face with no canvas.
    blank: wgpu::TextureView,
    picture: Option<Picture>,
}

/// Depth from the light, and what reads it.
struct ShadowMap {
    size: u32,
    view: wgpu::TextureView,
    skin_frame: wgpu::BindGroup,
    face_frame: wgpu::BindGroup,
    grid_frame: wgpu::BindGroup,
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
        gpu.skins.load(cx, &scene);
        gpu.draw_scene(cx, &scene, &self.canvases, shadow.is_some());
        gpu.place(cx);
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
            source: wgpu::ShaderSource::Wgsl(include_str!("viewport.wgsl").into()),
        });
        let instances = wgpu::VertexBufferLayout {
            array_stride: (FACE_FLOATS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4, 1 => Float32x4, 2 => Float32x4,
                3 => Float32x4, 4 => Float32x4, 5 => Float32x4
            ],
        };
        let shadow = shadow_pipeline(device, &shader, "shadow_vs", &[Some(instances.clone())]);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let faces = pipeline(
            device,
            &shader,
            ["face_vs", "face_fs"],
            &[Some(instances.clone())],
            (format, samples),
            Some(true),
        );
        let grid = pipeline(
            device,
            &shader,
            ["grid_vs", "grid_fs"],
            &[],
            (format, samples),
            Some(false),
        );
        let place = pipeline(
            device,
            &shader,
            ["place_vs", "place_fs"],
            &[],
            (site.format, site.samples),
            None,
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
            layout: &shadow.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_uniform.as_entire_binding(),
            }],
        });
        // Until something casts a shadow, any size will do.
        let skins = Skins::new(device, &shader, (format, samples), &frame_uniform);
        let shaded = [&faces, &grid, &skins.faces];
        let shadow_map = shadow_map(device, 1, shaded, &frame_uniform, &shadow_sampler);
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
            shadow_map,
            skins,
            faces,
            grid,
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
            [&self.faces, &self.grid, &self.skins.faces],
            &self.frame_uniform,
            &self.shadow_sampler,
        )
    }

    fn fit(&mut self, size: [u32; 2]) {
        if self.picture.as_ref().is_some_and(|p| p.size == size) {
            return;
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
        cx.write_buffer(&self.frame_uniform, 0, &bytes(&frame));
        let mut placed = site.rect.to_vec();
        placed.extend([site.size[0] as f32, site.size[1] as f32, encoded, 0.0]);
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
        let layout = self.faces.get_bind_group_layout(1);
        let mut instances = Vec::with_capacity(scene.cubes.len() * 6 * FACE_FLOATS);
        let mut parts = Vec::with_capacity(scene.cubes.len() * 6);
        for (index, cube) in scene.cubes.iter().enumerate() {
            for &(face, part) in Part::of(cube.shape) {
                instances.extend(part.instance(face, cube));
                let view = canvases
                    .get(&(index, face))
                    .filter(|painted| painted.source.is_some())
                    .and_then(|painted| painted.painter.view())
                    .unwrap_or(&self.blank);
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("motion-canvas"),
                    layout: &layout,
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
                parts.push((part.vertices(), bind));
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
            pass.set_pipeline(&self.shadow);
            pass.set_bind_group(0, &self.shadow_frame, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            for (at, (vertices, _)) in (0u32..).zip(&parts) {
                pass.draw(0..*vertices, at..at + 1);
            }
            self.skins.draw_shadows(&mut pass);
        }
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
        if !parts.is_empty() {
            pass.set_pipeline(&self.faces);
            pass.set_bind_group(0, &self.shadow_map.face_frame, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            for (at, (vertices, bind)) in (0u32..).zip(&parts) {
                pass.set_bind_group(1, bind, &[]);
                pass.draw(0..*vertices, at..at + 1);
            }
        }
        self.skins.draw(&mut pass, &self.shadow_map.skin_frame);
        if scene.floor != Floor::None {
            pass.set_pipeline(&self.grid);
            pass.set_bind_group(0, &self.shadow_map.grid_frame, &[]);
            pass.draw(0..6, 0..1);
        }
    }

    fn place(&self, cx: &mut EffectContext<'_>) {
        let Some(picture) = &self.picture else {
            return;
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
            ],
        });
        let mut pass = cx.begin_pass();
        pass.set_pipeline(&self.place);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..6, 0..1);
    }
}

/// `depth` is whether to write the depth buffer. `None` has none.
pub(crate) fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    (format, samples): (wgpu::TextureFormat, u32),
    depth: Option<bool>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: None,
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
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: depth.map(|write| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(write),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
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
    [faces, grid, skins]: [&wgpu::RenderPipeline; 3],
    frame: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> ShadowMap {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let view = texture(device, [size; 2], DEPTH, 1, usage);
    let bind = |pipeline: &wgpu::RenderPipeline| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-frame"),
            layout: &pipeline.get_bind_group_layout(0),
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
        })
    };
    ShadowMap {
        size,
        face_frame: bind(faces),
        grid_frame: bind(grid),
        skin_frame: bind(skins),
        view,
    }
}

/// Depth alone, as the light sees it.
pub(crate) fn shadow_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    vertex: &str,
    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: None,
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn texture(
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
fn linear(color: Color) -> Vec4 {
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
