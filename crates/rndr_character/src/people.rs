//! The data that people are made from: a body, what can be done to it, and what is around
//! it. See `data/pack.py` for where it is from.

use std::sync::OnceLock;

use glam::{Vec2, Vec3};
use serde::Deserialize;

use crate::mesh::{Corner, Mesh, PointId, Weights};

/// Units of the data in a metre.
const METRE: f32 = 10.0;

#[derive(Deserialize)]
struct Head {
    step: f32,
    points: usize,
    uvs: usize,
    meshes: Vec<Count>,
    bones: Vec<BoneHead>,
    shapes: Vec<Moved>,
    sliders: Vec<SliderHead>,
    faces: Vec<FaceHead>,
}

#[derive(Deserialize)]
struct Count {
    name: String,
    faces: usize,
}

#[derive(Deserialize)]
struct Moved {
    name: String,
    moved: usize,
}

/// A bone, and the points that it is in the middle of.
#[derive(Deserialize)]
pub(crate) struct BoneHead {
    pub name: String,
    pub parent: Option<usize>,
    pub at: Vec<usize>,
}

/// Something about a person that can be less or more.
#[derive(Deserialize)]
pub(crate) struct SliderHead {
    pub group: String,
    pub name: String,
    pub less: Option<usize>,
    pub more: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct FaceHead {
    pub name: String,
    pub shape: usize,
}

/// Four corners, the last one twice in a triangle: points, and places on a picture.
pub(crate) type Quad = [[u32; 2]; 4];

pub(crate) struct People {
    pub points: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    /// The body, and what is around it.
    pub meshes: Vec<(String, Vec<Quad>)>,
    pub bones: Vec<BoneHead>,
    /// Which of the bones move each point, and by how much.
    pub weights: Vec<Vec<(usize, f32)>>,
    /// How far each moves which points.
    pub shapes: Vec<(String, Vec<(u32, Vec3)>)>,
    pub sliders: Vec<SliderHead>,
    pub faces: Vec<FaceHead>,
}

struct Bytes(std::vec::IntoIter<u8>);

impl Bytes {
    fn byte(&mut self) -> Option<u8> {
        self.0.next()
    }

    fn four(&mut self) -> Option<[u8; 4]> {
        Some([self.byte()?, self.byte()?, self.byte()?, self.byte()?])
    }

    fn floats(&mut self, count: usize) -> Option<Vec<f32>> {
        (0..count)
            .map(|_| self.four().map(f32::from_le_bytes))
            .collect()
    }

    fn number(&mut self) -> Option<u32> {
        let mut number = 0;
        for shift in (0..32).step_by(7) {
            let byte = self.byte()?;
            number |= u32::from(byte & 127) << shift;
            if byte < 128 {
                return Some(number);
            }
        }
        None
    }

    fn signed(&mut self) -> Option<i64> {
        let number = i64::from(self.number()?);
        Some(if number % 2 == 0 {
            number / 2
        } else {
            -(number + 1) / 2
        })
    }
}

/// Spread what is on a part of a picture over all of it.
fn fill(uvs: &mut [Vec2], quads: &[Quad]) {
    let used = quads.iter().flatten().map(|corner| corner[1] as usize);
    let used: std::collections::BTreeSet<usize> = used.collect();
    let (low, high) = used
        .iter()
        .fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(low, high), at| {
            (low.min(uvs[*at]), high.max(uvs[*at]))
        });
    // As large in both directions, or what is painted would be stretched.
    let size = (high - low).max_element().max(1e-6) / 0.98;
    for at in used {
        uvs[at] = (uvs[at] - low) / size + 0.01;
    }
}

impl People {
    /// Read once, and kept.
    pub fn get() -> &'static Self {
        static PEOPLE: OnceLock<People> = OnceLock::new();
        PEOPLE.get_or_init(|| {
            Self::read(include_bytes!("../data/people.bin")).expect("`pack.py` wrote it")
        })
    }

    fn read(packed: &[u8]) -> Option<Self> {
        // How large it gets, and then a zlib stream.
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(packed.get(4..)?).ok()?;
        let long = u32::from_le_bytes(raw.get(..4)?.try_into().ok()?) as usize;
        let head: Head = serde_json::from_slice(raw.get(4..4 + long)?).ok()?;
        let mut bytes = Bytes(raw.get(4 + long..)?.to_vec().into_iter());

        let [x, y, z] = [(); 3].map(|()| bytes.floats(head.points));
        let (x, y, z) = (x?, y?, z?);
        let points = (0..head.points).map(|at| Vec3::new(x[at], y[at], z[at]) / METRE);
        let points: Vec<Vec3> = points.collect();
        let [u, v] = [(); 2].map(|()| bytes.floats(head.uvs));
        // In glTF the top of a picture is 0.
        let uvs = u?.into_iter().zip(v?).map(|(u, v)| Vec2::new(u, 1.0 - v));
        let mut uvs: Vec<Vec2> = uvs.collect();

        let mut meshes = Vec::new();
        for mesh in head.meshes {
            let mut quads: Vec<Quad> = vec![Default::default(); mesh.faces];
            for part in 0..2 {
                let mut last = 0;
                for corner in quads.iter_mut().flatten() {
                    last += bytes.signed()?;
                    corner[part] = u32::try_from(last).ok()?;
                }
            }
            meshes.push((mesh.name, quads));
        }
        // Legs and skirts are on a corner of their picture, so little would be seen of it.
        for (name, quads) in &meshes {
            if name == "tights" || name == "skirt" {
                fill(&mut uvs, quads);
            }
        }
        let mut weights = Vec::with_capacity(head.points);
        for _ in 0..head.points {
            let count = bytes.byte()?;
            let share = |bytes: &mut Bytes| {
                let bone = usize::from(bytes.byte()?);
                Some((bone, f32::from(bytes.byte()?) / 255.0))
            };
            let shares = (0..count).map(|_| share(&mut bytes));
            weights.push(shares.collect::<Option<Vec<_>>>()?);
        }
        let mut shapes = Vec::new();
        for shape in head.shapes {
            let mut next = 0;
            let mut moved = Vec::with_capacity(shape.moved);
            for _ in 0..shape.moved {
                next += bytes.number()?;
                moved.push((next, Vec3::ZERO));
                next += 1;
            }
            for axis in 0..3 {
                let mut last = 0;
                for (_, by) in &mut moved {
                    last += bytes.signed()?;
                    by[axis] = last as f32 * head.step / METRE;
                }
            }
            shapes.push((shape.name, moved));
        }
        Some(Self {
            points,
            uvs,
            meshes,
            bones: head.bones,
            weights,
            shapes,
            sliders: head.sliders,
            faces: head.faces,
        })
    }

    /// A mesh of the data that has all points of that, with the same ids.
    pub fn whole(&self, name: &str, places: &[Vec3], weights: impl Fn(usize) -> Weights) -> Mesh {
        let mut mesh = Mesh::new();
        let places = places.iter().enumerate();
        let ids: Vec<PointId> = places
            .map(|(n, at)| mesh.add_point(*at, weights(n)))
            .collect();
        for quad in self.mesh(name) {
            let count = if quad[2] == quad[3] { 3 } else { 4 };
            let corners = quad[..count].iter();
            let corners = corners.map(|c| Corner::new(ids[c[0] as usize], Vec2::ZERO));
            mesh.add_face(corners.collect(), 0);
        }
        mesh
    }

    pub fn mesh(&self, name: &str) -> &[Quad] {
        let found = self.meshes.iter().find(|(known, _)| known == name);
        found.map_or(&[], |(_, quads)| quads)
    }

    pub fn shape(&self, name: &str) -> &[(u32, Vec3)] {
        let found = self.shapes.iter().find(|(known, _)| known == name);
        found.map_or(&[], |(_, moved)| moved)
    }
}
