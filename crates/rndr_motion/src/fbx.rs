//! Makes a `.glb` file of an FBX file, so that all else only has to know one.

use std::borrow::Cow;

use glam::{DMat4, DQuat, DVec3, Vec3};
use serde_json::{json, Value};

/// The most memory a file may take. Damaged ones can ask for any amount.
const MOST_MEMORY: usize = 1 << 30;
/// Nodes in nodes. No skeleton is near it.
const DEEPEST: u32 = 1000;
/// How long a value that jumps takes to, in seconds.
const JUMP: f64 = 0.001;

/// Numbers that are the same but for rounding.
const SAME: f64 = 1e-5;

/// The file as it is, or what an FBX file has in it as a `.glb` file. Without
/// `meshes` those stay out, and only the skeleton and its animations are in it.
pub(crate) fn to_glb(file: &[u8], meshes: bool) -> Result<Cow<'_, [u8]>, String> {
    if !is_fbx(file) {
        return Ok(Cow::Borrowed(file));
    }
    let memory = || ufbx::AllocatorOpts {
        memory_limit: MOST_MEMORY,
        ..Default::default()
    };
    let scene = ufbx::load_memory(
        file,
        ufbx::LoadOpts {
            temp_allocator: memory(),
            result_allocator: memory(),
            file_format: ufbx::FileFormat::Fbx,
            ignore_embedded: !meshes,
            generate_missing_normals: true,
            node_depth_limit: DEEPEST,
            // Metres, with +Y up, in the mesh itself and not as a scale that
            // every bone would have.
            target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
            target_unit_meters: 1.0,
            space_conversion: ufbx::SpaceConversion::ModifyGeometry,
            geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
            inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
            ..Default::default()
        },
    )
    .map_err(|error| reason(&error))?;
    let mut writer = Writer::default();
    let rests = rests(&scene);
    writer.nodes(&scene, &rests)?;
    if meshes {
        for node in &scene.nodes {
            writer.mesh(node)?;
        }
    }
    for stack in &scene.anim_stacks {
        let opts = ufbx::BakeOpts {
            temp_allocator: memory(),
            result_allocator: memory(),
            trim_start_time: true,
            step_handling: ufbx::BakeStepHandling::CustomDuration,
            step_custom_duration: JUMP,
            key_reduction_enabled: true,
            key_reduction_rotation: true,
            ..Default::default()
        };
        let baked = ufbx::bake_anim(&scene, &stack.anim, opts).map_err(|error| reason(&error))?;
        writer.animation(&stack.element.name, &scene, &baked, &rests);
    }
    writer.finish().map(Cow::Owned)
}

fn is_fbx(file: &[u8]) -> bool {
    // The old kind is text, which can start with any remark.
    let start = &file[..file.len().min(4096)];
    let has = |what: &[u8]| start.windows(what.len()).any(|at| at == what);
    file.starts_with(b"Kaydara FBX Binary")
        || !file.starts_with(b"glTF")
            && !file.trim_ascii_start().starts_with(b"{")
            && (has(b"; FBX") || has(b"FBXHeaderExtension"))
}

fn reason(error: &ufbx::Error) -> String {
    match error.type_ {
        ufbx::ErrorType::UnsupportedVersion => {
            "its FBX version is too old. Export it as FBX 2011 or later".into()
        }
        ufbx::ErrorType::MemoryLimit | ufbx::ErrorType::OutOfMemory => "it is too large".into(),
        _ => "it is damaged".into(),
    }
}

/// Where a node is on the one it is in.
#[derive(Clone, Copy)]
struct Place {
    at: DVec3,
    turn: DQuat,
    size: DVec3,
}

impl Place {
    fn matrix(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(self.size, self.turn, self.at)
    }
}

fn vec3(v: ufbx::Vec3) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}

fn quat(q: ufbx::Quat) -> DQuat {
    DQuat::from_xyzw(q.x, q.y, q.z, q.w)
}

fn matrix(m: &ufbx::Matrix) -> DMat4 {
    DMat4::from_cols_array(&[
        m.m00, m.m10, m.m20, 0.0, m.m01, m.m11, m.m21, 0.0, m.m02, m.m12, m.m22, 0.0, m.m03, m.m13,
        m.m23, 1.0,
    ])
}

fn local(node: &ufbx::Node) -> Place {
    let place = &node.local_transform;
    Place {
        at: vec3(place.translation),
        turn: quat(place.rotation),
        size: vec3(place.scale),
    }
}

/// How each node rests. A file can be saved in the middle of a step, but the
/// skin, or else the pose it was bound in, remembers how the bones were.
fn rests(scene: &ufbx::Scene) -> Vec<Place> {
    let mut bound: Vec<Option<DMat4>> = vec![None; scene.nodes.len()];
    for pose in scene.poses.into_iter().filter(|pose| pose.is_bind_pose) {
        for bone in &pose.bone_poses {
            let index = bone.bone_node.element.typed_id as usize;
            bound[index].get_or_insert(matrix(&bone.bone_to_world));
        }
    }
    let mut skinned = vec![false; scene.nodes.len()];
    for cluster in &scene.skin_clusters {
        if let Some(bone) = &cluster.bone_node {
            let index = bone.element.typed_id as usize;
            if !std::mem::replace(&mut skinned[index], true) {
                bound[index] = Some(matrix(&cluster.bind_to_world));
            }
        }
    }
    let mut globals: Vec<DMat4> = Vec::new();
    let mut rests = Vec::new();
    // What a node is in comes before it.
    for (index, node) in scene.nodes.into_iter().enumerate() {
        let on = node.parent.as_ref().map(|on| on.element.typed_id as usize);
        let on = on.and_then(|on| globals.get(on)).copied();
        let on = on.unwrap_or(DMat4::IDENTITY);
        let rest = bound[index].filter(|_| !node.is_root).and_then(|global| {
            let (size, turn, at) = (on.inverse() * global).to_scale_rotation_translation();
            let whole = size.is_finite() && turn.is_finite() && at.is_finite();
            (whole && size.abs().min_element() > SAME).then_some(Place { at, turn, size })
        });
        let rest = rest.unwrap_or_else(|| local(node));
        globals.push(on * rest.matrix());
        rests.push(rest);
    }
    rests
}

/// The parts of a glTF file.
#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    nodes: Vec<Value>,
    tops: Vec<usize>,
    meshes: Vec<Value>,
    skins: Vec<Value>,
    materials: Vec<Value>,
    /// The material each one was made from.
    made: Vec<Option<u32>>,
    textures: Vec<Value>,
    images: Vec<Value>,
    animations: Vec<Value>,
}

/// The index of a node in the glTF file, where the scene isn't one.
fn index(node: &ufbx::Node) -> Option<usize> {
    (node.element.typed_id as usize).checked_sub(1)
}

impl Writer {
    fn view(&mut self, bytes: &[u8]) -> usize {
        let view = json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": bytes.len()});
        self.bytes.extend(bytes);
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        self.views.push(view);
        self.views.len() - 1
    }

    /// Numbers of a glTF `kind`, `count` times.
    fn numbers(&mut self, kind: &str, component: u32, count: usize, bytes: &[u8]) -> usize {
        let view = self.view(bytes);
        self.accessors.push(json!({
            "bufferView": view, "type": kind, "componentType": component, "count": count,
        }));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, all: &[[f32; N]]) -> usize {
        let kind = match N {
            1 => "SCALAR",
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            _ => "MAT4",
        };
        let bytes: Vec<u8> = all.iter().flatten().flat_map(|n| n.to_le_bytes()).collect();
        self.numbers(kind, 5126, all.len(), &bytes)
    }

    fn nodes(&mut self, scene: &ufbx::Scene, rests: &[Place]) -> Result<(), String> {
        for (node, rest) in scene.nodes.into_iter().zip(rests) {
            let children: Vec<usize> = node.children.into_iter().filter_map(index).collect();
            if node.is_root {
                self.tops = children;
                continue;
            }
            let Place { at, turn, size } = rest;
            if !(at.is_finite() && turn.is_finite() && size.is_finite()) {
                return Err("some of its numbers are missing or too large".into());
            }
            let mut value = json!({
                "name": &*node.element.name,
                "translation": at.as_vec3().to_array(),
                "rotation": turn.normalize().as_quat().to_array(),
                "scale": size.as_vec3().to_array(),
            });
            if !children.is_empty() {
                value["children"] = json!(children);
            }
            self.nodes.push(value);
        }
        Ok(())
    }

    fn mesh(&mut self, node: &ufbx::Node) -> Result<(), String> {
        let Some((mesh, at)) = node.mesh.as_ref().zip(index(node)) else {
            return Ok(());
        };
        if !node.visible {
            return Ok(());
        }
        if !mesh
            .vertices
            .iter()
            .all(|at| vec3(*at).as_vec3().is_finite())
        {
            return Err("some of its numbers are missing or too large".into());
        }
        let skin = mesh.skin_deformers.into_iter().next();
        let skin = skin.filter(|skin| !skin.clusters.is_empty());
        let mut parts = Vec::new();
        for part in &mesh.material_parts {
            let index = part.index as usize;
            let material = node.materials.as_ref().get(index);
            let material = material.or(mesh.materials.as_ref().get(index));
            let shift = material
                .and_then(|m| picture(m))
                .map_or(DMat4::IDENTITY, |p| {
                    if p.has_uv_transform {
                        matrix(&p.uv_to_texture)
                    } else {
                        DMat4::IDENTITY
                    }
                });
            if let Some(mut value) = self.part(mesh, part, skin, shift) {
                value["material"] = json!(self.material(material.map(|m| &**m)));
                parts.push(value);
            }
        }
        if parts.is_empty() {
            return Ok(());
        }
        self.nodes[at]["mesh"] = json!(self.meshes.len());
        self.meshes.push(json!({"primitives": parts}));
        if let Some(skin) = skin {
            let mut joints = Vec::new();
            let mut binds = Vec::new();
            for cluster in &skin.clusters {
                // Those without a bone are left out when it is loaded.
                let bone = cluster.bone_node.as_ref().and_then(|bone| index(bone));
                joints.push(bone.unwrap_or(at));
                binds.push(matrix(&cluster.geometry_to_bone).as_mat4().to_cols_array());
            }
            let binds = self.floats(&binds);
            self.nodes[at]["skin"] = json!(self.skins.len());
            self.skins
                .push(json!({"joints": joints, "inverseBindMatrices": binds}));
        }
        Ok(())
    }

    /// The faces of one material.
    fn part(
        &mut self,
        mesh: &ufbx::Mesh,
        part: &ufbx::MeshPart,
        skin: Option<&ufbx::SkinDeformer>,
        shift: DMat4,
    ) -> Option<Value> {
        let mut corners: Vec<u32> = Vec::new();
        let mut face_corners = vec![0; mesh.max_face_triangles * 3];
        for face in &part.face_indices {
            let face = mesh.faces[*face as usize];
            if face.num_indices >= 3 {
                let count = ufbx::triangulate_face(&mut face_corners, mesh, face) as usize;
                corners.extend(&face_corners[..count * 3]);
            }
        }
        if corners.is_empty() {
            return None;
        }
        // Corners that are the same in every way are one.
        let mut known = std::collections::HashMap::new();
        let mut firsts: Vec<(usize, [f32; 3], [f32; 2])> = Vec::new();
        let mut indices: Vec<u8> = Vec::new();
        for corner in &corners {
            let corner = *corner as usize;
            let vertex = mesh.vertex_indices[corner] as usize;
            let normal = match mesh.vertex_normal.exists {
                true => vec3(mesh.vertex_normal[corner]).normalize_or(DVec3::Y),
                false => DVec3::Y,
            };
            let normal = normal.as_vec3().to_array();
            let uv = match mesh.vertex_uv.exists {
                true => {
                    let uv = mesh.vertex_uv[corner];
                    let uv = shift.transform_point3(DVec3::new(uv.x, uv.y, 0.0));
                    // Pictures start at the bottom there.
                    [uv.x as f32, 1.0 - uv.y as f32]
                }
                false => [0.0; 2],
            };
            let key = (vertex, normal.map(f32::to_bits), uv.map(f32::to_bits));
            let index = *known.entry(key).or_insert_with(|| {
                firsts.push((vertex, normal, uv));
                firsts.len() as u32 - 1
            });
            indices.extend(index.to_le_bytes());
        }
        let places = firsts.iter().map(|(v, _, _)| vec3(mesh.vertices[*v]));
        let places: Vec<[f32; 3]> = places.map(|at| at.as_vec3().to_array()).collect();
        let normals: Vec<[f32; 3]> = firsts.iter().map(|(_, normal, _)| *normal).collect();
        let uvs: Vec<[f32; 2]> = firsts.iter().map(|(_, _, uv)| *uv).collect();
        let place = self.floats(&places);
        let corner = |pick: fn(Vec3, Vec3) -> Vec3| {
            let all = places.iter().map(|at| Vec3::from_array(*at));
            all.reduce(pick).unwrap_or_default().to_array()
        };
        self.accessors[place]["min"] = json!(corner(Vec3::min));
        self.accessors[place]["max"] = json!(corner(Vec3::max));
        let mut attributes = json!({
            "POSITION": place,
            "NORMAL": self.floats(&normals),
            "TEXCOORD_0": self.floats(&uvs),
        });
        if let Some(skin) = skin {
            let mut joints: Vec<u8> = Vec::new();
            let mut shares: Vec<[f32; 4]> = Vec::new();
            for (vertex, _, _) in &firsts {
                let mut most: Vec<(u16, f32)> = Vec::new();
                if let Some(vertex) = skin.vertices.as_ref().get(*vertex) {
                    let from = vertex.weight_begin as usize;
                    let all = &skin.weights.as_ref()[from..from + vertex.num_weights as usize];
                    let pull = |w: &ufbx::SkinWeight| {
                        Some((u16::try_from(w.cluster_index).ok()?, w.weight as f32))
                    };
                    most = all.iter().filter_map(pull).collect();
                    most.sort_by(|a, b| b.1.total_cmp(&a.1));
                }
                most.resize(4, (0, 0.0));
                joints.extend(most.iter().flat_map(|(joint, _)| joint.to_le_bytes()));
                shares.push([most[0].1, most[1].1, most[2].1, most[3].1]);
            }
            attributes["JOINTS_0"] = json!(self.numbers("VEC4", 5123, firsts.len(), &joints));
            attributes["WEIGHTS_0"] = json!(self.floats(&shares));
        }
        let indices = self.numbers("SCALAR", 5125, corners.len(), &indices);
        Some(json!({"attributes": attributes, "indices": indices}))
    }

    fn material(&mut self, material: Option<&ufbx::Material>) -> usize {
        let id = material.map(|m| m.element.element_id);
        if let Some(at) = self.made.iter().position(|made| *made == id) {
            return at;
        }
        // These programs show both sides unless told not to, and hair and
        // clothes count on it.
        let mut value = json!({"doubleSided": true});
        let mut color = [0.8, 0.8, 0.8, 1.0];
        if let Some(material) = material {
            let map = &material.pbr.base_color;
            if map.has_value {
                let factor = &material.pbr.base_factor;
                let factor = if factor.has_value {
                    factor.value_vec4.x
                } else {
                    1.0
                };
                let shade = |n: f64| (n * factor).clamp(0.0, 1.0);
                let ufbx::Vec4 { x, y, z, .. } = map.value_vec4;
                color = [shade(x), shade(y), shade(z), 1.0];
            }
            if let Some(texture) = picture(material) {
                // It is in place of the color.
                color = [1.0; 4];
                let texture = self.texture(texture);
                value["pbrMetallicRoughness"] = json!({"baseColorTexture": {"index": texture}});
                if material.pbr.opacity.texture.is_some() {
                    value["alphaMode"] = json!("MASK");
                }
            }
        }
        value["pbrMetallicRoughness"]["baseColorFactor"] = json!(color);
        self.materials.push(value);
        self.made.push(id);
        self.materials.len() - 1
    }

    fn texture(&mut self, texture: &ufbx::Texture) -> usize {
        let video = texture.video.as_ref().map(|video| &*video.content);
        let content = match &*texture.content {
            [] => video.unwrap_or_default(),
            content => content,
        };
        let image = if content.is_empty() {
            // Not in the file, which has only a place on someone's disk.
            json!({"uri": "missing"})
        } else {
            let kind = match content {
                [0x89, b'P', b'N', b'G', ..] => "image/png",
                _ => "image/jpeg",
            };
            json!({"bufferView": self.view(content), "mimeType": kind})
        };
        self.images.push(image);
        self.textures.push(json!({"source": self.images.len() - 1}));
        self.textures.len() - 1
    }

    fn animation(
        &mut self,
        name: &str,
        scene: &ufbx::Scene,
        baked: &ufbx::BakedAnim,
        rests: &[Place],
    ) {
        let mut all: Vec<Option<&ufbx::BakedNode>> = vec![None; rests.len()];
        for node in &baked.nodes {
            all[node.typed_id as usize] = Some(node);
        }
        let still =
            |n: &ufbx::BakedNode| n.constant_translation && n.constant_rotation && n.constant_scale;
        if baked.nodes.iter().all(still) {
            return;
        }
        // The times go by the keys. The range a file gives for them can be wrong.
        let firsts = baked.nodes.iter().flat_map(|n| {
            let place = n.translation_keys.first().map(|k| k.time);
            let turn = n.rotation_keys.first().map(|k| k.time);
            let size = n.scale_keys.first().map(|k| k.time);
            [
                place.filter(|_| !n.constant_translation),
                turn.filter(|_| !n.constant_rotation),
                size.filter(|_| !n.constant_scale),
            ]
        });
        let start = firsts.flatten().fold(f64::INFINITY, f64::min) as f32;
        let mut channels = Vec::new();
        let mut samplers = Vec::new();
        for ((node, rest), baked) in scene.nodes.into_iter().zip(rests).zip(all) {
            let Some(at) = index(node) else { continue };
            // What the animation leaves alone is where the file was saved, which
            // needn't be how it rests.
            let now = local(node);
            let vector = |v: DVec3| v.as_vec3().to_array();
            let turned = |q: DQuat| q.normalize().as_quat().to_array();
            let place = keys(
                baked.map(|b| b.translation_keys.iter().map(|k| (k.time, vec3(k.value)))),
                (now.at, rest.at),
                |a, b| a.abs_diff_eq(b, SAME),
                start,
            );
            let turn = keys(
                baked.map(|b| b.rotation_keys.iter().map(|k| (k.time, quat(k.value)))),
                (now.turn, rest.turn),
                |a, b| a.dot(b).abs() > 1.0 - SAME * SAME,
                start,
            );
            let size = keys(
                baked.map(|b| b.scale_keys.iter().map(|k| (k.time, vec3(k.value)))),
                (now.size, rest.size),
                |a, b| a.abs_diff_eq(b, SAME),
                start,
            );
            let mut channel = |path: &str, input: usize, output: usize| {
                let target = json!({"node": at, "path": path});
                channels.push(json!({"sampler": samplers.len(), "target": target}));
                samplers.push(json!({"input": input, "output": output}));
            };
            for (path, found) in [("translation", place), ("scale", size)] {
                if let Some((times, values)) = found {
                    let values: Vec<[f32; 3]> = values.into_iter().map(vector).collect();
                    channel(path, self.floats(&times), self.floats(&values));
                }
            }
            if let Some((times, values)) = turn {
                let values: Vec<[f32; 4]> = values.into_iter().map(turned).collect();
                channel("rotation", self.floats(&times), self.floats(&values));
            }
        }
        if !channels.is_empty() {
            let value = json!({"name": name, "channels": channels, "samplers": samplers});
            self.animations.push(value);
        }
    }

    fn finish(self) -> Result<Vec<u8>, String> {
        let mut root = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": self.tops}],
            "buffers": [{"byteLength": self.bytes.len()}],
        });
        for (name, all) in [
            ("bufferViews", self.views),
            ("accessors", self.accessors),
            ("nodes", self.nodes),
            ("meshes", self.meshes),
            ("skins", self.skins),
            ("materials", self.materials),
            ("textures", self.textures),
            ("images", self.images),
            ("animations", self.animations),
        ] {
            // None of them is said by leaving it out.
            if !all.is_empty() {
                root[name] = Value::Array(all);
            }
        }
        let mut text = root.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let long = 12 + 8 + text.len() + 8 + self.bytes.len();
        let size = |n: usize| u32::try_from(n).map_err(|_| "it is too large".to_owned());
        let mut file = Vec::with_capacity(long);
        file.extend(b"glTF");
        file.extend(2u32.to_le_bytes());
        file.extend(size(long)?.to_le_bytes());
        for (kind, bytes) in [(b"JSON", &text), (b"BIN\0", &self.bytes)] {
            file.extend(size(bytes.len())?.to_le_bytes());
            file.extend(kind);
            file.extend(bytes);
        }
        Ok(file)
    }
}

/// The picture on a material.
fn picture(material: &ufbx::Material) -> Option<&ufbx::Texture> {
    let map = &material.pbr.base_color;
    let texture = map.texture.as_ref().filter(|_| map.texture_enabled)?;
    // Of several on top of each other, the lowest covers all of it.
    let file = texture.file_textures.into_iter().next();
    Some(file.unwrap_or(texture))
}

type Keys<T> = (Vec<[f32; 1]>, Vec<T>);

/// The keys, or `None` when they only say what is so at rest. One that never
/// changes has one key, at `start`.
fn keys<T: Copy>(
    baked: Option<impl Iterator<Item = (f64, T)>>,
    (now, rest): (T, T),
    same: impl Fn(T, T) -> bool,
    start: f32,
) -> Option<Keys<T>> {
    let mut times: Vec<[f32; 1]> = Vec::new();
    let mut values = Vec::new();
    for (time, value) in baked.into_iter().flatten() {
        let time = time as f32;
        if times.last().is_none_or(|[last]| time > *last) {
            times.push([time]);
            values.push(value);
        }
    }
    let first = values.first().copied().unwrap_or(now);
    if values.iter().all(|value| same(*value, first)) {
        (times, values) = (vec![[start]], vec![first]);
    }
    let moves = values.iter().any(|value| !same(*value, rest));
    moves.then_some((times, values))
}
