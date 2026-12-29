//! The shapes a face can take, such as a smile. glTF calls them morph targets,
//! and FBX blend shapes.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use gltf::{accessor, json::validation, mesh};
use serde::Deserialize;

use crate::model::{self, Piece, Vertex};
use crate::reach;

/// The most shapes that are read of one model. The rest are left out.
pub(crate) const MOST: usize = 500;
/// The most vertices that shapes can move, all together. A face of 50 thousand
/// has room for 300 where every vertex moves.
const MOST_OFFSETS: usize = 1 << 24;
/// The most vertices and triangles that are looked at for it, as many shapes of
/// a small file can use the same numbers.
const MOST_WORK: usize = 1 << 27;

/// A shape of a model. The same one on several meshes, such as a face and its
/// teeth, is one.
#[derive(Clone)]
pub(crate) struct Morph {
    pub name: String,
    /// See [`plain`].
    pub plain: String,
    /// How strong it is until someone changes it, from 0 to 1.
    pub rest: f32,
    /// How much further what each bone has a part in moving goes at 1, in its box.
    pub reach: Vec<(usize, [Vec3; 2])>,
}

/// What a shape does to one piece.
#[derive(Clone)]
pub(crate) struct Offsets {
    /// Which of the model's shapes.
    pub morph: usize,
    pub moved: Vec<Offset>,
}

/// How far a vertex goes, and how the way it faces changes.
#[derive(Clone)]
pub(crate) struct Offset {
    pub vertex: u32,
    pub at: Vec3,
    pub normal: Vec3,
}

/// What is left of a name that programs write in their own ways: `jaw_open` and
/// `JawOpen`.
pub(crate) fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// What each shape of a mesh is called.
pub(crate) fn names(mesh: &gltf::Mesh<'_>) -> Vec<String> {
    #[derive(Default, Deserialize)]
    struct Extras {
        #[serde(default, rename = "targetNames")]
        names: Vec<serde_json::Value>,
    }
    let parts = mesh.primitives();
    let count = parts.map(|part| part.morph_targets().take(MOST).count());
    let count = count.max().unwrap_or(0);
    if count == 0 {
        return Vec::new();
    }
    let extras = mesh.extras().as_ref();
    let extras: Extras = extras
        .and_then(|text| serde_json::from_str(text.get()).ok())
        .unwrap_or_default();
    let own = mesh.name().map(model::name).filter(|name| !name.is_empty());
    let own = own.unwrap_or_else(|| "Shape".into());
    let given = extras.names.iter().take(count);
    let given: Vec<_> = given.map(|name| name.as_str().map(model::name)).collect();
    let before = prefix(given.iter().flatten());
    let mut names: Vec<String> = Vec::new();
    for at in 0..count {
        let name = given.get(at).and_then(Option::as_deref);
        let name = name.map(|name| name[before..].to_owned());
        let name = name.filter(|name| !name.is_empty());
        let name = name.unwrap_or_else(|| format!("{own} {}", at + 1));
        let taken = names.contains(&name);
        names.push(if taken {
            format!("{name} {}", at + 1)
        } else {
            name
        });
    }
    names
}

/// How many bytes to leave out of the start of each name. Maya puts what holds the
/// shapes there: `blendShape1.smile`. Sides are written like that too: `eye.L`.
fn prefix<'a>(names: impl Iterator<Item = &'a String> + Clone) -> usize {
    let mut parts = names.map(|name| name.split_once('.'));
    let Some(Some((of, _))) = parts.clone().next() else {
        return 0;
    };
    let several = parts.clone().count() > 1 || plain(of).contains("blendshape");
    let is_word = |rest: &str| rest.chars().filter(|c| c.is_alphabetic()).count() > 2;
    let same = parts.all(|part| part.is_some_and(|(o, rest)| o == of && is_word(rest)));
    if several && same {
        of.len() + 1
    } else {
        0
    }
}

/// How strong a file has each shape of the mesh on a node, before it is animated.
pub(crate) fn rests(node: &gltf::Node<'_>) -> Vec<f32> {
    let own = node.mesh().and_then(|mesh| mesh.weights());
    let all = node.weights().or(own).unwrap_or_default();
    all.iter()
        .take(MOST)
        .map(|weight| strength(*weight))
        .collect()
}

/// A weight that a slider can have.
pub(crate) fn strength(weight: f32) -> f32 {
    if weight.is_finite() {
        weight.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// What a mesh says about its shapes.
pub(crate) struct Shapes {
    mesh: usize,
    names: Vec<String>,
    rests: Vec<f32>,
}

impl Shapes {
    pub fn of(node: &gltf::Node<'_>, mesh: &gltf::Mesh<'_>) -> Self {
        Self {
            mesh: mesh.index(),
            names: names(mesh),
            rests: rests(node),
        }
    }
}

/// Reads the shapes of a model, one piece after another.
pub(crate) struct Reader {
    morphs: Vec<Morph>,
    /// Where each is first in the file: a mesh, and which of its shapes.
    first: Vec<[usize; 2]>,
    offsets: usize,
    work: usize,
}

impl Reader {
    pub fn new() -> Self {
        Self {
            morphs: Vec::new(),
            first: Vec::new(),
            offsets: MOST_OFFSETS,
            work: MOST_WORK,
        }
    }

    /// The shapes of a piece. `smooth` is whether the file says which way it faces.
    pub fn piece(
        &mut self,
        part: &mesh::Primitive<'_>,
        buffers: &[Vec<u8>],
        shapes: &Shapes,
        (vertices, indices): (&[Vertex], &[u32]),
        smooth: bool,
    ) -> Vec<Offsets> {
        let mut found = Vec::new();
        let mut surface = None;
        for (at, (target, name)) in part.morph_targets().zip(&shapes.names).enumerate() {
            let work = vertices.len() + indices.len() / 3;
            if work > self.work {
                break;
            }
            self.work -= work;
            let count = vertices.len();
            let places = target.positions().and_then(|a| read(&a, buffers, count));
            let mut places = places.unwrap_or_default();
            places.resize(count, Vec3::ZERO);
            let normals = match target.normals().filter(|_| smooth) {
                Some(normals) => read(&normals, buffers, count).unwrap_or_default(),
                None => {
                    let surface = surface.get_or_insert_with(|| Surface::new(vertices, indices));
                    surface.turned(&places, vertices, indices)
                }
            };
            let normals = normals.into_iter().chain(std::iter::repeat(Vec3::ZERO));
            let all = (0..).zip(places.into_iter().zip(normals));
            let all = all.map(|(vertex, (at, normal))| Offset { vertex, at, normal });
            let moves = |o: &Offset| o.at != Vec3::ZERO || o.normal.length_squared() > 1e-10;
            let moved: Vec<Offset> = all.filter(moves).collect();
            if moved.is_empty() {
                continue;
            }
            if moved.len() > self.offsets {
                break;
            }
            self.offsets -= moved.len();
            let rest = shapes.rests.get(at).copied().unwrap_or(0.0);
            if let Some(morph) = self.morph(name, rest, [shapes.mesh, at]) {
                found.push(Offsets { morph, moved });
            }
        }
        found
    }

    fn morph(&mut self, name: &str, rest: f32, first: [usize; 2]) -> Option<usize> {
        if let Some(at) = self.morphs.iter().position(|morph| morph.name == name) {
            let morph = &mut self.morphs[at];
            morph.rest = morph.rest.max(rest);
            self.first[at] = self.first[at].min(first);
            return Some(at);
        }
        if self.morphs.len() == MOST {
            return None;
        }
        self.morphs.push(Morph {
            name: name.to_owned(),
            plain: plain(name),
            rest,
            reach: Vec::new(),
        });
        self.first.push(first);
        Some(self.morphs.len() - 1)
    }

    /// All of them, in the order the file has them.
    pub fn finish(self, pieces: &mut [Piece]) -> Vec<Morph> {
        let mut all: Vec<_> = self
            .first
            .into_iter()
            .zip(self.morphs)
            .enumerate()
            .collect();
        all.sort_by_key(|(_, (first, _))| *first);
        let mut now = vec![0; all.len()];
        for (at, (was, _)) in all.iter().enumerate() {
            now[*was] = at;
        }
        for offsets in pieces.iter_mut().flat_map(|piece| &mut piece.morphs) {
            offsets.morph = now[offsets.morph];
        }
        all.into_iter().map(|(_, (_, morph))| morph).collect()
    }
}

/// The numbers of a shape, one for each of `count` vertices. `None` when it has
/// none that can be used.
fn read(accessor: &gltf::Accessor<'_>, buffers: &[Vec<u8>], count: usize) -> Option<Vec<Vec3>> {
    let three = accessor.dimensions() == accessor::Dimensions::Vec3
        && accessor.data_type() == accessor::DataType::F32;
    if !three || is_blank(accessor) || accessor.count() == 0 {
        return None;
    }
    let get = |buffer: gltf::Buffer<'_>| buffers.get(buffer.index()).map(Vec::as_slice);
    let all = accessor::Iter::<[f32; 3]>::new(accessor.clone(), get)?;
    let all: Vec<Vec3> = all.take(count).map(Vec3::from).collect();
    all.iter().all(|v| v.is_finite()).then_some(all)
}

/// Whether it says that all of it is zeros, as some exporters do for a shape that
/// leaves a mesh alone. The glTF reader can't take it.
pub(crate) fn is_blank(accessor: &gltf::Accessor<'_>) -> bool {
    accessor.view().is_none() && accessor.sparse().is_none()
}

/// Whether the glTF reader complains about one that [`is_blank`].
pub(crate) fn is_about_blank((path, error): &(gltf::json::Path, validation::Error)) -> bool {
    let path = path.as_str();
    let blank = path.starts_with("accessors[") && path.ends_with("].bufferView");
    blank && matches!(error, validation::Error::Missing)
}

/// A mesh, to find out how it faces when it is in a shape whose file doesn't say.
struct Surface {
    /// The same for vertices at one place, which a seam keeps apart.
    places: Vec<u32>,
    /// For each of those places, the normals around it, longer for larger faces.
    normals: Vec<Vec3>,
}

impl Surface {
    fn new(vertices: &[Vertex], indices: &[u32]) -> Self {
        let mut known = HashMap::new();
        let place = |v: &Vertex| {
            let next = known.len() as u32;
            *known
                .entry(v.at.to_array().map(f32::to_bits))
                .or_insert(next)
        };
        let places: Vec<u32> = vertices.iter().map(place).collect();
        let mut normals = vec![Vec3::ZERO; known.len()];
        for corners in indices.as_chunks::<3>().0 {
            let normal = facing(corners.map(|i| vertices[i as usize].at));
            for corner in corners {
                normals[places[*corner as usize] as usize] += normal;
            }
        }
        Self { places, normals }
    }

    /// How each vertex turns when they go `by` that far.
    fn turned(&self, by: &[Vec3], vertices: &[Vertex], indices: &[u32]) -> Vec<Vec3> {
        let mut changes = vec![Vec3::ZERO; self.normals.len()];
        for corners in indices.as_chunks::<3>().0 {
            let by = corners.map(|i| by[i as usize]);
            if by == [Vec3::ZERO; 3] {
                continue;
            }
            let was = corners.map(|i| vertices[i as usize].at);
            let now = [0, 1, 2].map(|i| was[i] + by[i]);
            let change = facing(now) - facing(was);
            for corner in corners {
                changes[self.places[*corner as usize] as usize] += change;
            }
        }
        let turned = |(vertex, place): (&Vertex, &u32)| {
            let (was, change) = (self.normals[*place as usize], changes[*place as usize]);
            let ways = was.try_normalize().zip((was + change).try_normalize());
            let ways = ways.filter(|_| change != Vec3::ZERO);
            // An edge that is sharp stays sharp.
            ways.map_or(Vec3::ZERO, |(was, now)| {
                reach::arc(was, now) * vertex.normal - vertex.normal
            })
        };
        vertices.iter().zip(&self.places).map(turned).collect()
    }
}

fn facing([a, b, c]: [Vec3; 3]) -> Vec3 {
    (b - a).cross(c - a)
}

impl Morph {
    /// Work out [`Self::reach`] of every shape, when `binds` take a vertex to the
    /// box of a bone.
    pub fn measure(morphs: &mut [Self], pieces: &[Piece], binds: &[(usize, Mat4)]) {
        let mut all: Vec<HashMap<usize, [Vec3; 2]>> = vec![HashMap::new(); morphs.len()];
        for piece in pieces {
            for offsets in &piece.morphs {
                for offset in &offsets.moved {
                    let vertex = &piece.vertices[offset.vertex as usize];
                    for (bind, share) in vertex.binds.iter().zip(vertex.shares.to_array()) {
                        if share > 0.0 {
                            let (bone, bind) = binds[usize::from(*bind)];
                            let by = bind.transform_vector3(offset.at);
                            let reach = all[offsets.morph].entry(bone).or_default();
                            *reach = [reach[0].min(by), reach[1].max(by)];
                        }
                    }
                }
            }
        }
        for (morph, reach) in morphs.iter_mut().zip(all) {
            morph.reach = reach.into_iter().collect();
        }
    }
}

impl Piece {
    /// Where its vertices are and which way they face, with the shapes as strong as
    /// `weights` says. `None` when that is as they are without any.
    pub fn shaped(&self, weights: &[f32]) -> Option<Vec<[Vec3; 2]>> {
        let weight = |morph: usize| weights.get(morph).copied().unwrap_or(0.0);
        let mut strong = self.morphs.iter().filter(|m| weight(m.morph) != 0.0);
        let first = strong.next()?;
        let mut all: Vec<[Vec3; 2]> = self.vertices.iter().map(|v| [v.at, v.normal]).collect();
        for offsets in std::iter::once(first).chain(strong) {
            let weight = weight(offsets.morph);
            for offset in &offsets.moved {
                let [at, normal] = &mut all[offset.vertex as usize];
                *at += offset.at * weight;
                *normal += offset.normal * weight;
            }
        }
        Some(all)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::person::{self, face};
    use crate::Model;

    fn names(model: &Model) -> Vec<&str> {
        model.morphs.iter().map(|m| m.name.as_str()).collect()
    }

    fn near(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-4, "{a} {b}");
    }

    /// Which is the hat.
    fn hat(model: &Model) -> &Piece {
        let mut pieces = model.pieces.iter();
        pieces.find(|piece| piece.vertices.len() == 4).unwrap()
    }

    fn body(model: &Model) -> &Piece {
        let mut pieces = model.pieces.iter();
        pieces.find(|piece| piece.vertices.len() > 4).unwrap()
    }

    /// How far each vertex of a piece goes.
    fn goes(piece: &Piece, weights: &[f32]) -> Vec<Vec3> {
        let shaped = piece.shaped(weights).unwrap();
        let from = piece.vertices.iter().zip(shaped);
        from.map(|(from, [to, _])| to - from.at).collect()
    }

    #[test]
    fn the_shapes_of_a_glb_are_read() {
        let model = Model::read(face::glb()).unwrap();
        // The one that does nothing is no use, and the hat smiles with the head.
        assert_eq!(names(&model), ["smile", "blink", "Hat 1"]);
        let rests: Vec<f32> = model.morphs.iter().map(|m| m.rest).collect();
        assert_eq!(rests, [0.0, 0.25, 0.0]);
        let (body, hat) = (body(&model), hat(&model));
        assert!(body.shaped(&[0.0; 3]).is_none() && body.shaped(&[]).is_none());
        // Each vertex goes as far as it is told, and the rest stay.
        let all = goes(body, &[0.5, 1.0, 1.0]);
        for (at, by) in all.iter().enumerate() {
            let was = body.vertices[at].at;
            let head = face::HEAD.contains(&at);
            let smile = if head && was.x > 0.0 {
                face::SMILE * 0.5
            } else {
                Vec3::ZERO
            };
            let top = head && at >= face::HEAD.end - 4;
            near(*by, smile + if top { face::BLINK } else { Vec3::ZERO });
        }
        assert!(all.iter().any(|by| by.x > 0.1 && by.y > 0.05));
        assert!(hat.shaped(&[0.0, 1.0, 0.0]).is_none());
        // What the file says about how it faces is so.
        let [at, normal] = hat.shaped(&[1.0, 0.0, 0.0]).unwrap()[0];
        near(at, Vec3::new(-0.1, 2.0, -0.1));
        near(normal, Vec3::X);
        let [_, normal] = hat.shaped(&[0.0, 0.0, 1.0]).unwrap()[0];
        near(normal, Vec3::Y);
    }

    #[test]
    fn a_shape_turns_the_surface() {
        let mut parts = face::parts();
        // The front edge of the hat goes up, and nothing says how it faces then.
        let by = [[0.0; 3], [0.0, 0.2, 0.0], [0.0, 0.2, 0.0], [0.0; 3]];
        let by = parts.floats(&by);
        parts.json["meshes"][1]["primitives"][0]["targets"][0] = json!({ "POSITION": by });
        let model = Model::read(parts.write()).unwrap();
        let shaped = hat(&model).shaped(&[0.0, 0.0, 1.0]).unwrap();
        for [_, normal] in shaped {
            near(normal, Vec3::new(0.0, 1.0, -1.0).normalize());
        }
    }

    #[test]
    fn a_person_without_shapes_has_none() {
        let model = Model::read(person::glb()).unwrap();
        assert!(model.morphs.is_empty());
        assert!(model.pieces.iter().all(|p| p.morphs.is_empty()));
    }

    #[test]
    fn names_make_do() {
        let before = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).into()).collect();
            prefix(names.iter())
        };
        assert_eq!(before(&["Face.mouthSmile_L", "Face.jaw"]), 5);
        assert_eq!(before(&["blendShape1.jaw"]), 12);
        for names in [
            &["eye.L", "eye.R"][..],
            &["Key.001", "Key.002"],
            &["Face.jaw", "Hair.long"],
            &["Face.jaw", "smile"],
            &["mouth.wide"],
            &[],
        ] {
            assert_eq!(before(names), 0, "{names:?}");
        }
        assert_eq!(plain("Mouth_Smile.L"), "mouthsmilel");
        let mut parts = face::parts();
        parts.json["meshes"][0]["extras"] = json!({"targetNames": ["a", "a", "a"]});
        parts.json["meshes"][1]["extras"] = json!("nothing");
        parts.json["meshes"][1]["name"] = json!("");
        let model = Model::read(parts.write()).unwrap();
        assert_eq!(names(&model), ["a", "a 2", "Shape 1", "Shape 2"]);
    }

    #[test]
    fn a_damaged_shape_is_an_error_or_left_out() {
        // A number that isn't one.
        let mut parts = face::parts();
        let smile = &parts.json["meshes"][0]["primitives"][0]["targets"][0]["POSITION"];
        let view = parts.json["accessors"][smile.as_u64().unwrap() as usize]["bufferView"].clone();
        let view = &parts.json["bufferViews"][view.as_u64().unwrap() as usize];
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        parts.bin[start..start + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        let model = Model::read(parts.write()).unwrap();
        assert!(body(&model)
            .morphs
            .iter()
            .all(|m| model.morphs[m.morph].name != "smile"));

        let change = |at: &str, value: serde_json::Value| {
            let mut parts = face::parts();
            let blink = &parts.json["meshes"][0]["primitives"][0]["targets"][1]["POSITION"];
            let blink = blink.as_u64().unwrap() as usize;
            *parts.json["accessors"][blink].pointer_mut(at).unwrap() = value;
            Model::read(parts.write())
        };
        // Nothing here may panic, or ask for memory the file doesn't have.
        assert!(change("/sparse/count", json!(4_000_000_000u32)).is_err());
        assert!(change("/sparse/indices/bufferView", json!(999)).is_err());
        let _ = change("/count", json!(4_000_000_000u32));
        let _ = change("/count", json!(3));
        let _ = change("/type", json!("SCALAR"));
        let _ = change("/componentType", json!(5123));

        // Places past the end of the mesh.
        let mut parts = face::parts();
        let blink = &parts.json["meshes"][0]["primitives"][0]["targets"][1]["POSITION"];
        let blink = &parts.json["accessors"][blink.as_u64().unwrap() as usize];
        let view = blink["sparse"]["indices"]["bufferView"].as_u64().unwrap() as usize;
        let start = parts.json["bufferViews"][view]["byteOffset"]
            .as_u64()
            .unwrap() as usize;
        parts.bin[start + 6..start + 8].copy_from_slice(&u16::MAX.to_le_bytes());
        let _ = Model::read(parts.write());

        // Only a shape can leave out all of its numbers.
        for wrong in ["POSITION", "WEIGHTS_0"] {
            let mut parts = face::parts();
            let part = &mut parts.json["meshes"][0]["primitives"][0];
            part["attributes"][wrong] = part["targets"][2]["POSITION"].clone();
            assert!(Model::read(parts.write()).is_err());
        }
        let mut parts = face::parts();
        let places = parts.json["accessors"][0].as_object_mut().unwrap();
        places.remove("bufferView");
        assert!(Model::read(parts.write()).is_err());

        // Weights that no slider has.
        let mut parts = face::parts();
        parts.json["meshes"][0]["weights"] = json!([-3.0, 1e30]);
        let model = Model::read(parts.write()).unwrap();
        let rests: Vec<f32> = model.morphs.iter().map(|m| m.rest).collect();
        assert_eq!(rests, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn there_is_an_end_to_how_many_are_read() {
        let mut parts = face::parts();
        let part = &mut parts.json["meshes"][0]["primitives"][0];
        let smile = part["targets"][0].clone();
        let rest = part["targets"][2].clone();
        let mut targets = vec![smile; 20_000];
        targets.push(rest);
        part["targets"] = targets.into();
        let model = Model::read(parts.write()).unwrap();
        assert_eq!(model.morphs.len(), MOST);
    }

    #[test]
    fn the_shapes_of_an_fbx_are_read() {
        let model = Model::read(face::fbx()).unwrap();
        assert_eq!(names(&model), ["smile", "blink"]);
        assert_eq!(model.morphs[0].rest, 0.0);
        assert!((model.morphs[1].rest - 0.25).abs() < 1e-6);
        let same = Model::read(face::glb()).unwrap();
        // In metres, wherever the smile goes on its way. The bones turn it up.
        let up = |v: Vec3| Vec3::new(v.x, v.z, -v.y);
        let [smile, blink] = [[1.0, 0.0], [0.0, 1.0]];
        let known = [smile, blink].map(|weights| goes(body(&same), &weights));
        for piece in &model.pieces {
            let all = [smile, blink].map(|weights| goes(piece, &weights));
            for (at, vertex) in piece.vertices.iter().enumerate() {
                let mut vertices = body(&same).vertices.iter();
                let near_it = |v: &Vertex| v.at.distance(up(vertex.at)) < 1e-3;
                let same = vertices.position(near_it).unwrap();
                near(up(all[0][at]), known[0][same]);
                near(up(all[1][at]), known[1][same]);
            }
        }
    }
}
