//! All that a character is made of, and the file it goes into.

use rndr_motion::Model;

use crate::material::Material;
use crate::mesh::Mesh;
use crate::motion::Motion;
use crate::rig::Rig;

mod read;
mod write;

pub(crate) use read::notes;

/// A character that can be changed in every part. [`Character::to_glb`] makes a file of it
/// that everything reads, and [`Character::model`] what a game shows.
///
/// ```
/// use rndr_character::{Character, Corner, Material, Weights};
/// use rndr_character::glam::{Vec2, Vec3};
/// use rndr_core::Color;
///
/// let mut flag = Character::default();
/// let pole = flag.rig.add_bone("Pole", None, Vec3::ZERO).unwrap();
/// flag.materials.push(Material::new("Cloth", Color::rgb(0.8, 0.1, 0.1)));
/// let corners = [[0.0, 0.0], [1.0, 0.5], [0.0, 1.0]].map(|[x, y]| {
///     let point = flag.mesh.add_point(Vec3::new(x, y, 0.0), Weights::of(pole));
///     Corner::new(point, Vec2::new(x, y))
/// });
/// flag.mesh.add_face(corners.into(), 0);
/// assert!(flag.model().is_ok());
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Character {
    /// Its surface.
    pub mesh: Mesh,
    /// Its bones.
    pub rig: Rig,
    /// What its faces are made of. [`Face::material`](crate::Face::material) counts these.
    pub materials: Vec<Material>,
    /// Its animations.
    pub motions: Vec<Motion>,
    /// What it was made from, for whoever wants to go on with that.
    pub(crate) notes: Option<Notes>,
}

/// What a file has beside what is shown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Notes {
    pub text: serde_json::Value,
    /// What that is about, such as pictures and clothes.
    pub files: Vec<Vec<u8>>,
}

impl Character {
    /// What a game or a scene shows.
    pub fn model(&self) -> Result<Model, String> {
        Model::read(self.to_glb()?)
    }

    /// Forget who this was made from, as [`Person::from_glb`](crate::Person::from_glb) would
    /// have them back without what was changed since.
    pub fn by_hand(mut self) -> Self {
        self.notes = None;
        self
    }

    /// Whether every number in it makes sense, and all that is meant is there.
    fn check(&self) -> Result<(), String> {
        if self.rig.bones().next().is_none() {
            return Err("it has no bones".into());
        }
        if self.mesh.faces().next().is_none() {
            return Err("it has no faces".into());
        }
        for (_, point) in self.mesh.points() {
            let shares = point.weights.shares();
            if shares.is_empty() {
                return Err("no bone moves some of its points".into());
            }
            if shares
                .iter()
                .any(|(bone, _)| self.rig.bone(*bone).is_none())
            {
                return Err("some of its points are moved by a bone that isn't there".into());
            }
        }
        let has = |at: usize| at < self.materials.len();
        if !self.mesh.faces().all(|(_, face)| has(face.material)) {
            return Err("some of its faces are of a material that isn't there".into());
        }
        Ok(())
    }
}
