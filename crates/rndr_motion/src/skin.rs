//! Draws glTF/FBX models with skeletal skinning, morph targets, and full PBR texture maps.

mod fold;

use crate::rndr_fold::Views;
use fold::{Geometry, Work};

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use rndr_render::{wgpu, EffectContext};

use crate::document::Look;
use crate::model::{Model, Piece, Stuff};
use crate::scene::{Scene3d, ViewMode};
use crate::viewport::{
    bytes, gbuf_pipeline, is_clear, is_gone, look_of, pipeline, shadow_pipeline, velocity_pipeline,
    Depth, Layouts,
};

/// Live GPU residency telemetry for skinned [`Model`] caches owned by a [`Viewport`](crate::Viewport).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResidentSkinStats {
    /// Number of distinct [`Model`] instances currently resident on the GPU.
    pub loaded_model_count: usize,
    /// Total mesh pieces currently resident across all loaded models.
    pub loaded_piece_count: usize,
    /// Total triangles currently resident across all loaded model pieces.
    pub loaded_triangle_count: usize,
    /// Number of decoded PBR textures currently resident across all loaded models.
    pub loaded_texture_count: usize,
    /// Total GPU memory bytes occupied by resident skin vertex, index, morph, material, and texture data.
    pub loaded_gpu_bytes: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum SkinView {
    Camera,
    Cascade(usize),
    /// The lamp planner selects whole models independently of camera visibility.
    Lamp,
}

/// `SkinIn` per-vertex attributes in `viewport.wgsl`:
/// position(3) + normal(3) + uv(2) + color(4) + binds(4xu16) + shares(4) + tangent(4) + uv1(2) = 96 bytes.
const VERTEX: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32x2,
    3 => Float32x4,
    4 => Uint16x4,
    5 => Float32x4,
    6 => Float32x4,
    9 => Float32x2
];
const VERTEX_BYTES: usize = 96;
/// Whole-character Look override: `whole(4)` + `whole_pbr(4)` = 32 bytes.
const WHOLE: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
    7 => Float32x4,
    8 => Float32x4
];
const WHOLE_BYTES: usize = 32;
/// How far triangles sink below the surface they stand for, in the world.
const DIP: f32 = 0.004;

/// Everything that draws skinned PBR models.
pub(crate) struct Skins {
    faces: wgpu::RenderPipeline,
    /// Hair, with as many samples of each pixel as it covers.
    strands: wgpu::RenderPipeline,
    /// Depth prepass for see-through characters so interior limbs do not double-blend.
    nearest: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    /// 1x variants used when drawing clear skins over the 1x HDR SSR+Fog composite target.
    nearest_1x: wgpu::RenderPipeline,
    clear_1x: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    thin_shadow: wgpu::RenderPipeline,
    /// Alpha-tested depth prepass / shadow pipeline for `alphaMode: MASK` pieces.
    cutout_depth: wgpu::RenderPipeline,
    /// 1x G-buffer prepass writing normal, roughness, and F0 for SSR.
    gbuf: wgpu::RenderPipeline,
    /// Lazily created `(solid, cutout)` per-bone screen-space velocity pipelines for TAA.
    velocity: Option<(wgpu::RenderPipeline, wgpu::RenderPipeline)>,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Uploaded models in the scene, cached by `Arc<Model>` identity.
    loaded: Vec<Loaded>,
    wireframe: bool,
    /// Per-frame active model instances.
    shown: Vec<Shown>,
}

struct Shown {
    model: usize,
    model_ref: Arc<Model>,
    face: Arc<[Option<wgpu::Buffer>]>,
    schedule: Vec<Work>,
    pose_bytes: Vec<u8>,
    whole_bytes: [u32; 8],
    pose: wgpu::BindGroup,
    prev_pose: wgpu::BindGroup,
    /// `SkinIn.whole` + `SkinIn.whole_pbr` in `viewport.wgsl`.
    whole: wgpu::Buffer,
    is_clear: bool,
    has_blend: bool,
    is_gone: bool,
    middle: Vec3,
}

/// Morph-target deformed vertex buffers for a model instance.
struct Face {
    used: bool,
    pieces: Arc<[Option<wgpu::Buffer>]>,
}

struct Loaded {
    model: Arc<Model>,
    pieces: Vec<LoadedPiece>,
    /// Exact morph-weight bits, scoped to this model and vertex layout.
    faces: HashMap<Vec<u32>, Face>,
    texture_count: usize,
    texture_bytes: usize,
}

struct LoadedPiece {
    geometry: Geometry,
    material: wgpu::BindGroup,
    material_uniform_bytes: usize,
    blend: bool,
    has_cutoff: bool,
    /// Whether it is strands, which cover a part of a pixel.
    is_hair: bool,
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
                array_stride: WHOLE_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &WHOLE,
            }),
        ];
        let entries = ["skin_vs", "skin_fs"];
        let groups = [&layouts.shaded, &layouts.pose, &layouts.pbr_material];
        let draw = |depth| pipeline(device, shader, entries, &groups, &buffers, target, depth);
        let draw_1x = |depth| {
            pipeline(
                device,
                shader,
                entries,
                &groups,
                &buffers,
                (target.0, 1),
                depth,
            )
        };
        let shadow_groups = [&layouts.frame, &layouts.pose];
        let shadow = |entries| shadow_pipeline(device, shader, entries, &shadow_groups, &buffers);
        let cutout_groups = [&layouts.frame, &layouts.pose, &layouts.pbr_material];
        let cutout_depth = shadow_pipeline(
            device,
            shader,
            ("skin_cutout_depth_vs", Some("skin_cutout_depth_fs")),
            &cutout_groups,
            &buffers,
        );
        let gbuf = gbuf_pipeline(
            device,
            shader,
            ["skin_gbuf_vs", "skin_gbuf_fs"],
            &cutout_groups,
            &buffers,
        );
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
            strands: pipeline(
                device,
                shader,
                ["skin_vs", "strand_fs"],
                &groups,
                &buffers,
                target,
                Depth::Solid,
            ),
            nearest: draw(Depth::Unseen),
            clear: draw(Depth::Clear),
            nearest_1x: draw_1x(Depth::Unseen),
            clear_1x: draw_1x(Depth::Clear),
            shadow: shadow(("skin_shadow_vs", None)),
            thin_shadow: shadow(("skin_thin_vs", Some("thin_fs"))),
            cutout_depth,
            gbuf,
            velocity: None,
            material_layout: layouts.pbr_material.clone(),
            sampler,
            loaded: Vec::new(),
            wireframe: false,
            shown: Vec::new(),
        }
    }

    /// Prepare all models in `scene` for drawing and drop those no longer present.
    pub fn load(
        &mut self,
        cx: &EffectContext<'_>,
        layouts: &Layouts,
        scene: &Scene3d,
        views: &Views,
    ) {
        let used = |model: &Arc<Model>| scene.skins.iter().any(|s| Arc::ptr_eq(&s.model, model));
        self.loaded.retain(|loaded| used(&loaded.model));
        let wireframe = scene.view_mode == ViewMode::Wireframe;
        if self.wireframe != wireframe {
            // Cached morph buffers must agree with the vertex order. Retain the
            // expensive textures, materials and pipelines across mode changes.
            self.wireframe = wireframe;
            self.shown.clear();
            for loaded in &mut self.loaded {
                loaded.faces.clear();
                for (original, piece) in loaded.model.pieces.iter().zip(&mut loaded.pieces) {
                    piece.geometry = Geometry::upload(cx, original, wireframe);
                }
            }
        }
        // Match previous instances by slot + model identity (falling back to any unclaimed
        // matching model if actors reordered) so per-bone velocity stays exact across frames.
        let mut old_shown: Vec<Option<Shown>> = std::mem::take(&mut self.shown)
            .into_iter()
            .map(Some)
            .collect();
        self.shown.reserve(scene.skins.len());
        for (slot, skin) in scene.skins.iter().enumerate() {
            let Some(boxes) = skin.boxes(&scene.cubes) else {
                continue;
            };
            let whole = skin.bones.first().and_then(|at| scene.cubes.get(*at));
            let look = whole.map_or_else(Look::default, |cube| cube.look);
            let known = |l: &Loaded| Arc::ptr_eq(&l.model, &skin.model);
            let model = self.loaded.iter().position(known).unwrap_or_else(|| {
                let loaded = self.upload(cx, &skin.model);
                self.loaded.push(loaded);
                self.loaded.len() - 1
            });
            let face = self.loaded[model].face(cx, &skin.morphs);
            let mut previous = if old_shown
                .get(slot)
                .and_then(|o| o.as_ref())
                .is_some_and(|old| Arc::ptr_eq(&old.model_ref, &skin.model))
            {
                old_shown[slot].take()
            } else if let Some(found) = old_shown.iter_mut().find(|o| {
                o.as_ref()
                    .is_some_and(|old| Arc::ptr_eq(&old.model_ref, &skin.model))
            }) {
                found.take()
            } else {
                old_shown.get_mut(slot).and_then(Option::take)
            };
            let same_model = previous
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(&old.model_ref, &skin.model));
            let pose = skin.model.pose(&boxes);
            // Reuse scratch capacity by slot, never last frame's decisions.
            let mut schedule = previous
                .as_mut()
                .map(|old| std::mem::take(&mut old.schedule))
                .unwrap_or_default();
            let pieces = &self.loaded[model].pieces;
            schedule.resize_with(pieces.len(), Work::default);
            for (piece, work) in pieces.iter().zip(&mut schedule) {
                piece.geometry.schedule(&pose, views, work);
            }
            let pose: Vec<f32> = pose.iter().flat_map(|m| m.to_cols_array()).collect();
            let pose_bytes = bytes(&pose);
            let pose = if let Some(old) = previous.as_ref().filter(|p| p.pose_bytes == pose_bytes) {
                old.pose.clone()
            } else {
                let pose = buffer(cx, "motion-pose", &pose_bytes, wgpu::BufferUsages::STORAGE);
                cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("motion-pose"),
                    layout: &layouts.pose,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: pose.as_entire_binding(),
                    }],
                })
            };
            let prev_pose = if !scene.camera_cut && same_model {
                previous
                    .as_ref()
                    .filter(|old| old.pose_bytes.len() == pose_bytes.len())
                    .map_or_else(|| pose.clone(), |old| old.pose.clone())
            } else {
                pose.clone()
            };
            let [opacity, glow, shine, _] = look_of(look);
            let whole_floats = [
                opacity,
                glow,
                shine,
                look.metallic,
                look.roughness.unwrap_or(-1.0),
                look.clearcoat,
                0.0,
                0.0,
            ];
            let whole_bytes = whole_floats.map(f32::to_bits);
            let whole_buffer = match previous {
                Some(old) if old.whole_bytes == whole_bytes => old.whole,
                _ => buffer(
                    cx,
                    "motion-whole",
                    &bytes(&whole_floats),
                    wgpu::BufferUsages::VERTEX,
                ),
            };
            let has_blend = self.loaded[model].pieces.iter().any(|p| p.blend);
            self.shown.push(Shown {
                model,
                model_ref: Arc::clone(&skin.model),
                face,
                pose,
                prev_pose,
                schedule,
                pose_bytes,
                whole_bytes,
                whole: whole_buffer,
                is_clear: is_clear(look),
                has_blend,
                is_gone: is_gone(look),
                middle: whole.map_or(Vec3::ZERO, |cube| cube.position),
            });
        }
        // Keep at most the distinct expressions used by this frame.
        for loaded in &mut self.loaded {
            loaded.faces.retain(|_, f| std::mem::take(&mut f.used));
        }
    }

    /// Draw opaque skinned pieces. Group 0 (frame) is already bound.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let all = self.shown.iter();
        let solid = all.filter(|shown| !shown.is_clear && !shown.is_gone);
        let solid: Vec<&Shown> = solid.collect();
        if solid.is_empty() {
            return;
        }
        pass.set_pipeline(&self.faces);
        for shown in &solid {
            self.draw_one(pass, shown, SkinView::Camera, true, |p| {
                !p.blend && !p.is_hair
            });
        }
        let has_hair = |shown: &&&Shown| self.loaded[shown.model].pieces.iter().any(|p| p.is_hair);
        let mut hair = solid.iter().filter(has_hair).peekable();
        if hair.peek().is_some() {
            pass.set_pipeline(&self.strands);
        }
        for shown in hair {
            self.draw_one(pass, shown, SkinView::Camera, true, |p| p.is_hair);
        }
    }

    /// Indices of transparent skinned models (either whole-model clear or containing BLEND pieces).
    pub fn clear(&self) -> impl Iterator<Item = usize> + '_ {
        let all = self.shown.iter().enumerate();
        let clear = all.filter(|(_, shown)| (shown.is_clear || shown.has_blend) && !shown.is_gone);
        clear.map(|(at, _)| at)
    }

    /// Approximate world position of transparent model `at`.
    pub fn middle(&self, at: usize) -> Vec3 {
        self.shown[at].middle
    }

    /// Draw transparent skinned model `at` with depth-only prepass to prevent self-overlap.
    pub fn draw_clear(&self, pass: &mut wgpu::RenderPass<'_>, at: usize) {
        self.draw_clear_with(pass, at, &self.nearest, &self.clear);
    }

    /// Draw transparent skinned model `at` onto the 1x post-SSR/post-Fog HDR target.
    pub fn draw_clear_1x(&self, pass: &mut wgpu::RenderPass<'_>, at: usize) {
        self.draw_clear_with(pass, at, &self.nearest_1x, &self.clear_1x);
    }

    fn draw_clear_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        at: usize,
        nearest: &wgpu::RenderPipeline,
        clear: &wgpu::RenderPipeline,
    ) {
        let shown = &self.shown[at];
        if shown.is_clear {
            for pipeline in [nearest, clear] {
                pass.set_pipeline(pipeline);
                self.draw_one(pass, shown, SkinView::Camera, true, |_| true);
            }
        } else {
            pass.set_pipeline(clear);
            self.draw_one(pass, shown, SkinView::Camera, true, |p| p.blend);
        }
    }

    /// Draw the shadow-casting models whose number `which` accepts into a shadow map pass.
    pub fn draw_shadows(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
        view: SkinView,
        which: impl Fn(usize) -> bool,
    ) {
        let those = self.shown.iter().enumerate();
        let those = those.filter(|(at, shown)| !shown.is_gone && which(*at));
        for (_, shown) in those {
            if shown.is_clear {
                pass.set_pipeline(&self.thin_shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, view, false, |_| true);
                continue;
            }
            let pieces = &self.loaded[shown.model].pieces;
            if pieces.iter().any(|p| !p.blend && !p.has_cutoff) {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, view, false, |p| !p.blend && !p.has_cutoff);
            }
            if pieces.iter().any(|p| p.has_cutoff) {
                pass.set_pipeline(&self.cutout_depth);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, view, true, |p| p.has_cutoff);
            }
            if shown.has_blend {
                pass.set_pipeline(&self.thin_shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, view, false, |p| p.blend);
            }
        }
    }

    /// Draw opaque and alpha-cutout models into the 1x camera depth prepass for GTAO.
    pub fn draw_depth_prepass(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) {
        for shown in self
            .shown
            .iter()
            .filter(|shown| !shown.is_clear && !shown.is_gone)
        {
            let pieces = &self.loaded[shown.model].pieces;
            if pieces.iter().any(|p| !p.blend && !p.has_cutoff) {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, SkinView::Camera, false, |p| {
                    !p.blend && !p.has_cutoff
                });
            }
            if pieces.iter().any(|p| p.has_cutoff) {
                pass.set_pipeline(&self.cutout_depth);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, SkinView::Camera, true, |p| p.has_cutoff);
            }
        }
    }

    /// Draw transparent skinned models and blended pieces into the 1x depth buffer before PostFX.
    pub fn draw_clear_depth_prepass(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
    ) {
        for shown in self.shown.iter().filter(|shown| !shown.is_gone) {
            if shown.is_clear {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, SkinView::Camera, false, |_| true);
            } else if shown.has_blend {
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, frame, &[]);
                self.draw_one(pass, shown, SkinView::Camera, false, |p| p.blend);
            }
        }
    }

    /// Draw opaque and alpha-cutout models into the 1x G-buffer + depth prepass for SSR.
    pub fn draw_gbuf(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) {
        let mut solid = self
            .shown
            .iter()
            .filter(|shown| !shown.is_clear && !shown.is_gone)
            .peekable();
        if solid.peek().is_none() {
            return;
        }
        pass.set_pipeline(&self.gbuf);
        pass.set_bind_group(0, frame, &[]);
        for shown in solid {
            self.draw_one(pass, shown, SkinView::Camera, true, |p| !p.blend);
        }
    }

    /// Lazily create the `(solid, cutout)` per-bone screen-space velocity pipelines for TAA.
    pub fn ensure_velocity(
        &mut self,
        device: &wgpu::Device,
        velocity_shader: &wgpu::ShaderModule,
        vel_frame_layout: &wgpu::BindGroupLayout,
        layouts: &Layouts,
    ) {
        if self.velocity.is_some() {
            return;
        }
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: VERTEX_BYTES as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &VERTEX,
        })];
        let solid_groups = [vel_frame_layout, &layouts.pose, &layouts.pose];
        let solid = velocity_pipeline(
            device,
            velocity_shader,
            ["skin_velocity_vs", "velocity_fs"],
            &solid_groups,
            &buffers,
        );
        let cutout_groups = [
            vel_frame_layout,
            &layouts.pose,
            &layouts.pose,
            &layouts.pbr_material,
        ];
        let cutout = velocity_pipeline(
            device,
            velocity_shader,
            ["skin_cutout_velocity_vs", "skin_cutout_velocity_fs"],
            &cutout_groups,
            &buffers,
        );
        self.velocity = Some((solid, cutout));
    }

    /// Draw opaque and alpha-cutout skinned models into the 1x TAA velocity pass.
    pub fn draw_velocity(&self, pass: &mut wgpu::RenderPass<'_>, vel_frame: &wgpu::BindGroup) {
        let Some((solid_pipe, cutout_pipe)) = &self.velocity else {
            return;
        };
        for shown in self
            .shown
            .iter()
            .filter(|shown| !shown.is_clear && !shown.is_gone)
        {
            let pieces = &self.loaded[shown.model].pieces;
            if pieces.iter().any(|p| !p.blend && !p.has_cutoff) {
                pass.set_pipeline(solid_pipe);
                pass.set_bind_group(0, vel_frame, &[]);
                pass.set_bind_group(1, &shown.pose, &[]);
                pass.set_bind_group(2, &shown.prev_pose, &[]);
                for ((piece, shaped), work) in
                    pieces.iter().zip(shown.face.iter()).zip(&shown.schedule)
                {
                    if !piece.blend && !piece.has_cutoff {
                        piece
                            .geometry
                            .draw(pass, shaped.as_ref(), work, SkinView::Camera);
                    }
                }
            }
            if pieces.iter().any(|p| p.has_cutoff) {
                pass.set_pipeline(cutout_pipe);
                pass.set_bind_group(0, vel_frame, &[]);
                pass.set_bind_group(1, &shown.pose, &[]);
                pass.set_bind_group(2, &shown.prev_pose, &[]);
                for ((piece, shaped), work) in
                    pieces.iter().zip(shown.face.iter()).zip(&shown.schedule)
                {
                    if piece.has_cutoff {
                        pass.set_bind_group(3, &piece.material, &[]);
                        piece
                            .geometry
                            .draw(pass, shaped.as_ref(), work, SkinView::Camera);
                    }
                }
            }
        }
    }

    /// Current GPU residency statistics across all cached [`Model`] uploads.
    pub fn resident_stats(&self) -> ResidentSkinStats {
        let mut stats = ResidentSkinStats {
            loaded_model_count: self.loaded.len(),
            ..ResidentSkinStats::default()
        };
        for loaded in &self.loaded {
            stats.loaded_piece_count += loaded.pieces.len();
            stats.loaded_texture_count += loaded.texture_count;
            stats.loaded_gpu_bytes += loaded.texture_bytes;
            for piece in &loaded.pieces {
                stats.loaded_triangle_count += piece.geometry.triangle_count();
                stats.loaded_gpu_bytes += piece.geometry.gpu_bytes() + piece.material_uniform_bytes;
            }
            for face in loaded.faces.values() {
                for buf in face.pieces.iter().flatten() {
                    stats.loaded_gpu_bytes += buf.size() as usize;
                }
            }
        }
        stats
    }

    fn draw_one(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        shown: &Shown,
        view: SkinView,
        materials: bool,
        mut filter: impl FnMut(&LoadedPiece) -> bool,
    ) {
        pass.set_bind_group(1, &shown.pose, &[]);
        pass.set_vertex_buffer(1, shown.whole.slice(..));
        let pieces = self.loaded[shown.model].pieces.iter();
        for ((piece, shaped), work) in pieces.zip(shown.face.iter()).zip(&shown.schedule) {
            if !filter(piece) {
                continue;
            }
            if materials {
                pass.set_bind_group(2, &piece.material, &[]);
            }
            piece.geometry.draw(pass, shaped.as_ref(), work, view);
        }
    }

    fn upload(&self, cx: &EffectContext<'_>, model: &Arc<Model>) -> Loaded {
        // Track which picture slots need sRGB vs linear upload so normal/MR/AO maps are never gamma-corrupted.
        let mut srgb_views: Vec<Option<wgpu::TextureView>> = vec![None; model.pictures.len()];
        let mut linear_views: Vec<Option<wgpu::TextureView>> = vec![None; model.pictures.len()];
        let mut texture_count = 0usize;
        let mut texture_bytes = 0usize;

        for piece in &model.pieces {
            for idx in [piece.picture, piece.pbr.emissive_texture]
                .into_iter()
                .flatten()
            {
                if idx < model.pictures.len() && srgb_views[idx].is_none() {
                    if let Some((view, bytes)) = picture(cx, &model.pictures[idx], true) {
                        srgb_views[idx] = Some(view);
                        texture_count += 1;
                        texture_bytes += bytes;
                    }
                }
            }
            for idx in [
                piece.pbr.metallic_roughness_texture,
                piece.pbr.normal_texture,
                piece.pbr.occlusion_texture,
                piece.pbr.height_texture,
            ]
            .into_iter()
            .flatten()
            {
                if idx < model.pictures.len() && linear_views[idx].is_none() {
                    if let Some((view, bytes)) = picture(cx, &model.pictures[idx], false) {
                        linear_views[idx] = Some(view);
                        texture_count += 1;
                        texture_bytes += bytes;
                    }
                }
            }
        }

        let white_srgb = upload_levels(cx, &[(1, 1, vec![255, 255, 255, 255])], true);
        let white_linear = upload_levels(cx, &[(1, 1, vec![255, 255, 255, 255])], false);
        let flat_normal = upload_levels(cx, &[(1, 1, vec![128, 128, 255, 255])], false);

        let pieces = model
            .pieces
            .iter()
            .map(|piece| {
                let base_tex = piece
                    .picture
                    .and_then(|i| srgb_views.get(i)?.as_ref())
                    .unwrap_or(&white_srgb);
                let mr_tex = piece
                    .pbr
                    .metallic_roughness_texture
                    .and_then(|i| linear_views.get(i)?.as_ref())
                    .unwrap_or(&white_linear);
                let normal_opt = piece
                    .pbr
                    .normal_texture
                    .and_then(|i| linear_views.get(i)?.as_ref());
                let has_normal_map = normal_opt.is_some();
                let normal_tex = normal_opt.unwrap_or(&flat_normal);
                let ao_tex = piece
                    .pbr
                    .occlusion_texture
                    .and_then(|i| linear_views.get(i)?.as_ref())
                    .unwrap_or(&white_linear);
                let emissive_tex = piece
                    .pbr
                    .emissive_texture
                    .and_then(|i| srgb_views.get(i)?.as_ref())
                    .unwrap_or(&white_srgb);
                let height_tex = piece
                    .pbr
                    .height_texture
                    .and_then(|i| linear_views.get(i)?.as_ref())
                    .unwrap_or(&white_linear);
                self.upload_piece(
                    cx,
                    piece,
                    [
                        base_tex,
                        mr_tex,
                        normal_tex,
                        ao_tex,
                        emissive_tex,
                        height_tex,
                    ],
                    has_normal_map,
                )
            })
            .collect();

        Loaded {
            model: Arc::clone(model),
            pieces,
            faces: HashMap::new(),
            texture_count,
            texture_bytes,
        }
    }

    fn upload_piece(
        &self,
        cx: &EffectContext<'_>,
        piece: &Piece,
        textures: [&wgpu::TextureView; 6],
        has_normal_map: bool,
    ) -> LoadedPiece {
        let two_sided = f32::from(u8::from(piece.two_sided));
        let unlit = f32::from(u8::from(piece.pbr.unlit));
        let has_normal = f32::from(u8::from(has_normal_map));
        let alpha_flag = if piece.blend { -1.0 } else { piece.cutoff };
        let mut mat_floats = Vec::with_capacity(72);
        mat_floats.extend(piece.color.to_array());
        mat_floats.extend([
            piece.pbr.emissive_factor.x,
            piece.pbr.emissive_factor.y,
            piece.pbr.emissive_factor.z,
            unlit,
        ]);
        mat_floats.extend([
            piece.pbr.metallic,
            piece.pbr.roughness,
            piece.pbr.normal_scale,
            piece.pbr.occlusion_strength,
        ]);
        mat_floats.extend([alpha_flag, two_sided, DIP, has_normal]);
        for map in &piece.pbr.uv_maps {
            mat_floats.extend([map.offset.x, map.offset.y, map.scale.x, map.scale.y]);
        }
        // uv_b.w tells the shader which slots need real samples. Failed
        // uploads still have the original fallback textures bound.
        let mapped = [
            piece.picture.is_some(),
            piece.pbr.metallic_roughness_texture.is_some(),
            has_normal_map,
            piece.pbr.occlusion_texture.is_some(),
            piece.pbr.emissive_texture.is_some(),
        ];
        for (map, present) in piece.pbr.uv_maps.iter().zip(mapped) {
            let (sin_r, cos_r) = (-map.rotation).sin_cos();
            mat_floats.extend([cos_r, sin_r, map.tex_coord as f32, f32::from(present)]);
        }
        let has_height = piece.pbr.height_texture.is_some() && piece.pbr.parallax_scale > 0.0;
        mat_floats.extend([
            piece.pbr.stuff.number(),
            piece.pbr.subsurface_extent,
            piece.pbr.parallax_scale,
            f32::from(u8::from(has_height)),
        ]);
        mat_floats.extend([
            piece.pbr.clearcoat_factor,
            piece.pbr.clearcoat_roughness,
            piece.pbr.anisotropy_strength,
            piece.pbr.anisotropy_rotation,
        ]);
        mat_floats.extend([
            piece.pbr.sheen_color[0],
            piece.pbr.sheen_color[1],
            piece.pbr.sheen_color[2],
            piece.pbr.sheen_roughness,
        ]);
        mat_floats.extend([
            piece.pbr.subsurface_color[0],
            piece.pbr.subsurface_color[1],
            piece.pbr.subsurface_color[2],
            piece.pbr.subsurface_strength,
        ]);

        let mat_buf = buffer(
            cx,
            "motion-skin-material",
            &bytes(&mat_floats),
            wgpu::BufferUsages::UNIFORM,
        );
        let material_uniform_bytes = mat_buf.size() as usize;
        let material = cx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("motion-skin-pbr"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(textures[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(textures[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(textures[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(textures[3]),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(textures[4]),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: mat_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(textures[5]),
                },
            ],
        });

        LoadedPiece {
            geometry: Geometry::upload(cx, piece, self.wireframe),
            material,
            material_uniform_bytes,
            blend: piece.blend,
            has_cutoff: !piece.blend && piece.cutoff > 0.0,
            is_hair: !piece.blend && piece.cutoff > 0.0 && piece.pbr.stuff == Stuff::Hair,
        }
    }
}

impl Loaded {
    /// Deformed vertices of each piece whose morph targets are active.
    fn face(&mut self, cx: &EffectContext<'_>, weights: &[f32]) -> Arc<[Option<wgpu::Buffer>]> {
        let key = weights.iter().map(|w| w.to_bits()).collect();
        let face = self.faces.entry(key).or_insert_with(|| {
            let pieces = self.model.pieces.iter().zip(&self.pieces);
            Face {
                used: false,
                pieces: pieces
                    .map(|(piece, loaded)| loaded.geometry.shaped(cx, piece, weights))
                    .collect(),
            }
        });
        face.used = true;
        Arc::clone(&face.pieces)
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

fn picture(cx: &EffectContext<'_>, file: &[u8], srgb: bool) -> Option<(wgpu::TextureView, usize)> {
    let raster = rndr_render::decode(file).ok()?;
    let limit = cx.device.limits().max_texture_dimension_2d;
    let mut levels: Vec<Level> = vec![(raster.width, raster.height, raster.rgba)];
    while let Some(next) = levels.last().and_then(half) {
        if levels.last().is_some_and(|(w, h, _)| *w.max(h) > limit) {
            levels.clear();
        }
        levels.push(next);
    }
    let total_bytes: usize = levels.iter().map(|(_, _, rgba)| rgba.len()).sum();
    Some((upload_levels(cx, &levels, srgb), total_bytes))
}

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

fn upload_levels(cx: &EffectContext<'_>, levels: &[Level], srgb: bool) -> wgpu::TextureView {
    let extent = |width, height| wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let (width, height, _) = levels[0];
    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let texture = cx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("motion-picture"),
        size: extent(width, height),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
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
