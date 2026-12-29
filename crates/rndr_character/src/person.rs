//! Someone to put in a game, as a list of what they are like. A character is made of that.

use rndr_core::Color;
use serde::{Deserialize, Serialize};

use crate::build::Build;
use crate::character::{notes, Character, Notes};
use crate::hair::{Beard, Hair};
use crate::material::{Finish, Maps, Picture};
use crate::real::skin::Complexion;
use crate::wear::{Garment, Worn};

mod gear;
mod make;

/// How someone is drawn. Their body, their bones and what they do are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Style {
    /// Smooth and simple, for many of them at once.
    #[default]
    Simple,
    /// With strands of hair, blood under the skin and threads in the cloth, to be seen from
    /// near.
    Real,
}

/// Someone: how they are built, their hair and skin, and what they wear.
///
/// It is only a list, so that all of it can be changed at any time.
/// [`Self::character`] makes the surface and the bones. Those are called the same for
/// everyone, so animations and what is in a hand go on when someone changes their clothes or
/// their build.
///
/// ```
/// use rndr_character::{Build, Cut, Finish, Garment, Person};
///
/// let someone = Person {
///     build: Build { man: 1.0, tall: 1.85, muscle: 0.8, ..Build::default() },
///     clothes: vec![
///         Garment::new(Cut::Jacket, Finish::leather(0.12, 0.12, 0.14)),
///         Garment::new(Cut::Trousers, Finish::cloth(0.2, 0.25, 0.4)),
///         Garment::new(Cut::Boots, Finish::leather(0.1, 0.08, 0.07)),
///     ],
///     ..Person::default()
/// };
/// let file = someone.to_glb().unwrap();
/// // The file knows who it is, so that it can be changed later.
/// assert_eq!(Person::from_glb(&file), Some(someone));
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    /// Their body and face.
    pub build: Build,
    /// How they are drawn.
    pub style: Style,
    /// Their skin.
    pub skin: Finish,
    /// What is on the skin of their face, when they are [real](Style::Real).
    pub complexion: Complexion,
    /// Pictures for the skin, laid out as MakeHuman has them.
    #[serde(skip)]
    pub skin_maps: Maps,
    /// The colour of their eyes.
    #[serde(with = "rgb")]
    pub eyes: Color,
    /// Their hair, if they have any.
    pub hair: Option<Hair>,
    /// How far hair comes down over the forehead, from 0 to 1, when they are
    /// [real](Style::Real).
    pub fringe: f32,
    /// How far hair hangs in front of the ears, from 0 to 1, when they are
    /// [real](Style::Real).
    pub locks: f32,
    /// Their beard, if they have one. It has the colour of the hair.
    pub beard: Option<Beard>,
    /// The colour of their hair, brows and beard.
    pub hair_color: Finish,
    /// What they wear, over a plain top and shorts that everyone has on.
    pub clothes: Vec<Garment>,
    /// Clothes, hair and the like that came from files.
    pub worn: Vec<Worn>,
}

impl Default for Person {
    fn default() -> Self {
        Self {
            build: Build::default(),
            style: Style::Simple,
            complexion: Complexion::default(),
            fringe: 0.0,
            locks: 0.0,
            skin: Finish::new(0.80, 0.60, 0.48, 0.0, 0.55),
            skin_maps: Maps::default(),
            eyes: Color::rgb(0.33, 0.22, 0.12), // design-lint: A thing in the scene has it.
            hair: Some(Hair::Short),
            beard: None,
            hair_color: Finish::new(0.13, 0.09, 0.07, 0.0, 0.5),
            clothes: Vec::new(),
            worn: Vec::new(),
        }
    }
}

mod rgb {
    use rndr_core::Color;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(color: &Color, to: S) -> Result<S::Ok, S::Error> {
        [color.r, color.g, color.b].serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Color, D::Error> {
        let all = <[f32; 3]>::deserialize(from)?;
        let [r, g, b] = all.map(|n| n.clamp(0.0, 1.0));
        Ok(Color::rgb(r, g, b)) // design-lint: A thing in the scene has it.
    }
}

/// How a person is written into a file.
#[derive(Serialize, Deserialize)]
struct Record {
    person: Person,
    /// Which of the files each picture is, those of the skin first and then those of the
    /// clothes.
    maps: Vec<[Option<usize>; 5]>,
    /// Which of the files each thing is that came from one.
    worn: Vec<usize>,
}

impl Person {
    /// The pictures of the skin, the clothes and what came from files.
    fn all_maps(&self) -> impl Iterator<Item = &Maps> {
        let clothes = self.clothes.iter().map(|garment| &garment.maps);
        std::iter::once(&self.skin_maps).chain(clothes)
    }

    fn all_maps_mut(&mut self) -> impl Iterator<Item = &mut Maps> {
        let clothes = self.clothes.iter_mut().map(|garment| &mut garment.maps);
        std::iter::once(&mut self.skin_maps).chain(clothes)
    }

    fn notes(&self) -> Notes {
        let mut files: Vec<Vec<u8>> = Vec::new();
        let mut keep = |file: &[u8]| {
            let known = files.iter().position(|known| known == file);
            known.unwrap_or_else(|| {
                files.push(file.to_vec());
                files.len() - 1
            })
        };
        let mut picture = |map: &Option<Picture>| map.as_ref().map(|map| keep(map.file()));
        let maps = self.all_maps().map(|maps| maps.all().map(&mut picture));
        let maps = maps.collect();
        let worn = self.worn.iter().map(|worn| keep(worn.file())).collect();
        let record = Record {
            person: self.clone(),
            maps,
            worn,
        };
        Notes {
            // There is nothing in it that JSON doesn't have.
            text: serde_json::to_value(record).unwrap_or_default(),
            files,
        }
    }

    /// Who a file of [`Self::to_glb`] shows, to change them. `None` for other files, and for
    /// one that was changed by hand since.
    pub fn from_glb(file: &[u8]) -> Option<Self> {
        let notes = notes(file)?;
        let record: Record = serde_json::from_value(notes.text).ok()?;
        let mut person = record.person;
        let mut all = record.maps.into_iter();
        for maps in person.all_maps_mut() {
            for (to, at) in maps.all_mut().into_iter().zip(all.next()?) {
                *to = match at {
                    Some(at) => Some(Picture::new(notes.files.get(at)?.clone()).ok()?),
                    None => None,
                };
            }
        }
        if person.worn.len() != record.worn.len() {
            return None;
        }
        for (worn, at) in person.worn.iter_mut().zip(record.worn) {
            worn.load(notes.files.get(at)?.clone()).ok()?;
        }
        Some(person)
    }

    /// Their surface, bones and animations.
    ///
    /// They are who they were made from until something is changed by hand, so drop that
    /// with [`Character::by_hand`] when you do.
    pub fn character(&self) -> Character {
        let mut character = make::character(self);
        character.notes = Some(self.notes());
        character
    }

    /// A `.glb` file of them. It also has what [`Self::from_glb`] needs.
    pub fn to_glb(&self) -> Result<Vec<u8>, String> {
        self.character().to_glb()
    }

    /// What a game or a scene shows.
    pub fn model(&self) -> Result<rndr_motion::Model, String> {
        self.character().model()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use glam::Vec3;

    use super::*;
    use crate::mesh::{Mesh, PointId, Weights};
    use crate::near::Surface;
    use crate::people::People;
    use crate::wear::Cut;

    /// Clothes are all outside of the body, however someone is built.
    fn is_all_outside(outfit: [Cut; 3], style: Style) {
        let builds = [
            (0.0, 0.3, 0.3),
            (0.0, 1.0, 0.5),
            (1.0, 0.2, 1.0),
            (1.0, 1.0, 0.2),
        ];
        for (man, weight, muscle) in builds {
            let cloth = Finish::cloth(0.5, 0.5, 0.5);
            let person = Person {
                build: Build {
                    man,
                    weight,
                    muscle,
                    ..Build::default()
                },
                clothes: outfit.map(|cut| Garment::new(cut, cloth)).into(),
                hair: None,
                style,
                ..Person::default()
            };
            let people = People::get();
            let places = person.build.points(people);
            let body = people.whole("body", &places, |_| Weights::default());
            let normals = body.normals(&places);
            let surface = Surface::new(&body, |_| true);
            let made = person.character();
            // They are lifted by their soles.
            let top = |mesh: &Mesh| mesh.points().map(|(_, p)| p.at.y).fold(0.0, f32::max);
            let lift = Vec3::Y * (top(&made.mesh) - top(&body));
            for cut in outfit {
                let name = cut.name();
                let slot = made.materials.iter().position(|m| m.name == name);
                let faces = made.mesh.faces();
                let faces = faces.filter(|(_, face)| Some(face.material) == slot);
                let points: BTreeSet<_> = faces
                    .flat_map(|(_, f)| f.corners.iter().map(|c| c.point))
                    .collect();
                assert!(points.len() > 100, "{name} is all covered");
                let is_inside = |id: &&PointId| {
                    let at = made.mesh.point(**id).expect("a point").at - lift;
                    let spot = surface.nearest(at).expect("a body");
                    let corners = surface.corners[spot.triangle].iter();
                    let shares = corners.zip(spot.shares.to_array());
                    let out: Vec3 = shares.map(|(c, s)| normals[c.0 as usize] * s).sum();
                    // A hem is folded that far to the inside.
                    (at - spot.at).dot(out.normalize()) < -0.005
                };
                let inside = points.iter().filter(is_inside).count() as f32;
                let inside = inside / points.len() as f32;
                // Between legs, the other one can be the nearest.
                assert!(inside < 0.02, "{inside} of {name} in {:?}", person.build);
            }
        }
    }

    #[test]
    fn no_skin_comes_through_trousers() {
        is_all_outside([Cut::Tee, Cut::Trousers, Cut::Shoes], Style::Simple);
    }

    #[test]
    fn no_skin_comes_through_a_skirt() {
        is_all_outside([Cut::Shirt, Cut::Skirt, Cut::Boots], Style::Simple);
    }

    #[test]
    fn no_skin_comes_through_what_is_tight() {
        is_all_outside([Cut::Tank, Cut::Leggings, Cut::Jacket], Style::Simple);
    }

    #[test]
    fn no_skin_comes_through_clothes_with_folds() {
        is_all_outside([Cut::Turtleneck, Cut::Trousers, Cut::Hoodie], Style::Real);
    }
}
