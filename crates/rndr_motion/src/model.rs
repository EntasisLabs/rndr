//! Reads a glTF or FBX file into a skin and the bones that bend it.

use std::collections::HashSet;
use std::sync::OnceLock;

use base64::prelude::{Engine, BASE64_STANDARD};
use glam::{Mat4, Vec2, Vec3, Vec4};
use gltf::{accessor, buffer, image, mesh};

use crate::body::{Body, Skeleton};
use crate::clip::{Clip, Parts};
use crate::fbx;
use crate::morph::{self, Morph, Offsets, Shapes};
use crate::quantized;
use crate::sides;
use crate::sight::Sight;

mod pbr;
mod tangents;

pub(crate) use pbr::PbrMaterial;
#[cfg(feature = "viewport")]
pub(crate) use pbr::Stuff;

/// A mesh with bones, from a `.glb` or `.fbx` file. Without a skeleton it has one bone,
/// which moves all of it.
///
/// [`Edit::AddModel`](crate::Edit::AddModel) puts it in a document, with an
/// object for each bone. It stands on the floor facing the way it did in the
/// file, as big as it was there unless that was tiny or huge.
pub struct Model {
    file: Vec<u8>,
    pub(crate) bones: Vec<Bone>,
    /// What moves the vertices: a bone, and the way from a mesh to the box of
    /// that bone.
    binds: Vec<(usize, Mat4)>,
    pub(crate) pieces: Vec<Piece>,
    size: Vec3,
    /// Encoded pictures. One that couldn't be had is empty.
    pub(crate) pictures: Vec<Vec<u8>>,
    clips: Vec<Clip>,
    pub(crate) morphs: Vec<Morph>,
    nodes: Nodes,
    /// From the file's scene to where the model stands.
    fit: Mat4,
    /// How many times as large it was made.
    grown: f32,
    /// Made when a game first asks for it.
    sight: OnceLock<Sight>,
}

/// A joint, and the box around what it moves. Its axes are the scene's.
pub(crate) struct Bone {
    pub name: String,
    /// Always one before it.
    pub parent: Option<usize>,
    pub joint: Vec3,
    pub middle: Vec3,
    pub size: Vec3,
    /// The corners of everything it has a part in moving, in its box.
    pub reach: Option<[Vec3; 2]>,
    /// What it is in the file. One that was made for a model can be nothing.
    node: Option<usize>,
}

/// Triangles with one look.
#[derive(Clone)]
#[cfg_attr(
    not(feature = "viewport"),
    expect(dead_code, reason = "only the viewport draws")
)]
pub(crate) struct Piece {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Linear, over which the picture is multiplied.
    pub color: Vec4,
    /// An index in [`Model::pictures`].
    pub picture: Option<usize>,
    /// Less of the picture than this is a hole.
    pub cutoff: f32,
    /// Whether `alphaMode` is `BLEND` (alpha-blended rather than alpha-cutout).
    pub blend: bool,
    /// Whether it is seen from behind too.
    pub two_sided: bool,
    /// What shapes do to it.
    pub morphs: Vec<Offsets>,
    /// Physically-based material parameters and texture indices.
    pub pbr: PbrMaterial,
}

#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub at: Vec3,
    pub normal: Vec3,
    /// Unit tangent in `xyz` and bitangent handedness (`+1.0` or `-1.0`) in `w`.
    pub tangent: Vec4,
    pub uv: Vec2,
    pub uv1: Vec2,
    pub color: Vec4,
    /// What moves it, and by which shares. The shares add up to 1.
    pub binds: [u16; 4],
    pub shares: Vec4,
}

/// The height a model gets when its own makes no sense in metres.
const HEIGHT: f32 = 1.8;
const SENSIBLE: std::ops::RangeInclusive<f32> = 0.2..=30.0;
/// The least size of a bone's box.
const THINNEST: f32 = 0.01;

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Model({} bones)", self.bones.len())
    }
}

impl PartialEq for Model {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || (self.file == other.file && self.grown == other.grown)
    }
}

impl Model {
    /// Read the contents of a `.glb` or `.fbx` file, or of a `.gltf` file that has
    /// everything in it.
    pub fn read(file: Vec<u8>) -> Result<Self, String> {
        let file = guarded(|| Ok(fbx::to_glb(&file, true)?.into_owned()))?;
        let file = guarded(|| Ok(quantized::to_plain(&file)?.into_owned()))?;
        let mut model = guarded(|| Self::parse(&file, 1.0))?;
        model.file = file;
        Ok(model)
    }

    /// The same, but `grown` times as large as when it was read.
    pub(crate) fn resized(&self, grown: f32) -> Result<Self, String> {
        let mut model = Self::parse(&self.file, grown)?;
        model.file.clone_from(&self.file);
        Ok(model)
    }

    /// Whether both were read from the same file.
    pub(crate) fn is_from(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.file == other.file
    }

    /// What it hides, when it has a single bone.
    pub(crate) fn sight(&self) -> Option<&Sight> {
        let is_one = self.bones.len() == 1;
        is_one.then(|| self.sight.get_or_init(|| Sight::new(self)))
    }

    /// The same look on the bones of `other`, for someone who changes their clothes while
    /// they do something. `None` when it has other bones, or they rest elsewhere. It has no
    /// animations.
    pub(crate) fn worn_by(&self, other: &Self) -> Option<Self> {
        /// How far apart two joints are that are the same, in metres.
        const SAME: f32 = 0.004;
        let same = self.bones.len() == other.bones.len()
            && self.morphs.len() == other.morphs.len()
            && self
                .morphs
                .iter()
                .zip(&other.morphs)
                .all(|(a, b)| a.name == b.name);
        // Thick soles lift all of it, and its middle is elsewhere in a wide coat.
        let lift = other.bones.first()?.joint - self.bones.first()?.joint;
        let pairs = || self.bones.iter().zip(&other.bones);
        let rests = |(a, b): (&Bone, &Bone)| {
            // Who carries the others is called as they are.
            (a.parent.is_none() || a.name == b.name)
                && a.parent == b.parent
                && (a.joint + lift).distance(b.joint) < SAME * other.grown.max(1.0)
        };
        if !same || !pairs().all(rests) {
            return None;
        }
        // From the box of a bone here to its box there.
        let over: Vec<Mat4> = pairs()
            .map(|(a, b)| b.rest().inverse() * Mat4::from_translation(lift) * a.rest())
            .collect();
        let corners = |[low, high]: [Vec3; 2], to: &Mat4| {
            [to.transform_point3(low), to.transform_point3(high)]
        };
        let bones = pairs().zip(&over).map(|((a, b), over)| Bone {
            name: b.name.clone(),
            parent: b.parent,
            joint: b.joint,
            middle: b.middle,
            size: b.size,
            reach: a.reach.map(|reach| corners(reach, over)),
            node: a.node,
        });
        let binds = self.binds.iter();
        let binds = binds.map(|(bone, bind)| (*bone, over[*bone] * *bind));
        let mut morphs = self.morphs.clone();
        for (bone, [low, high]) in morphs.iter_mut().flat_map(|morph| &mut morph.reach) {
            // These are how far it goes, and not places.
            (*low, *high) = (
                over[*bone].transform_vector3(*low),
                over[*bone].transform_vector3(*high),
            );
        }
        Some(Self {
            file: self.file.clone(),
            bones: bones.collect(),
            binds: binds.collect(),
            pieces: self.pieces.clone(),
            size: self.size,
            pictures: self.pictures.clone(),
            clips: Vec::new(),
            morphs,
            nodes: self.nodes.clone(),
            fit: self.fit,
            grown: self.grown,
            sight: OnceLock::new(),
        })
    }

    /// How many times as large it is as when it was read.
    pub(crate) fn grown(&self) -> f32 {
        self.grown
    }

    /// Read the file at `path`, and the pictures and `.bin` files it names. They are
    /// looked for where it says, and next to it.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let file = sides::open(path.as_ref(), true)?;
        Self::read(file)
    }

    /// All but the file.
    fn parse(file: &[u8], grown: f32) -> Result<Self, String> {
        let (gltf, buffers) = open(file)?;
        let raw_materials = pbr::raw_material_info(file);
        let nodes = Nodes::new(&gltf)?;
        let mut reader = Reader {
            buffers: &buffers,
            nodes: &nodes,
            raw_materials: &raw_materials,
            rigid: Vec::new(),
            skins: Vec::new(),
            binds: Vec::new(),
            pieces: Vec::new(),
            morphs: morph::Reader::new(),
        };
        let scene = gltf.default_scene().or_else(|| gltf.scenes().next());
        let mut next: Vec<gltf::Node<'_>> = match scene {
            Some(scene) => scene.nodes().collect(),
            None => gltf
                .nodes()
                .filter(|n| nodes.parents[n.index()].is_none())
                .collect(),
        };
        while let Some(node) = next.pop() {
            reader.node(&node)?;
            next.extend(node.children());
        }
        let Reader {
            mut binds,
            mut pieces,
            rigid,
            skins,
            morphs,
            ..
        } = reader;
        let mut joints: HashSet<usize> = binds.iter().filter_map(|(joint, _)| *joint).collect();
        // A part that moves by itself, such as a wheel, is a bone too.
        let clips = gltf.animations();
        let clips: Vec<Clip> = clips.filter_map(|c| Clip::read(&c, &buffers)).collect();
        joints.extend(clips.iter().flat_map(|c| &c.moves).map(|m| m.node));
        for (node, index) in rigid {
            let joint = nodes.up(Some(node)).find(|up| joints.contains(up));
            if let Some(joint) = joint {
                let to = nodes.global[joint].inverse() * nodes.global[node];
                binds[usize::from(index)] = (Some(joint), to);
            }
        }
        if pieces.is_empty() {
            return Err(match gltf.animations().len() {
                0 => "there is no mesh in it".into(),
                _ => "it only has animations. Select a character to give them to".into(),
            });
        }
        let pictures = gltf
            .images()
            .map(|image| picture(&image, &buffers).unwrap_or_default())
            .collect();
        let morphs = morphs.finish(&mut pieces);
        let mut model = Self {
            file: Vec::new(),
            bones: Vec::new(),
            binds: Vec::new(),
            pieces,
            size: Vec3::ZERO,
            pictures,
            clips,
            morphs,
            nodes,
            fit: Mat4::IDENTITY,
            grown,
            sight: OnceLock::new(),
        };
        // Without a skeleton, what no moving part carries stays where it is.
        let still = skins.is_empty() && binds.iter().any(|(joint, _)| joint.is_none());
        model.build(&binds, still)?;
        let Self {
            clips,
            bones,
            nodes,
            morphs,
            ..
        } = &mut model;
        let moved: HashSet<usize> = bones.iter().flat_map(|b| nodes.up(b.node)).collect();
        // Others move only cameras and the like.
        clips.retain_mut(|clip| {
            let bones = clip.moves.iter().any(|m| moved.contains(&m.node));
            if !bones {
                clip.moves.clear();
            }
            bones || clip.has_face(morphs)
        });
        Ok(model)
    }

    /// What [`Self::read`] read. It is a `.glb` file when that was an `.fbx` file.
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// Its width, height and depth, before it is posed.
    pub fn size(&self) -> Vec3 {
        self.size
    }

    /// Whether the file has all of its pictures in it. One that is somewhere else
    /// is left out, and what it covers is plain.
    pub fn has_pictures(&self) -> bool {
        let used = self.pieces.iter().filter_map(|piece| piece.picture);
        let mut used = used.filter_map(|at| self.pictures.get(at));
        used.all(|picture| !picture.is_empty())
    }

    /// The animations that came with it, in the order of the file. One where
    /// nothing moves is left out.
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    /// Names of the model's skeleton bones in bone-index order.
    pub fn bone_names(&self) -> Vec<&str> {
        self.bones.iter().map(|b| b.name.as_str()).collect()
    }

    /// Names of the model's facial/mesh morph targets in morph-index order.
    pub fn morph_names(&self) -> Vec<&str> {
        self.morphs.iter().map(|m| m.name.as_str()).collect()
    }

    /// Which bones are which parts of a person, if it is one.
    pub(crate) fn body(&self) -> Option<Body> {
        let bones = &self.bones;
        Body::find(&Skeleton {
            names: bones.iter().map(|b| b.name.as_str()).collect(),
            parents: bones.iter().map(|b| b.parent).collect(),
            joints: bones.iter().map(|b| b.joint).collect(),
            moved: vec![true; bones.len()],
        })
    }

    /// The first bone with more than one on it, when it isn't the first of all.
    pub(crate) fn hips(&self) -> Option<usize> {
        let mut at = 0;
        loop {
            let bones = self.bones.iter().enumerate();
            let mut on = bones.filter(|(_, b)| b.parent == Some(at)).map(|(i, _)| i);
            let next = on.next()?;
            if on.next().is_some() {
                return (at > 0).then_some(at);
            }
            at = next;
        }
    }

    /// How each bone has moved, from where it is before it is posed, `seconds`
    /// into a clip.
    pub(crate) fn motion(&self, clip: &Clip, seconds: f32) -> Vec<Mat4> {
        let nodes = &self.nodes;
        let globals = nodes.globals(clip, seconds);
        let out = self.fit.inverse();
        let moved = |bone: &Bone| {
            let node = bone.node?;
            let moved = self.fit * globals[node] * nodes.global[node].inverse() * out;
            // What has no size in the file can't be told apart from its start.
            moved.is_finite().then_some(moved)
        };
        let bones = self.bones.iter();
        bones
            .map(|bone| moved(bone).unwrap_or(Mat4::IDENTITY))
            .collect()
    }

    /// Make the bones. `binds` are from a mesh to a joint. With `still`, the
    /// first bone is for what never moves.
    fn build(&mut self, binds: &[(Option<usize>, Mat4)], still: bool) -> Result<(), String> {
        let nodes = &self.nodes;
        // Joints of skins in the scene, and what they hang from.
        let known: HashSet<usize> = binds.iter().filter_map(|(joint, _)| *joint).collect();
        let above = |node: usize| nodes.up(nodes.parents[node]).find(|up| known.contains(up));
        // What it is attached to comes first.
        let mut joints: Vec<usize> = known.iter().copied().collect();
        joints.sort_by_key(|joint| (nodes.up(Some(*joint)).count(), *joint));
        let tops: Vec<usize> = joints
            .iter()
            .copied()
            .filter(|j| above(*j).is_none())
            .collect();
        // One bone moves all of it. If none does, make one, where the bones
        // come together.
        let made = still || tops.len() != 1;
        let mut order: Vec<Option<usize>> = Vec::new();
        order.extend(made.then_some(None));
        order.extend(joints.iter().copied().map(Some));
        let meet = tops.first().and_then(|first| {
            let shared = |up: &usize| {
                tops.iter()
                    .all(|top| nodes.up(Some(*top)).any(|n| n == *up))
            };
            nodes.up(nodes.parents[*first]).find(shared)
        });
        let index = |node: Option<usize>| {
            let found = node.and_then(|n| order.iter().position(|o| *o == Some(n)));
            found.unwrap_or(0)
        };
        let global = |node: Option<usize>| node.map_or(Mat4::IDENTITY, |n| nodes.global[n]);

        // Where all of it is in the file's own scene, to see how big it is.
        let world: Vec<Mat4> = binds
            .iter()
            .map(|(node, bind)| global(*node) * *bind)
            .collect();
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        for piece in &self.pieces {
            for vertex in &piece.vertices {
                let at = vertex.blend(&world).transform_point3(vertex.at);
                if !at.is_finite() {
                    return Err("some of its numbers are missing or too large".into());
                }
                low = low.min(at);
                high = high.max(at);
            }
        }
        let long = (high - low).max_element();
        if long <= 0.0 || !long.is_finite() {
            return Err("its mesh has no size".into());
        }
        let grow = if SENSIBLE.contains(&long) {
            1.0
        } else {
            HEIGHT / long
        } * self.grown;
        self.size = (high - low) * grow;
        let floor = Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5);
        let fit = Mat4::from_scale(Vec3::splat(grow)) * Mat4::from_translation(-floor);
        self.fit = fit;
        let world: Vec<Mat4> = world.iter().map(|to| fit * *to).collect();

        // Each vertex is in the box of the bone that moves it most.
        let mut boxes = vec![[Vec3::INFINITY, Vec3::NEG_INFINITY]; order.len()];
        for vertex in self.pieces.iter().flat_map(|p| &p.vertices) {
            let at = vertex.blend(&world).transform_point3(vertex.at);
            let bone = &mut boxes[index(binds[vertex.leader()].0)];
            *bone = [bone[0].min(at), bone[1].max(at)];
        }
        let joints: Vec<Vec3> = order
            .iter()
            .map(|node| fit.transform_point3(global(node.or(meet)).w_axis.truncate()))
            .collect();
        let parents: Vec<Option<usize>> = order
            .iter()
            .enumerate()
            .map(|(at, node)| (at > 0).then(|| index(node.and_then(above))))
            .collect();
        for (at, node) in order.iter().enumerate() {
            let joint = joints[at];
            if !joint.is_finite() {
                return Err("some of its bones have no place".into());
            }
            let [mut low, mut high] = boxes[at];
            if low.x > high.x {
                // It moves nothing by itself, so it reaches to its parts.
                (low, high) = (joint, joint);
                for (part, _) in parents.iter().enumerate().filter(|(_, p)| **p == Some(at)) {
                    low = low.min(joints[part]);
                    high = high.max(joints[part]);
                }
            }
            let name = node.and_then(|n| nodes.names[n].clone());
            self.bones.push(Bone {
                name: name.unwrap_or_else(|| format!("Bone {}", at + 1)),
                parent: parents[at],
                joint,
                middle: (low + high) * 0.5,
                size: (high - low).max(Vec3::splat(THINNEST)),
                reach: None,
                node: node.or(meet.filter(|_| !still)),
            });
        }
        self.binds = binds
            .iter()
            .zip(&world)
            .map(|((node, _), world)| {
                let bone = index(*node);
                (bone, self.bones[bone].rest().inverse() * *world)
            })
            .collect();
        for vertex in self.pieces.iter().flat_map(|p| &p.vertices) {
            for (bind, share) in vertex.binds.iter().zip(vertex.shares.to_array()) {
                if share > 0.0 {
                    let (bone, bind) = self.binds[usize::from(*bind)];
                    let at = bind.transform_point3(vertex.at);
                    let [low, high] = self.bones[bone].reach.unwrap_or([at, at]);
                    self.bones[bone].reach = Some([low.min(at), high.max(at)]);
                }
            }
        }
        Morph::measure(&mut self.morphs, &self.pieces, &self.binds);
        Ok(())
    }

    /// Where each of [`Vertex::binds`] takes a vertex, when the boxes of the
    /// bones are at `boxes`.
    pub(crate) fn pose(&self, boxes: &[Mat4]) -> Vec<Mat4> {
        self.binds
            .iter()
            .map(|(bone, bind)| boxes[*bone] * *bind)
            .collect()
    }

    /// Points that everything is between, when the boxes are at `boxes` and the
    /// shapes are as strong as `weights` says.
    #[cfg(feature = "viewport")]
    pub(crate) fn corners<'a>(
        &'a self,
        boxes: &'a [Mat4],
        weights: &[f32],
    ) -> impl Iterator<Item = Vec3> + 'a {
        let mut reaches: Vec<Option<[Vec3; 2]>> = self.bones.iter().map(|b| b.reach).collect();
        for (morph, weight) in self.morphs.iter().zip(weights) {
            for (bone, [low, high]) in morph.reach.iter().filter(|_| *weight != 0.0) {
                if let Some(reach) = &mut reaches[*bone] {
                    *reach = [reach[0] + *low * *weight, reach[1] + *high * *weight];
                }
            }
        }
        reaches.into_iter().zip(boxes).flat_map(|(reach, at)| {
            let corner = move |[low, high]: [Vec3; 2]| {
                let pick = move |i: u32| {
                    let side = |axis: usize| {
                        if i >> axis & 1 == 1 {
                            high[axis]
                        } else {
                            low[axis]
                        }
                    };
                    at.transform_point3(Vec3::new(side(0), side(1), side(2)))
                };
                (0..8).map(pick)
            };
            reach.into_iter().flat_map(corner)
        })
    }

    /// The bone a ray meets first, and how far away.
    pub(crate) fn hit(
        &self,
        (boxes, weights): (&[Mat4], &[f32]),
        origin: Vec3,
        way: Vec3,
    ) -> Option<(usize, f32)> {
        let mut hits = [None];
        self.hit_rays((boxes, weights), &[(origin, way)], &mut hits);
        hits[0]
    }

    /// Deform one piece at a time, regardless of the number of rays.
    pub(crate) fn hit_rays(
        &self,
        (boxes, weights): (&[Mat4], &[f32]),
        rays: &[(Vec3, Vec3)],
        hits: &mut [Option<(usize, f32)>],
    ) {
        let pose = self.pose(boxes);
        for piece in &self.pieces {
            let shaped = piece.shaped(weights);
            let place = |(at, v): (usize, &Vertex)| {
                let at = shaped.as_ref().map_or(v.at, |all| all[at][0]);
                v.blend(&pose).transform_point3(at)
            };
            let vertices = piece.vertices.iter().enumerate();
            let places: Vec<Vec3> = vertices.map(place).collect();
            // Cull only batches. Use the actual posed and morphed vertices,
            // never the bind pose or the actor's root box.
            let bounds = (rays.len() > 1).then(|| PickBounds::of(&places)).flatten();
            for (&(origin, way), nearest) in rays.iter().zip(hits.iter_mut()) {
                if bounds.as_ref().is_some_and(|b| b.misses(origin, way)) {
                    continue;
                }
                for corners in piece.indices.as_chunks::<3>().0 {
                    let corners = corners.map(|i| i as usize);
                    let Some((distance, corner)) = meet(corners.map(|i| places[i]), origin, way)
                    else {
                        continue;
                    };
                    if nearest.is_none_or(|(_, before)| distance < before) {
                        let vertex = &piece.vertices[corners[corner]];
                        *nearest = Some((self.binds[vertex.leader()].0, distance));
                    }
                }
            }
        }
    }
}

struct PickBounds {
    lo: Vec3,
    hi: Vec3,
}

impl PickBounds {
    fn of(places: &[Vec3]) -> Option<Self> {
        let mut lo = *places.first()?;
        let mut hi = lo;
        for &p in places {
            if !p.is_finite() {
                return None;
            }
            lo = lo.min(p);
            hi = hi.max(p);
        }
        Some(Self { lo, hi })
    }

    fn misses(&self, origin: Vec3, way: Vec3) -> bool {
        if !origin.is_finite() || !way.is_finite() {
            return false;
        }
        // Intersect the three slabs in double precision. Expand the box
        // relative to world scale so grazing rays still reach the triangle test.
        let scale = self
            .lo
            .abs()
            .max(self.hi.abs())
            .max(origin.abs())
            .max_element()
            .max(1.);
        let pad = f64::from(scale) * 64. * f64::from(f32::EPSILON);
        let mut near = 0.0_f64;
        let mut far = f64::INFINITY;
        for axis in 0..3 {
            let start = f64::from(origin[axis]);
            let lo = f64::from(self.lo[axis]) - start - pad;
            let hi = f64::from(self.hi[axis]) - start + pad;
            let step = f64::from(way[axis]);
            if step == 0. {
                if lo > 0. || hi < 0. {
                    return true;
                }
                continue;
            }
            let (a, b) = (lo / step, hi / step);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
            if near > far {
                return true;
            }
        }
        false
    }
}

impl Bone {
    /// Its box when nothing has moved.
    fn rest(&self) -> Mat4 {
        Mat4::from_translation(self.middle) * Mat4::from_scale(self.size)
    }
}

impl Vertex {
    pub(crate) fn blend(&self, pose: &[Mat4]) -> Mat4 {
        let shares = self.shares.to_array();
        let parts = self.binds.iter().zip(shares);
        parts.fold(Mat4::ZERO, |sum, (bind, share)| {
            sum + pose[usize::from(*bind)] * share
        })
    }

    /// The bind that moves it most.
    fn leader(&self) -> usize {
        let shares = self.shares.to_array();
        let most = (0..4).max_by(|a, b| shares[*a].total_cmp(&shares[*b]));
        usize::from(self.binds[most.unwrap_or(0)])
    }
}

/// How far along `way` a triangle is, and which of its corners is nearest to
/// there.
pub(crate) fn meet([a, b, c]: [Vec3; 3], origin: Vec3, way: Vec3) -> Option<(f32, usize)> {
    let (ab, ac) = (b - a, c - a);
    let across = way.cross(ac);
    let size = ab.dot(across);
    if size.abs() < 1e-12 {
        return None;
    }
    let from = origin - a;
    let u = from.dot(across) / size;
    let up = from.cross(ab);
    let v = way.dot(up) / size;
    let distance = ac.dot(up) / size;
    if u < 0.0 || v < 0.0 || u + v > 1.0 || distance <= 0.0 {
        return None;
    }
    let shares = [1.0 - u - v, u, v];
    let nearest = (0..3).max_by(|a, b| shares[*a].total_cmp(&shares[*b]));
    Some((distance, nearest.unwrap_or(0)))
}

/// How the nodes of the file hang together.
#[derive(Clone)]
pub(crate) struct Nodes {
    pub parents: Vec<Option<usize>>,
    pub names: Vec<Option<String>>,
    /// From each node to the one it is in.
    local: Vec<Mat4>,
    /// From each node to the file's scene.
    pub global: Vec<Mat4>,
}

impl Nodes {
    pub fn new(gltf: &gltf::Gltf) -> Result<Self, String> {
        let count = gltf.nodes().count();
        let mut nodes = Self {
            parents: vec![None; count],
            names: vec![None; count],
            local: Vec::new(),
            global: Vec::new(),
        };
        for node in gltf.nodes() {
            nodes.names[node.index()] = node.name().map(name).filter(|name| !name.is_empty());
            nodes
                .local
                .push(Mat4::from_cols_array_2d(&node.transform().matrix()));
        }
        // Some exporters leave a second parent behind that isn't in the scene.
        let mut seen = vec![false; count];
        let scene = gltf.default_scene().or_else(|| gltf.scenes().next());
        let mut next: Vec<_> = scene.iter().flat_map(|scene| scene.nodes()).collect();
        next.iter().for_each(|node| seen[node.index()] = true);
        while let Some(node) = next.pop() {
            for child in node.children() {
                if std::mem::replace(&mut seen[child.index()], true) {
                    return Err("a node in it has two parents".into());
                }
                nodes.parents[child.index()] = Some(node.index());
                next.push(child);
            }
        }
        for node in gltf.nodes().filter(|node| !seen[node.index()]) {
            for child in node.children().filter(|child| !seen[child.index()]) {
                if nodes.parents[child.index()].replace(node.index()).is_some() {
                    return Err("a node in it has two parents".into());
                }
            }
        }
        for node in 0..count {
            if nodes.up(Some(node)).take(count + 1).count() > count {
                return Err("a node in it is inside itself".into());
            }
            let chain = nodes.up(Some(node));
            let global = chain.fold(Mat4::IDENTITY, |to, up| nodes.local[up] * to);
            nodes.global.push(global);
        }
        Ok(nodes)
    }

    /// From each node to the file's scene, `seconds` into a clip.
    pub fn globals(&self, clip: &Clip, seconds: f32) -> Vec<Mat4> {
        let mut parts: Vec<Option<Parts>> = vec![None; self.local.len()];
        for part in &clip.moves {
            let rest = self.local[part.node].to_scale_rotation_translation();
            parts[part.node] = Some(rest);
        }
        clip.pose(seconds, &mut parts);
        let local = |node: usize| {
            parts[node].map_or(self.local[node], |(size, turn, place)| {
                Mat4::from_scale_rotation_translation(size, turn, place)
            })
        };
        let global = |node| {
            let up = self.up(Some(node));
            up.fold(Mat4::IDENTITY, |to, up| local(up) * to)
        };
        (0..self.local.len()).map(global).collect()
    }

    /// `from`, what it is in, and so on up.
    fn up(&self, from: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(from, |node| self.parents[*node])
    }
}

/// A name that a document takes.
pub(crate) fn name(name: &str) -> String {
    // `mixamorig:LeftArm`, for one. The first part is the same for them all.
    let name = name.rsplit(':').next().unwrap_or(name).trim();
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

struct Reader<'a> {
    buffers: &'a [Vec<u8>],
    nodes: &'a Nodes,
    raw_materials: &'a [pbr::RawMaterialInfo],
    /// The bind of each node with a mesh that doesn't bend.
    rigid: Vec<(usize, u16)>,
    /// The first bind of each skin that is used.
    skins: Vec<(usize, u16)>,
    /// A joint, if any, and the way there from a mesh.
    binds: Vec<(Option<usize>, Mat4)>,
    pieces: Vec<Piece>,
    morphs: morph::Reader,
}

impl Reader<'_> {
    fn bind(&mut self, joint: Option<usize>, to: Mat4) -> Result<u16, String> {
        let index = u16::try_from(self.binds.len()).map_err(|_| "it has too many bones")?;
        self.binds.push((joint, to));
        Ok(index)
    }

    fn node(&mut self, node: &gltf::Node<'_>) -> Result<(), String> {
        let Some(mesh) = node.mesh() else {
            return Ok(());
        };
        let skin = node.skin();
        let first = match &skin {
            Some(skin) => self.skin(skin)?,
            None => {
                // The joint it is in carries it. Until every skin is read, there
                // is no telling which nodes are joints.
                let index = self.bind(None, self.nodes.global[node.index()])?;
                self.rigid.push((node.index(), index));
                index
            }
        };
        let joints = skin.as_ref().map_or(0, |skin| skin.joints().count());
        let shapes = Shapes::of(node, &mesh);
        for part in mesh.primitives() {
            self.piece(&part, first, joints, &shapes)?;
        }
        Ok(())
    }

    fn skin(&mut self, skin: &gltf::Skin<'_>) -> Result<u16, String> {
        if let Some((_, first)) = self.skins.iter().find(|(s, _)| *s == skin.index()) {
            return Ok(*first);
        }
        let buffers = self.buffers;
        let reader = skin.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let inverse = reader.read_inverse_bind_matrices();
        let mut inverse = inverse.into_iter().flatten();
        let first = self.binds.len();
        for joint in skin.joints() {
            let bind = inverse
                .next()
                .map_or(Mat4::IDENTITY, |m| Mat4::from_cols_array_2d(&m));
            self.bind(Some(joint.index()), bind)?;
        }
        if first == self.binds.len() {
            return Err("a skin in it has no bones".into());
        }
        let first = u16::try_from(first).map_err(|_| "it has too many bones")?;
        self.skins.push((skin.index(), first));
        Ok(first)
    }

    fn piece(
        &mut self,
        part: &gltf::Primitive<'_>,
        first: u16,
        joints: usize,
        shapes: &Shapes,
    ) -> Result<(), String> {
        let buffers = self.buffers;
        let reader = part.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let Some(places) = reader.read_positions() else {
            return Ok(());
        };
        let blank = Vertex {
            at: Vec3::ZERO,
            normal: Vec3::ZERO,
            tangent: Vec4::new(1.0, 0.0, 0.0, 1.0),
            uv: Vec2::ZERO,
            uv1: Vec2::ZERO,
            color: Vec4::ONE,
            binds: [first; 4],
            shares: Vec4::X,
        };
        let place = |at| Vertex {
            at: Vec3::from(at),
            ..blank
        };
        let mut vertices: Vec<Vertex> = places.map(place).collect();
        let count = vertices.len() as u32;
        let corners: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..count).collect(),
        };
        if corners.iter().any(|i| *i >= count) {
            return Err("a triangle in it has a corner that is missing".into());
        }
        let indices = triangles(&corners, part.mode());
        if indices.is_empty() {
            // Points and lines have no surface.
            return Ok(());
        }
        let material = part.material();
        let raw = material
            .index()
            .and_then(|idx| self.raw_materials.get(idx).copied())
            .unwrap_or_default();
        let (pbr, spec_gloss_color) = PbrMaterial::from_gltf(&material, raw);
        let look = material.pbr_metallic_roughness();
        // Older files have their colour elsewhere.
        let old = material.pbr_specular_glossiness();
        let (texture, raw_color) = match &old {
            Some(old) => (old.diffuse_texture(), old.diffuse_factor()),
            None => (look.base_color_texture(), look.base_color_factor()),
        };
        let color: Vec4 = spec_gloss_color.unwrap_or_else(|| raw_color.into());
        if let Some(all) = reader.read_tex_coords(0) {
            for (vertex, uv) in vertices.iter_mut().zip(all.into_f32()) {
                let uv: Vec2 = uv.into();
                vertex.uv = uv;
                vertex.uv1 = uv;
            }
        }
        if let Some(all) = reader.read_tex_coords(1) {
            for (vertex, uv) in vertices.iter_mut().zip(all.into_f32()) {
                vertex.uv1 = uv.into();
            }
        }
        if let Some(all) = reader.read_colors(0) {
            for (vertex, color) in vertices.iter_mut().zip(all.into_rgba_f32()) {
                vertex.color = color.into();
            }
        }
        if joints > 0 {
            let binds = reader.read_joints(0).zip(reader.read_weights(0));
            let (binds, shares) = binds.ok_or("a skin in it doesn't say which bones move it")?;
            let all = binds.into_u16().zip(shares.into_f32());
            for (vertex, (binds, shares)) in vertices.iter_mut().zip(all) {
                if binds.iter().any(|bind| usize::from(*bind) >= joints) {
                    return Err("a skin in it has a bone that is missing".into());
                }
                let shares = Vec4::from(shares).max(Vec4::ZERO);
                let sum = shares.element_sum();
                if sum > 0.0 && sum.is_finite() {
                    vertex.binds = binds.map(|bind| first + bind);
                    vertex.shares = shares / sum;
                }
            }
        }
        let normals = reader.read_normals();
        let smooth = normals.is_some();
        match normals {
            Some(all) => {
                for (vertex, normal) in vertices.iter_mut().zip(all) {
                    vertex.normal = normal.into();
                }
            }
            None => round_off(&mut vertices, &indices),
        }
        match reader.read_tangents() {
            Some(all) => tangents::from_gltf(&mut vertices, all),
            None => tangents::compute(&mut vertices, &indices),
        }
        let (cutoff, blend) = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => (0.0, false),
            gltf::material::AlphaMode::Mask => (material.alpha_cutoff().unwrap_or(0.5), false),
            gltf::material::AlphaMode::Blend => (0.0, true),
        };
        let mesh = (&vertices[..], &indices[..]);
        let morphs = self.morphs.piece(part, buffers, shapes, mesh, smooth);
        self.pieces.push(Piece {
            vertices,
            indices,
            color,
            picture: texture.map(|t| t.texture().source().index()),
            cutoff,
            blend,
            two_sided: material.double_sided(),
            morphs,
            pbr,
        });
        Ok(())
    }
}

fn triangles(corners: &[u32], mode: mesh::Mode) -> Vec<u32> {
    match mode {
        mesh::Mode::Triangles => corners[..corners.len() / 3 * 3].to_vec(),
        // Every other one goes round the other way.
        mesh::Mode::TriangleStrip => corners
            .windows(3)
            .enumerate()
            .flat_map(|(i, c)| [c[0], c[1 + i % 2], c[2 - i % 2]])
            .collect(),
        mesh::Mode::TriangleFan => {
            let rim = corners.get(1..).unwrap_or_default().windows(2);
            rim.flat_map(|c| [corners[0], c[0], c[1]]).collect()
        }
        mesh::Mode::Points | mesh::Mode::Lines | mesh::Mode::LineLoop | mesh::Mode::LineStrip => {
            Vec::new()
        }
    }
}

/// Normals for a mesh that came without.
fn round_off(vertices: &mut [Vertex], indices: &[u32]) {
    for corners in indices.as_chunks::<3>().0 {
        let [a, b, c] = corners.map(|i| i as usize);
        let [at, to, other] = [a, b, c].map(|i| vertices[i].at);
        let normal = (to - at).cross(other - at);
        for corner in [a, b, c] {
            vertices[corner].normal += normal;
        }
    }
    for vertex in vertices {
        vertex.normal = vertex.normal.try_normalize().unwrap_or(Vec3::Y);
    }
}

/// Some damaged files make the glTF reader panic, and a file must not be able to
/// end the app.
pub(crate) fn guarded<T>(
    read: impl FnOnce() -> Result<T, String> + std::panic::UnwindSafe,
) -> Result<T, String> {
    let read = std::panic::catch_unwind(read);
    read.unwrap_or_else(|_| Err("it is damaged".into()))
}

/// A file, and what it keeps its numbers in.
pub(crate) fn open(file: &[u8]) -> Result<(gltf::Gltf, Vec<Vec<u8>>), String> {
    let gltf = gltf::Gltf::from_slice(file).or_else(|error| match error {
        // `check_bounds` looks at which they are.
        gltf::Error::Validation(all) if all.iter().all(morph::is_about_blank) => {
            gltf::Gltf::from_slice_without_validation(file)
        }
        _ => Err(error),
    });
    let gltf = gltf.map_err(|error| match error {
        gltf::Error::Validation(_) => {
            format!("it uses something that isn't supported ({error})")
        }
        _ => "it isn't a glTF or FBX file, or it is damaged".to_owned(),
    })?;
    let buffers = buffers(&gltf)?;
    check_bounds(&gltf, &buffers)?;
    Ok((gltf, buffers))
}

fn buffers(gltf: &gltf::Gltf) -> Result<Vec<Vec<u8>>, String> {
    gltf.buffers()
        .map(|buffer| match buffer.source() {
            buffer::Source::Bin => gltf
                .blob
                .clone()
                .ok_or_else(|| "it is cut short".to_owned()),
            buffer::Source::Uri(uri) => inline(uri).ok_or_else(|| {
                "some of it is in other files. Export it as one .glb file".to_owned()
            }),
        })
        .collect()
}

/// What a `data:` address holds.
pub(crate) fn inline(uri: &str) -> Option<Vec<u8>> {
    let (kind, data) = uri.strip_prefix("data:")?.split_once(',')?;
    kind.ends_with(";base64").then_some(())?;
    BASE64_STANDARD.decode(data).ok()
}

fn picture(image: &gltf::Image<'_>, buffers: &[Vec<u8>]) -> Option<Vec<u8>> {
    match image.source() {
        image::Source::View { view, .. } => {
            let from = view.offset();
            let bytes = buffers
                .get(view.buffer().index())?
                .get(from..from + view.length())?;
            Some(bytes.to_vec())
        }
        image::Source::Uri { uri, .. } => inline(uri),
    }
}

/// Whether every accessor stays inside its buffer. Reading trusts them.
fn check_bounds(gltf: &gltf::Gltf, buffers: &[Vec<u8>]) -> Result<(), String> {
    let cut = || "it is cut short".to_owned();
    let fits = |view: &buffer::View<'_>, from: usize, count: usize, size: usize| {
        let Some(last) = count.checked_sub(1) else {
            return true;
        };
        let step = view.stride().unwrap_or(size);
        let end = last
            .checked_mul(step)
            .and_then(|at| at.checked_add(from)?.checked_add(size));
        end.is_some_and(|end| end <= view.length())
    };
    for view in gltf.views() {
        let end = view.offset().checked_add(view.length()).ok_or_else(cut)?;
        let whole = buffers.get(view.buffer().index()).map_or(0, Vec::len);
        if end > whole {
            return Err(cut());
        }
    }
    // Exporters leave out what a shape doesn't change.
    let targets = gltf.meshes().flat_map(|mesh| mesh.primitives());
    let targets = targets.flat_map(|part| part.morph_targets());
    let targets = targets.flat_map(|t| [t.positions(), t.normals(), t.tangents()]);
    let targets = targets.flatten().filter(morph::is_blank);
    let shapes: HashSet<usize> = targets.map(|accessor| accessor.index()).collect();
    for accessor in gltf.accessors() {
        let (count, size) = (accessor.count(), accessor.size());
        if let Some(view) = accessor.view() {
            if !fits(&view, accessor.offset(), count, size) {
                return Err(cut());
            }
        } else if morph::is_blank(&accessor) && !shapes.contains(&accessor.index()) {
            // It says it is all zeros, which no mesh is. The reader can't take it.
            return Err("some of its numbers are left out".into());
        }
        if let Some(sparse) = accessor.sparse() {
            let (places, values) = (sparse.indices(), sparse.values());
            let width = match places.index_type() {
                accessor::sparse::IndexType::U8 => 1,
                accessor::sparse::IndexType::U16 => 2,
                accessor::sparse::IndexType::U32 => 4,
            };
            if !fits(&places.view(), places.offset(), sparse.count(), width)
                || !fits(&values.view(), values.offset(), sparse.count(), size)
            {
                return Err(cut());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::person;
    use crate::{
        Block, Document, Edit, EditError, ObjectId, OrbitCamera, Project, Property, Shape,
    };

    fn person() -> Project {
        let model = Arc::new(Model::read(person::glb()).unwrap());
        let mut project = Project::default();
        let id = project.add_model(model, "Ann", Vec3::X * 2.0).unwrap();
        assert_eq!(id, ObjectId(1));
        project
    }

    fn id(project: &Project, name: &str) -> ObjectId {
        let mut all = project.document().objects().iter();
        all.find(|o| o.name == name).expect(name).id()
    }

    fn joint(project: &Project, name: &str) -> Vec3 {
        let placed = project.document().placed(id(project, name), 0.0);
        placed.unwrap().joint
    }

    fn pull(project: &mut Project, name: &str, by: Vec3) {
        let from = joint(project, name);
        let (id, to, frame) = (id(project, name), from + by, 0);
        project
            .edit(Edit::Reach {
                id,
                from,
                to,
                frame,
            })
            .unwrap();
    }

    /// Where every vertex is.
    fn skin(document: &Document) -> Vec<Vec3> {
        let scene = document.scene(0.0, OrbitCamera::default());
        let skin = &scene.skins[0];
        let pose = skin.model.pose(&skin.boxes(&scene.cubes).unwrap());
        let vertices = skin.model.pieces.iter().flat_map(|p| &p.vertices);
        let place = |v: &Vertex| v.blend(&pose).transform_point3(v.at);
        vertices.map(place).collect()
    }

    #[test]
    fn a_person_comes_in_as_the_file_shows_it() {
        let project = person();
        let document = project.document();
        let names: Vec<&str> = document.objects().iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names.len(), 23);
        assert_eq!(names[0], "Ann");
        assert!(names.contains(&"LeftForeArm"));
        // Feet on the floor, which are where the file has them.
        assert!(joint(&project, "LeftFoot").distance(Vec3::new(2.1, 0.08, -0.02)) < 1e-3);
        for (at, was) in skin(document).iter().zip(&document_vertices()) {
            // Legs as straight as these bend a touch when they are planted.
            let near = if was.y < 1.0 { 0.03 } else { 1e-4 };
            let far = at.distance(*was + Vec3::new(2.0, 0.0, -0.02));
            assert!(far < near, "{at} {was}");
        }
        for object in document.objects() {
            assert_eq!(object.shape, Shape::Bone);
            assert!(object.rotation.at(0.0).length() < 1e-3, "{}", object.name);
            let foot = object.name.ends_with("Foot");
            assert_eq!(object.is_planted(), foot, "{}", object.name);
        }
    }

    /// The mesh as it is in the file.
    fn document_vertices() -> Vec<Vec3> {
        let model = Model::read(person::glb()).unwrap();
        model.pieces[0].vertices.iter().map(|v| v.at).collect()
    }

    #[test]
    fn the_skin_follows_the_bones_and_knees_and_elbows_know_their_way() {
        let mut project = person();
        let before = skin(project.document());
        let foot = joint(&project, "LeftFoot");
        pull(&mut project, "Ann", Vec3::Y * -0.3);
        assert!(joint(&project, "LeftFoot").distance(foot) < 1e-3);
        assert!(
            joint(&project, "LeftLeg").z > foot.z + 0.2,
            "knees go forward"
        );
        let after = skin(project.document());
        let mut moved = 0;
        for (now, was) in after.iter().zip(&before) {
            // Soles stay on the floor, and the head comes down with the hips.
            if was.y < 0.05 {
                assert!(now.distance(*was) < 1e-3);
            } else if was.y > 1.6 {
                assert!((*now - *was).distance(Vec3::Y * -0.3) < 1e-3);
                moved += 1;
            }
        }
        assert!(moved > 0);

        let shoulder = joint(&project, "LeftArm");
        pull(&mut project, "LeftHand", Vec3::X * -0.2);
        assert!(
            joint(&project, "LeftArm").distance(shoulder) < 1e-3,
            "a collarbone stays"
        );
        assert!(
            joint(&project, "LeftForeArm").z < shoulder.z - 0.1,
            "elbows go back"
        );

        // A longer thigh takes its half of the skin along and leaves the rest.
        let (id, frame) = (id(&project, "Head"), 0);
        let value = project.document().object(id).unwrap().scale.at(0.0) * 2.0;
        let property = Property::Scale;
        project
            .edit(Edit::Set {
                id,
                property,
                frame,
                value,
            })
            .unwrap();
        let top = |all: &[Vec3]| all.iter().map(|v| v.y).fold(0.0, f32::max);
        let grown = top(&skin(project.document())) - top(&after);
        assert!((grown - 0.2).abs() < 1e-3, "{grown}");
    }

    #[test]
    fn fingers_pull_the_hand_and_toes_the_foot() {
        let project = person();
        let document = project.document();
        let pulled = |name: &str| {
            let pulled = document.pulled(id(&project, name));
            document.object(pulled).unwrap().name.clone()
        };
        for (part, whole) in [
            ("LeftIndexTip", "LeftHand"),
            ("LeftRing", "LeftHand"),
            ("LeftToes", "LeftFoot"),
            ("LeftToesTip", "LeftFoot"),
            ("LeftHand", "LeftHand"),
            ("LeftForeArm", "LeftForeArm"),
            ("RightArm", "RightArm"),
            ("RightLeg", "RightLeg"),
            ("Head", "Head"),
            ("Spine", "Spine"),
            ("Ann", "Ann"),
        ] {
            assert_eq!(pulled(part), whole);
        }
    }

    #[test]
    fn a_model_is_picked_by_the_bone_under_the_pointer() {
        let mut project = person();
        pull(&mut project, "LeftHand", Vec3::new(-0.2, -0.3, 0.1));
        let camera = OrbitCamera {
            target: Vec3::new(2.0, 1.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            ..OrbitCamera::default()
        };
        let scene = project.document().scene(0.0, camera);
        for name in ["Ann", "Head", "LeftHand", "RightLeg", "Spine"] {
            let placed = project.document().placed(id(&project, name), 0.0).unwrap();
            let at = camera
                .view_projection(1.0)
                .project_point3(placed.cube.position);
            let hit = scene
                .pick([0.5 + at.x / 2.0, 0.5 - at.y / 2.0], 1.0)
                .unwrap();
            assert_eq!(project.document().objects()[hit.cube].name, name);
            assert!((hit.distance - camera.distance).abs() < 0.3);
        }
        assert_eq!(scene.pick([0.1, 0.1], 1.0), None);
    }

    #[test]
    fn a_document_keeps_its_model_and_only_all_of_it_can_go() {
        let mut project = person();
        let text = project.document().to_json();
        assert_eq!(&Document::from_json(&text).unwrap(), project.document());
        let lost = text.replace("\"shape\": \"bone\"", "\"shape\": \"sphere\"");
        assert!(Document::from_json(&lost).unwrap_err().contains("bones"));

        let hand = id(&project, "LeftHand");
        assert_eq!(project.edit(Edit::Remove(hand)), Err(EditError::Bone));
        // A bone that was taken off goes all the same.
        let (to, frame) = (None, 0);
        project
            .edit(Edit::Attach {
                id: hand,
                to,
                frame,
            })
            .unwrap();
        project.edit(Edit::Remove(ObjectId(1))).unwrap();
        assert!(project.document().objects().is_empty());
        assert!(!project.document().to_json().contains("characters"));
        project.undo();
        assert_eq!(
            project
                .document()
                .scene(0.0, OrbitCamera::default())
                .skins
                .len(),
            1
        );
    }

    #[test]
    fn a_file_that_is_damaged_is_refused() {
        let file = person::glb();
        assert!(Model::read(file.clone()).unwrap().has_pictures());
        assert!(Model::read(Vec::new()).is_err());
        assert!(Model::read(b"a document".to_vec()).is_err());
        for cut in (0..file.len()).step_by(997) {
            assert!(Model::read(file[..cut].to_vec()).is_err(), "{cut}");
        }
        // Some of these still make sense. None may end the app.
        let text = file.windows(4).position(|w| w == b"BIN\0").unwrap();
        for at in 20..text {
            if file[at].is_ascii_digit() {
                let mut wrong = file.clone();
                wrong[at] = b'9' - (wrong[at] - b'0');
                let _ = Model::read(wrong);
            }
        }
    }

    fn perform(project: &mut Project, frame: u32, repeat: bool) -> Result<(), EditError> {
        project.edit(Edit::Perform {
            id: id(project, "LeftHand"),
            clip: 0,
            frame,
            repeat,
        })
    }

    fn vertices(model: &Model, pose: &[Mat4]) -> Vec<Vec3> {
        let vertices = model.pieces.iter().flat_map(|p| &p.vertices);
        let place = |v: &Vertex| v.blend(pose).transform_point3(v.at);
        vertices.map(place).collect()
    }

    fn skin_at(document: &Document, frame: u32) -> Vec<Vec3> {
        let scene = document.scene(frame as f32, OrbitCamera::default());
        let skin = &scene.skins[0];
        vertices(
            &skin.model,
            &skin.model.pose(&skin.boxes(&scene.cubes).unwrap()),
        )
    }

    fn joint_at(project: &Project, name: &str, frame: u32) -> Vec3 {
        let placed = project.document().placed(id(project, name), frame as f32);
        placed.unwrap().joint
    }

    #[test]
    fn a_clip_becomes_keys_that_do_what_the_file_does() {
        let mut project = person();
        let before = project.document().clone();
        let clips = before.clips(ObjectId(1));
        assert_eq!(clips.len(), 1, "one that is still is left out");
        assert_eq!(clips[0], ("Wave", 1.0));
        perform(&mut project, 0, false).unwrap();
        let document = project.document();
        let model = Model::read(person::glb()).unwrap();
        for frame in 0..=30 {
            let moved = model.motion(&model.clips()[0], frame as f32 / 30.0);
            let boxes = model.bones.iter().zip(moved);
            let boxes: Vec<Mat4> = boxes.map(|(b, moved)| moved * b.rest()).collect();
            let all = vertices(&model, &model.pose(&boxes));
            for (at, file) in skin_at(document, frame).iter().zip(all) {
                let file = file + Vec3::X * 2.0;
                assert!(at.distance(file) < 5e-3, "{frame}: {at} is not {file}");
            }
        }

        // And that is what the file was made to do.
        let shoulder = joint_at(&project, "LeftArm", 30);
        assert!(shoulder.distance(Vec3::new(2.2, 1.45, 0.98)) < 2e-3);
        let hand = joint_at(&project, "LeftHand", 30) - shoulder;
        let down = Vec3::new(1.4f32.cos(), -(1.4f32.sin()), 0.0) * 0.5;
        assert!(hand.distance(down) < 2e-3, "{hand}");
        let elbow = |frame| {
            let elbow = joint_at(&project, "RightForeArm", frame);
            joint_at(&project, "RightHand", frame) - elbow
        };
        let turned = |frame| elbow(frame).angle_between(Vec3::NEG_X);
        assert!(turned(3) < 0.06, "a curve starts slowly");
        assert!((turned(15) - 0.6).abs() < 0.01);
        assert!((turned(30) - 1.2).abs() < 0.01);
        let head = document.object(id(&project, "Head")).unwrap();
        assert!(head.rotation.at(14.0).length() < 0.1);
        assert!((head.rotation.at(15.0).y - 0.5f32.to_degrees()).abs() < 0.1);

        // Few enough keys to work with, and none for what doesn't move.
        let keys = |name: &str, property| {
            let object = document.object(id(&project, name)).unwrap();
            object.track(property).keys().len()
        };
        assert_eq!(keys("Ann", Property::Position), 2);
        let curve = keys("RightForeArm", Property::Rotation);
        assert!((3..=16).contains(&curve), "{curve}");
        assert_eq!(keys("RightForeArm", Property::Position), 0);
        assert_eq!(keys("Spine", Property::Rotation), 0);
        assert!(!document.objects().iter().any(|o| o.is_planted()));

        let saved = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(&saved, document);
        assert_eq!(saved.clips(ObjectId(1)).len(), 1);
        project.undo();
        assert_eq!(project.document(), &before);
    }

    #[test]
    fn a_clip_starts_where_the_character_is_and_goes_on_from_there() {
        let mut project = person();
        let turn = Edit::Set {
            id: ObjectId(1),
            property: Property::Rotation,
            frame: 0,
            value: Vec3::Y * 90.0,
        };
        project.edit(turn).unwrap();
        let feet = joint_at(&project, "LeftFoot", 0);
        perform(&mut project, 0, true).unwrap();
        assert_eq!(project.document().last_frame(), 120);
        let start = joint_at(&project, "Ann", 0);
        assert!(joint_at(&project, "LeftFoot", 0).distance(feet) < 0.03);
        // Forward is where it faces. Each time it gets a metre further.
        for (frame, far) in [(15, 0.5), (30, 1.0), (75, 2.5), (120, 4.0)] {
            let at = joint_at(&project, "Ann", frame);
            assert!(at.distance(start + Vec3::X * far) < 5e-3, "{frame}: {at}");
        }

        // From another pose it gets there smoothly, and what came before stays.
        let mut project = person();
        pull(&mut project, "Ann", Vec3::Y * -0.3);
        let low = joint_at(&project, "Ann", 0);
        perform(&mut project, 100, false).unwrap();
        assert_eq!(project.document().last_frame(), 130, "there is room for it");
        assert!(joint_at(&project, "Ann", 100).distance(low) < 1e-3);
        let up = joint_at(&project, "Ann", 106).y;
        assert!((up - low.y - 0.3).abs() < 1e-3, "it stands on the floor");
        let between = joint_at(&project, "Ann", 103).y;
        assert!(between > low.y + 0.05 && between < up - 0.05);

        let refused = |project: &mut Project, clip, frame| {
            let id = ObjectId(1);
            let repeat = false;
            project.edit(Edit::Perform {
                id,
                clip,
                frame,
                repeat,
            })
        };
        assert_eq!(refused(&mut project, 1, 0), Err(EditError::NoClip));
        assert_eq!(refused(&mut project, 0, 131), Err(EditError::Frame));
        let cube = project
            .add(crate::Object::cube("Cube", rndr_core::Color::WHITE))
            .unwrap();
        let on_cube = Edit::Perform {
            id: cube,
            clip: 0,
            frame: 0,
            repeat: false,
        };
        assert_eq!(project.edit(on_cube), Err(EditError::NoClip));

        // A curve can have a key on every frame, and a slower rate still works.
        project.edit(Edit::SetFps(8)).unwrap();
        Document::from_json(&project.document().to_json()).unwrap();
    }

    #[test]
    fn a_part_that_moves_without_a_skeleton_is_a_bone() {
        // A triangle that stays, and one that goes up two metres in a second.
        let numbers = [
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [3.0, 0.0, 0.0],
            [3.0, 2.0, 0.0],
        ];
        let bytes: Vec<u8> = numbers
            .iter()
            .flatten()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let text = format!(
            r#"{{"asset":{{"version":"2.0"}},"scenes":[{{"nodes":[0,1]}}],
            "nodes":[{{"name":"Base","mesh":0}},{{"name":"Lift","mesh":0,"translation":[3,0,0]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],
            "animations":[{{"samplers":[{{"input":1,"output":2}}],
                "channels":[{{"sampler":0,"target":{{"node":1,"path":"translation"}}}}]}}],
            "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},
                {{"bufferView":0,"byteOffset":36,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]}},
                {{"bufferView":0,"byteOffset":48,"componentType":5126,"count":2,"type":"VEC3"}}],
            "bufferViews":[{{"buffer":0,"byteLength":{0}}}],
            "buffers":[{{"byteLength":{0},"uri":"data:application/octet-stream;base64,{1}"}}]}}"#,
            bytes.len(),
            BASE64_STANDARD.encode(&bytes),
        );
        let model = Model::read(text.into_bytes()).unwrap();
        assert_eq!(model.clips()[0].name(), "Animation 1");
        let mut project = Project::default();
        let first = project
            .add_model(Arc::new(model), "Lift", Vec3::ZERO)
            .unwrap();
        let before = skin_at(project.document(), 0);
        project
            .edit(Edit::Perform {
                id: first,
                clip: 0,
                frame: 0,
                repeat: false,
            })
            .unwrap();
        let after = skin_at(project.document(), 30);
        let mut moved: Vec<f32> = after
            .iter()
            .zip(&before)
            .map(|(a, b)| (*a - *b).y)
            .collect();
        moved.sort_by(f32::total_cmp);
        assert!(moved[..3].iter().all(|up| up.abs() < 1e-4), "{moved:?}");
        assert!(
            moved[3..].iter().all(|up| (up - 2.0).abs() < 2e-3),
            "{moved:?}"
        );
    }

    fn borrow(project: &mut Project, file: Vec<u8>) -> Result<(), EditError> {
        project.edit(Edit::Borrow {
            id: ObjectId(1),
            name: "Hello".into(),
            motions: Arc::new(crate::Motions::read(file).unwrap()),
        })
    }

    #[test]
    fn a_borrowed_animation_fits_who_borrows_it() {
        for hangs in [false, true] {
            fits_who_borrows_it(person::moves(hangs));
        }
    }

    fn fits_who_borrows_it(moves: Vec<u8>) {
        let error = Model::read(moves.clone()).unwrap_err();
        assert!(error.contains("only has animations"), "{error}");
        let mut own = person();
        perform(&mut own, 0, false).unwrap();
        let mut project = person();
        borrow(&mut project, moves.clone()).unwrap();
        let before = project.document().clone();
        let clips = before.clips(ObjectId(1));
        assert_eq!(clips, [("Wave", 1.0), ("Hello", 1.0)]);
        borrow(&mut project, moves).unwrap();
        assert_eq!(project.document(), &before, "it is there once");
        let hello = Edit::Perform {
            id: ObjectId(1),
            clip: 1,
            frame: 0,
            repeat: false,
        };
        project.edit(hello).unwrap();

        // The other is twice as big and goes two metres, the other way. The
        // arms are where the other's are, and the rest is as in their own.
        for frame in 0..=30 {
            for name in ["Ann", "LeftFoot", "RightLeg", "Spine", "Head"] {
                let [at, same] = [&project, &own].map(|p| joint_at(p, name, frame));
                assert!(at.distance(same) < 5e-3, "{name} {frame}: {at}, {same}");
            }
            let limb = |from: &str, to: &str| {
                joint_at(&project, to, frame) - joint_at(&project, from, frame)
            };
            let along = frame as f32 / 30.0;
            let low = -0.8 - 1.4 * along;
            let arm = Vec3::new(low.cos(), low.sin(), 0.0) * 0.5;
            let hand = limb("LeftArm", "LeftHand");
            assert!(hand.distance(arm) < 5e-3, "{frame}: {hand}, {arm}");
            let other = Vec3::new(-(0.8f32.cos()), -(0.8f32.sin()), 0.0) * 0.25;
            let upper = limb("RightArm", "RightForeArm");
            assert!(upper.distance(other) < 5e-3, "{frame}: {upper}");
        }
        let elbow = joint_at(&project, "RightHand", 30) - joint_at(&project, "RightForeArm", 30);
        let rest = Vec3::new(-(0.8f32.cos()), -(0.8f32.sin()), 0.0) * 0.25;
        let bent = glam::Quat::from_rotation_y(-1.2) * rest;
        assert!(elbow.distance(bent) < 5e-3, "{elbow}, {bent}");

        let saved = Document::from_json(&project.document().to_json()).unwrap();
        assert_eq!(&saved, project.document());
        assert_eq!(saved.clips(ObjectId(1)).len(), 2);
    }

    #[test]
    fn only_a_file_for_the_same_bones_can_be_borrowed_from() {
        let mut project = person();
        let before = project.document().clone();
        let mut other = person::moves(false);
        // As long as before, so the file stays whole.
        for at in 0..other.len() - 11 {
            if &other[at..at + 11] == b"mixamorig1:" {
                other[at + 11..at + 14].copy_from_slice(b"zzz");
            }
        }
        assert_eq!(borrow(&mut project, other), Err(EditError::OtherBones));
        assert_eq!(project.document(), &before);
        assert!(crate::Motions::read(b"glTF".to_vec()).is_err());
    }

    #[test]
    fn a_skeleton_whose_first_bone_stays_behind_still_gets_ahead() {
        let model = Arc::new(Model::read(person::on_a_root()).unwrap());
        let mut project = Project::default();
        project.add_model(model, "Ann", Vec3::ZERO).unwrap();
        let start = joint_at(&project, "Hips", 0);
        perform(&mut project, 0, true).unwrap();
        for (frame, far) in [(15, 0.5), (45, 1.5), (120, 4.0)] {
            let at = joint_at(&project, "Hips", frame);
            assert!(at.distance(start + Vec3::Z * far) < 5e-3, "{frame}: {at}");
        }
    }

    #[test]
    fn an_fbx_file_is_the_same_as_a_gltf_file() {
        let model = Arc::new(Model::read(person::fbx(true)).unwrap());
        assert_eq!(model.pieces[0].color, Vec4::new(1.0, 0.0, 0.0, 1.0));
        let mut project = Project::default();
        project.add_model(model, "Ann", Vec3::X * 2.0).unwrap();
        let mut same = person();
        let clips = project.document().clips(ObjectId(1));
        assert_eq!(clips, [("Wave", 1.0)]);
        for project in [&mut project, &mut same] {
            perform(project, 0, false).unwrap();
        }
        let names = |project: &Project| -> Vec<String> {
            let mut all: Vec<String> = Vec::new();
            all.extend(project.document().objects().iter().map(|o| o.name.clone()));
            all.sort();
            all
        };
        assert_eq!(names(&project), names(&same));
        for frame in [0, 4, 14, 15, 23, 30] {
            for name in names(&project) {
                let [at, was] = [&project, &same].map(|p| joint_at(p, &name, frame));
                assert!(at.distance(was) < 5e-3, "{name} {frame}: {at} {was}");
            }
            let [skin, was] = [&project, &same].map(|p| skin_at(p.document(), frame));
            for at in &skin {
                let near = was.iter().map(|was| at.distance(*was));
                let near = near.fold(f32::INFINITY, f32::min);
                assert!(near < 5e-3, "{frame}: {at} is {near} off");
            }
        }
        // What is saved can be read without knowing what it came from.
        let document = project.document();
        let saved = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(&saved, document);
    }

    #[test]
    fn animations_can_be_borrowed_from_an_fbx_file() {
        let mut project = person();
        borrow(&mut project, person::fbx(false)).unwrap();
        let mut own = person();
        perform(&mut own, 0, false).unwrap();
        let hello = Edit::Perform {
            id: ObjectId(1),
            clip: 1,
            frame: 0,
            repeat: false,
        };
        project.edit(hello).unwrap();
        for frame in 0..=30 {
            for name in ["Ann", "LeftFoot", "Head", "LeftHand", "RightHand"] {
                let [at, was] = [&project, &own].map(|p| joint_at(p, name, frame));
                assert!(at.distance(was) < 5e-3, "{name} {frame}: {at} {was}");
            }
        }
    }

    #[test]
    fn a_damaged_fbx_file_is_refused() {
        let file = person::fbx(true);
        assert!(Model::read(file[..file.len() / 2].to_vec()).is_err());
        let error = Model::read(b"Kaydara FBX Binary  \0\x1a\0".to_vec()).unwrap_err();
        assert_eq!(error, "it is damaged");
        let error = Model::read(person::fbx(false)).unwrap_err();
        assert!(error.contains("only has animations"), "{error}");
    }

    fn blocks(project: &Project) -> Vec<(u32, u32)> {
        let blocks = project.document().blocks(ObjectId(1)).iter();
        blocks.map(|b| (b.frame, b.end())).collect()
    }

    fn block(project: &Project, at: usize) -> Block {
        project.document().blocks(ObjectId(1))[at]
    }

    /// The furthest any joint goes from one frame to the next.
    fn fastest(project: &Project, last: u32) -> f32 {
        let document = project.document();
        let joints = |frame: u32| -> Vec<Vec3> {
            let ids = document.objects().iter().map(|o| o.id());
            ids.map(|id| document.placed(id, frame as f32).unwrap().joint)
                .collect()
        };
        let mut most = 0.0f32;
        for frame in 0..last {
            let (from, to) = (joints(frame), joints(frame + 1));
            let far = from.iter().zip(&to).map(|(a, b)| a.distance(*b));
            most = far.fold(most, f32::max);
        }
        most
    }

    #[test]
    fn animations_that_overlap_turn_into_each_other() {
        let mut project = person();
        let start = joint_at(&project, "Ann", 0);
        perform(&mut project, 0, false).unwrap();
        let alone = fastest(&project, 30);
        // One right after another overlaps it a little, for the arm is down there
        // and starts out.
        perform(&mut project, 30, false).unwrap();
        assert_eq!(blocks(&project), [(0, 30), (24, 54)]);
        let ahead = |project: &Project, frame| joint_at(project, "Ann", frame).z - start.z;
        assert!((ahead(&project, 24) - 0.8).abs() < 5e-3);
        assert!((ahead(&project, 54) - 1.8).abs() < 5e-3);

        // Over a longer time it is smoother.
        let later = block(&project, 1);
        project
            .edit(Edit::SetBlock(Block { frame: 12, ..later }))
            .unwrap();
        assert_eq!(blocks(&project), [(0, 30), (12, 42)]);
        assert!((ahead(&project, 42) - 1.4).abs() < 5e-3);
        let both = fastest(&project, 42);
        assert!(both < alone * 1.5, "{both} is a jump, next to {alone}");
        let arm = |project: &Project, frame| {
            let [from, to] = ["LeftArm", "LeftHand"].map(|n| joint_at(project, n, frame));
            (to - from).angle_between(Vec3::X)
        };
        // Half way, one is at 0.98 and the other at 0.42.
        assert!(
            (arm(&project, 21) - 0.7).abs() < 0.02,
            "{}",
            arm(&project, 21)
        );
        assert!((arm(&project, 42) - 1.4).abs() < 0.02);

        // One in the middle of another ends it, and one that covers another is in
        // its place.
        project.edit(Edit::RemoveBlock(later.id)).unwrap();
        perform(&mut project, 10, false).unwrap();
        assert_eq!(blocks(&project), [(0, 16), (10, 40)]);
        perform(&mut project, 0, true).unwrap();
        assert_eq!(blocks(&project), [(0, 120)]);
        assert!((ahead(&project, 120) - 4.0).abs() < 5e-3);
        // The arm goes 0.7 metres back each time, not all at once.
        let back = fastest(&project, 120);
        assert!(back < 0.2, "{back}");
    }

    #[test]
    fn a_block_can_be_moved_trimmed_and_taken_out() {
        let mut project = person();
        pull(&mut project, "LeftHand", Vec3::new(-0.2, 0.3, 0.1));
        let before = project.document().clone();
        perform(&mut project, 20, false).unwrap();
        let first = block(&project, 0);
        let set = |project: &mut Project, block| project.edit(Edit::SetBlock(block));

        // It starts over past its end, and part of its start can go.
        let long = Block {
            frame: 40,
            frames: 50,
            skip: 15,
            ..first
        };
        set(&mut project, long).unwrap();
        let far = |project: &Project, from, to| {
            joint_at(project, "Ann", to).z - joint_at(project, "Ann", from).z
        };
        assert!(far(&project, 0, 40).abs() < 1e-3);
        assert!((far(&project, 50, 90) - 4.0 / 3.0).abs() < 5e-3);

        // Where it was before, nothing is left.
        set(&mut project, first).unwrap();
        let mut again = Project::new(before.clone());
        perform(&mut again, 20, false).unwrap();
        let same = |a: &Document, b: &Document, frame: u32| {
            a.objects().iter().all(|object| {
                let [a, b] = [a, b].map(|d| d.placed(object.id(), frame as f32).unwrap());
                a.joint.distance(b.joint) < 5e-3
            })
        };
        for frame in [0, 25, 40, 50, 70] {
            assert!(same(project.document(), again.document(), frame), "{frame}");
        }
        project.edit(Edit::RemoveBlock(first.id)).unwrap();
        assert!(same(project.document(), &before, 0));
        let bones = project.document().objects().iter();
        let tracks = bones.flat_map(|o| Property::ALL.map(|p| o.track(p)));
        assert_eq!(tracks.filter(|track| !track.keys().is_empty()).count(), 0);

        assert_eq!(set(&mut project, first), Err(EditError::NoBlock));
        let gone = project.edit(Edit::RemoveBlock(first.id));
        assert_eq!(gone, Err(EditError::NoBlock));
        perform(&mut project, 0, false).unwrap();
        let block = block(&project, 0);
        for (bad, error) in [
            (Block { frames: 0, ..block }, EditError::Length),
            (
                Block {
                    frame: u32::MAX,
                    ..block
                },
                EditError::Length,
            ),
            (Block { clip: 1, ..block }, EditError::NoClip),
        ] {
            assert_eq!(set(&mut project, bad), Err(error));
        }
    }

    #[test]
    fn what_is_posed_by_hand_goes_with_its_animation() {
        let mut project = person();
        perform(&mut project, 10, false).unwrap();
        // Where the head looks, and where all of it is, for a moment.
        for (name, property, by) in [
            ("Head", Property::Rotation, Vec3::X * 30.0),
            ("Ann", Property::Position, Vec3::Y * 0.25),
        ] {
            let id = id(&project, name);
            let track = project.document().object(id).unwrap().track(property);
            let value = track.at(20.0) + by;
            project
                .edit(Edit::Set {
                    id,
                    property,
                    frame: 20,
                    value,
                })
                .unwrap();
        }
        let names = ["Ann", "Head", "LeftHand", "RightHand", "LeftFoot"];
        let at = |project: &Project, first: u32| -> Vec<Vec3> {
            let frames = (6..=30).flat_map(|f| names.map(|n| (n, first + f)));
            frames.map(|(n, f)| joint_at(project, n, f)).collect()
        };
        let head = |project: &Project, frame: f32| {
            let head = project.document().object(id(project, "Head")).unwrap();
            head.rotation.at(frame)
        };
        let was = at(&project, 10);
        let looks = head(&project, 20.0);
        assert!(looks.x > 25.0);
        let moved = Block {
            frame: 60,
            ..block(&project, 0)
        };
        project.edit(Edit::SetBlock(moved)).unwrap();
        for (at, was) in at(&project, 60).iter().zip(&was) {
            assert!(at.distance(*was) < 5e-3, "{at} {was}");
        }
        assert!(head(&project, 70.0).distance(looks) < 0.5);

        // Another frame rate, and back.
        for fps in [60, 30] {
            project.edit(Edit::SetFps(fps)).unwrap();
            let block = block(&project, 0);
            assert_eq!((block.frame, block.frames), (fps * 2, fps));
            let time = 70.0 * fps as f32 / 30.0;
            assert!(head(&project, time).distance(looks) < 0.5, "{fps}");
        }
        let saved = Document::from_json(&project.document().to_json()).unwrap();
        assert_eq!(&saved, project.document());
        let mut project = Project::new(saved);
        project
            .edit(Edit::SetBlock(Block { frame: 10, ..moved }))
            .unwrap();
        for (at, was) in at(&project, 10).iter().zip(&was) {
            assert!(at.distance(*was) < 5e-3, "{at} {was}");
        }
    }

    #[test]
    fn a_planted_foot_stays_put_when_its_animation_moves() {
        let mut project = person();
        perform(&mut project, 0, false).unwrap();
        let foot = id(&project, "LeftFoot");
        let plant = Edit::Plant {
            id: foot,
            planted: true,
            frame: 10,
        };
        project.edit(plant).unwrap();
        let steps = |project: &Project, first: u32| -> Vec<Vec3> {
            let frames = (6..=30).map(|f| joint_at(project, "LeftFoot", first + f));
            frames.collect()
        };
        let was = steps(&project, 0);
        // At another frame rate it is planted still.
        for fps in [60, 30] {
            project.edit(Edit::SetFps(fps)).unwrap();
            assert!(project.document().object(foot).unwrap().is_planted());
        }
        for (at, was) in steps(&project, 0).iter().zip(&was) {
            assert!(at.distance(*was) < 5e-3, "{at} {was}");
        }
        let moved = Block {
            frame: 40,
            ..block(&project, 0)
        };
        project.edit(Edit::SetBlock(moved)).unwrap();
        assert!(!project.document().object(foot).unwrap().is_planted());
        for (at, was) in steps(&project, 40).iter().zip(&was) {
            assert!(at.distance(*was) < 0.02, "{at} {was}");
        }
    }

    #[test]
    fn an_animation_from_mixamo_is_called_what_its_file_is() {
        let mut model = Model::read(person::glb()).unwrap();
        model.clips[0].name = "mixamo.com".into();
        let mut project = Project::default();
        let id = project
            .add_model(Arc::new(model), "Dying", Vec3::ZERO)
            .unwrap();
        assert_eq!(project.document().clips(id)[0].0, "Dying");
    }
}
