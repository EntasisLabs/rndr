//! Reads a glTF file into a skin and the bones that bend it.

use std::collections::HashSet;

use base64::prelude::{Engine, BASE64_STANDARD};
use glam::{Mat4, Vec2, Vec3, Vec4};
use gltf::{accessor, buffer, image, mesh};

/// A mesh with bones, from a `.glb` file. Without a skeleton it has one bone,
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
    reach: Option<[Vec3; 2]>,
}

/// Triangles with one look.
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
    /// Whether it is seen from behind too.
    pub two_sided: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub at: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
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
        std::ptr::eq(self, other) || self.file == other.file
    }
}

impl Model {
    /// Read the contents of a `.glb` file, or of a `.gltf` file that has
    /// everything in it.
    pub fn read(file: Vec<u8>) -> Result<Self, String> {
        // Some damaged files make the glTF reader panic, and a file must not be
        // able to end the app.
        let read = std::panic::catch_unwind(|| Self::parse(&file));
        let mut model = read.unwrap_or_else(|_| Err("it is damaged".into()))?;
        model.file = file;
        Ok(model)
    }

    /// All but the file.
    fn parse(file: &[u8]) -> Result<Self, String> {
        let gltf = gltf::Gltf::from_slice(file).map_err(|error| match error {
            gltf::Error::Validation(_) => {
                format!("it uses something that isn't supported ({error})")
            }
            _ => "it isn't a glTF file, or it is damaged".to_owned(),
        })?;
        let buffers = buffers(&gltf)?;
        check_bounds(&gltf, &buffers)?;
        let nodes = Nodes::new(&gltf)?;
        let mut reader = Reader {
            buffers: &buffers,
            nodes: &nodes,
            rigid: Vec::new(),
            skins: Vec::new(),
            binds: Vec::new(),
            pieces: Vec::new(),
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
            pieces,
            rigid,
            ..
        } = reader;
        let joints: HashSet<usize> = binds.iter().filter_map(|(joint, _)| *joint).collect();
        for (node, index) in rigid {
            let joint = nodes.up(Some(node)).find(|up| joints.contains(up));
            if let Some(joint) = joint {
                let to = nodes.global[joint].inverse() * nodes.global[node];
                binds[usize::from(index)] = (Some(joint), to);
            }
        }
        if pieces.is_empty() {
            return Err("there is no mesh in it".into());
        }
        let pictures = gltf
            .images()
            .map(|image| picture(&image, &buffers).unwrap_or_default())
            .collect();
        let mut model = Self {
            file: Vec::new(),
            bones: Vec::new(),
            binds: Vec::new(),
            pieces,
            size: Vec3::ZERO,
            pictures,
        };
        model.build(&nodes, &binds)?;
        Ok(model)
    }

    /// What [`Self::read`] read.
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

    /// Make the bones. `binds` are from a mesh to a joint.
    fn build(&mut self, nodes: &Nodes, binds: &[(Option<usize>, Mat4)]) -> Result<(), String> {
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
        let made = tops.len() != 1;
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
        };
        self.size = (high - low) * grow;
        let floor = Vec3::new((low.x + high.x) * 0.5, low.y, (low.z + high.z) * 0.5);
        let fit = Mat4::from_scale(Vec3::splat(grow)) * Mat4::from_translation(-floor);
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

    /// Points that everything is between, when the boxes are at `boxes`.
    #[cfg(feature = "viewport")]
    pub(crate) fn corners<'a>(&'a self, boxes: &'a [Mat4]) -> impl Iterator<Item = Vec3> + 'a {
        let bones = self.bones.iter().zip(boxes);
        bones.flat_map(|(bone, at)| {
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
            bone.reach.into_iter().flat_map(corner)
        })
    }

    /// The bone a ray meets first, and how far away.
    pub(crate) fn hit(&self, boxes: &[Mat4], origin: Vec3, way: Vec3) -> Option<(usize, f32)> {
        let pose = self.pose(boxes);
        let mut nearest: Option<(&Vertex, f32)> = None;
        for piece in &self.pieces {
            let place = |v: &Vertex| v.blend(&pose).transform_point3(v.at);
            let places: Vec<Vec3> = piece.vertices.iter().map(place).collect();
            for corners in piece.indices.as_chunks::<3>().0 {
                let corners = corners.map(|i| i as usize);
                let Some((distance, corner)) = meet(corners.map(|i| places[i]), origin, way) else {
                    continue;
                };
                if nearest.is_none_or(|(_, before)| distance < before) {
                    nearest = Some((&piece.vertices[corners[corner]], distance));
                }
            }
        }
        nearest.map(|(vertex, distance)| (self.binds[vertex.leader()].0, distance))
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
fn meet([a, b, c]: [Vec3; 3], origin: Vec3, way: Vec3) -> Option<(f32, usize)> {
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
struct Nodes {
    parents: Vec<Option<usize>>,
    names: Vec<Option<String>>,
    /// From each node to the file's scene.
    global: Vec<Mat4>,
}

impl Nodes {
    fn new(gltf: &gltf::Gltf) -> Result<Self, String> {
        let count = gltf.nodes().count();
        let mut nodes = Self {
            parents: vec![None; count],
            names: vec![None; count],
            global: Vec::new(),
        };
        let mut local = Vec::new();
        for node in gltf.nodes() {
            nodes.names[node.index()] = node.name().map(name).filter(|name| !name.is_empty());
            local.push(Mat4::from_cols_array_2d(&node.transform().matrix()));
            for child in node.children() {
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
            let global = chain.fold(Mat4::IDENTITY, |to, up| local[up] * to);
            nodes.global.push(global);
        }
        Ok(nodes)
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
    /// The bind of each node with a mesh that doesn't bend.
    rigid: Vec<(usize, u16)>,
    /// The first bind of each skin that is used.
    skins: Vec<(usize, u16)>,
    /// A joint, if any, and the way there from a mesh.
    binds: Vec<(Option<usize>, Mat4)>,
    pieces: Vec<Piece>,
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
        for part in mesh.primitives() {
            self.piece(&part, first, joints)?;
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
    ) -> Result<(), String> {
        let buffers = self.buffers;
        let reader = part.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let Some(places) = reader.read_positions() else {
            return Ok(());
        };
        let blank = Vertex {
            at: Vec3::ZERO,
            normal: Vec3::ZERO,
            uv: Vec2::ZERO,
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
        let look = material.pbr_metallic_roughness();
        let texture = look.base_color_texture();
        let set = texture.as_ref().map_or(0, |t| t.tex_coord());
        if let Some(all) = reader.read_tex_coords(set) {
            for (vertex, uv) in vertices.iter_mut().zip(all.into_f32()) {
                vertex.uv = uv.into();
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
        match reader.read_normals() {
            Some(all) => {
                for (vertex, normal) in vertices.iter_mut().zip(all) {
                    vertex.normal = normal.into();
                }
            }
            None => round_off(&mut vertices, &indices),
        }
        let cutoff = match material.alpha_mode() {
            gltf::material::AlphaMode::Opaque => 0.0,
            gltf::material::AlphaMode::Mask => material.alpha_cutoff().unwrap_or(0.5),
            // Nothing is see-through here. It is there or it isn't.
            gltf::material::AlphaMode::Blend => 0.5,
        };
        self.pieces.push(Piece {
            vertices,
            indices,
            color: look.base_color_factor().into(),
            picture: texture.map(|t| t.texture().source().index()),
            cutoff,
            two_sided: material.double_sided(),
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
fn inline(uri: &str) -> Option<Vec<u8>> {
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
    for accessor in gltf.accessors() {
        let (count, size) = (accessor.count(), accessor.size());
        if let Some(view) = accessor.view() {
            if !fits(&view, accessor.offset(), count, size) {
                return Err(cut());
            }
        } else if accessor.sparse().is_none() && count > 0 {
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
    use crate::{Document, Edit, EditError, ObjectId, OrbitCamera, Project, Property, Shape};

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
}
