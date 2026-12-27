//! Draws models, bent by their bones.

use std::sync::Arc;

use glam::Vec3;
use rndr_render::{wgpu, EffectContext};

use crate::model::{Model, Piece};
use crate::scene::Scene3d;
use crate::viewport::{
    bytes, is_clear, is_gone, look_of, pipeline, shadow_pipeline, Depth, Layouts,
};

/// `SkinIn` in viewport.wgsl.
const VERTEX: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Float32x3, 2 => Float32x2,
    3 => Float32x4, 4 => Uint16x4, 5 => Float32x4
];
const VERTEX_BYTES: usize = 72;
const LOOK: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4];
const LOOK_BYTES: usize = 32;
/// What all of a model is like.
const WHOLE: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![8 => Float32x4];
const WHOLE_BYTES: usize = 16;
/// How far triangles sink below the surface they stand for, in the world.
const DIP: f32 = 0.004;

/// Everything that draws models.
pub(crate) struct Skins {
    faces: wgpu::RenderPipeline,
    /// For what is see-through: first only its depth, or what is inside it and
    /// behind it would show through too.
    nearest: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    thin_shadow: wgpu::RenderPipeline,
    picture: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The models in the scene, uploaded once.
    loaded: Vec<Loaded>,
    /// What to draw this time: an index in `loaded`, and how it is bent.
    shown: Vec<Shown>,
}

struct Shown {
    model: usize,
    face: Face,
    pose: wgpu::BindGroup,
    /// `SkinIn.whole` in viewport.wgsl.
    whole: wgpu::Buffer,
    is_clear: bool,
    is_gone: bool,
    /// About where it is.
    middle: Vec3,
}

/// The pieces of a model whose face isn't as it was made.
struct Face {
    model: Arc<Model>,
    /// How strong each shape is.
    weights: Vec<f32>,
    /// In place of the vertices of each piece that a shape changes.
    pieces: Vec<Option<wgpu::Buffer>>,
}

struct Loaded {
    model: Arc<Model>,
    pieces: Vec<LoadedPiece>,
}

struct LoadedPiece {
    /// What is in `vertices`, when shapes can change it.
    plain: Vec<u8>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    look: wgpu::Buffer,
    count: u32,
    picture: wgpu::BindGroup,
}

impl Skins {
    pub fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layouts: &Layouts,
        target: (wgpu::TextureFormat, u32),
    ) -> Self {
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: LOOK_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &LOOK,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: WHOLE_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &WHOLE,
            }),
        ];
        let entries = ["skin_vs", "skin_fs"];
        let groups = [&layouts.shaded, &layouts.pose, &layouts.picture];
        let draw = |depth| pipeline(device, shader, entries, &groups, &buffers, target, depth);
        let groups = [&layouts.frame, &layouts.pose];
        let shadow = |entries| shadow_pipeline(device, shader, entries, &groups, &buffers);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("motion-skin"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        Self {
            faces: draw(Depth::Solid),
            nearest: draw(Depth::Unseen),
            clear: draw(Depth::Clear),
            shadow: shadow(("skin_shadow_vs", None)),
            thin_shadow: shadow(("skin_thin_vs", Some("thin_fs"))),
            picture: layouts.picture.clone(),
            sampler,
            loaded: Vec::new(),
            shown: Vec::new(),
        }
    }

    /// Get ready to draw the models of `scene`, and forget those that are gone.
    pub fn load(&mut self, cx: &EffectContext<'_>, layouts: &Layouts, scene: &Scene3d) {
        let used = |model: &Arc<Model>| scene.skins.iter().any(|s| Arc::ptr_eq(&s.model, model));
        self.loaded.retain(|loaded| used(&loaded.model));
        let mut last: Vec<Face> = self.shown.drain(..).map(|shown| shown.face).collect();
        for skin in &scene.skins {
            let Some(boxes) = skin.boxes(&scene.cubes) else {
                continue;
            };
            // Its first bone says what all of it is like.
            let whole = skin.bones.first().and_then(|at| scene.cubes.get(*at));
            let look = whole.map_or_else(Default::default, |cube| cube.look);
            let known = |l: &Loaded| Arc::ptr_eq(&l.model, &skin.model);
            let model = self.loaded.iter().position(known).unwrap_or_else(|| {
                let loaded = self.upload(cx, &skin.model);
                self.loaded.push(loaded);
                self.loaded.len() - 1
            });
            // Most of the time a face is as it was the last time.
            let same = |f: &Face| Arc::ptr_eq(&f.model, &skin.model) && f.weights == skin.morphs;
            let face = last.iter().position(same).map(|at| last.swap_remove(at));
            let face = face.unwrap_or_else(|| Face {
                model: Arc::clone(&skin.model),
                weights: skin.morphs.clone(),
                pieces: self.loaded[model].shaped(cx, &skin.morphs),
            });
            let pose = skin.model.pose(&boxes);
            let pose: Vec<f32> = pose.iter().flat_map(|m| m.to_cols_array()).collect();
            let usage = wgpu::BufferUsages::STORAGE;
            let pose = buffer(cx, "motion-pose", &bytes(&pose), usage);
            let pose = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion-pose"),
                layout: &layouts.pose,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pose.as_entire_binding(),
                }],
            });
            let vertex = wgpu::BufferUsages::VERTEX;
            self.shown.push(Shown {
                model,
                face,
                pose,
                whole: buffer(cx, "motion-whole", &bytes(&look_of(look)), vertex),
                is_clear: is_clear(look),
                is_gone: is_gone(look),
                middle: whole.map_or(Vec3::ZERO, |cube| cube.position),
            });
        }
    }

    /// Draw what is solid. The frame is bound already.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let mut solid = self.shown.iter().filter(|shown| !shown.is_clear).peekable();
        if solid.peek().is_some() {
            pass.set_pipeline(&self.faces);
        }
        for shown in solid {
            self.draw_one(pass, shown, true);
        }
    }

    /// Which are see-through.
    pub fn clear(&self) -> impl Iterator<Item = usize> + '_ {
        let all = self.shown.iter().enumerate();
        let clear = all.filter(|(_, shown)| shown.is_clear && !shown.is_gone);
        clear.map(|(at, _)| at)
    }

    /// About where one of them is.
    pub fn middle(&self, at: usize) -> Vec3 {
        self.shown[at].middle
    }

    /// Draw one that is see-through.
    pub fn draw_clear(&self, pass: &mut wgpu::RenderPass<'_>, at: usize) {
        for pipeline in [&self.nearest, &self.clear] {
            pass.set_pipeline(pipeline);
            self.draw_one(pass, &self.shown[at], true);
        }
    }

    pub fn draw_shadows(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) {
        for shown in self.shown.iter().filter(|shown| !shown.is_gone) {
            pass.set_pipeline(if shown.is_clear {
                &self.thin_shadow
            } else {
                &self.shadow
            });
            pass.set_bind_group(0, frame, &[]);
            self.draw_one(pass, shown, false);
        }
    }

    fn draw_one(&self, pass: &mut wgpu::RenderPass<'_>, shown: &Shown, pictures: bool) {
        pass.set_bind_group(1, &shown.pose, &[]);
        pass.set_vertex_buffer(2, shown.whole.slice(..));
        let pieces = self.loaded[shown.model].pieces.iter();
        for (piece, shaped) in pieces.zip(&shown.face.pieces) {
            if pictures {
                pass.set_bind_group(2, &piece.picture, &[]);
            }
            piece.draw(pass, shaped.as_ref());
        }
    }

    fn upload(&self, cx: &EffectContext<'_>, model: &Arc<Model>) -> Loaded {
        // A picture that can't be read is left out, and the colour shows.
        let pictures = model.pictures.iter();
        let pictures: Vec<_> = pictures.map(|file| picture(cx, file)).collect();
        let white = upload_levels(cx, &[(1, 1, vec![255; 4])]);
        let pieces = model.pieces.iter().map(|piece| {
            let found = piece.picture.and_then(|at| pictures.get(at)?.as_ref());
            self.upload_piece(cx, piece, found.unwrap_or(&white))
        });
        Loaded {
            model: Arc::clone(model),
            pieces: pieces.collect(),
        }
    }

    fn upload_piece(
        &self,
        cx: &EffectContext<'_>,
        piece: &Piece,
        picture: &wgpu::TextureView,
    ) -> LoadedPiece {
        let mut vertices = Vec::with_capacity(piece.vertices.len() * VERTEX_BYTES);
        for v in &piece.vertices {
            let before = [v.at.to_array(), v.normal.to_array()].concat();
            let before = before.into_iter().chain(v.uv.to_array());
            let before = before.chain(v.color.to_array());
            vertices.extend(before.flat_map(f32::to_le_bytes));
            vertices.extend(v.binds.into_iter().flat_map(u16::to_le_bytes));
            vertices.extend(v.shares.to_array().into_iter().flat_map(f32::to_le_bytes));
        }
        let indices: Vec<u8> = piece.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let two_sided = f32::from(u8::from(piece.two_sided));
        let mut look = piece.color.to_array().to_vec();
        look.extend([piece.cutoff, two_sided, DIP, 0.0]);
        let picture = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-skin"),
            layout: &self.picture,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(picture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let vertex = wgpu::BufferUsages::VERTEX;
        LoadedPiece {
            vertices: buffer(cx, "motion-skin", &vertices, vertex),
            indices: buffer(cx, "motion-skin", &indices, wgpu::BufferUsages::INDEX),
            look: buffer(cx, "motion-skin", &bytes(&look), vertex),
            count: piece.indices.len() as u32,
            picture,
            plain: if piece.morphs.is_empty() {
                Vec::new()
            } else {
                vertices
            },
        }
    }
}

impl Loaded {
    /// The vertices of each piece that shapes as strong as `weights` change.
    fn shaped(&self, cx: &EffectContext<'_>, weights: &[f32]) -> Vec<Option<wgpu::Buffer>> {
        let pieces = self.model.pieces.iter().zip(&self.pieces);
        let shaped = pieces.map(|(piece, loaded)| {
            let shaped = piece.shaped(weights)?;
            let mut vertices = loaded.plain.clone();
            let all = vertices.as_chunks_mut::<VERTEX_BYTES>().0;
            for (vertex, shaped) in all.iter_mut().zip(shaped) {
                let numbers = shaped.iter().flat_map(|v| v.to_array());
                for (into, number) in vertex.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
                    *into = number.to_le_bytes();
                }
            }
            let usage = wgpu::BufferUsages::VERTEX;
            Some(buffer(cx, "motion-face", &vertices, usage))
        });
        shaped.collect()
    }
}

impl LoadedPiece {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, shaped: Option<&wgpu::Buffer>) {
        pass.set_vertex_buffer(0, shaped.unwrap_or(&self.vertices).slice(..));
        pass.set_vertex_buffer(1, self.look.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.count, 0, 0..1);
    }
}

fn buffer(
    cx: &EffectContext<'_>,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let buffer = cx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: contents.len() as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    cx.queue.write_buffer(&buffer, 0, contents);
    buffer
}

/// Width, height and RGBA.
type Level = (u32, u32, Vec<u8>);

fn picture(cx: &EffectContext<'_>, file: &[u8]) -> Option<wgpu::TextureView> {
    let raster = rndr_render::decode(file).ok()?;
    let limit = cx.device.limits().max_texture_dimension_2d;
    let mut levels: Vec<Level> = vec![(raster.width, raster.height, raster.rgba)];
    while let Some(next) = levels.last().and_then(half) {
        // Too large to upload, so start smaller.
        if levels.last().is_some_and(|(w, h, _)| *w.max(h) > limit) {
            levels.clear();
        }
        levels.push(next);
    }
    Some(upload_levels(cx, &levels))
}

/// Half as wide and high. Far away, whole pictures would shimmer.
fn half((width, height, rgba): &Level) -> Option<Level> {
    if *width.max(height) <= 1 {
        return None;
    }
    let size = [(width / 2).max(1), (height / 2).max(1)];
    let texel = |x: u32, y: u32, channel: u32| {
        let (x, y) = (x.min(width - 1) as usize, y.min(height - 1) as usize);
        u32::from(rgba[(y * *width as usize + x) * 4 + channel as usize])
    };
    let mut small = Vec::with_capacity((size[0] * size[1] * 4) as usize);
    for y in 0..size[1] {
        for x in 0..size[0] {
            for channel in 0..4 {
                let all = [(0, 0), (1, 0), (0, 1), (1, 1)];
                let sum = all.map(|(a, b)| texel(x * 2 + a, y * 2 + b, channel));
                small.push((sum.iter().sum::<u32>() / 4) as u8);
            }
        }
    }
    Some((size[0], size[1], small))
}

fn upload_levels(cx: &EffectContext<'_>, levels: &[Level]) -> wgpu::TextureView {
    let extent = |width, height| wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let (width, height, _) = levels[0];
    let texture = cx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-picture"),
        size: extent(width, height),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip_level, (width, height, rgba)) in (0u32..).zip(levels) {
        let to = wgpu::TexelCopyTextureInfo {
            mip_level,
            ..texture.as_image_copy()
        };
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        };
        cx.queue
            .write_texture(to, rgba, layout, extent(*width, *height));
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
