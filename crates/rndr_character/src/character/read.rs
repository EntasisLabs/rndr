//! Reads a character out of a file.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::prelude::{Engine, BASE64_STANDARD};
use glam::{Mat4, Quat, Vec2, Vec3};
use gltf::animation::{util::ReadOutputs, Interpolation};
use gltf::{buffer, image, mesh};
use rndr_core::Color;
use rndr_motion::Model;
use serde_json::Value;

use super::{Character, Notes};
use crate::material::{from_linear, Maps, Material, PbrExtensions, Picture, Stuff};
use crate::mesh::{Corner, Mesh, PointId, ShapeKey, Weights};
use crate::motion::{BoneTrack, Motion};
use crate::rig::BoneId;

/// Steps for each stretch of a smooth curve, which becomes straight ones.
const SMOOTH: usize = 4;

impl Character {
    /// Read a `.glb` or `.fbx` file, so that every part of it can be changed. One of
    /// [`Character::to_glb`] comes back as it was.
    ///
    /// Points that are at the same place and do the same become one. Sizes that change in
    /// an animation, second places on pictures and colours of points are left out.
    pub fn read(file: Vec<u8>) -> Result<Self, String> {
        // It knows about damaged files, and makes one kind of file of them all.
        let model = Model::read(file)?;
        let file = model.file();
        let gltf = gltf::Gltf::from_slice_without_validation(file);
        let gltf = gltf.map_err(|error| error.to_string())?;
        let buffers: Vec<Vec<u8>> = gltf
            .buffers()
            .map(|buffer| match buffer.source() {
                buffer::Source::Bin => gltf.blob.clone(),
                buffer::Source::Uri(uri) => inline(uri),
            })
            .collect::<Option<_>>()
            .ok_or("some of it is in other files")?;
        let raw_materials = raw_material_json(file);
        let mut reader = Reader::new(&gltf, &buffers, raw_materials);
        for node in gltf.nodes() {
            if reader.seen[node.index()] {
                reader.mesh(&node)?;
            }
        }
        let motions = gltf.animations().map(|clip| reader.motion(&clip));
        reader.out.motions = motions.filter(|m| m.seconds() > 0.0).collect();
        reader.out.notes = notes(file);
        reader.out.check()?;
        Ok(reader.out)
    }

    /// Read the file at `path`.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        // Pictures and the like that it names are put into it.
        Self::read(Model::open(path)?.file().to_vec())
    }
}

fn inline(uri: &str) -> Option<Vec<u8>> {
    let (_, data) = uri.strip_prefix("data:")?.split_once(";base64,")?;
    BASE64_STANDARD.decode(data).ok()
}

/// The JSON of a `.glb` file, and its numbers.
pub(crate) fn apart(file: &[u8]) -> Option<(Value, &[u8])> {
    let long = |at: usize| {
        let bytes = file.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    };
    let end = 20_usize.checked_add(long(12)?)?;
    let json = file.get(20..end).filter(|_| file.starts_with(b"glTF"))?;
    let bytes = long(end).and_then(|size| file.get(end + 8..(end + 8).checked_add(size)?));
    Some((
        serde_json::from_slice(json).ok()?,
        bytes.unwrap_or_default(),
    ))
}

/// What a file says it was made from.
pub(crate) fn notes(file: &[u8]) -> Option<Notes> {
    let (json, bytes) = apart(file)?;
    let notes = &json["extras"]["rndr_character"];
    let part = |view: &Value| {
        let view = &json["bufferViews"][view.as_u64()? as usize];
        let from = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let to = from.checked_add(view["byteLength"].as_u64()? as usize)?;
        Some(bytes.get(from..to)?.to_vec())
    };
    let files = notes["files"].as_array()?.iter().map(part);
    Some(Notes {
        text: notes.get("made_from")?.clone(),
        files: files.collect::<Option<_>>()?,
    })
}

struct Reader<'a> {
    buffers: &'a [Vec<u8>],
    raw_materials: Vec<Value>,
    /// Whether each node is in the scene.
    seen: Vec<bool>,
    parents: Vec<Option<usize>>,
    /// From each node to the scene.
    global: Vec<Mat4>,
    /// The bone that each node is.
    bones: HashMap<usize, BoneId>,
    /// Points by where they are and what they do.
    known: HashMap<Vec<u32>, PointId>,
    materials: HashMap<Option<usize>, usize>,
    out: Character,
}

fn raw_material_json(file: &[u8]) -> Vec<Value> {
    let root = apart(file)
        .map(|(json, _)| json)
        .or_else(|| serde_json::from_slice::<Value>(file).ok());
    root.and_then(|v| v.get("materials")?.as_array().cloned())
        .unwrap_or_default()
}

fn json_unit(obj: &Value, key: &str) -> f32 {
    obj.get(key)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .map_or(0.0, |v| v.clamp(0.0, 1.0))
}

fn json_unit_rgb(obj: &Value, key: &str) -> [f32; 3] {
    let Some(arr) = obj.get(key).and_then(Value::as_array) else {
        return [0.0, 0.0, 0.0];
    };
    if arr.len() < 3 {
        return [0.0, 0.0, 0.0];
    }
    let channel = |idx: usize| {
        arr[idx]
            .as_f64()
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| v.clamp(0.0, 1.0))
    };
    [channel(0), channel(1), channel(2)]
}

fn pbr_extensions(from: &gltf::Material<'_>, raw: Option<&Value>) -> PbrExtensions {
    let mut ext = PbrExtensions::default();
    if let Some(extensions) = raw.and_then(|m| m.get("extensions")) {
        if let Some(cc) = extensions.get("KHR_materials_clearcoat") {
            ext.clearcoat_factor = json_unit(cc, "clearcoatFactor");
            ext.clearcoat_roughness = json_unit(cc, "clearcoatRoughnessFactor");
        }
        if let Some(sheen) = extensions.get("KHR_materials_sheen") {
            ext.sheen_color = json_unit_rgb(sheen, "sheenColorFactor");
            ext.sheen_roughness = json_unit(sheen, "sheenRoughnessFactor");
        }
        if let Some(aniso) = extensions.get("KHR_materials_anisotropy") {
            ext.anisotropy_strength = json_unit(aniso, "anisotropyStrength");
            ext.anisotropy_rotation = aniso
                .get("anisotropyRotation")
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
        }
    }
    let parsed_extras = from
        .extras()
        .as_ref()
        .and_then(|raw_ext| serde_json::from_str::<Value>(raw_ext.get()).ok());
    let extras = raw.and_then(|m| m.get("extras")).or(parsed_extras.as_ref());
    if let Some(sss) = extras.and_then(|e| e.get("rndr_subsurface")) {
        ext.subsurface_strength = json_unit(sss, "strength");
        ext.subsurface_color = json_unit_rgb(sss, "color");
        ext.subsurface_extent = sss
            .get("extent")
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
    }
    ext
}

/// What light does in it, from its `extras`.
fn stuff(from: &gltf::Material<'_>) -> Stuff {
    let extras = from.extras().as_ref();
    let extras = extras.and_then(|raw| serde_json::from_str::<Value>(raw.get()).ok());
    let name = extras
        .as_ref()
        .and_then(|extras| extras.get("rndr_stuff")?.as_str());
    let known = Stuff::ALL.into_iter();
    let mut known = known.filter(|stuff| Some(stuff.name().to_lowercase().as_str()) == name);
    known.next().unwrap_or_default()
}

impl<'a> Reader<'a> {
    fn new(gltf: &gltf::Gltf, buffers: &'a [Vec<u8>], raw_materials: Vec<Value>) -> Self {
        let count = gltf.nodes().count();
        let mut reader = Self {
            buffers,
            raw_materials,
            seen: vec![false; count],
            parents: vec![None; count],
            global: vec![Mat4::IDENTITY; count],
            bones: HashMap::new(),
            known: HashMap::new(),
            materials: HashMap::new(),
            out: Character::default(),
        };
        let scene = gltf.default_scene().or_else(|| gltf.scenes().next());
        let mut next: Vec<_> = scene
            .iter()
            .flat_map(|scene| scene.nodes())
            .map(|node| (node, Mat4::IDENTITY))
            .collect();
        while let Some((node, on)) = next.pop() {
            let at = node.index();
            let global = on * Mat4::from_cols_array_2d(&node.transform().matrix());
            reader.global[at] = global;
            reader.seen[at] = true;
            for child in node.children().filter(|child| !reader.seen[child.index()]) {
                reader.parents[child.index()] = Some(at);
                next.push((child, global));
            }
        }

        // What bends a skin is a bone, and so is what moves by itself.
        let mut joints: BTreeSet<usize> = BTreeSet::new();
        for node in gltf.nodes().filter(|n| n.mesh().is_some()) {
            if let Some(skin) = node.skin() {
                joints.extend(skin.joints().map(|joint| joint.index()));
            }
        }
        let moved = gltf.animations().flat_map(|clip| {
            let channels = clip.channels().map(|channel| channel.target());
            let turns = |to: &gltf::animation::Target<'_>| {
                to.property() != gltf::animation::Property::MorphTargetWeights
            };
            let nodes = channels.filter(turns).map(|to| to.node());
            // An animated mesh with a skin stays where that is.
            let nodes = nodes.filter(|node| node.skin().is_none());
            nodes.map(|node| node.index()).collect::<Vec<_>>()
        });
        joints.extend(moved);
        for node in gltf
            .nodes()
            .filter(|n| n.mesh().is_some() && n.skin().is_none())
        {
            let is_carried = reader.up(node.index()).any(|up| joints.contains(&up));
            if !is_carried {
                joints.insert(node.index());
            }
        }
        // As they are in the file, so that one of ours has the same bones again.
        let joints: Vec<_> = gltf
            .nodes()
            .filter(|node| reader.seen[node.index()] && joints.contains(&node.index()))
            .collect();
        for node in &joints {
            let at = node.index();
            let place = reader.place(at);
            let name = node.name().map(str::to_owned);
            let name = name.unwrap_or_else(|| format!("Bone {}", at + 1));
            let bone = reader.out.rig.add_bone(name, None, place.w_axis.truncate());
            if let Some(id) = bone {
                if let Some(bone) = reader.out.rig.bone_mut(id) {
                    bone.turn = Quat::from_mat4(&place).normalize();
                }
                reader.bones.insert(at, id);
            }
        }
        for node in &joints {
            let at = node.index();
            let on = reader.up(at).skip(1).find_map(|up| reader.bones.get(&up));
            if let (Some(id), Some(on)) = (reader.bones.get(&at), on) {
                reader.out.rig.set_parent(*id, Some(*on));
            }
        }
        reader
    }

    fn up(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(node), |node| self.parents[*node])
    }

    /// Where a node is, without its size.
    fn place(&self, node: usize) -> Mat4 {
        let (_, turn, at) = self.global[node].to_scale_rotation_translation();
        let turn = if turn.is_finite() {
            turn
        } else {
            Quat::IDENTITY
        };
        Mat4::from_rotation_translation(turn.normalize(), at)
    }

    fn mesh(&mut self, node: &gltf::Node<'_>) -> Result<(), String> {
        let Some(mesh) = node.mesh() else {
            return Ok(());
        };
        let names = names(&mesh);
        // Each bone, and the way from the mesh to the scene when everything rests.
        let binds: Vec<(BoneId, Mat4)> = match node.skin() {
            Some(skin) => {
                let buffers = self.buffers;
                let reader = skin.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
                let inverse = reader.read_inverse_bind_matrices();
                let mut inverse = inverse.into_iter().flatten();
                let joints = skin.joints().map(|joint| {
                    let back = inverse.next().map(|m| Mat4::from_cols_array_2d(&m));
                    let at = joint.index();
                    let bone = self.bones.get(&at).copied()?;
                    Some((bone, self.global[at] * back.unwrap_or_default()))
                });
                let joints: Option<Vec<_>> = joints.collect();
                joints.ok_or("a bone of it isn't in the scene")?
            }
            None => {
                let bone = self.up(node.index()).find_map(|up| self.bones.get(&up));
                let bone = *bone.ok_or("a part of it hangs from nothing")?;
                vec![(bone, self.global[node.index()])]
            }
        };
        for part in mesh.primitives() {
            self.part(&part, &binds, &names)?;
        }
        Ok(())
    }

    fn part(
        &mut self,
        part: &gltf::Primitive<'_>,
        binds: &[(BoneId, Mat4)],
        names: &[String],
    ) -> Result<(), String> {
        let buffers = self.buffers;
        let reader = part.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let Some(places) = reader.read_positions() else {
            return Ok(());
        };
        let places: Vec<Vec3> = places.map(Vec3::from).collect();
        let count = places.len();
        let normals: Option<Vec<Vec3>> = reader.read_normals().map(|n| n.map(Vec3::from).collect());
        let mut uvs: Vec<Vec2> = reader
            .read_tex_coords(0)
            .map(|all| all.into_f32().map(Vec2::from).collect())
            .unwrap_or_default();
        uvs.resize(count, Vec2::ZERO);
        let info = part.material().pbr_metallic_roughness();
        if let Some(map) = info
            .base_color_texture()
            .and_then(|t| t.texture_transform())
        {
            let turn = Vec2::from_angle(-map.rotation());
            for uv in &mut uvs {
                *uv = Vec2::from(map.offset()) + turn.rotate(*uv * Vec2::from(map.scale()));
            }
        }
        let joints = reader
            .read_joints(0)
            .map(|j| j.into_u16().collect::<Vec<_>>());
        let shares = reader
            .read_weights(0)
            .map(|w| w.into_f32().collect::<Vec<_>>());
        let targets: Vec<Vec<Vec3>> = reader
            .read_morph_targets()
            .map(|(places, _, _)| places.map_or_else(Vec::new, |all| all.map(Vec3::from).collect()))
            .collect();

        let mut points = Vec::with_capacity(count);
        let mut own_normals = Vec::with_capacity(count);
        for (at, place) in places.iter().enumerate() {
            let parts = joints.as_ref().zip(shares.as_ref());
            let parts = parts.and_then(|(j, w)| Some((j.get(at)?, w.get(at)?)));
            let mut to = Mat4::ZERO;
            let mut total = 0.0;
            let mut weights = Vec::new();
            for (joint, share) in parts.iter().flat_map(|(j, w)| j.iter().zip(*w)) {
                if let Some((bone, bind)) = binds.get(usize::from(*joint)) {
                    let share = share.max(0.0);
                    to += *bind * share;
                    total += share;
                    weights.push((*bone, share));
                }
            }
            if total > 0.0 {
                to *= 1.0 / total;
            } else {
                to = binds[0].1;
                weights = vec![(binds[0].0, 1.0)];
            }
            let weights = Weights::new(weights);
            let place = to.transform_point3(*place);
            let moves = targets.iter().map(|target| {
                let by = target.get(at).copied().unwrap_or_default();
                to.transform_vector3(by)
            });
            let moves: Vec<Vec3> = moves.collect();
            points.push(self.point(place, weights, &moves, names));
            let turned = to.inverse().transpose();
            own_normals.push(
                normals
                    .as_ref()
                    .and_then(|all| turned.transform_vector3(*all.get(at)?).try_normalize()),
            );
        }
        let corners: Vec<u32> = match reader.read_indices() {
            Some(indices) => indices.into_u32().collect(),
            None => (0..count as u32).collect(),
        };
        let material = self.material(&part.material());
        let is_inside_out = binds[0].1.determinant() < 0.0;
        for mut triangle in triangles(&corners, part.mode()) {
            if is_inside_out {
                triangle.swap(1, 2);
            }
            let corners = triangle.map(|at| {
                let at = at as usize;
                Corner {
                    point: points[at],
                    uv: uvs[at],
                    normal: own_normals[at],
                }
            });
            // One without any size isn't seen.
            let _ = self.out.mesh.add_face(corners.into(), material);
        }
        Ok(())
    }

    fn point(&mut self, at: Vec3, weights: Weights, moves: &[Vec3], names: &[String]) -> PointId {
        let mut key: Vec<u32> = at.to_array().map(|n| (n + 0.0).to_bits()).into();
        for (bone, share) in weights.shares() {
            key.extend([bone.0, (share * 4096.0) as u32]);
        }
        key.extend(
            moves
                .iter()
                .flat_map(|by| by.to_array())
                .map(|n| (n + 0.0).to_bits()),
        );
        if let Some(id) = self.known.get(&key) {
            return *id;
        }
        let mesh: &mut Mesh = &mut self.out.mesh;
        let id = mesh.add_point(at, weights);
        for (name, by) in names.iter().zip(moves) {
            let shape = match mesh.shapes.iter().position(|shape| shape.name == *name) {
                Some(at) => at,
                None => {
                    mesh.shapes.push(ShapeKey {
                        name: name.clone(),
                        moves: BTreeMap::new(),
                    });
                    mesh.shapes.len() - 1
                }
            };
            if *by != Vec3::ZERO {
                mesh.shapes[shape].moves.insert(id, *by);
            }
        }
        self.known.insert(key, id);
        id
    }

    fn material(&mut self, from: &gltf::Material<'_>) -> usize {
        if let Some(known) = self.materials.get(&from.index()) {
            return *known;
        }
        let base = from.pbr_metallic_roughness();
        let picture = |texture: gltf::Texture<'_>| {
            let file = match texture.source().source() {
                image::Source::View { view, .. } => {
                    let buffer = self.buffers.get(view.buffer().index())?;
                    let from = view.offset();
                    buffer.get(from..from + view.length())?.to_vec()
                }
                image::Source::Uri { uri, .. } => inline(uri)?,
            };
            Picture::new(file).ok()
        };
        let [r, g, b, a] = base.base_color_factor();
        let [r, g, b] = [r, g, b].map(from_linear);
        let [red, green, blue] = from.emissive_factor().map(from_linear);
        let mode = from.alpha_mode();
        let holes =
            (mode == gltf::material::AlphaMode::Mask).then(|| from.alpha_cutoff().unwrap_or(0.5));
        let is_clear = mode == gltf::material::AlphaMode::Blend;
        let raw_mat = from.index().and_then(|idx| self.raw_materials.get(idx));
        let material = Material {
            name: from.name().unwrap_or("Material").to_owned(),
            color: Color {
                r,
                g,
                b,
                a: if is_clear { a } else { 1.0 },
            },
            metallic: base.metallic_factor(),
            roughness: base.roughness_factor(),
            glow: Color::rgb(red, green, blue), // design-lint: A thing in the scene has it.
            holes,
            two_sided: from.double_sided(),
            stuff: stuff(from),
            maps: Maps {
                color: base.base_color_texture().and_then(|t| picture(t.texture())),
                bumps: from.normal_texture().and_then(|t| picture(t.texture())),
                surface: base
                    .metallic_roughness_texture()
                    .and_then(|t| picture(t.texture())),
                shade: from.occlusion_texture().and_then(|t| picture(t.texture())),
                glow: from.emissive_texture().and_then(|t| picture(t.texture())),
            },
            extensions: pbr_extensions(from, raw_mat),
        };
        self.out.materials.push(material);
        let at = self.out.materials.len() - 1;
        self.materials.insert(from.index(), at);
        at
    }

    fn motion(&self, clip: &gltf::Animation<'_>) -> Motion {
        let mut motion = Motion {
            name: clip.name().unwrap_or("Animation").to_owned(),
            ..Motion::default()
        };
        for channel in clip.channels() {
            let buffers = self.buffers;
            let reader = channel.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let Some((times, values)) = reader.read_inputs().zip(reader.read_outputs()) else {
                continue;
            };
            let times: Vec<f32> = times.collect();
            let way = channel.sampler().interpolation();
            let node = channel.target().node();
            if let ReadOutputs::MorphTargetWeights(all) = &values {
                let all: Vec<f32> = all.clone().into_f32().collect();
                let names = node.mesh().map(|mesh| names(&mesh)).unwrap_or_default();
                for (at, name) in names.iter().enumerate() {
                    let own = all.iter().skip(at).step_by(names.len());
                    let own: Vec<[f32; 4]> = own.map(|n| [*n, 0.0, 0.0, 0.0]).collect();
                    let keys = keys(&times, &own, way, false).into_iter();
                    let keys: Vec<(f32, f32)> = keys.map(|(t, n)| (t, n[0])).collect();
                    if keys.iter().any(|(_, much)| *much != 0.0) {
                        motion.shapes.push((name.clone(), keys));
                    }
                }
                continue;
            }
            let Some(bone) = self.bones.get(&node.index()).copied() else {
                continue;
            };
            // From what it is in, in the file, to the bone that it hangs from.
            let on = self.parents[node.index()];
            let own = on.map_or(Mat4::IDENTITY, |on| self.global[on]);
            let up = self.out.rig.bone(bone).and_then(|bone| bone.parent());
            let up = up.and_then(|up| self.out.rig.bone(up));
            let way_in = up.map_or(Mat4::IDENTITY, |up| up.bind().inverse()) * own;
            let track = match motion.bones.iter().position(|track| track.bone == bone) {
                Some(at) => &mut motion.bones[at],
                None => {
                    motion.bones.push(BoneTrack {
                        bone,
                        ..BoneTrack::default()
                    });
                    let last = motion.bones.len() - 1;
                    &mut motion.bones[last]
                }
            };
            match values {
                ReadOutputs::Rotations(all) => {
                    let all: Vec<[f32; 4]> = all.into_f32().collect();
                    let (_, turn, _) = way_in.to_scale_rotation_translation();
                    let keys = keys(&times, &all, way, true).into_iter();
                    let keys = keys.map(|(t, q)| (t, (turn * Quat::from_array(q)).normalize()));
                    track.turns = keys.collect();
                }
                ReadOutputs::Translations(all) => {
                    let all: Vec<[f32; 4]> = all.map(|[x, y, z]| [x, y, z, 0.0]).collect();
                    let (_, rest) = self.out.rest(bone);
                    let keys = keys(&times, &all, way, false).into_iter();
                    let keys = keys.map(|(t, [x, y, z, _])| {
                        (t, way_in.transform_point3(Vec3::new(x, y, z)) - rest)
                    });
                    track.shifts = keys.collect();
                }
                ReadOutputs::Scales(_) | ReadOutputs::MorphTargetWeights(_) => {}
            }
        }
        motion
            .bones
            .retain(|t| !t.turns.is_empty() || !t.shifts.is_empty());
        motion
    }
}

/// Keys with straight ways between them, which look like those of a file.
fn keys(times: &[f32], all: &[[f32; 4]], way: Interpolation, turns: bool) -> Vec<(f32, [f32; 4])> {
    match way {
        Interpolation::Linear => times.iter().copied().zip(all.iter().copied()).collect(),
        Interpolation::Step => {
            let mut keys = Vec::new();
            for (at, (time, value)) in times.iter().zip(all).enumerate() {
                keys.push((*time, *value));
                if let Some(next) = times.get(at + 1) {
                    keys.push((time + (next - time) * 0.999, *value));
                }
            }
            keys
        }
        Interpolation::CubicSpline => {
            // How it arrives, the value, and how it leaves.
            let all = all.as_chunks::<3>().0;
            let mut keys = Vec::new();
            for (at, (from, [_, a, leaves])) in times.iter().zip(all).enumerate() {
                keys.push((*from, *a));
                let next = times.get(at + 1).zip(all.get(at + 1));
                let Some((to, [arrives, b, _])) = next else {
                    continue;
                };
                let long = to - from;
                for step in 1..SMOOTH {
                    let t = step as f32 / SMOOTH as f32;
                    let (t2, t3) = (t * t, t * t * t);
                    let mut value = [0.0; 4];
                    for (n, value) in value.iter_mut().enumerate() {
                        *value = (2.0 * t3 - 3.0 * t2 + 1.0) * a[n]
                            + (t3 - 2.0 * t2 + t) * long * leaves[n]
                            + (3.0 * t2 - 2.0 * t3) * b[n]
                            + (t3 - t2) * long * arrives[n];
                    }
                    if turns {
                        value = Quat::from_array(value).normalize().to_array();
                    }
                    keys.push((from + long * t, value));
                }
            }
            keys
        }
    }
}

/// What the shapes of a mesh are called.
fn names(mesh: &gltf::Mesh<'_>) -> Vec<String> {
    let count = mesh.primitives().map(|part| part.morph_targets().count());
    let count = count.max().unwrap_or(0);
    let extras = mesh.extras().as_ref();
    let extras = extras.and_then(|text| serde_json::from_str::<Value>(text.get()).ok());
    let name = |at: usize| {
        let given = extras.as_ref()?["targetNames"][at].as_str();
        given.map(str::to_owned)
    };
    (0..count)
        .map(|at| name(at).unwrap_or_else(|| format!("Shape {}", at + 1)))
        .collect()
}

fn triangles(corners: &[u32], mode: mesh::Mode) -> Vec<[u32; 3]> {
    match mode {
        mesh::Mode::Triangles => corners.as_chunks::<3>().0.to_vec(),
        // Every other one goes round the other way.
        mesh::Mode::TriangleStrip => corners
            .windows(3)
            .enumerate()
            .map(|(at, c)| [c[0], c[1 + at % 2], c[2 - at % 2]])
            .collect(),
        mesh::Mode::TriangleFan => {
            let rim = corners.get(1..).unwrap_or_default();
            rim.windows(2).map(|c| [corners[0], c[0], c[1]]).collect()
        }
        _ => Vec::new(),
    }
}
