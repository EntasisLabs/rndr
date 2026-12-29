//! Writes a character as a binary glTF 2.0 file.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{Vec2, Vec3};
use rndr_core::Color;
use serde_json::{json, Map, Value};

use super::Character;
use crate::material::{to_linear, Material, Picture, Stuff};
use crate::mesh::{Mesh, PointId};
use crate::rig::BoneId;

const FLOAT: u32 = 5126;
const SHORT: u32 = 5123;
const LONG: u32 = 5125;

/// The numbers of a file, and what says where they are.
#[derive(Default)]
struct Numbers {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Numbers {
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        let from = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        let mut view = json!({"buffer": 0, "byteOffset": from, "byteLength": bytes.len()});
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.views.push(view);
        self.views.len() - 1
    }

    fn accessor(&mut self, accessor: Value) -> usize {
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }

    /// Floats, `N` to each. With `bounds` it says how low and high they go.
    fn floats<const N: usize>(&mut self, all: &[[f32; N]], bounds: bool, on: Option<u32>) -> usize {
        let bytes: Vec<u8> = all.iter().flatten().flat_map(|n| n.to_le_bytes()).collect();
        let view = self.view(&bytes, on);
        let kind = ["", "SCALAR", "VEC2", "VEC3", "VEC4"]
            .get(N)
            .unwrap_or(&"MAT4");
        let mut accessor = json!({
            "bufferView": view, "componentType": FLOAT, "count": all.len(), "type": kind,
        });
        if bounds {
            let [low, high] = ends(all);
            accessor["min"] = json!(low.to_vec());
            accessor["max"] = json!(high.to_vec());
        }
        self.accessor(accessor)
    }

    /// Mostly zeros, so only the others are written.
    fn sparse(&mut self, count: usize, some: &[(u32, Vec3)], bounds: bool) -> usize {
        let places: Vec<u8> = some.iter().flat_map(|(at, _)| at.to_le_bytes()).collect();
        let values: Vec<[f32; 3]> = some.iter().map(|(_, by)| by.to_array()).collect();
        let bytes: Vec<u8> = values
            .iter()
            .flatten()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let (places, bytes) = (self.view(&places, None), self.view(&bytes, None));
        let mut accessor = json!({
            "componentType": FLOAT, "count": count, "type": "VEC3",
            "sparse": {
                "count": some.len(),
                "indices": {"bufferView": places, "componentType": LONG},
                "values": {"bufferView": bytes},
            },
        });
        if bounds {
            // The zeros count too.
            let [low, high] = ends(&values);
            accessor["min"] = json!(low.map(|n| n.min(0.0)).to_vec());
            accessor["max"] = json!(high.map(|n| n.max(0.0)).to_vec());
        }
        self.accessor(accessor)
    }
}

fn ends<const N: usize>(all: &[[f32; N]]) -> [[f32; N]; 2] {
    let mut ends = [[f32::INFINITY; N], [f32::NEG_INFINITY; N]];
    for one in all {
        for (axis, n) in one.iter().enumerate() {
            ends[0][axis] = ends[0][axis].min(*n);
            ends[1][axis] = ends[1][axis].max(*n);
        }
    }
    ends
}

/// What a shape does to every point, and to the way the surface faces there.
struct Moves {
    places: BTreeMap<PointId, Vec3>,
    normals: Vec<Vec3>,
}

impl Moves {
    fn new(mesh: &Mesh, normals: &[Vec3], moves: &BTreeMap<PointId, Vec3>) -> Self {
        let mut places = mesh.places();
        for (point, by) in moves {
            if let Some(at) = places.get_mut(point.0 as usize) {
                *at += *by;
            }
        }
        let turned = mesh.normals(&places);
        let turned = turned.iter().zip(normals).map(|(to, from)| *to - *from);
        Self {
            places: moves.clone(),
            normals: turned.collect(),
        }
    }
}

/// The corners of all faces of one material, without those that are the same.
#[derive(Default)]
struct Part {
    known: HashMap<(PointId, [u32; 5]), u32>,
    points: Vec<PointId>,
    /// Whether each has a normal of its own.
    own: Vec<bool>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

fn linear(color: Color) -> [f32; 3] {
    [color.r, color.g, color.b].map(to_linear)
}

impl Character {
    /// A `.glb` file of it, with everything in that. Its shapes, bones and animations are
    /// there for whatever reads it.
    pub fn to_glb(&self) -> Result<Vec<u8>, String> {
        self.check()?;
        let mut numbers = Numbers::default();
        let order: Vec<BoneId> = self.rig.bones().map(|(id, _)| id).collect();
        let joints: HashMap<BoneId, usize> =
            order.iter().enumerate().map(|(at, id)| (*id, at)).collect();
        // The mesh is the first node, and the bones come after it.
        let node = |bone: &BoneId| joints[bone] + 1;
        let names: Vec<&str> = self.mesh.shapes.iter().map(|s| s.name.as_str()).collect();

        let (primitives, used) = self.primitives(&mut numbers, &joints);
        let mut mesh = json!({"name": "Character", "primitives": primitives});
        if !names.is_empty() {
            mesh["weights"] = json!(vec![0.0; names.len()]);
            mesh["extras"] = json!({"targetNames": names});
        }

        let mut nodes = vec![json!({"name": "Character", "mesh": 0, "skin": 0})];
        let mut tops = vec![0];
        let mut inverse: Vec<[f32; 16]> = Vec::new();
        for id in &order {
            let Some(bone) = self.rig.bone(*id) else {
                continue;
            };
            let (turn, at) = self.rest(*id);
            let mut joint = json!({
                "name": bone.name, "translation": at.to_array(), "rotation": turn.to_array(),
            });
            let children: Vec<usize> = self.rig.children(*id).map(|child| node(&child)).collect();
            if !children.is_empty() {
                joint["children"] = json!(children);
            }
            if bone.parent().is_none() {
                tops.push(node(id));
            }
            nodes.push(joint);
            inverse.push(bone.bind().inverse().to_cols_array());
        }
        let inverse = numbers.floats(&inverse, false, None);
        let skin = json!({
            "joints": order.iter().map(node).collect::<Vec<_>>(),
            "inverseBindMatrices": inverse,
        });

        let animations = self.animations(&mut numbers, &names, node);
        let mut pictures: Vec<&Picture> = Vec::new();
        let mut extensions_used: BTreeSet<&'static str> = BTreeSet::new();
        let used = used.into_iter().map(|at| &self.materials[at]);
        let materials: Vec<Value> = used
            .map(|m| material(m, &mut pictures, &mut extensions_used))
            .collect();
        let mut images = Vec::new();
        for picture in &pictures {
            let view = numbers.view(picture.file(), None);
            images.push(json!({"bufferView": view, "mimeType": picture.kind()}));
        }

        let mut file = Map::new();
        file.insert(
            "asset".into(),
            json!({"version": "2.0", "generator": "rndr_character"}),
        );
        if !extensions_used.is_empty() {
            file.insert(
                "extensionsUsed".into(),
                json!(extensions_used.into_iter().collect::<Vec<_>>()),
            );
        }
        file.insert("scene".into(), json!(0));
        file.insert("scenes".into(), json!([{"nodes": tops}]));
        file.insert("nodes".into(), json!(nodes));
        file.insert("meshes".into(), json!([mesh]));
        file.insert("skins".into(), json!([skin]));
        file.insert("materials".into(), json!(materials));
        if !images.is_empty() {
            let textures = (0..images.len()).map(|at| json!({"source": at, "sampler": 0}));
            file.insert("textures".into(), textures.collect());
            file.insert("images".into(), json!(images));
            // Smooth from near and far, and again and again beyond its rim.
            let sampler = json!({
                "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497,
            });
            file.insert("samplers".into(), json!([sampler]));
        }
        if !animations.is_empty() {
            file.insert("animations".into(), json!(animations));
        }
        if let Some(notes) = &self.notes {
            let files = notes.files.iter().map(|file| numbers.view(file, None));
            let files: Vec<usize> = files.collect();
            file.insert(
                "extras".into(),
                json!({"rndr_character": {"made_from": notes.text, "files": files}}),
            );
        }
        file.insert("accessors".into(), json!(numbers.accessors));
        file.insert("bufferViews".into(), json!(numbers.views));
        file.insert(
            "buffers".into(),
            json!([{"byteLength": numbers.bytes.len()}]),
        );
        pack(&Value::Object(file), &numbers.bytes)
    }

    /// How a bone rests, from the one that it hangs from.
    pub(super) fn rest(&self, id: BoneId) -> (glam::Quat, Vec3) {
        let Some(bone) = self.rig.bone(id) else {
            return Default::default();
        };
        let Some(on) = bone.parent().and_then(|parent| self.rig.bone(parent)) else {
            return (bone.turn.normalize(), bone.at);
        };
        let back = on.turn.inverse();
        ((back * bone.turn).normalize(), back * (bone.at - on.at))
    }

    /// The faces of each material that is used, and which one that is.
    fn primitives(
        &self,
        numbers: &mut Numbers,
        joints: &HashMap<BoneId, usize>,
    ) -> (Vec<Value>, Vec<usize>) {
        const POINTS: Option<u32> = Some(34962);
        let mesh = &self.mesh;
        let places = mesh.places();
        let normals = mesh.normals(&places);
        let mut parts: BTreeMap<usize, Part> = BTreeMap::new();
        for (_, face) in mesh.faces() {
            let part = parts.entry(face.material).or_default();
            let corners: Vec<u32> = face
                .corners
                .iter()
                .map(|corner| {
                    let own = mesh.own_normal(corner);
                    let normal = own.unwrap_or(normals[corner.point.0 as usize]);
                    let (normal, uv) = (normal.to_array(), corner.uv.to_array());
                    let [x, y, z] = normal;
                    // -0 is 0.
                    let same = [x, y, z, uv[0], uv[1]].map(|n| (n + 0.0).to_bits());
                    *part.known.entry((corner.point, same)).or_insert_with(|| {
                        part.points.push(corner.point);
                        part.own.push(own.is_some());
                        part.normals.push(normal);
                        part.uvs.push(uv);
                        part.points.len() as u32 - 1
                    })
                })
                .collect();
            for triangle in mesh.triangles(face) {
                part.indices.extend(triangle.map(|corner| corners[corner]));
            }
        }
        let shapes = mesh.shapes.iter();
        let shapes: Vec<Moves> = shapes
            .map(|s| Moves::new(mesh, &normals, &s.moves))
            .collect();

        let mut primitives = Vec::new();
        for (at, part) in parts.values().enumerate() {
            let points = part.points.iter();
            let at_places: Vec<_> = points
                .clone()
                .map(|p| places[p.0 as usize].to_array())
                .collect();
            let mut binds: Vec<u8> = Vec::new();
            let mut shares: Vec<[f32; 4]> = Vec::new();
            for point in points {
                let (mut bind, mut share) = ([0_u16; 4], [0.0; 4]);
                let weights = mesh.point(*point).map(|p| p.weights).unwrap_or_default();
                for (to, (bone, much)) in weights.shares().iter().enumerate() {
                    (bind[to], share[to]) = (joints[bone] as u16, *much);
                }
                binds.extend(bind.iter().flat_map(|b| b.to_le_bytes()));
                shares.push(share);
            }
            let count = part.points.len();
            let binds = numbers.view(&binds, POINTS);
            let binds = numbers.accessor(json!({
                "bufferView": binds, "componentType": SHORT, "count": count, "type": "VEC4",
            }));
            let indices: Vec<u8> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let indices = numbers.view(&indices, Some(34963));
            let indices = numbers.accessor(json!({
                "bufferView": indices, "componentType": LONG,
                "count": part.indices.len(), "type": "SCALAR",
            }));
            let tangents = compute_tangents(&at_places, &part.normals, &part.uvs, &part.indices);
            let mut primitive = json!({
                "attributes": {
                    "POSITION": numbers.floats(&at_places, true, POINTS),
                    "NORMAL": numbers.floats(&part.normals, false, POINTS),
                    "TANGENT": numbers.floats(&tangents, false, POINTS),
                    "TEXCOORD_0": numbers.floats(&part.uvs, false, POINTS),
                    "JOINTS_0": binds,
                    "WEIGHTS_0": numbers.floats(&shares, false, POINTS),
                },
                "indices": indices,
                "material": at,
            });
            if !shapes.is_empty() {
                let targets = shapes.iter().map(|shape| target(numbers, part, shape));
                primitive["targets"] = targets.collect();
            }
            primitives.push(primitive);
        }
        (primitives, parts.into_keys().collect())
    }

    fn animations(
        &self,
        numbers: &mut Numbers,
        names: &[&str],
        node: impl Fn(&BoneId) -> usize,
    ) -> Vec<Value> {
        let mut animations = Vec::new();
        for motion in &self.motions {
            let (mut channels, mut samplers) = (Vec::new(), Vec::new());
            let mut channel = |numbers: &mut Numbers, node, path, times: &[[f32; 1]], values| {
                let times = numbers.floats(times, true, None);
                samplers.push(json!({"input": times, "output": values}));
                channels.push(json!({
                    "sampler": samplers.len() - 1, "target": {"node": node, "path": path},
                }));
            };
            for track in &motion.bones {
                if self.rig.bone(track.bone).is_none() {
                    continue;
                }
                let at = node(&track.bone);
                if !track.turns.is_empty() {
                    let times: Vec<_> = track.turns.iter().map(|(t, _)| [*t]).collect();
                    let turns = track.turns.iter().map(|(_, q)| q.normalize().to_array());
                    let values = numbers.floats(&turns.collect::<Vec<_>>(), false, None);
                    channel(numbers, at, "rotation", &times, values);
                }
                if !track.shifts.is_empty() {
                    let (_, rest) = self.rest(track.bone);
                    let times: Vec<_> = track.shifts.iter().map(|(t, _)| [*t]).collect();
                    let places = track.shifts.iter().map(|(_, by)| (rest + *by).to_array());
                    let values = numbers.floats(&places.collect::<Vec<_>>(), false, None);
                    channel(numbers, at, "translation", &times, values);
                }
            }
            // All shapes are in one channel, so all have the times of any of them.
            let known = |name: &str| names.contains(&name);
            let shapes: Vec<_> = motion
                .shapes
                .iter()
                .filter(|(name, _)| known(name))
                .collect();
            let mut times: Vec<f32> = shapes
                .iter()
                .flat_map(|(_, k)| k.iter().map(|k| k.0))
                .collect();
            times.sort_by(f32::total_cmp);
            times.dedup();
            if !times.is_empty() {
                let weights = times.iter().flat_map(|time| {
                    let shapes = &shapes;
                    names.iter().map(move |name| {
                        let shape = shapes.iter().find(|(known, _)| known == name);
                        [shape.map_or(0.0, |(_, keys)| at_time(keys, *time))]
                    })
                });
                let values = numbers.floats(&weights.collect::<Vec<_>>(), false, None);
                let times: Vec<_> = times.iter().map(|t| [*t]).collect();
                channel(numbers, 0, "weights", &times, values);
            }
            if !channels.is_empty() {
                animations.push(json!({
                    "name": motion.name, "channels": channels, "samplers": samplers,
                }));
            }
        }
        animations
    }
}

fn at_time(keys: &[(f32, f32)], time: f32) -> f32 {
    let after = keys.partition_point(|(at, _)| *at <= time);
    match (after.checked_sub(1).map(|at| keys[at]), keys.get(after)) {
        (Some((from, a)), Some((to, b))) => a + (b - a) * (time - from) / (to - from),
        (Some((_, a)), None) => a,
        (None, Some((_, b))) => *b,
        (None, None) => 0.0,
    }
}

fn target(numbers: &mut Numbers, part: &Part, shape: &Moves) -> Value {
    let points = || (0_u32..).zip(&part.points);
    let places = points().filter_map(|(at, point)| Some((at, *shape.places.get(point)?)));
    let mut places: Vec<_> = places.collect();
    let normals = points().zip(&part.own).filter_map(|((at, point), own)| {
        // One of its own doesn't know how to turn.
        let by = shape.normals[point.0 as usize];
        (!own && by.length_squared() > 1e-8).then_some((at, by))
    });
    let mut normals: Vec<_> = normals.collect();
    // What is empty isn't allowed.
    for all in [&mut places, &mut normals] {
        if all.is_empty() {
            all.push((0, Vec3::ZERO));
        }
    }
    let count = part.points.len();
    json!({
        "POSITION": numbers.sparse(count, &places, true),
        "NORMAL": numbers.sparse(count, &normals, false),
    })
}

/// Computes area-weighted, Gram-Schmidt orthogonalized `VEC4` vertex tangents
/// (`[tx, ty, tz, w]`) with unit XYZ and handedness `w` in `{-1.0, +1.0}` such that
/// `B = w * cross(N, T)` points up in a picture (`-V`, matching Y-up normal maps).
fn compute_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    const EPSILON: f32 = 1e-12;
    let count = positions.len();
    let mut tan_acc = vec![Vec3::ZERO; count];
    let mut bitan_acc = vec![Vec3::ZERO; count];

    for tri in indices.as_chunks::<3>().0 {
        let [i0, i1, i2] = tri.map(|i| i as usize);
        if i0 >= count || i1 >= count || i2 >= count {
            continue;
        }
        let p0 = Vec3::from(positions[i0]);
        let p1 = Vec3::from(positions[i1]);
        let p2 = Vec3::from(positions[i2]);
        let uv0 = Vec2::from(uvs[i0]);
        let uv1 = Vec2::from(uvs[i1]);
        let uv2 = Vec2::from(uvs[i2]);

        let e1 = p1 - p0;
        let e2 = p2 - p0;
        let area = e1.cross(e2).length();
        if !area.is_finite() || area <= EPSILON {
            continue;
        }

        let duv1 = uv1 - uv0;
        let duv2 = uv2 - uv0;
        let det = duv1.x * duv2.y - duv1.y * duv2.x;
        if !det.is_finite() || det.abs() <= EPSILON {
            continue;
        }

        let inv_det = 1.0 / det;
        let t_tri = (e1 * duv2.y - e2 * duv1.y) * inv_det;
        let b_tri = (e2 * duv1.x - e1 * duv2.x) * inv_det;
        let (Some(t_dir), Some(b_dir)) = (t_tri.try_normalize(), b_tri.try_normalize()) else {
            continue;
        };

        let t_weighted = t_dir * area;
        let b_weighted = b_dir * area;
        for idx in [i0, i1, i2] {
            tan_acc[idx] += t_weighted;
            bitan_acc[idx] += b_weighted;
        }
    }

    (0..count)
        .map(|i| {
            let n = Vec3::from(normals[i]).try_normalize().unwrap_or(Vec3::Y);
            let t_acc = tan_acc[i];
            let ortho = t_acc - n * n.dot(t_acc);
            let len_sq = ortho.length_squared();
            if len_sq > EPSILON && len_sq.is_finite() {
                let t = ortho / len_sq.sqrt();
                let w = if n.cross(t).dot(bitan_acc[i]) > 0.0 {
                    -1.0
                } else {
                    1.0
                };
                [t.x, t.y, t.z, w]
            } else {
                let reference = if n.y.abs() < 0.999 { Vec3::Y } else { Vec3::X };
                let t = reference.cross(n).normalize();
                [t.x, t.y, t.z, 1.0]
            }
        })
        .collect()
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn material<'a>(
    material: &'a Material,
    pictures: &mut Vec<&'a Picture>,
    extensions_used: &mut BTreeSet<&'static str>,
) -> Value {
    let mut texture = |picture: &'a Option<Picture>| {
        let picture = picture.as_ref()?;
        let known = pictures.iter().position(|known| known.is(picture));
        let at = known.unwrap_or_else(|| {
            pictures.push(picture);
            pictures.len() - 1
        });
        Some(json!({"index": at}))
    };
    let [r, g, b] = linear(material.color);
    let alpha = material.color.a.clamp(0.0, 1.0);
    let mut base = json!({
        "baseColorFactor": [r, g, b, alpha],
        "metallicFactor": material.metallic.clamp(0.0, 1.0),
        "roughnessFactor": material.roughness.clamp(0.0, 1.0),
    });
    let maps = &material.maps;
    if let Some(map) = texture(&maps.color) {
        base["baseColorTexture"] = map;
    }
    if let Some(map) = texture(&maps.surface) {
        base["metallicRoughnessTexture"] = map;
    }
    let mut value = json!({"name": material.name, "pbrMetallicRoughness": base});
    let dark = Color::rgb(0.0, 0.0, 0.0); // design-lint: A thing in the scene has it.
    if material.glow != dark {
        value["emissiveFactor"] = json!(linear(material.glow));
    }
    let others = [
        ("normalTexture", &maps.bumps),
        ("occlusionTexture", &maps.shade),
        ("emissiveTexture", &maps.glow),
    ];
    for (name, map) in others {
        if let Some(map) = texture(map) {
            value[name] = map;
        }
    }
    if let Some(cutoff) = material.holes {
        value["alphaMode"] = json!("MASK");
        value["alphaCutoff"] = json!(cutoff.clamp(0.0, 1.0));
    } else if alpha < 1.0 {
        value["alphaMode"] = json!("BLEND");
    }
    if material.two_sided {
        value["doubleSided"] = json!(true);
    }

    let ext = material.extensions;
    let mut extensions = Map::new();
    if ext.has_clearcoat() {
        extensions.insert(
            "KHR_materials_clearcoat".into(),
            json!({
                "clearcoatFactor": clamp_unit(ext.clearcoat_factor),
                "clearcoatRoughnessFactor": clamp_unit(ext.clearcoat_roughness),
            }),
        );
        extensions_used.insert("KHR_materials_clearcoat");
    }
    if ext.has_sheen() {
        extensions.insert(
            "KHR_materials_sheen".into(),
            json!({
                "sheenColorFactor": ext.sheen_color.map(clamp_unit),
                "sheenRoughnessFactor": clamp_unit(ext.sheen_roughness),
            }),
        );
        extensions_used.insert("KHR_materials_sheen");
    }
    if ext.has_anisotropy() {
        let rotation = if ext.anisotropy_rotation.is_finite() {
            ext.anisotropy_rotation
        } else {
            0.0
        };
        extensions.insert(
            "KHR_materials_anisotropy".into(),
            json!({
                "anisotropyStrength": clamp_unit(ext.anisotropy_strength),
                "anisotropyRotation": rotation,
            }),
        );
        extensions_used.insert("KHR_materials_anisotropy");
    }
    if !extensions.is_empty() {
        value["extensions"] = Value::Object(extensions);
    }

    let mut extras = Map::new();
    if material.stuff != Stuff::Plain {
        extras.insert(
            "rndr_stuff".into(),
            json!(material.stuff.name().to_lowercase()),
        );
    }
    if ext.has_subsurface() {
        let extent = if ext.subsurface_extent.is_finite() && ext.subsurface_extent > 0.0 {
            ext.subsurface_extent
        } else {
            0.0
        };
        extras.insert(
            "rndr_subsurface".into(),
            json!({
                "strength": clamp_unit(ext.subsurface_strength),
                "color": ext.subsurface_color.map(clamp_unit),
                "extent": extent,
            }),
        );
    }
    if !extras.is_empty() {
        value["extras"] = Value::Object(extras);
    }
    value
}

fn pack(json: &Value, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut json = serde_json::to_vec(json).map_err(|error| error.to_string())?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let whole = 12 + 8 + json.len() + 8 + bytes.len();
    let whole = u32::try_from(whole).map_err(|_| "it is too large for a file".to_owned())?;
    let mut file = Vec::with_capacity(whole as usize);
    file.extend_from_slice(b"glTF");
    file.extend_from_slice(&2_u32.to_le_bytes());
    file.extend_from_slice(&whole.to_le_bytes());
    for (kind, part) in [(b"JSON", &json[..]), (b"BIN\0", bytes)] {
        file.extend_from_slice(&(part.len() as u32).to_le_bytes());
        file.extend_from_slice(kind);
        file.extend_from_slice(part);
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};
    use rndr_core::Color;
    use rndr_motion::Model;

    use crate::character::read::apart;
    use crate::material::{Material, PbrExtensions, Stuff};
    use crate::mesh::{Corner, Weights};
    use crate::Character;

    fn quad_character(material: Material, uvs: [[f32; 2]; 4]) -> Character {
        let mut character = Character::default();
        let root = character.rig.add_bone("Root", None, Vec3::ZERO).unwrap();
        character.materials.push(material);
        let pts = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]
        .map(|[x, y, z]| {
            character
                .mesh
                .add_point(Vec3::new(x, y, z), Weights::of(root))
        });
        let corners = (0..4)
            .map(|i| Corner::new(pts[i], Vec2::from(uvs[i])))
            .collect();
        character.mesh.add_face(corners, 0);
        character
    }

    #[test]
    fn to_glb_emits_valid_vec4_tangents_and_loads_in_motion_model() {
        let character = quad_character(
            Material::new("Quad", Color::WHITE),
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        );
        let glb = character.to_glb().unwrap();

        let (json, _) = apart(&glb).unwrap();
        let prim = &json["meshes"][0]["primitives"][0];
        let tangent_acc_idx = prim["attributes"]["TANGENT"]
            .as_u64()
            .expect("TANGENT attribute must be present") as usize;
        let tangent_acc = &json["accessors"][tangent_acc_idx];
        assert_eq!(tangent_acc["type"], "VEC4");
        assert_eq!(tangent_acc["componentType"], 5126);
        assert_eq!(tangent_acc["count"], 4);

        // Verify parsed glTF tangents are unit length, orthogonal to normals, and |w| == 1.0.
        let doc = gltf::Gltf::from_slice(&glb).unwrap();
        let blob = doc.blob.as_deref().unwrap();
        let gltf_prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let reader = gltf_prim.reader(|_| Some(blob));
        let normals: Vec<[f32; 3]> = reader.read_normals().unwrap().collect();
        let tangents: Vec<[f32; 4]> = reader
            .read_tangents()
            .expect("glTF reader must find TANGENT")
            .collect();
        assert_eq!(tangents.len(), 4);
        for (n, t) in normals.iter().zip(&tangents) {
            let n = Vec3::from(*n).normalize();
            let tv = Vec3::new(t[0], t[1], t[2]);
            assert!((tv.length() - 1.0).abs() < 1e-5, "non-unit tangent: {t:?}");
            assert!(
                tv.dot(n).abs() < 1e-5,
                "tangent not orthogonal to normal: T={tv}, N={n}"
            );
            assert!(t[3].abs() == 1.0, "handedness must be ±1.0, got {}", t[3]);
            // +U = +X, +V = +Y, N = +Z => T = +X, w = -1.0 (B = -Y = -V).
            assert!(tv.abs_diff_eq(Vec3::X, 1e-5), "expected +X, got {tv}");
            assert_eq!(t[3], -1.0);
        }

        // Must also parse cleanly through rndr_motion::Model::read.
        let model = Model::read(glb).unwrap();
        assert!(!model.file().is_empty());
        assert_eq!(model.bone_names(), vec!["Root"]);
    }

    #[test]
    fn to_glb_degenerate_uvs_produce_valid_orthonormal_fallback_tangents() {
        let character = quad_character(Material::new("Degenerate", Color::WHITE), [[0.5, 0.5]; 4]);
        let glb = character.to_glb().unwrap();
        let doc = gltf::Gltf::from_slice(&glb).unwrap();
        let blob = doc.blob.as_deref().unwrap();
        let gltf_prim = doc.meshes().next().unwrap().primitives().next().unwrap();
        let reader = gltf_prim.reader(|_| Some(blob));
        let normals: Vec<[f32; 3]> = reader.read_normals().unwrap().collect();
        let tangents: Vec<[f32; 4]> = reader.read_tangents().unwrap().collect();
        assert_eq!(tangents.len(), 4);
        for (n, t) in normals.iter().zip(&tangents) {
            let n = Vec3::from(*n).normalize();
            let tv = Vec3::new(t[0], t[1], t[2]);
            assert!(tv.is_finite());
            assert!((tv.length() - 1.0).abs() < 1e-5);
            assert!(tv.dot(n).abs() < 1e-5);
            assert_eq!(t[3].abs(), 1.0);
        }
        assert!(Model::read(glb).is_ok());
    }

    #[test]
    fn default_pbr_extensions_emit_no_extensions_used_or_material_extensions() {
        let mat = Material::new("Plain", Color::WHITE);
        assert!(mat.extensions.is_default());
        assert!(!mat.extensions.has_clearcoat());
        assert!(!mat.extensions.has_sheen());
        assert!(!mat.extensions.has_anisotropy());
        assert!(!mat.extensions.has_subsurface());

        let character = quad_character(mat, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        let glb = character.to_glb().unwrap();
        let (json, _) = apart(&glb).unwrap();
        assert!(
            json.get("extensionsUsed").is_none(),
            "default material must not emit extensionsUsed: {json}"
        );
        assert!(
            json["materials"][0].get("extensions").is_none(),
            "default material must not emit material.extensions"
        );
        assert!(
            json["materials"][0].get("extras").is_none(),
            "default plain material must not emit material.extras"
        );

        let read_back = Character::read(glb).unwrap();
        assert_eq!(read_back.materials[0].extensions, PbrExtensions::default());
    }

    #[test]
    fn pbr_extensions_round_trip_through_glb_and_character_read() {
        let ext = PbrExtensions {
            clearcoat_factor: 0.75,
            clearcoat_roughness: 0.15,
            sheen_color: [0.8, 0.4, 0.2],
            sheen_roughness: 0.55,
            anisotropy_strength: 0.65,
            anisotropy_rotation: 1.25,
            subsurface_strength: 0.45,
            subsurface_color: [0.9, 0.25, 0.15],
            subsurface_extent: 0.018,
        };
        assert!(!ext.is_default());
        assert!(ext.has_clearcoat());
        assert!(ext.has_sheen());
        assert!(ext.has_anisotropy());
        assert!(ext.has_subsurface());

        let mut mat = Material::new("Fancy", Color::WHITE);
        mat.stuff = Stuff::Skin;
        mat.extensions = ext;

        let character = quad_character(mat, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        let glb = character.to_glb().unwrap();

        let (json, _) = apart(&glb).unwrap();
        let used = json["extensionsUsed"]
            .as_array()
            .expect("extensionsUsed must be present");
        let used_names: Vec<&str> = used.iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(
            used_names,
            vec![
                "KHR_materials_anisotropy",
                "KHR_materials_clearcoat",
                "KHR_materials_sheen",
            ]
        );
        assert!(json["materials"][0]["extensions"]["KHR_materials_clearcoat"].is_object());
        assert!(json["materials"][0]["extensions"]["KHR_materials_sheen"].is_object());
        assert!(json["materials"][0]["extensions"]["KHR_materials_anisotropy"].is_object());
        assert_eq!(json["materials"][0]["extras"]["rndr_stuff"], "skin");
        assert!(json["materials"][0]["extras"]["rndr_subsurface"].is_object());

        // Round-trip through Character::read (which also validates via Model::read).
        let read_back = Character::read(glb.clone()).unwrap();
        assert_eq!(read_back.materials.len(), 1);
        assert_eq!(read_back.materials[0].stuff, Stuff::Skin);
        assert_eq!(read_back.materials[0].extensions, ext);

        // And directly through rndr_motion::Model::read.
        assert!(Model::read(glb).is_ok());
    }
}
