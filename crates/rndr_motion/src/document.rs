//! What a project holds, and every way to change it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};
use rndr_core::Color;
use rndr_paint::{Canvas, Cap, Join, Path, Scene, Stroke};
use serde::{Deserialize, Serialize};

use crate::borrow::{Fit, Motions};
use crate::clip::Clip;
use crate::form::Form;
use crate::material_graph::MaterialPreset;
use crate::model::Model;
use crate::reach;
use crate::scene::{
    Cube, Face, FaceCanvas, Floor, Fog, Light, LocalLight, OrbitCamera, PostProcess, Scene3d,
    Shape, Skin,
};
use crate::sound::{Cue, Misfit, Sound, SoundTrack};
use crate::terrain::Terrain;
use crate::track::{Ease, Key, Track, TrackEdit};

/// Width and height of a face's drawing, in its own units. A face that goes all
/// the way round a shape is wider, or pen strokes would come out stretched.
pub const DRAWING_SIZE: f32 = 400.0;

mod blocks;
mod face;
mod kept;
mod level;
mod look;
mod play;
mod printer;
mod role;
mod swap;

pub use blocks::{Block, BlockId};
pub use kept::Kept;
pub use level::{Copied, Shift};
pub use look::{Look, Sky, SkyKind};
pub use play::{
    Attack, Controls, Feeling, Footprint, Happening, Hides, Line, Moment, NewsItem, PairSolve,
    Phase, Play, PlayEvent, Question, Score, Spoken, Strength,
};
pub use printer::Printer;
pub use role::Role;

const VERSION: u32 = 1;
/// How long it takes to get from a pose to the start of a clip.
const BLEND: f32 = 0.2;
const FARTHEST: f32 = 10_000.0;
const SMALLEST: f32 = 0.001;
const LONGEST: u32 = 100_000;
const SIDES: std::ops::RangeInclusive<u32> = 16..=4096;

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// Objects and how they move. Change it through a
/// [`Project`](crate::Project), which keeps the history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    version: u32,
    /// Frames shown each second.
    fps: u32,
    /// The last frame. The first is 0.
    last_frame: u32,
    /// Width and height of its video in pixels.
    #[serde(default = "default_size")]
    size: [u32; 2],
    /// The key light.
    light: Light,
    /// Additional local point, spot, and area lights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lights: Vec<LocalLight>,
    /// What is behind everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sky: Option<Sky>,
    /// Volumetric exponential height fog and sun light shafts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fog: Option<Fog>,
    /// Procedural or sculpted heightfield terrain and foliage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terrain: Option<Terrain>,
    /// Screen-space reflection intensity in `0.0..=1.0`.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    ssr_strength: f32,
    /// Cinematic post-processing settings (DoF, motion blur, vignette, color grading).
    #[serde(default, skip_serializing_if = "PostProcess::is_neutral")]
    post: PostProcess,
    /// What films the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    camera: Option<Camera>,
    objects: Vec<Object>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    characters: Vec<Character>,
    /// What is heard with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sound: Option<SoundTrack>,
    /// What is heard in a game, where that isn't the usual.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sounds: Vec<(Moment, SoundTrack)>,
    /// What the rules of a game make a sound with, each by its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    called: Vec<(String, SoundTrack)>,
    /// What was put away to be used again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept>,
    /// The printer that it is for, when it is something to print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    printer: Option<Printer>,
    /// It is there to model something in, so nothing moves or plays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    models: bool,
    /// What shows over it in a game.
    #[serde(default, with = "written", skip_serializing_if = "Option::is_none")]
    hud: Option<Arc<str>>,
    /// Ids are never used twice, so an old one can't name a new object.
    next_id: u64,
}

/// A model, and the objects that are its bones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Character {
    /// In a file, this is all of the model's own file.
    #[serde(with = "packed")]
    model: Arc<Model>,
    /// How many times as large as that it is.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    grown: f32,
    /// What it was called when it was added, which is what its file is called.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    bones: Vec<ObjectId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    borrowed: Vec<Borrowed>,
    /// In the order they start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    blocks: Vec<Block>,
    /// How strong each shape of the model is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    morphs: Vec<Track>,
}

impl Character {
    /// Make its model this many times as large as its file has it.
    /// One of `known` that is just that is shared.
    fn resize(&mut self, grown: f32, known: &[Arc<Model>]) -> Result<(), EditError> {
        if !SIZES.contains(&grown) {
            return Err(EditError::Value(Property::Scale));
        }
        let mut known = known.iter();
        if let Some(same) = known.find(|m| m.is_from(&self.model) && m.grown() == grown) {
            self.model = Arc::clone(same);
        } else if grown != self.model.grown() {
            let model = self.model.resized(grown);
            self.model = Arc::new(model.map_err(|_| EditError::Value(Property::Scale))?);
        }
        self.grown = grown;
        Ok(())
    }
}

/// How many times as large as in its file a character can be.
const SIZES: std::ops::RangeInclusive<f32> = 0.001..=1000.0;

/// Animations from another file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Borrowed {
    name: String,
    #[serde(with = "packed")]
    motions: Arc<Motions>,
}

/// An animation that a character can do, and how it fits when it was borrowed.
struct Performance<'a> {
    model: &'a Model,
    clip: &'a Clip,
    borrowed: Option<(&'a Motions, Fit)>,
}

impl Performance<'_> {
    fn motion(&self, seconds: f32) -> Vec<Mat4> {
        match &self.borrowed {
            Some((motions, fit)) => motions.motion(fit, self.model, self.clip, seconds),
            None => self.model.motion(self.clip, seconds),
        }
    }
}

impl Character {
    /// Every animation, its own first, with what to call it.
    fn clips(&self) -> impl Iterator<Item = (&str, &Clip, Option<&Motions>)> {
        let own = self.model.clips().iter().map(|clip| {
            // Mixamo calls all of them that.
            let name = match clip.name() {
                "mixamo.com" if !self.name.is_empty() => &self.name,
                name => name,
            };
            (name, clip, None)
        });
        let borrowed = self.borrowed.iter().flat_map(|from| {
            let clips = from.motions.clips();
            clips.iter().map(move |clip| {
                // Every file from some places calls its only one the same.
                let name = if clips.len() == 1 {
                    &from.name
                } else {
                    clip.name()
                };
                (name, clip, Some(&*from.motions))
            })
        });
        own.chain(borrowed)
    }
}

/// Text in JSON that is part of the document's file as it is, so that people can read and
/// change it there.
mod written {
    use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    use super::Arc;

    pub fn is_object(text: &str) -> bool {
        serde_json::from_str::<Value>(text).is_ok_and(|value| value.is_object())
    }

    pub fn serialize<S: Serializer>(text: &Option<Arc<str>>, to: S) -> Result<S::Ok, S::Error> {
        let value = text.as_deref().map(serde_json::from_str::<Value>);
        let value = value.transpose().map_err(serde::ser::Error::custom)?;
        value.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Arc<str>>, D::Error> {
        match Option::<Value>::deserialize(from)? {
            None => Ok(None),
            Some(value) if value.is_object() => Ok(Some(value.to_string().into())),
            Some(_) => Err(D::Error::custom("the HUD isn't an object")),
        }
    }
}

/// Files inside the document's own.
pub(crate) mod packed {
    use base64::prelude::{Engine, BASE64_STANDARD};
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    use super::{Arc, Model, Motions};

    pub trait Packed: Sized {
        fn file(&self) -> &[u8];
        fn read(file: Vec<u8>) -> Result<Self, String>;
    }

    impl Packed for Model {
        fn file(&self) -> &[u8] {
            self.file()
        }
        fn read(file: Vec<u8>) -> Result<Self, String> {
            Self::read(file)
        }
    }

    impl Packed for Motions {
        fn file(&self) -> &[u8] {
            self.file()
        }
        fn read(file: Vec<u8>) -> Result<Self, String> {
            Self::read(file)
        }
    }

    pub fn serialize<T: Packed, S: Serializer>(it: &Arc<T>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&BASE64_STANDARD.encode(it.file()))
    }

    pub fn deserialize<'de, T: Packed, D: Deserializer<'de>>(from: D) -> Result<Arc<T>, D::Error> {
        let text = String::deserialize(from)?;
        let file = BASE64_STANDARD.decode(text).map_err(D::Error::custom)?;
        T::read(file).map(Arc::new).map_err(D::Error::custom)
    }
}

fn one() -> f32 {
    1.0
}

fn is_solid(hole: &bool) -> bool {
    !*hole
}

fn is_one(number: &f32) -> bool {
    *number == 1.0
}

fn default_size() -> [u32; 2] {
    [1920, 1080]
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: VERSION,
            fps: 30,
            last_frame: 120,
            size: default_size(),
            light: Light::default(),
            lights: Vec::new(),
            sky: None,
            fog: None,
            terrain: None,
            ssr_strength: 0.0,
            post: PostProcess::neutral(),
            camera: None,
            objects: Vec::new(),
            characters: Vec::new(),
            sound: None,
            sounds: Vec::new(),
            called: Vec::new(),
            kept: Vec::new(),
            printer: None,
            models: false,
            hud: None,
            next_id: 1,
        }
    }
}

/// Names an [`Object`] for as long as its document exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub u64);

/// A shape with a name, a place in time, and drawings on its faces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    id: ObjectId,
    /// What people call it.
    pub name: String,
    /// What it looks like.
    #[serde(default, skip_serializing_if = "is_cube")]
    pub shape: Shape,
    /// Colour of the bare surface.
    #[serde(with = "color")]
    pub color: Color,
    /// What its surface is like, once someone said. See [`Document::look`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// Procedural PBR material preset baked onto the object's faces.
    #[serde(default, skip_serializing_if = "MaterialPreset::is_none")]
    pub material: MaterialPreset,
    /// What it is in a game. See [`Document::role`].
    #[serde(default, skip_serializing_if = "role::is_plain")]
    pub role: Role,
    /// Whether it is a hole in something to print. Attached to something, it is only in
    /// what that is a part of, and else in everything it touches.
    #[serde(default, skip_serializing_if = "is_solid")]
    pub hole: bool,
    /// What it is attached to, and moves and turns with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<ObjectId>,
    /// Where its joint goes on what it is attached to, when it is planted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    planted: Option<Vec3>,
    /// The way its joint bends when the limb is straight, along its own axes. Zero
    /// is forward.
    #[serde(default, skip_serializing_if = "is_zero")]
    bends: Vec3,
    /// The point it turns and grows about, from its centre along its own axes,
    /// as a share of its size. The top is 0.5 along Y. A new object's is its
    /// centre.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub joint: Vec3,
    /// Where its joint is. When it is attached, that is from the joint of what
    /// it is attached to, along that object's axes. When it is planted, that is
    /// in the scene, as is its rotation.
    pub position: Track,
    /// Degrees about X, then Y, then Z. A whole turn is 360, not 0. When it is
    /// attached, this is on top of the turn of what it is attached to.
    pub rotation: Track,
    /// Size along each of its own axes.
    pub scale: Track,
    /// Drawings, by the face they are on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub drawings: BTreeMap<Face, Drawing>,
}

impl Object {
    /// A unit cube sitting on the floor.
    pub fn cube(name: impl Into<String>, color: Color) -> Self {
        Self::new(Shape::Cube, name, color)
    }

    /// A shape one unit in size, sitting on the floor. A plane is three wide,
    /// and just above the floor so that the two don't flicker. One that was made is as
    /// large as it was drawn.
    pub fn new(shape: Shape, name: impl Into<String>, color: Color) -> Self {
        let (height, scale) = match &shape {
            Shape::Plane => (0.01, Vec3::new(3.0, 1.0, 3.0)),
            Shape::Made(form) => (form.size().y * 0.5, form.size()),
            Shape::Cube | Shape::Sphere | Shape::Cylinder | Shape::Bone => (0.5, Vec3::ONE),
        };
        Self {
            id: ObjectId(0),
            name: name.into(),
            shape,
            color,
            look: None,
            material: MaterialPreset::None,
            role: Role::default(),
            hole: false,
            parent: None,
            planted: None,
            bends: Vec3::ZERO,
            joint: Vec3::ZERO,
            position: Track::new(Vec3::Y * height),
            rotation: Track::new(Vec3::ZERO),
            scale: Track::new(scale),
            drawings: BTreeMap::new(),
        }
    }

    /// Where a pen is on the drawing of `face`, from where
    /// [`Scene3d::pick`] says it is on the face.
    ///
    /// `last` is the stroke's point before. Going over the line where the
    /// edges of a drawing meet carries on past the edge, and shows on the other
    /// side.
    pub fn pen(&self, face: Face, uv: [f32; 2], last: Option<[f32; 2]>) -> [f32; 2] {
        let [width, height] = self.paper(face).size;
        let (mut x, y) = (uv[0] * width, uv[1] * height);
        if let Some(last) = last.filter(|_| self.shape.wraps(face)) {
            x += ((last[0] - x) / width).round() * width;
        }
        [x, y]
    }

    /// Whether an eraser at `at`, a place [`Self::pen`] gives, touches a stroke.
    pub fn is_drawn(&self, face: Face, at: [f32; 2], reach: f32) -> bool {
        let drawing = self.drawings.get(&face);
        drawing.is_some_and(|d| d.inks().iter().any(|ink| d.touches(ink, at, reach)))
    }

    /// What a drawing on `face` is on.
    fn paper(&self, face: Face) -> Paper {
        // How far round it is, for each unit of height.
        let wide = match &self.shape {
            Shape::Sphere if self.shape.wraps(face) => 2.0,
            Shape::Cylinder if self.shape.wraps(face) => std::f32::consts::PI,
            Shape::Made(form) => {
                // A pen is about as thick on all of them.
                let ratio = form.ratio(face).clamp(1.0 / 9.0, 9.0).sqrt();
                return Paper {
                    size: [DRAWING_SIZE * ratio, DRAWING_SIZE / ratio],
                    wraps: self.shape.wraps(face),
                };
            }
            _ => 1.0,
        };
        Paper {
            size: [DRAWING_SIZE * wide, DRAWING_SIZE],
            wraps: self.shape.wraps(face),
        }
    }

    /// Record drawings again that were made without knowing the shape.
    fn record(&mut self) {
        for (face, drawing) in std::mem::take(&mut self.drawings) {
            let paper = self.paper(face);
            let drawing = if drawing.paper == paper {
                drawing
            } else {
                Drawing::new(Vec::from(drawing), paper)
            };
            self.drawings.insert(face, drawing);
        }
    }

    /// The same object, holding still at `position`.
    pub fn at(self, position: Vec3) -> Self {
        Self {
            position: Track::new(position),
            ..self
        }
    }

    /// Its id. Zero until it is added to a document.
    pub fn id(&self) -> ObjectId {
        self.id
    }

    /// The same object, to be planted once [`Edit::AddGroup`] has attached it.
    /// Its position and rotation are still from there.
    pub fn to_plant(self) -> Self {
        Self {
            planted: Some(Vec3::ZERO),
            ..self
        }
    }

    /// Whether it stays where it is in the scene, and its limb bends to reach
    /// it. See [`Edit::Plant`].
    pub fn is_planted(&self) -> bool {
        self.planted.is_some()
    }

    /// What it is attached to.
    pub fn parent(&self) -> Option<ObjectId> {
        self.parent
    }

    /// The track behind `property`.
    pub fn track(&self, property: Property) -> &Track {
        match property {
            Property::Position => &self.position,
            Property::Rotation => &self.rotation,
            Property::Scale => &self.scale,
        }
    }

    fn track_mut(&mut self, property: Property) -> &mut Track {
        match property {
            Property::Position => &mut self.position,
            Property::Rotation => &mut self.rotation,
            Property::Scale => &mut self.scale,
        }
    }

    /// Its shape at `frame`, when its joint is at `place`, and its numbers count
    /// along `base`.
    fn placed(&self, frame: f32, place: Place, base: Quat) -> Placed {
        let Place {
            at: joint,
            turn: rotation,
        } = place;
        let scale = self.scale.at(frame);
        let mut surface_paint = BTreeMap::new();
        if self.shape != Shape::Bone {
            if let Some(surface) = self.material.surface() {
                for face in Face::ALL {
                    surface_paint.insert(face, Arc::clone(&surface));
                }
            }
        }
        let cube = Cube {
            shape: self.shape.clone(),
            position: joint - rotation * (scale * self.joint),
            rotation,
            scale,
            color: self.color,
            look: self.look.unwrap_or_default(),
            canvases: self
                .drawings
                .iter()
                .map(|(face, drawing)| (*face, drawing.canvas()))
                .collect(),
            surface_paint,
        };
        Placed { cube, joint, base }
    }

    /// The way a limb bends, when this is its second part and faces `turn`.
    fn way(&self, limb: [Vec3; 3], turn: Quat) -> Vec3 {
        if self.bends == Vec3::ZERO {
            reach::way(limb, turn * Vec3::Z)
        } else {
            reach::way_towards(limb, turn * self.bends)
        }
    }

    /// Whether it is off to a side of the line from the joint before to its
    /// own, as a foot is from a leg. How they are turned makes no difference.
    fn sticks_out(&self, frame: f32) -> bool {
        let place = self.planted.unwrap_or(self.position.at(frame));
        let limb = place.normalize_or_zero();
        let own = (self.scale.at(frame) * -self.joint).normalize_or_zero();
        own != Vec3::ZERO && limb.dot(own) < 0.85
    }

    fn check(&self) -> Result<(), EditError> {
        for property in Property::ALL {
            if !self.track(property).check(LONGEST, |v| property.allows(v)) {
                return Err(EditError::Value(property));
            }
        }
        check_place(self.joint)?;
        check_place(self.planted.unwrap_or_default())?;
        check_place(self.bends)?;
        check_name(&self.name)?;
        check_color(self.color)?;
        self.look.as_ref().map_or(Ok(()), look::check_look)?;
        let mut inks = self.drawings.values().flat_map(Drawing::inks);
        inks.try_for_each(Ink::check)
    }
}

/// Where an object is on some frame. See [`Document::placed`].
#[derive(Clone, Debug)]
pub struct Placed {
    /// Its shape in the scene.
    pub cube: Cube,
    /// Where the point it turns about is in the scene.
    pub joint: Vec3,
    /// The turn of what it is attached to. Its own numbers count along these
    /// axes.
    pub base: Quat,
}

/// Where a joint is in the scene, and how what turns about it is turned.
#[derive(Clone, Copy)]
struct Place {
    at: Vec3,
    turn: Quat,
}

impl Place {
    /// What the numbers of something attached to nothing count from.
    const SCENE: Self = Self {
        at: Vec3::ZERO,
        turn: Quat::IDENTITY,
    };

    /// Something on it, with numbers that count from here.
    fn on(self, at: Vec3, turn: Quat) -> Self {
        Self {
            at: self.at + self.turn * at,
            turn: (self.turn * turn).normalize(),
        }
    }
}

type Places = HashMap<ObjectId, Place>;

fn is_zero(joint: &Vec3) -> bool {
    *joint == Vec3::ZERO
}

fn is_cube(shape: &Shape) -> bool {
    *shape == Shape::Cube
}

/// What about an object can be animated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    /// [`Object::position`].
    Position,
    /// [`Object::rotation`].
    Rotation,
    /// [`Object::scale`].
    Scale,
}

impl Property {
    /// Every property.
    pub const ALL: [Self; 3] = [Self::Position, Self::Rotation, Self::Scale];

    fn allows(self, value: Vec3) -> bool {
        value.is_finite()
            && value.abs().max_element() <= FARTHEST
            && (self != Self::Scale || value.min_element() >= SMALLEST)
    }
}

/// What films the video. It can move, and look at something that moves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// Where it is.
    pub position: Track,
    /// The point it looks at.
    pub target: Track,
}

impl Camera {
    /// The track behind `part`.
    pub fn track(&self, part: CameraPart) -> &Track {
        match part {
            CameraPart::Position => &self.position,
            CameraPart::Target => &self.target,
        }
    }

    fn track_mut(&mut self, part: CameraPart) -> &mut Track {
        match part {
            CameraPart::Position => &mut self.position,
            CameraPart::Target => &mut self.target,
        }
    }

    /// The view it has at `frame`.
    pub fn at(&self, frame: f32) -> OrbitCamera {
        OrbitCamera::looking(self.position.at(frame), self.target.at(frame))
    }
}

/// What about the camera can be animated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CameraPart {
    /// [`Camera::position`].
    Position,
    /// [`Camera::target`].
    Target,
}

impl CameraPart {
    /// Every part.
    pub const ALL: [Self; 2] = [Self::Position, Self::Target];
}

/// Turns [`Object::rotation`] degrees into a rotation.
pub(crate) fn quat(degrees: Vec3) -> Quat {
    let r = degrees * std::f32::consts::PI / 180.0;
    Quat::from_euler(EulerRot::ZYX, r.z, r.y, r.x)
}

/// The degrees nearest to `degrees` that turn by `rotation`.
pub(crate) fn degrees_near(rotation: Quat, degrees: Vec3) -> Vec3 {
    let (z, y, x) = rotation.to_euler(EulerRot::ZYX);
    let one = Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI);
    let other = Vec3::new(one.x + 180.0, 180.0 - one.y, one.z + 180.0);
    let near = |v: Vec3| v - ((v - degrees) / 360.0).round() * 360.0;
    let (one, other) = (near(one), near(other));
    if one.distance(degrees) <= other.distance(degrees) {
        one
    } else {
        other
    }
}

/// How far one value is from another, where 1 is as far as nobody sees. `size` is
/// that of the whole model.
fn miss(property: Property, value: Vec3, other: Vec3, size: f32) -> f32 {
    match property {
        Property::Position => value.distance(other) / (size * 0.0005),
        Property::Rotation => quat(value).angle_between(quat(other)) / 0.008,
        Property::Scale => {
            let least = other.abs().max(Vec3::splat(SMALLEST));
            ((value - other).abs() / least).max_element() / 0.005
        }
    }
}

/// The part of a turn that is about the axis up.
fn heading(turn: Quat) -> Quat {
    let about = Vec2::new(turn.y, turn.w).try_normalize();
    about.map_or(Quat::IDENTITY, |v| Quat::from_xyzw(0.0, v.x, 0.0, v.y))
}

/// One stroke of a pen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ink {
    /// Where it went. One point is a dot.
    pub points: Vec<[f32; 2]>,
    /// Its colour.
    #[serde(with = "color")]
    pub color: Color,
    /// Its width in drawing units.
    pub width: f32,
}

impl Ink {
    fn check(&self) -> Result<(), EditError> {
        let ok = |v: f32| v.is_finite() && v.abs() <= FARTHEST;
        let points = !self.points.is_empty() && self.points.iter().flatten().all(|v| ok(*v));
        if points && ok(self.width) && self.width > 0.0 {
            check_color(self.color)
        } else {
            Err(EditError::Ink)
        }
    }
}

/// What a drawing is on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Paper {
    size: [f32; 2],
    /// It goes round its shape, so what is past one edge shows at the other.
    wraps: bool,
}

/// Strokes on a face, [`DRAWING_SIZE`] units square unless the face goes round
/// its shape or was made. [`Object::pen`] says where on it a point is.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "Vec<Ink>", into = "Vec<Ink>")]
pub struct Drawing {
    inks: Arc<Vec<Ink>>,
    /// Recorded once for each change, so an unchanged drawing isn't repainted.
    recorded: Arc<Scene>,
    paper: Paper,
}

impl Default for Drawing {
    fn default() -> Self {
        Self::from(Vec::new())
    }
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        self.inks == other.inks
    }
}

impl From<Vec<Ink>> for Drawing {
    fn from(inks: Vec<Ink>) -> Self {
        let paper = Paper {
            size: [DRAWING_SIZE; 2],
            wraps: false,
        };
        Self::new(inks, paper)
    }
}

impl From<Drawing> for Vec<Ink> {
    fn from(drawing: Drawing) -> Self {
        Arc::unwrap_or_clone(drawing.inks)
    }
}

impl Drawing {
    /// Whether any of `ink` is within `reach` of `at`.
    fn touches(&self, ink: &Ink, at: [f32; 2], reach: f32) -> bool {
        let at = Vec2::from(at);
        let reach = reach + ink.width / 2.0;
        let width = self.paper.size[0];
        let first = ink.points.first().map(|p| [*p, *p]);
        let lines = ink.points.windows(2).map(|p| [p[0], p[1]]);
        first.into_iter().chain(lines).any(|line| {
            let [from, to] = line.map(Vec2::from);
            let mut at = at;
            if self.paper.wraps {
                // A stroke that went round is past the edge, at the same place.
                at.x += ((from.x + to.x - 2.0 * at.x) / (2.0 * width)).round() * width;
            }
            let way = to - from;
            let along = (at - from).dot(way) / way.length_squared().max(1e-6);
            at.distance(from + way * along.clamp(0.0, 1.0)) <= reach
        })
    }

    fn new(inks: Vec<Ink>, paper: Paper) -> Self {
        let mut canvas = Canvas::new();
        for ink in &inks {
            for shift in turns(ink, paper) {
                let place = |at: &[f32; 2]| [at[0] + shift, at[1]];
                let Some(first) = ink.points.first().map(place) else {
                    continue;
                };
                let mut path = Path::builder();
                path.move_to(first);
                // A tap is a dot, and a path of one point draws nothing.
                path.line_to([first[0] + 0.01, first[1]]);
                for point in &ink.points[1..] {
                    path.line_to(place(point));
                }
                let stroke = Stroke::solid(ink.width)
                    .with_cap(Cap::Round)
                    .with_join(Join::Round);
                canvas.stroke(path.build(), ink.color, stroke);
            }
        }
        Self {
            inks: Arc::new(inks),
            recorded: Arc::new(canvas.into_scene()),
            paper,
        }
    }

    /// The strokes, oldest first.
    pub fn inks(&self) -> &[Ink] {
        &self.inks
    }

    fn canvas(&self) -> FaceCanvas {
        FaceCanvas {
            scene: Arc::clone(&self.recorded),
            size: self.paper.size,
            scale: 2.0,
        }
    }
}

/// How far to move a stroke along, once for each time it shows on the drawing.
fn turns(ink: &Ink, paper: Paper) -> impl Iterator<Item = f32> {
    let width = paper.size[0];
    let across = ink.points.iter().map(|p| p[0]);
    let low = across.clone().fold(f32::INFINITY, f32::min) - ink.width;
    let high = across.fold(f32::NEG_INFINITY, f32::max) + ink.width;
    let range = if paper.wraps {
        (low / width).floor() as i32..=(high / width).floor() as i32
    } else {
        0..=0
    };
    range.map(move |turn| turn as f32 * -width)
}

/// A place an eraser was. See [`Edit::Rub`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rub {
    /// The object.
    pub id: ObjectId,
    /// The face of it.
    pub face: Face,
    /// Where on the drawing, as [`Object::pen`] gives it.
    pub at: [f32; 2],
    /// How far from there it erases.
    pub reach: f32,
}

/// One change to a [`Document`].
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Put an object at the end, attached to nothing. It gets a new id.
    Add(Box<Object>),
    /// [`Self::Add`] several. Each can be attached to one before it in the
    /// list, counted from 0, and its position and rotation are from there.
    AddGroup(Vec<(Object, Option<usize>)>),
    /// Add a model, with an object for each of its bones. The first is what all
    /// the others are attached to. Its feet are planted.
    AddModel {
        /// The model.
        model: Arc<Model>,
        /// What to call the first bone.
        name: String,
        /// Where the middle of it goes on the floor.
        at: Vec3,
    },
    /// Have a character be another model, such as the same one in other clothes. Bones
    /// with the same names go on with their keys, and with what is attached to them. It
    /// needs about the same bones.
    SwapModel {
        /// Any bone of the character.
        id: ObjectId,
        /// What it is from now on.
        model: Arc<Model>,
    },
    /// Give a model the animations of another file, after those it has. They have
    /// to be for bones with the same names, or for a person when this is one, or
    /// for shapes of a face with the same names.
    Borrow {
        /// Any bone of the model.
        id: ObjectId,
        /// What to call the animation, when there is one.
        name: String,
        /// The animations.
        motions: Arc<Motions>,
    },
    /// Put an animation of a model on its timeline, as a [`Block`]. That makes
    /// keys, for every bone it moves, in place of those they have on the same
    /// frames. It starts on `frame`, from where the model is and the way that
    /// faces, and the document gets longer if it has to. Feet are let go of.
    ///
    /// Another block that is still going on there ends a moment later. One that
    /// ends right there overlaps it a little, unless the poses fit as they are.
    /// One that is covered is gone.
    Perform {
        /// Any bone of the model.
        id: ObjectId,
        /// Which of [`Document::clips`].
        clip: usize,
        /// The frame it starts on.
        frame: u32,
        /// Do it again and again, until the last frame.
        repeat: bool,
    },
    /// Change a block, with the keys it makes. What was changed in those by hand
    /// stays changed, and feet are let go of. One that ends after the next one does ends with that.
    SetBlock(Block),
    /// Take a block out, with its keys.
    RemoveBlock(BlockId),
    /// Take an object out, with everything attached to it. A model goes when its
    /// first bone does. The others can't be taken out alone.
    Remove(ObjectId),
    /// Attach an object to another, or to nothing. It stays where it is on
    /// `frame`, and its keys change to fit. On other frames it can end up
    /// elsewhere, as the other object moves there.
    Attach {
        /// The object.
        id: ObjectId,
        /// What it moves with from now on.
        to: Option<ObjectId>,
        /// The frame to stay put on.
        frame: u32,
    },
    /// Change [`Object::joint`]. The object, and what is attached to it, stay
    /// where they are on `frame`.
    SetJoint {
        /// The object.
        id: ObjectId,
        /// The new joint.
        joint: Vec3,
        /// The frame to stay put on.
        frame: u32,
    },
    /// Change its name.
    Rename(ObjectId, String),
    /// Change its colour.
    Recolor(ObjectId, Color),
    /// Change what its surface is like, or go back to what it is by itself. All
    /// bones of a model have the same.
    SetLook(ObjectId, Option<Look>),
    /// Change the procedural PBR material preset baked onto its faces.
    SetMaterial(ObjectId, MaterialPreset),
    /// Change what it is in a game.
    SetRole(ObjectId, Role),
    /// Make an object a hole in what is printed, or something solid again. See
    /// [`Object::hole`].
    SetHole(ObjectId, bool),
    /// Say which printer the document is for, or that it isn't something to print.
    SetPrinter(Option<Printer>),
    /// Say whether the document is there to model something in.
    SetModels(bool),
    /// Change [`Document::hud`], or go back to the usual one.
    SetHud(Option<Arc<str>>),
    /// Change a property. If it has keys, this changes or makes the one on
    /// `frame`. Moving or turning something that is attached to nothing takes
    /// along what is planted on it.
    Set {
        /// The object.
        id: ObjectId,
        /// The property.
        property: Property,
        /// The frame it is being changed on.
        frame: u32,
        /// The new value.
        value: Vec3,
    },
    /// Pull on a part, so that what it is attached through turns to let the
    /// part follow. Joints turn, but nothing comes apart.
    ///
    /// The two parts before it bend. What carries on from the limb, like a hand,
    /// turns with it, and what sticks out from it, like a foot, goes on facing
    /// the way it does. Nearer the body, the part itself bends too. The body ends a limb: it is
    /// attached to nothing, or more than one limb is attached to it. Pulling on
    /// what is attached to nothing moves it, and what is planted stays.
    ///
    /// Pulling on a limb that something planted is on turns its bend that way.
    ///
    /// Some bones of a model pull the one before: see [`Document::pulled`].
    Reach {
        /// The part.
        id: ObjectId,
        /// The place on it that is pulled, in the scene.
        from: Vec3,
        /// Where that place goes, or as near as the limb gets.
        to: Vec3,
        /// The frame it is being changed on.
        frame: u32,
    },
    /// Plant the end of a limb, or let go of it. What is planted stays where it
    /// is in the scene, and the two parts before it bend on every frame to
    /// reach it. When it is too far away it comes along.
    ///
    /// Either way, everything stays where it is on `frame`, and on every frame
    /// where the limb or what it is on has a key.
    Plant {
        /// The end of the limb.
        id: ObjectId,
        /// Whether to plant it.
        planted: bool,
        /// The frame to stay put on.
        frame: u32,
    },
    /// Put a key on `frame` with the value the property has there.
    AddKey(ObjectId, Property, u32),
    /// [`Self::AddKey`] for every property of an object, and of everything
    /// attached to it. The first bone of a model takes its face along.
    AddKeys(ObjectId, u32),
    /// Take the key on a frame out.
    RemoveKey(ObjectId, Property, u32),
    /// Move a key to another frame, over any key already there.
    MoveKey {
        /// The object.
        id: ObjectId,
        /// The property.
        property: Property,
        /// The frame it is on.
        from: u32,
        /// The frame it goes to.
        to: u32,
    },
    /// Change how a key leaves for the next.
    SetEase(ObjectId, Property, u32, Ease),
    /// Add a stroke to a face.
    Draw(ObjectId, Face, Ink),
    /// Take out every stroke that an eraser touched.
    Rub(Vec<Rub>),
    /// Take the drawing off a face.
    Erase(ObjectId, Face),
    /// Take every drawing off an object.
    EraseAll(ObjectId),
    /// Change the light.
    SetLight(Light),
    /// Put a sky behind everything as it comes, or take it away. The light goes with
    /// it, unless someone changed that.
    PickSky(Option<SkyKind>),
    /// Change the sky.
    SetSky(Option<Sky>),
    /// Replace the document's local lights.
    SetLights(Vec<LocalLight>),
    /// Change exponential height fog, or turn it off.
    SetFog(Option<Fog>),
    /// Change procedural or sculpted terrain, or turn it off.
    SetTerrain(Option<Terrain>),
    /// Set screen-space reflection strength in `0.0..=1.0`.
    SetSsr(f32),
    /// Change cinematic post-processing settings (DoF, motion blur, vignette, color grading).
    SetPost(PostProcess),
    /// Put the camera somewhere, making one if there is none. A part that has
    /// keys gets one on `frame`.
    PlaceCamera {
        /// The frame it is being placed on.
        frame: u32,
        /// Where it is.
        position: Vec3,
        /// The point it looks at.
        target: Vec3,
    },
    /// Take the camera out.
    RemoveCamera,
    /// Change one part of the camera.
    Camera(CameraPart, TrackEdit),
    /// [`TrackEdit::AddKey`] for every part of the camera.
    AddCameraKeys(u32),
    /// Change the last frame. Keys after it are kept, for when it is moved
    /// back.
    SetLastFrame(u32),
    /// Change the frames shown each second. Keys and the end move to the frame
    /// nearest to their old time.
    SetFps(u32),
    /// Change the width and height of the video.
    SetSize([u32; 2]),
    /// Put a sound on the timeline, all of it, in place of the one there. The
    /// video doesn't get longer.
    AddSound {
        /// What to call it.
        name: String,
        /// The sound.
        sound: Arc<Sound>,
        /// The second it starts at.
        start: f32,
    },
    /// Move or trim the sound, or change how loud it is.
    SetSound(Cue),
    /// Take the sound out.
    RemoveSound,
    /// Have a game sound like this at a moment, or as usual with `None`.
    SetSoundOf(Moment, Option<SoundTrack>),
    /// Have a sound for the rules of a game, by a name that no other has. `None` takes
    /// it out.
    SetSoundCalled(String, Option<SoundTrack>),
    /// Change how strong a shape of a model's face is. The first number of the value
    /// goes from 0 to 1, and the others are 0.
    Morph {
        /// Any bone of the model.
        id: ObjectId,
        /// Which of [`Document::morphs`].
        shape: usize,
        /// The change to its track.
        edit: TrackEdit,
    },
    /// Move, turn or grow several objects together, with what is attached to them.
    /// Where they have keys, all of those change, so they go on moving as they did.
    Shift(Shift),
    /// Put each of these down on what is under it, or on top of what it is in the
    /// middle of. As with [`Self::Shift`], all of its keys change.
    Drop {
        /// The objects. What is attached to them comes along.
        ids: Vec<ObjectId>,
        /// The frame that things are where they are on.
        frame: u32,
    },
    /// Put copies of objects at the end, with new ids and names. They stay attached
    /// to what the first ones were on, if that is there.
    Paste {
        /// What [`Document::copy`] gave.
        copied: Arc<Copied>,
        /// How far from the first ones they go.
        by: Vec3,
        /// The frame that things are where they are on.
        frame: u32,
    },
    /// Put something away under a name, to be used again. When there is one with that
    /// name, this gets a number.
    Keep {
        /// What to call it.
        name: String,
        /// What [`Document::as_one`] gave.
        what: Arc<Copied>,
    },
    /// Call something that was put away something else. It is counted from 0.
    RenameKept(usize, String),
    /// Throw away something that was put away. Those in the scene stay.
    Forget(usize),
    /// Change every object with one form to have another, in the scene and in what was
    /// put away. They stay where they are.
    Reshape {
        /// The form they have.
        from: Arc<Form>,
        /// The one they get.
        to: Arc<Form>,
    },
    /// Give one object the form that a [`Design`](crate::Design) of it came to. What
    /// didn't change of it stays just where it is, at the size that it has now. The design
    /// starts with [`Bench::design_of`](crate::Bench::design_of) the object.
    Remake {
        /// The object. A cube, sphere or cylinder can get one too.
        id: ObjectId,
        /// The form it gets.
        to: Arc<Form>,
    },
    /// Several changes as one step, in order. One that is refused refuses them all.
    All(Vec<Edit>),
}

/// Why a change was refused. The document is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// No object has that id.
    NoObject,
    /// An object would be attached to itself, or to something attached to it.
    Loop,
    /// It isn't at the end of a limb of two parts, or something else on that
    /// limb is planted.
    Limb,
    /// It is one of the bones of a model, which can't do without.
    Bone,
    /// There is no such animation.
    NoClip,
    /// There is no such block.
    NoBlock,
    /// The bones of an animation aren't the ones of the model.
    OtherBones,
    /// There is nothing to draw on.
    NoFace,
    /// It has no inside, or it came from a file, so it can't be modeled.
    NoInside,
    /// There is no camera.
    NoCamera,
    /// There is no key on that frame.
    NoKey,
    /// The frame is after the last one.
    Frame,
    /// The number is too large, too small, or not a number.
    Value(Property),
    /// A name is empty or longer than 100 characters.
    Name,
    /// A colour channel is outside 0 to 1.
    Color,
    /// The stroke has no points, or its numbers are out of range.
    Ink,
    /// A number of the light is out of range.
    Light,
    /// The fog of the sky is out of range.
    Fog,
    /// A number of a surface is out of range.
    Look,
    /// A side of a printer is out of range.
    Printer,
    /// There would be too few or too many frames.
    Length,
    /// The frame rate is out of range.
    Fps,
    /// At that frame rate two keys of a property would be on one frame.
    KeysMeet,
    /// The video would be too small or too large, or a side is odd.
    Size,
    /// There is no sound.
    NoSound,
    /// A sound would start before the video, or go on for longer than it is.
    Cue,
    /// The volume is out of range.
    Volume,
    /// There is no such shape of a face.
    NoMorph,
    /// A shape of a face would be stronger than it can be, or less than nothing.
    Morph,
    /// A terrain setting is out of range or non-finite.
    Terrain,
    /// What is to show over a game isn't a JSON object.
    Hud,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoObject => "That object is gone",
            Self::Loop => "It can't be attached to itself or to its own parts",
            Self::Limb => "Only the end of a limb with two parts can be planted",
            Self::Bone => {
                "A bone can't be deleted by itself. Delete the first one to delete them all"
            }
            Self::NoClip => "That character has no such animation",
            Self::NoBlock => "That animation isn't on the timeline any more",
            Self::OtherBones => "Its bones don't match this character's",
            Self::NoFace => "A character's skin can't be drawn on yet",
            Self::NoInside => "Only something solid can be modeled",
            Self::NoCamera => "There is no camera",
            Self::NoKey => "There is no key on that frame",
            Self::Frame => "That frame is after the end",
            Self::Value(Property::Scale) => "Scale must be above 0 and at most 10000",
            Self::Value(_) => "That number is too large",
            Self::Name => "A name needs 1 to 100 characters",
            Self::Color => "That colour is out of range",
            Self::Ink => "That stroke can't be drawn",
            Self::Light => "Strength and fill go from 0 to 100, softness from 0 to 1",
            Self::Fog => "Fog goes from 0 to 100",
            Self::Look => "Glow, see-through and shine go from 0 to 100",
            Self::Printer => "A side of a printer goes from 20 to 1000 mm",
            Self::Length => "The length goes from 1 to 100000 frames",
            Self::Fps => "The frame rate is a whole number from 1 to 240",
            Self::KeysMeet => "Some keys are too close together for that frame rate",
            Self::Size => "Width and height are even numbers from 16 to 4096",
            Self::NoSound => "There is no sound",
            Self::Cue => "The sound can't go there",
            Self::Volume => "The volume goes from 0 to 200",
            Self::NoMorph => "That character's face has no such shape",
            Self::Morph => "A shape of a face goes from 0 to 1",
            Self::Terrain => "Terrain settings must be finite and within range",
            Self::Hud => "The HUD can't be read",
        })
    }
}

impl std::error::Error for EditError {}

impl Document {
    /// Frames shown each second.
    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// The last frame. The first is 0.
    pub fn last_frame(&self) -> u32 {
        self.last_frame
    }

    /// Width and height of its video in pixels. Both are even.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The light.
    pub fn light(&self) -> Light {
        self.light
    }

    /// Additional local point, spot, and area lights.
    pub fn lights(&self) -> &[LocalLight] {
        &self.lights
    }

    /// Volumetric exponential height fog, if enabled.
    pub fn fog(&self) -> Option<Fog> {
        self.fog
    }

    /// Procedural or sculpted terrain, if enabled.
    pub fn terrain(&self) -> Option<&Terrain> {
        self.terrain.as_ref()
    }

    /// Screen-space reflection intensity in `0.0..=1.0`.
    pub fn ssr_strength(&self) -> f32 {
        self.ssr_strength
    }

    /// Cinematic post-processing settings (DoF, motion blur, vignette, color grading).
    pub fn post(&self) -> PostProcess {
        self.post
    }

    /// What films the video, if there is one.
    pub fn camera(&self) -> Option<&Camera> {
        self.camera.as_ref()
    }

    /// What is heard with it.
    pub fn sound(&self) -> Option<&SoundTrack> {
        self.sound.as_ref()
    }

    /// What a game made of it sounds like at a moment, when that isn't the usual.
    pub fn sound_of(&self, moment: Moment) -> Option<&SoundTrack> {
        let mut all = self.sounds.iter();
        all.find(|(of, _)| *of == moment).map(|(_, track)| track)
    }

    /// The sound for the rules of a game that has this name.
    pub fn sound_called(&self, name: &str) -> Option<&SoundTrack> {
        let mut all = self.called.iter();
        all.find(|(of, _)| of == name).map(|(_, track)| track)
    }

    /// Every object, oldest first.
    pub fn objects(&self) -> &[Object] {
        &self.objects
    }

    /// The object called `id`.
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// Where the object called `id` is at `frame`.
    pub fn placed(&self, id: ObjectId, frame: f32) -> Option<Placed> {
        let object = self.object(id)?;
        if let Some((joint, base)) = self.branch(object, frame) {
            return Some(object.placed(frame, joint, base.turn));
        }
        Some(self.place(object, frame, &self.places(frame)))
    }

    /// Schedule a single query from its ancestors, parent first. A planted
    /// endpoint can rotate ancestors outside that chain, so in that case run
    /// the full solver. Bound repeated ID scans for deep imported skeletons.
    fn branch(&self, object: &Object, frame: f32) -> Option<(Place, Place)> {
        if self.objects.iter().any(Object::is_planted) {
            return None;
        }
        let mut path = [object; 8];
        let mut depth = 0;
        let mut parent = object.parent;
        while let Some(id) = parent {
            let ancestor = self.object(id)?;
            *path.get_mut(depth)? = ancestor;
            parent = ancestor.parent;
            depth += 1;
        }
        let apply = |on: Place, part: &Object| {
            on.on(part.position.at(frame), quat(part.rotation.at(frame)))
        };
        let base = path[..depth]
            .iter()
            .rev()
            .fold(Place::SCENE, |on, p| apply(on, p));
        Some((apply(base, object), base))
    }

    fn place(&self, object: &Object, frame: f32, places: &Places) -> Placed {
        object.placed(frame, places[&object.id], base(object, places).turn)
    }

    /// Where every joint is.
    fn places(&self, frame: f32) -> Places {
        let mut places = Places::with_capacity(self.objects.len());
        // A parent-first document is already a valid execution schedule.
        // Stop at the first unresolved dependency and rebuild in tree order.
        if !self.objects.iter().any(Object::is_planted) {
            for part in &self.objects {
                let base = match part.parent {
                    None => Place::SCENE,
                    Some(id) => match places.get(&id) {
                        Some(&on) => on,
                        None => break,
                    },
                };
                places.insert(
                    part.id,
                    base.on(part.position.at(frame), quat(part.rotation.at(frame))),
                );
            }
            if places.len() == self.objects.len() {
                return places;
            }
            places.clear();
        }
        // What is planted, by the first part of its limb.
        let planted: HashMap<ObjectId, [&Object; 2]> = self
            .objects
            .iter()
            .filter(|o| o.is_planted())
            .filter_map(|end| {
                let [lower, upper] = self.limb_of(end)?;
                Some((upper.id, [lower, end]))
            })
            .collect();
        // The turns of second parts, which the first ones settle.
        let mut turns: HashMap<ObjectId, Quat> = HashMap::new();
        for (object, _) in self.tree() {
            let on = object.parent.map_or(Place::SCENE, |p| places[&p]);
            let position = object.position.at(frame);
            let turn = quat(object.rotation.at(frame));
            let mut place = if let Some(at) = object.planted {
                let end = on.on(at, Quat::IDENTITY).at;
                let far = end.distance(position) > 1e-3;
                Place {
                    at: if far { end } else { position },
                    turn,
                }
            } else {
                on.on(position, turn)
            };
            if let Some(turn) = turns.get(&object.id) {
                place.turn = *turn;
            }
            if let Some([lower, end]) = planted.get(&object.id) {
                let turn = quat(lower.rotation.at(frame));
                let second = place.on(lower.position.at(frame), turn);
                let tip = second.on(end.planted.unwrap_or_default(), Quat::IDENTITY);
                let limb = [place.at, second.at, tip.at];
                let way = lower.way(limb, second.turn);
                let [a, b] = reach::bend(limb, end.position.at(frame), way);
                place.turn = (a * place.turn).normalize();
                turns.insert(lower.id, (b * second.turn).normalize());
            }
            places.insert(object.id, place);
        }
        places
    }

    /// The two parts before `end`, the nearer first.
    fn limb_of(&self, end: &Object) -> Option<[&Object; 2]> {
        let lower = self.object(end.parent?)?;
        Some([lower, self.object(lower.parent?)?])
    }

    /// What is planted at the end of the limb that `id` is a part of.
    pub fn held_by(&self, id: ObjectId) -> Option<&Object> {
        let mut planted = self.objects.iter().filter(|o| o.is_planted());
        planted.find(|end| {
            let limb = self.limb_of(end);
            limb.is_some_and(|limb| limb.iter().any(|part| part.id == id))
        })
    }

    /// The animations of the model that `id` is a bone of: their names, and how
    /// many seconds they take. First those that came with it, then borrowed ones.
    pub fn clips(&self, id: ObjectId) -> Vec<(&str, f32)> {
        let mut characters = self.characters.iter();
        let character = characters.find(|c| c.bones.contains(&id));
        let clips = character.into_iter().flat_map(Character::clips);
        clips
            .map(|(name, clip, _)| (name, clip.seconds()))
            .collect()
    }

    /// The model that `id` is a bone of, as it is now.
    pub fn model(&self, id: ObjectId) -> Option<&Arc<Model>> {
        let mut characters = self.characters.iter();
        let character = characters.find(|c| c.bones.contains(&id))?;
        Some(&character.model)
    }

    /// Every bone of the model that `id` is a bone of, with the one that carries all the
    /// others first. Something that isn't a bone has none.
    pub fn bones(&self, id: ObjectId) -> &[ObjectId] {
        let mut characters = self.characters.iter();
        let character = characters.find(|c| c.bones.contains(&id));
        character.map_or(&[], |character| &character.bones)
    }

    /// Whether [`Edit::Plant`] can plant it, or it already is.
    pub fn can_plant(&self, id: ObjectId) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        let limb = self.limb_of(object).into_iter().flatten();
        object.is_planted()
            || self.has_free_limb(object) && limb.into_iter().all(|part| self.is_limb(part))
    }

    /// Whether `end` has two parts before it, and nothing else that is planted has
    /// a part in them. More than that, a file needn't promise.
    fn has_free_limb(&self, end: &Object) -> bool {
        let others = self.objects.iter();
        let others = others.filter(|o| o.is_planted() && o.id != end.id);
        let held = others.filter_map(|o| self.limb_of(o)).flatten();
        let held: HashSet<ObjectId> = held.map(|o| o.id).collect();
        let free = |part: &Object| !part.is_planted() && !held.contains(&part.id);
        let limb = self.limb_of(end);
        !held.contains(&end.id) && limb.is_some_and(|limb| limb.into_iter().all(free))
    }

    /// Every object with how many it is attached through. Each comes after
    /// what it is attached to, and the oldest come first.
    pub fn tree(&self) -> Vec<(&Object, usize)> {
        let mut attached: HashMap<Option<ObjectId>, Vec<&Object>> = HashMap::new();
        for object in self.objects.iter().rev() {
            attached.entry(object.parent).or_default().push(object);
        }
        let mut found = Vec::new();
        let first = attached.remove(&None).unwrap_or_default();
        let mut next: Vec<_> = first.into_iter().map(|o| (o, 0)).collect();
        while let Some((object, depth)) = next.pop() {
            found.push((object, depth));
            let parts = attached.remove(&Some(object.id)).unwrap_or_default();
            next.extend(parts.into_iter().map(|o| (o, depth + 1)));
        }
        found
    }

    /// `from`, what it is attached to, and so on up.
    fn chain(&self, from: Option<ObjectId>) -> impl Iterator<Item = &Object> {
        let find = |id: Option<ObjectId>| self.object(id?);
        std::iter::successors(find(from), move |object| find(object.parent))
    }

    /// `id` and everything attached to it.
    fn group(&self, id: ObjectId) -> HashSet<ObjectId> {
        let mut group = HashSet::new();
        for (object, _) in self.tree() {
            if object.id == id || object.parent.is_some_and(|on| group.contains(&on)) {
                group.insert(object.id);
            }
        }
        group
    }

    /// The scene at `frame`, seen from `camera`. Its cubes are in the order of
    /// [`Self::objects`].
    pub fn scene(&self, frame: f32, camera: OrbitCamera) -> Scene3d {
        Scene3d {
            camera,
            light: self.light,
            lights: self.lights.clone(),
            sky: self.sky,
            fog: self.fog,
            terrain: self.terrain.clone(),
            ssr_strength: self.ssr_strength,
            post: self.post,
            sparks: Vec::new(),
            cubes: {
                let places = self.places(frame);
                let placed = |o| self.place(o, frame, &places).cube;
                self.objects.iter().map(placed).collect()
            },
            skins: self.skins(frame),
            floor: Floor::Grid,
            ..Scene3d::default()
        }
    }

    fn skins(&self, frame: f32) -> Vec<Skin> {
        if self.characters.is_empty() {
            return Vec::new();
        }
        let objects = self.objects.iter().enumerate();
        let index: HashMap<ObjectId, usize> = objects.map(|(at, o)| (o.id, at)).collect();
        let skin = |character: &Character| {
            let bones = character.bones.iter().map(|id| index.get(id).copied());
            Some(Skin {
                model: Arc::clone(&character.model),
                bones: bones.collect::<Option<_>>()?,
                morphs: character.morphs.iter().map(|t| t.at(frame).x).collect(),
            })
        };
        self.characters.iter().filter_map(skin).collect()
    }

    /// As text, for a file.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a checked document has only finite numbers")
    }

    /// Read [`Self::to_json`]. What it says is checked as edits are.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let document: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut document = document.checked()?;
        document.share_forms();
        Ok(document)
    }

    fn checked(self) -> Result<Self, String> {
        let mut document = self;
        if document.version != VERSION {
            return Err(format!("version {} is not supported", document.version));
        }
        check_fps(document.fps)
            .and_then(|()| check_length(document.last_frame))
            .and_then(|()| check_size(document.size))
            .and_then(|()| check_light(&document.light))
            .and_then(|()| check_local_lights(&document.lights))
            .and_then(|()| document.sky.as_ref().map_or(Ok(()), look::check_sky))
            .and_then(|()| document.fog.as_ref().map_or(Ok(()), check_fog))
            .and_then(|()| document.terrain.as_ref().map_or(Ok(()), check_terrain))
            .and_then(|()| check_ssr(document.ssr_strength))
            .and_then(|()| check_post(&document.post))
            .and_then(|()| document.printer.as_ref().map_or(Ok(()), Printer::check))
            .map_err(|e| e.to_string())?;
        for part in CameraPart::ALL {
            let track = document.camera.as_ref().map(|c| c.track(part));
            // Its numbers can be what an object's position can.
            if !track.is_none_or(|t| t.check(LONGEST, |v| Property::Position.allows(v))) {
                return Err("the camera has a number or a key that can't be used".into());
            }
        }
        if let Some(track) = &document.sound {
            check_sound(track).map_err(|e| format!("the sound: {e}"))?;
        }
        let mut moments = HashSet::new();
        for (moment, track) in &document.sounds {
            check_sound(track).map_err(|e| format!("a sound of the game: {e}"))?;
            if !moments.insert(*moment) {
                return Err("two sounds are for the same moment".into());
            }
        }
        let mut names = HashSet::new();
        for (name, track) in &document.called {
            check_sound(track).map_err(|e| format!("a sound of the game: {e}"))?;
            if !names.insert(name) {
                return Err("two sounds have the same name".into());
            }
        }
        if document.next_id > u64::MAX / 2 {
            return Err("it has run out of object ids".into());
        }
        let mut seen = HashSet::new();
        for object in &document.objects {
            if object.id.0 == 0 || object.id.0 >= document.next_id || !seen.insert(object.id) {
                return Err(format!("object id {} can't be used", object.id.0));
            }
            object
                .check()
                .map_err(|e| format!("{}: {e}", object.name))?;
        }
        for object in &document.objects {
            if object.parent.is_some_and(|p| !seen.contains(&p)) {
                return Err(format!("{}: {}", object.name, EditError::NoObject));
            }
            // A loop would go on for ever.
            let count = document.objects.len();
            if document.chain(Some(object.id)).take(count + 1).count() > count {
                return Err(format!("{}: {}", object.name, EditError::Loop));
            }
        }
        for object in document.objects.iter().filter(|o| o.is_planted()) {
            if !document.has_free_limb(object) {
                return Err(format!("{}: {}", object.name, EditError::Limb));
            }
        }
        let mut bones = HashSet::new();
        let mut blocks = HashSet::new();
        let mut models = Vec::new();
        for character in &mut document.characters {
            let grown = character.grown;
            character
                .resize(grown, &models)
                .map_err(|e| e.to_string())?;
            models.push(Arc::clone(&character.model));
            if !character.check_face() {
                return Err("a character in it has a face that doesn't fit".into());
            }
        }
        for character in &document.characters {
            let bone = |id: &ObjectId| {
                let object = document.object(*id);
                object.is_some_and(|o| o.shape == Shape::Bone) && bones.insert(*id)
            };
            if character.bones.len() != character.model.bones.len()
                || !character.bones.iter().all(bone)
            {
                return Err("a character in it has lost some of its bones".into());
            }
            for borrowed in &character.borrowed {
                check_name(&borrowed.name).map_err(|e| e.to_string())?;
            }
            character.check_blocks().map_err(|e| e.to_string())?;
            for block in &character.blocks {
                let id = block.id.0;
                if id >= document.next_id || !blocks.insert(id) {
                    return Err(format!("animation id {id} can't be used"));
                }
            }
        }
        let kept = std::mem::take(&mut document.kept).into_iter();
        document.kept = kept.map(Kept::check).collect::<Result<_, _>>()?;
        document.objects.iter_mut().for_each(Object::record);
        document.characters.iter_mut().for_each(Character::arrange);
        Ok(document)
    }

    /// The id the next [`Edit::Add`] gives.
    pub fn next_id(&self) -> ObjectId {
        ObjectId(self.next_id)
    }

    /// Everything is checked before anything changes.
    pub(crate) fn apply(&mut self, edit: Edit) -> Result<(), EditError> {
        match edit {
            Edit::Add(object) => {
                object.check()?;
                self.push(*object, None);
            }
            Edit::AddGroup(parts) => {
                for (index, (object, parent)) in parts.iter().enumerate() {
                    object.check()?;
                    if parent.is_some_and(|p| p >= index) {
                        return Err(EditError::NoObject);
                    }
                }
                let mut ids = Vec::new();
                let mut plant = Vec::new();
                for (object, parent) in parts {
                    let parent = parent.map(|p| ids[p]);
                    let planted = object.is_planted();
                    let id = self.push(object, parent);
                    ids.push(id);
                    plant.extend(planted.then_some(id));
                }
                for id in plant {
                    self.plant(id, 0)?;
                }
            }
            Edit::AddModel { model, name, at } => self.add_model(&model, name, at)?,
            Edit::SwapModel { id, model } => self.swap_model(id, &model)?,
            Edit::Borrow { id, name, motions } => {
                check_name(&name)?;
                let mut all = self.characters.iter_mut();
                let character = all.find(|c| c.bones.contains(&id));
                let character = character.ok_or(EditError::NoObject)?;
                if motions.fit(&character.model).is_none() && !character.has_face_for(&motions) {
                    return Err(EditError::OtherBones);
                }
                let has = character.borrowed.iter().any(|b| b.motions == motions);
                if !has {
                    character.borrowed.push(Borrowed { name, motions });
                }
            }
            Edit::Perform {
                id,
                clip,
                frame,
                repeat,
            } => self.perform(id, clip, frame, repeat)?,
            Edit::SetBlock(block) => self.set_block(block)?,
            Edit::RemoveBlock(id) => self.remove_block(id)?,
            Edit::Remove(id) => {
                self.find(id)?;
                let mut gone = self.group(id);
                // Bones that were attached elsewhere go with the first.
                loop {
                    let count = gone.len();
                    for character in &self.characters {
                        if character.bones.first().is_some_and(|id| gone.contains(id)) {
                            let bones = character.bones.iter();
                            gone.extend(bones.flat_map(|id| self.group(*id)));
                        }
                    }
                    if gone.len() == count {
                        break;
                    }
                }
                let whole = |c: &Character| c.bones.first().is_some_and(|id| gone.contains(id));
                let some = |c: &Character| c.bones.iter().any(|id| gone.contains(id));
                if self.characters.iter().any(|c| some(c) && !whole(c)) {
                    return Err(EditError::Bone);
                }
                self.characters.retain(|c| !some(c));
                self.objects.retain(|o| !gone.contains(&o.id));
            }
            Edit::Attach { id, to, frame } => self.attach(id, to, frame)?,
            Edit::SetJoint { id, joint, frame } => self.set_joint(id, joint, frame)?,
            Edit::Reach {
                id,
                from,
                to,
                frame,
            } => self.reach(id, from, to, frame)?,
            Edit::Rename(id, name) => {
                let object = self.find(id)?;
                check_name(&name)?;
                object.name = name;
            }
            Edit::Recolor(id, color) => {
                let object = self.find(id)?;
                check_color(color)?;
                object.color = color;
            }
            Edit::SetLook(id, look) => self.set_look(id, look)?,
            Edit::SetMaterial(id, preset) => {
                let object = self.find(id)?;
                object.material = preset;
            }
            Edit::SetRole(id, role) => self.find(id)?.role = role,
            Edit::SetHole(id, hole) => self.find(id)?.hole = hole,
            Edit::SetPrinter(printer) => {
                printer.as_ref().map_or(Ok(()), Printer::check)?;
                self.printer = printer;
            }
            Edit::SetModels(models) => self.models = models,
            Edit::SetHud(hud) => {
                if hud.as_deref().is_some_and(|text| !written::is_object(text)) {
                    return Err(EditError::Hud);
                }
                self.hud = hud;
            }
            Edit::Set {
                id,
                property,
                frame,
                value,
            } => {
                self.find_track(id, property, frame)?;
                if !property.allows(value) {
                    return Err(EditError::Value(property));
                }
                self.set(id, property, frame, value)?;
            }
            Edit::Plant { id, planted, frame } => {
                self.check_frame(frame)?;
                let was = self.find(id)?.is_planted();
                match (was, planted) {
                    (false, true) => self.plant(id, frame)?,
                    (true, false) => self.let_go(id, frame)?,
                    _ => {}
                }
            }
            Edit::AddKey(id, property, frame) => {
                let track = self.find_track(id, property, frame)?;
                track.set_key(frame, track.at(frame as f32));
            }
            Edit::AddKeys(id, frame) => {
                self.check_frame(frame)?;
                self.find(id)?;
                let group = self.group(id);
                for object in self.objects.iter_mut().filter(|o| group.contains(&o.id)) {
                    for property in Property::ALL {
                        let track = object.track_mut(property);
                        track.set_key(frame, track.at(frame as f32));
                    }
                }
                let whole = |c: &&mut Character| c.bones.first().is_some_and(|b| group.contains(b));
                for character in self.characters.iter_mut().filter(whole) {
                    for track in &mut character.morphs {
                        track.set_key(frame, track.at(frame as f32));
                    }
                }
            }
            Edit::RemoveKey(id, property, frame) => {
                let track = self.find_track(id, property, frame)?;
                track.remove_key(frame).ok_or(EditError::NoKey)?;
            }
            Edit::MoveKey {
                id,
                property,
                from,
                to,
            } => {
                let track = self.find_track(id, property, to)?;
                track.move_key(from, to).ok_or(EditError::NoKey)?;
            }
            Edit::SetEase(id, property, frame, ease) => {
                let track = self.find_track(id, property, frame)?;
                track.set_ease(frame, ease).ok_or(EditError::NoKey)?;
            }
            Edit::Draw(id, face, ink) => {
                let object = self.find(id)?;
                if object.shape == Shape::Bone {
                    return Err(EditError::NoFace);
                }
                ink.check()?;
                let paper = object.paper(face);
                let drawing = object.drawings.entry(face).or_default();
                let mut inks = Vec::from(std::mem::take(drawing));
                inks.push(ink);
                *drawing = Drawing::new(inks, paper);
            }
            Edit::Rub(rubs) => {
                for Rub {
                    id,
                    face,
                    at,
                    reach,
                } in rubs
                {
                    let object = self.find(id)?;
                    if !object.is_drawn(face, at, reach) {
                        continue;
                    }
                    if let Some(drawing) = object.drawings.remove(&face) {
                        let mut left = drawing.inks().to_vec();
                        left.retain(|ink| !drawing.touches(ink, at, reach));
                        if !left.is_empty() {
                            let drawing = Drawing::new(left, drawing.paper);
                            object.drawings.insert(face, drawing);
                        }
                    }
                }
            }
            Edit::Erase(id, face) => {
                self.find(id)?.drawings.remove(&face);
            }
            Edit::SetLight(light) => {
                check_light(&light)?;
                self.light = light;
            }
            Edit::PickSky(kind) => self.pick_sky(kind),
            Edit::SetSky(sky) => {
                sky.as_ref().map_or(Ok(()), look::check_sky)?;
                self.sky = sky;
            }
            Edit::SetLights(lights) => {
                check_local_lights(&lights)?;
                self.lights = lights;
            }
            Edit::SetFog(fog) => {
                fog.as_ref().map_or(Ok(()), check_fog)?;
                self.fog = fog;
            }
            Edit::SetTerrain(terrain) => {
                terrain.as_ref().map_or(Ok(()), check_terrain)?;
                self.terrain = terrain;
            }
            Edit::SetSsr(strength) => {
                check_ssr(strength)?;
                self.ssr_strength = strength;
            }
            Edit::SetPost(post) => {
                check_post(&post)?;
                self.post = post;
            }
            Edit::PlaceCamera {
                frame,
                position,
                target,
            } => {
                self.check_frame(frame)?;
                check_place(position)?;
                check_place(target)?;
                let camera = self.camera.get_or_insert_with(|| Camera {
                    position: Track::new(position),
                    target: Track::new(target),
                });
                camera.position.set(frame, position);
                camera.target.set(frame, target);
            }
            Edit::RemoveCamera => {
                self.camera.take().ok_or(EditError::NoCamera)?;
            }
            Edit::Camera(part, edit) => {
                let last = self.last_frame;
                let camera = self.camera.as_mut().ok_or(EditError::NoCamera)?;
                if edit.frame() > last {
                    return Err(EditError::Frame);
                }
                if let TrackEdit::Set { value, .. } = edit {
                    check_place(value)?;
                }
                let track = camera.track_mut(part);
                track.edit(edit).ok_or(EditError::NoKey)?;
            }
            Edit::AddCameraKeys(frame) => {
                for part in CameraPart::ALL {
                    self.apply(Edit::Camera(part, TrackEdit::AddKey(frame)))?;
                }
            }
            Edit::SetLastFrame(last) => {
                check_length(last)?;
                self.last_frame = last;
            }
            Edit::SetFps(fps) => self.set_fps(fps)?,
            Edit::SetSize(size) => {
                check_size(size)?;
                self.size = size;
            }
            Edit::EraseAll(id) => self.find(id)?.drawings.clear(),
            Edit::AddSound { name, sound, start } => {
                let track = SoundTrack::new(name, sound, start);
                check_sound(&track)?;
                self.sound = Some(track);
            }
            Edit::SetSound(cue) => {
                let mut track = self.sound.clone().ok_or(EditError::NoSound)?;
                track.cue = cue;
                check_sound(&track)?;
                self.sound = Some(track);
            }
            Edit::RemoveSound => {
                self.sound.take().ok_or(EditError::NoSound)?;
            }
            Edit::SetSoundOf(moment, track) => {
                track.as_ref().map_or(Ok(()), check_sound)?;
                let at = self.sounds.iter().position(|(of, _)| *of == moment);
                match (at, track) {
                    (Some(at), Some(track)) => self.sounds[at].1 = track,
                    (None, Some(track)) => self.sounds.push((moment, track)),
                    (Some(at), None) => {
                        self.sounds.remove(at);
                    }
                    (None, None) => {}
                }
            }
            Edit::SetSoundCalled(name, track) => {
                track.as_ref().map_or(Ok(()), check_sound)?;
                self.called.retain(|(of, _)| *of != name);
                self.called.extend(track.map(|track| (name, track)));
            }
            Edit::Morph { id, shape, edit } => self.edit_morph(id, shape, edit)?,
            Edit::Shift(shift) => self.shift(&shift)?,
            Edit::Drop { ids, frame } => self.put_down(&ids, frame)?,
            Edit::Keep { name, what } => self.keep(name, what)?,
            Edit::RenameKept(index, name) => self.rename_kept(index, name)?,
            Edit::Forget(index) => self.forget(index)?,
            Edit::Reshape { from, to } => self.reshape(&from, &to)?,
            Edit::Remake { id, to } => self.remake(id, &to)?,
            Edit::Paste { copied, by, frame } => self.paste(&copied, by, frame)?,
            Edit::All(edits) => edits.into_iter().try_for_each(|edit| self.apply(edit))?,
        }
        Ok(())
    }

    fn add_model(&mut self, model: &Arc<Model>, name: String, at: Vec3) -> Result<(), EditError> {
        check_place(at)?;
        check_name(&name)?;
        let bones = &model.bones;
        let mut ids: Vec<ObjectId> = Vec::new();
        for bone in bones {
            let on = bone.parent.map(|p| bones[p].joint);
            let mut object = Object::new(Shape::Bone, bone.name.clone(), Color::WHITE)
                .at(bone.joint - on.unwrap_or(-at));
            if ids.is_empty() {
                object.name.clone_from(&name);
            }
            object.joint = (bone.joint - bone.middle) / bone.size;
            object.scale = Track::new(bone.size);
            object.check()?;
            ids.push(self.push(object, bone.parent.map(|p| ids[p])));
        }
        self.characters.push(Character {
            grown: model.grown(),
            model: Arc::clone(model),
            name,
            bones: ids.clone(),
            borrowed: Vec::new(),
            blocks: Vec::new(),
            morphs: model.morphs.iter().map(|m| face::still(m.rest)).collect(),
        });

        // Knees bend forward and elbows back. Arms start above where the legs do.
        let hips = ids.iter().position(|id| self.limbs(*id).count() > 1);
        let start = |bone: usize| {
            // The last one going up that is still a part of the limb.
            let chain = self.chain(Some(ids[bone]));
            let limb = chain.take_while(|o| self.is_limb(o)).map(|o| o.id);
            limb.last().unwrap_or(ids[bone])
        };
        let place = |id: ObjectId| {
            let bone = ids.iter().position(|i| *i == id);
            bone.map_or(Vec3::ZERO, |bone| bones[bone].joint)
        };
        let level = bones[hips.unwrap_or(0)].joint.y * 1.05;
        let bends: Vec<Vec3> = (0..bones.len())
            .map(|bone| {
                let above = place(start(bone)).y > level;
                if above {
                    Vec3::NEG_Z
                } else {
                    Vec3::Z
                }
            })
            .collect();
        for (id, bends) in ids.iter().zip(bends) {
            self.find(*id)?.bends = bends;
        }

        // A foot is the first part of a leg that is down by the floor.
        let top = bones.iter().map(|b| b.joint.y).fold(0.0, f32::max);
        let low = |bone: &crate::model::Bone| bone.joint.y < top * 0.15;
        for (bone, id) in bones.iter().zip(&ids) {
            let knee = bone.parent.map(|p| &bones[p]);
            let foot = low(bone) && knee.is_some_and(|knee| !low(knee));
            let out = self.object(*id).is_some_and(|o| o.sticks_out(0.0));
            if foot && out && self.can_plant(*id) {
                self.plant(*id, 0)?;
            }
        }
        Ok(())
    }

    fn push(&mut self, object: Object, parent: Option<ObjectId>) -> ObjectId {
        let id = self.next_id();
        self.next_id += 1;
        let mut object = Object {
            id,
            parent,
            planted: None,
            ..object
        };
        object.record();
        self.objects.push(object);
        id
    }

    fn attach(&mut self, id: ObjectId, to: Option<ObjectId>, frame: u32) -> Result<(), EditError> {
        self.check_frame(frame)?;
        let from = self.find(id)?.parent;
        if let Some(to) = to {
            self.find(to)?;
        }
        if from == to {
            return Ok(());
        }
        if self.chain(to).any(|o| o.id == id) {
            return Err(EditError::Loop);
        }
        // A limb that is taken apart can't hold on.
        let end = self.held_by(id).map(Object::id);
        let end = end.or_else(|| self.object(id).filter(|o| o.is_planted()).map(Object::id));
        if let Some(end) = end {
            self.let_go(end, frame)?;
        }
        let places = self.places(frame as f32);
        let place = |id: Option<ObjectId>| id.map_or(Place::SCENE, |id| places[&id]);
        let (old, new) = (place(from), place(to));
        let back = new.turn.inverse();
        let turn = back * old.turn;
        let shift = back * (old.at - new.at);
        // Numbers that can stay as they are keep their full turns.
        let turns = turn.w.abs() < 1.0 - 1e-6;
        let object = self.find(id)?;
        object.parent = to;
        object.position.map(|at| shift + turn * at);
        if turns {
            object
                .rotation
                .map(|degrees| degrees_near(turn * quat(degrees), degrees));
        }
        object.check()
    }

    fn set_joint(&mut self, id: ObjectId, joint: Vec3, frame: u32) -> Result<(), EditError> {
        self.check_frame(frame)?;
        check_place(joint)?;
        self.find(id)?;
        // A limb that has to bend to where it is could bend differently.
        if let Some(end) = self.held_by(id).map(Object::id) {
            self.settle(end, frame)?;
        }
        let at = frame as f32;
        let places = self.places(at);
        let object = self.find(id)?;
        let on = object.parent.map_or(Quat::IDENTITY, |p| places[&p].turn);
        let turned = on.inverse() * places[&id].turn;
        let frame = at;
        // How far the joint goes, along the object's own axes.
        let moved = object.scale.at(frame) * (joint - object.joint);
        let shift = quat(object.rotation.at(frame)) * moved;
        object.joint = joint;
        object.position.map(|at| at + shift);
        object.planted = object.planted.map(|at| at + turned * moved);
        object.check()?;
        for part in self.objects.iter_mut().filter(|o| o.parent == Some(id)) {
            match &mut part.planted {
                Some(at) => *at -= moved,
                None => part.position.map(|at| at - moved),
            }
            part.check()?;
        }
        Ok(())
    }

    /// Change one value, and take along what is planted when a whole figure
    /// moves or turns.
    fn set(
        &mut self,
        id: ObjectId,
        property: Property,
        frame: u32,
        value: Vec3,
    ) -> Result<(), EditError> {
        let object = self.find(id)?;
        let whole = object.parent.is_none() && property != Property::Scale;
        let at = frame as f32;
        let place = |o: &Object| Place::SCENE.on(o.position.at(at), quat(o.rotation.at(at)));
        let old = place(object);
        let track = object.track_mut(property);
        let keys: Vec<u32> = track.keys().iter().map(|key| key.frame).collect();
        track.set(frame, value);
        let new = place(object);
        if !whole {
            return Ok(());
        }
        let group = self.group(id);
        let turn = new.turn * old.turn.inverse();
        let moved = |at: Vec3| new.at + turn * (at - old.at);
        let turned = |degrees: Vec3| degrees_near(turn * quat(degrees), degrees);
        let planted = self.objects.iter_mut().filter(|o| o.is_planted());
        for part in planted.filter(|o| group.contains(&o.id)) {
            let position = (&mut part.position, &moved as &dyn Fn(Vec3) -> Vec3);
            let rotation = (&mut part.rotation, &turned as &dyn Fn(Vec3) -> Vec3);
            let turns = property == Property::Rotation;
            for (track, to) in std::iter::once(position).chain(turns.then_some(rotation)) {
                if keys.is_empty() {
                    // The figure is there on every frame.
                    track.map(to);
                    continue;
                }
                if track.keys().is_empty() {
                    // It stays where it was on the figure's other keys.
                    let still = track.at(at);
                    keys.iter().for_each(|key| track.set_key(*key, still));
                }
                track.set(frame, to(track.at(at)));
            }
            part.check()?;
        }
        Ok(())
    }

    /// Every frame where the limb of `end`, or what it is on, has a key.
    fn limb_keys(&self, end: ObjectId) -> BTreeSet<u32> {
        let tracks = self
            .chain(Some(end))
            .flat_map(|o| [&o.position, &o.rotation]);
        let keys = tracks.flat_map(|track| track.keys());
        keys.map(|key| key.frame).collect()
    }

    /// Give `id` the turns that `turn` makes of its places, on each of `frames`,
    /// or for good when there are none.
    fn keep_turn(
        &mut self,
        id: ObjectId,
        frames: &BTreeMap<u32, Places>,
        still: &Places,
        turn: impl Fn(&Places) -> Quat,
    ) -> Result<(), EditError> {
        let track = &mut self.find(id)?.rotation;
        if frames.is_empty() {
            let near = track.at(0.0);
            *track = Track::new(degrees_near(turn(still), near));
        }
        let mut near = track.at(0.0);
        for (frame, places) in frames {
            // Its own numbers there say how many full turns it made.
            let own = track.key(*frame).map_or(near, |key| key.value);
            near = degrees_near(turn(places), own);
            track.set_key(*frame, near);
        }
        Ok(())
    }

    fn plant(&mut self, id: ObjectId, frame: u32) -> Result<(), EditError> {
        if !self.can_plant(id) {
            return Err(EditError::Limb);
        }
        let still = self.places(frame as f32);
        let frames = self.limb_keys(id).into_iter();
        let frames: BTreeMap<u32, Places> = frames.map(|f| (f, self.places(f as f32))).collect();
        self.keep_turn(id, &frames, &still, |places| places[&id].turn)?;
        let object = self.find(id)?;
        object.planted = Some(object.position.at(frame as f32));
        object.position = Track::new(still[&id].at);
        for (frame, places) in &frames {
            object.position.set_key(*frame, places[&id].at);
        }
        object.check()
    }

    fn let_go(&mut self, id: ObjectId, frame: u32) -> Result<(), EditError> {
        let still = self.places(frame as f32);
        let frames = self.limb_keys(id).into_iter();
        let frames: BTreeMap<u32, Places> = frames.map(|f| (f, self.places(f as f32))).collect();
        let parts: Vec<_> = self.chain(Some(id)).take(3).collect();
        let parts: Vec<_> = parts.iter().map(|o| (o.id, o.parent)).collect();
        for (part, on) in parts {
            self.keep_turn(part, &frames, &still, |places| {
                let on = on.map_or(Quat::IDENTITY, |on| places[&on].turn);
                on.inverse() * places[&part].turn
            })?;
        }
        let object = self.find(id)?;
        if let Some(at) = object.planted.take() {
            object.position = Track::new(at);
        }
        object.check()
    }

    /// Make the turns of a planted limb the ones it has on `frame`.
    fn settle(&mut self, end: ObjectId, frame: u32) -> Result<(), EditError> {
        let places = self.places(frame as f32);
        let limb = self.object(end).and_then(|end| self.limb_of(end));
        let limb = limb.ok_or(EditError::Limb)?;
        let turns = limb.map(|part| (part.id, places[&part.id].turn));
        self.set_turns(turns, frame)
    }

    /// Turn objects to face these ways in the scene. The turns are of one
    /// moment, so what an object is attached to counts as turned already.
    fn set_turns(
        &mut self,
        turns: impl IntoIterator<Item = (ObjectId, Quat)>,
        frame: u32,
    ) -> Result<(), EditError> {
        let at = frame as f32;
        let turns: HashMap<ObjectId, Quat> = turns.into_iter().collect();
        let places = self.places(at);
        for (id, turn) in &turns {
            let object = self.find(*id)?;
            let on = object.parent.map_or(Quat::IDENTITY, |parent| {
                turns.get(&parent).copied().unwrap_or(places[&parent].turn)
            });
            let near = object.rotation.at(at);
            object
                .rotation
                .set(frame, degrees_near(on.inverse() * *turn, near));
            object.check()?;
        }
        Ok(())
    }

    /// What is attached to `id`.
    fn attached(&self, id: ObjectId) -> impl Iterator<Item = &Object> {
        self.objects.iter().filter(move |o| o.parent == Some(id))
    }

    /// What is attached to `id` and has something attached to it.
    fn limbs(&self, id: ObjectId) -> impl Iterator<Item = &Object> {
        let goes_on = |part: &&Object| self.attached(part.id).next().is_some();
        self.attached(id).filter(goes_on)
    }

    /// Whether this is part of a limb, and not what limbs are attached to.
    fn is_limb(&self, object: &Object) -> bool {
        object.parent.is_some() && self.limbs(object.id).count() < 2 && !self.is_stub(object)
    }

    /// Whether this is a short bone that a limb of a model starts with, like a
    /// collarbone. The limb proper is the two after it.
    fn is_stub(&self, object: &Object) -> bool {
        let starts = |parent: ObjectId| self.limbs(parent).count() > 1;
        if object.shape != Shape::Bone || !object.parent.is_some_and(starts) {
            return false;
        }
        let long = |o: &Object| o.planted.unwrap_or(o.position.at(0.0)).length();
        // Both go on, or it is a neck.
        let upper = self.limbs(object.id).next();
        let lower = upper.and_then(|upper| self.limbs(upper.id).next());
        upper
            .zip(lower)
            .is_some_and(|(u, l)| long(u) < 0.7 * long(l))
    }

    /// Whether this is the body of a model that hangs from other bones, which
    /// only say where all of it is.
    fn is_body(&self, object: &Object) -> bool {
        let limbs = |id| self.limbs(id).count();
        let mut above = self
            .chain(object.parent)
            .take_while(|o| o.shape == Shape::Bone);
        object.shape == Shape::Bone && limbs(object.id) > 1 && above.all(|o| limbs(o.id) == 1)
    }

    /// Whether this is a hand or a foot, with fingers or toes.
    fn is_end(&self, end: &Object) -> bool {
        let limb = self.limb_of(end);
        let limb = limb.is_some_and(|limb| limb.iter().all(|part| self.is_limb(part)));
        let long = |o: &Object| o.planted.unwrap_or(o.position.at(0.0)).length();
        // Arms start at a chest, and are longer than the back is from joint to
        // joint. Fingers are shorter than what a hand is on.
        let shorter = |part: &Object| {
            let chain = self.chain(Some(part.id)).take_while(|o| o.id != end.id);
            chain.map(long).sum::<f32>() < long(end)
        };
        let parts = self.group(end.id);
        let mut parts = self.objects.iter().filter(|o| parts.contains(&o.id));
        limb && (self.limbs(end.id).count() > 1 || end.sticks_out(0.0)) && parts.all(shorter)
    }

    /// The body, when `back` is the first of several bones between that and where
    /// the arms start.
    fn hips_of(&self, back: &Object) -> Option<ObjectId> {
        let hips = self.object(back.parent?)?;
        let body = hips.parent.is_none() || self.is_body(hips);
        if back.shape != Shape::Bone || !body || self.limbs(hips.id).count() < 2 {
            return None;
        }
        let mut next = back;
        loop {
            let mut limbs = self.limbs(next.id);
            let only = limbs.next()?;
            if limbs.next().is_some() {
                return (next.id != back.id).then_some(hips.id);
            }
            next = only;
        }
    }

    /// What [`Edit::Reach`] pulls when it is told to pull `id`. The toes of a model take the foot along, its
    /// fingers the hand, and the bottom of its back the hips. The rest of the back
    /// bends.
    pub fn pulled(&self, id: ObjectId) -> ObjectId {
        if let Some(hips) = self.object(id).and_then(|back| self.hips_of(back)) {
            return hips;
        }
        let part = self.object(id).filter(|o| o.shape == Shape::Bone);
        let mut above = self.chain(part.and_then(Object::parent));
        above.find(|end| self.is_end(end)).map_or(id, Object::id)
    }

    fn reach(&mut self, id: ObjectId, from: Vec3, to: Vec3, frame: u32) -> Result<(), EditError> {
        self.check_frame(frame)?;
        check_place(from)?;
        check_place(to)?;
        self.find(id)?;
        let id = self.pulled(id);
        let body = self
            .object(id)
            .is_some_and(|o| o.parent.is_none() || self.is_body(o));
        let up = self.chain(Some(id)).skip(1).take(2);
        // What is planted, or holds on to it, doesn't turn with what it carries.
        let free = |o: &&Object| !o.is_planted() && self.held_by(o.id).is_none();
        let limb: Vec<ObjectId> = up
            .take_while(|o| !body && self.is_limb(o) && free(o))
            .map(|o| o.id)
            .collect();
        let at = frame as f32;
        let place = |id| self.placed(id, at).ok_or(EditError::NoObject);
        let part = place(id)?;
        if self.object(id).is_some_and(Object::is_planted) {
            let goes = part.joint + to - from;
            check_place(goes)?;
            self.find(id)?.position.set(frame, goes);
            // No further than the limb gets, or it would seem stuck on the way
            // back.
            let gets = self.placed(id, at).map_or(goes, |p| p.joint);
            self.find(id)?.position.set(frame, gets);
            return Ok(());
        }
        if let Some(end) = self.held_by(id) {
            let [lower, upper] = self.limb_of(end).ok_or(EditError::Limb)?;
            let [first, second, end] = [upper.id, lower.id, end.id].map(place);
            let (first, second, end) = (first?, second?, end?.joint);
            let limb = [first.joint, second.joint, end];
            let [a, b] = reach::bend(limb, end, to - first.joint);
            let turns = [
                (upper.id, a * first.cube.rotation),
                (lower.id, b * second.cube.rotation),
            ];
            return self.set_turns(turns, frame);
        }
        let turns = match limb[..] {
            [lower, upper] => {
                let [first, second] = [place(upper)?, place(lower)?];
                let level = self.object(id).is_some_and(|o| o.sticks_out(at));
                let (end, to) = if level {
                    (part.joint, part.joint + to - from)
                } else {
                    (from, to)
                };
                let joints = [first.joint, second.joint, end];
                let part_way = self
                    .object(lower)
                    .map(|o| o.way(joints, second.cube.rotation));
                let way = part_way.ok_or(EditError::NoObject)?;
                let [a, b] = reach::bend(joints, to, way);
                let mut turns = vec![
                    (upper, a * first.cube.rotation),
                    (lower, b * second.cube.rotation),
                ];
                turns.extend(level.then_some((id, part.cube.rotation)));
                turns
            }
            [upper] => {
                let first = place(upper)?;
                let joints = [first.joint, part.joint, from];
                let way = self.object(id).map(|o| o.way(joints, part.cube.rotation));
                let way = way.ok_or(EditError::NoObject)?;
                let [a, b] = reach::bend(joints, to, way);
                vec![
                    (upper, a * first.cube.rotation),
                    (id, b * part.cube.rotation),
                ]
            }
            _ if body => {
                let track = self.find_track(id, Property::Position, frame)?;
                let position = track.at(at) + part.base.inverse() * (to - from);
                check_place(position)?;
                track.set(frame, position);
                return Ok(());
            }
            _ => vec![(id, reach::swing(part.joint, from, to) * part.cube.rotation)],
        };
        self.set_turns(turns, frame)
    }

    fn set_fps(&mut self, fps: u32) -> Result<(), EditError> {
        check_fps(fps)?;
        let touches = self.strip_all(fps)?;
        let from = self.fps;
        let retime = |frame: u32| retime(frame, from, fps);
        let last_frame = retime(self.last_frame).max(1);
        check_length(last_frame)?;
        let retime = |track: &mut Track, merge: bool| {
            track.retime(retime);
            if merge {
                track.merge();
            }
            if track.keys().last().is_some_and(|key| key.frame > LONGEST) {
                return Err(EditError::Length);
            }
            if track.keys().windows(2).any(|k| k[0].frame == k[1].frame) {
                return Err(EditError::KeysMeet);
            }
            Ok(())
        };
        let mut objects = self.objects.clone();
        for object in &mut objects {
            for property in Property::ALL {
                // The keys of a clip can be a frame apart. A slower rate has no
                // use for them all.
                let bone = object.shape == Shape::Bone;
                retime(object.track_mut(property), bone)?;
            }
        }
        let mut camera = self.camera.clone();
        if let Some(camera) = &mut camera {
            for part in CameraPart::ALL {
                retime(camera.track_mut(part), false)?;
            }
        }
        for track in self.characters.iter_mut().flat_map(|c| &mut c.morphs) {
            retime(track, true)?;
        }
        self.objects = objects;
        self.camera = camera;
        self.last_frame = last_frame;
        self.fps = fps;
        self.bake_all(&touches)
    }

    fn check_frame(&self, frame: u32) -> Result<(), EditError> {
        let fits = frame <= self.last_frame;
        fits.then_some(()).ok_or(EditError::Frame)
    }

    fn find(&mut self, id: ObjectId) -> Result<&mut Object, EditError> {
        let object = self.objects.iter_mut().find(|o| o.id == id);
        object.ok_or(EditError::NoObject)
    }

    fn find_track(
        &mut self,
        id: ObjectId,
        property: Property,
        frame: u32,
    ) -> Result<&mut Track, EditError> {
        let last = self.last_frame;
        let object = self.find(id)?;
        if frame > last {
            return Err(EditError::Frame);
        }
        Ok(object.track_mut(property))
    }
}

/// The nearest frame at another rate. No frame is large enough to overflow.
fn retime(frame: u32, from: u32, to: u32) -> u32 {
    let [frame, from, to] = [frame, from, to].map(u64::from);
    ((frame * to * 2 + from) / (from * 2)) as u32
}

/// What the numbers of `object` count from.
fn base(object: &Object, places: &Places) -> Place {
    let on = object.parent.filter(|_| !object.is_planted());
    on.map_or(Place::SCENE, |on| places[&on])
}

/// Whether the camera, or what it looks at, can be at `place`.
fn check_place(place: Vec3) -> Result<(), EditError> {
    let fits = Property::Position.allows(place);
    fits.then_some(())
        .ok_or(EditError::Value(Property::Position))
}

fn check_name(name: &str) -> Result<(), EditError> {
    let fits = !name.trim().is_empty() && name.chars().count() <= 100;
    fits.then_some(()).ok_or(EditError::Name)
}

fn check_sound(track: &SoundTrack) -> Result<(), EditError> {
    check_name(&track.name)?;
    track.check().map_err(|misfit| match misfit {
        Misfit::Volume => EditError::Volume,
        Misfit::Place => EditError::Cue,
    })
}

fn check_length(last_frame: u32) -> Result<(), EditError> {
    let fits = (1..=LONGEST).contains(&last_frame);
    fits.then_some(()).ok_or(EditError::Length)
}

fn check_fps(fps: u32) -> Result<(), EditError> {
    (1..=240).contains(&fps).then_some(()).ok_or(EditError::Fps)
}

fn check_size(size: [u32; 2]) -> Result<(), EditError> {
    // Video stores colour for each two by two pixels.
    let fits = size.iter().all(|s| SIDES.contains(s) && s % 2 == 0);
    fits.then_some(()).ok_or(EditError::Size)
}

fn check_light(light: &Light) -> Result<(), EditError> {
    let strength = |v: f32| (0.0..=100.0).contains(&v);
    let fits = light.toward.is_finite()
        && light.toward.try_normalize().is_some()
        && strength(light.intensity)
        && strength(light.ambient)
        && (0.0..=1.0).contains(&light.softness);
    fits.then_some(()).ok_or(EditError::Light)?;
    check_color(light.color)
}

fn check_color(color: Color) -> Result<(), EditError> {
    let channels = [color.r, color.g, color.b, color.a];
    let fits = channels.iter().all(|c| (0.0..=1.0).contains(c));
    fits.then_some(()).ok_or(EditError::Color)
}

fn check_local_lights(lights: &[LocalLight]) -> Result<(), EditError> {
    for light in lights {
        let ok = light.position.is_finite()
            && light.intensity.is_finite()
            && (0.0..=10_000.0).contains(&light.intensity)
            && light.range.is_finite()
            && (0.0..=10_000.0).contains(&light.range);
        ok.then_some(()).ok_or(EditError::Light)?;
        check_color(light.color)?;
        match light.kind {
            crate::scene::LocalLightKind::Point => {}
            crate::scene::LocalLightKind::Spot {
                direction,
                inner_cone,
                outer_cone,
            } => {
                let spot_ok = direction.is_finite()
                    && inner_cone.is_finite()
                    && outer_cone.is_finite()
                    && inner_cone >= 0.0
                    && outer_cone >= 0.0;
                spot_ok.then_some(()).ok_or(EditError::Light)?;
            }
            crate::scene::LocalLightKind::Area {
                right,
                up,
                width,
                height,
            } => {
                let area_ok = right.is_finite()
                    && up.is_finite()
                    && width.is_finite()
                    && height.is_finite()
                    && width >= 0.0
                    && height >= 0.0;
                area_ok.then_some(()).ok_or(EditError::Light)?;
            }
        }
    }
    Ok(())
}

fn check_fog(fog: &Fog) -> Result<(), EditError> {
    let ok = fog.density.is_finite()
        && fog.density >= 0.0
        && fog.height_falloff.is_finite()
        && fog.height_falloff >= 0.0
        && fog.base_height.is_finite()
        && fog.inscattering.is_finite()
        && fog.inscattering >= 0.0
        && fog.shafts.is_finite()
        && fog.shafts >= 0.0;
    ok.then_some(()).ok_or(EditError::Fog)?;
    if let Some(c) = fog.color {
        check_color(c)?;
    }
    Ok(())
}

fn check_terrain(terrain: &Terrain) -> Result<(), EditError> {
    let ok = terrain.size.is_finite()
        && terrain.size > 0.0
        && terrain.height_scale.is_finite()
        && terrain.frequency.is_finite()
        && terrain.frequency >= 0.0
        && terrain.snow_height.is_finite()
        && terrain.rock_slope.is_finite()
        && terrain
            .heights
            .as_ref()
            .is_none_or(|h| h.iter().all(|v| v.is_finite()));
    ok.then_some(()).ok_or(EditError::Terrain)?;
    check_color(terrain.grass_color)?;
    check_color(terrain.rock_color)?;
    check_color(terrain.snow_color)?;
    if let Some(f) = &terrain.foliage {
        let f_ok = f.density.is_finite()
            && f.density >= 0.0
            && f.blade_height.is_finite()
            && f.blade_height >= 0.0
            && f.wind_strength.is_finite()
            && f.wind_time.is_finite();
        f_ok.then_some(()).ok_or(EditError::Terrain)?;
        check_color(f.color_base)?;
        check_color(f.color_tip)?;
    }
    Ok(())
}

fn check_ssr(strength: f32) -> Result<(), EditError> {
    let ok = strength.is_finite() && (0.0..=1.0).contains(&strength);
    ok.then_some(()).ok_or(EditError::Look)
}

fn check_post(post: &PostProcess) -> Result<(), EditError> {
    let scalars = [
        post.dof_focus_distance,
        post.dof_aperture,
        post.dof_max_blur,
        post.motion_blur,
        post.vignette,
        post.chromatic_aberration,
        post.film_grain,
        post.contrast,
        post.saturation,
        post.temperature,
        post.tint,
        post.grain_time,
    ];
    let ok = scalars.into_iter().all(f32::is_finite)
        && post.lift.into_iter().all(f32::is_finite)
        && post.gamma.into_iter().all(|v| v.is_finite() && v > 0.0)
        && post.gain.into_iter().all(|v| v.is_finite() && v >= 0.0)
        && post.dof_focus_distance > 0.0
        && post.dof_aperture >= 0.0
        && post.dof_max_blur >= 0.0
        && post.motion_blur >= 0.0
        && post.vignette >= 0.0
        && post.chromatic_aberration >= 0.0
        && post.film_grain >= 0.0
        && post.contrast > 0.0
        && post.saturation >= 0.0;
    ok.then_some(()).ok_or(EditError::Look)
}

/// Colours as `[red, green, blue, alpha]`.
pub(crate) mod color {
    use rndr_core::Color;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(color: &Color, to: S) -> Result<S::Ok, S::Error> {
        [color.r, color.g, color.b, color.a].serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Color, D::Error> {
        let [r, g, b, a] = <[f32; 4]>::deserialize(from)?;
        Ok(Color { r, g, b, a })
    }
}

/// Optional colours as `Option<[red, green, blue, alpha]>`.
pub(crate) mod opt_color {
    use rndr_core::Color;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(color: &Option<Color>, to: S) -> Result<S::Ok, S::Error> {
        color.map(|c| [c.r, c.g, c.b, c.a]).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Color>, D::Error> {
        let raw = Option::<[f32; 4]>::deserialize(from)?;
        Ok(raw.map(|[r, g, b, a]| Color { r, g, b, a }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_schedule_agrees_with_tree_on_moves_reordering_and_constraints() {
        let mut doc = Document::default();
        for i in 0..12 {
            let mut part = Object::cube("piece", Color::WHITE).at(Vec3::new(i as f32, 1., 0.5));
            part.rotation = Track::new(Vec3::new(18., i as f32 * 3., 32.));
            part.joint = Vec3::Y * 0.2;
            part.id = ObjectId(i + 1);
            part.parent = (i > 0).then_some(ObjectId(i));
            doc.objects.push(part);
        }
        let check = |doc: &Document| {
            let places = doc.places(0.);
            for obj in &doc.objects {
                let a = doc.placed(obj.id, 0.).unwrap();
                let b = doc.place(obj, 0., &places);
                assert_eq!(
                    (a.joint, a.base, a.cube.model()),
                    (b.joint, b.base, b.cube.model())
                );
            }
        };
        check(&doc);
        assert!(doc.branch(&doc.objects[11], 0.).is_none());
        let old = doc.placed(ObjectId(4), 0.).unwrap().joint;
        doc.objects[0].position.map(|p| p + Vec3::X);
        assert_ne!(doc.placed(ObjectId(4), 0.).unwrap().joint, old);
        let expected = doc.scene(0., OrbitCamera::default());
        doc.objects.reverse();
        check(&doc);
        let reversed = doc.scene(0., OrbitCamera::default());
        for (a, b) in expected.cubes.iter().zip(reversed.cubes.iter().rev()) {
            assert_eq!(a.model(), b.model());
        }
        doc.objects[0].planted = Some(Vec3::Y);
        assert!(doc.branch(&doc.objects[11], 0.).is_none());
        check(&doc);
    }

    fn ink(points: Vec<[f32; 2]>) -> Ink {
        Ink {
            points,
            color: Color::WHITE,
            width: 9.0,
        }
    }

    #[test]
    fn shapes_are_kept_in_a_file_and_a_cube_is_written_as_before() {
        let mut document = Document::default();
        for shape in Shape::ALL {
            let object = Object::new(shape, "Thing", Color::WHITE);
            document.apply(Edit::Add(Box::new(object))).unwrap();
            let id = document.objects.last().unwrap().id;
            let stroke = ink(vec![[10.0, 200.0], [-30.0, 210.0]]);
            document.apply(Edit::Draw(id, Face::Front, stroke)).unwrap();
        }
        let text = document.to_json();
        assert_eq!(text.matches("\"shape\"").count(), 3, "{text}");
        assert!(text.contains("\"shape\": \"cylinder\""), "{text}");
        let read = Document::from_json(&text).unwrap();
        assert_eq!(read, document);
        // Shown the same too, on both sides of where a drawing meets itself.
        for (read, was) in read.objects.iter().zip(&document.objects) {
            let [read, was] = [read, was].map(|o| &o.drawings[&Face::Front]);
            assert_eq!(read.paper, was.paper);
            assert_eq!(read.recorded.commands.len(), was.recorded.commands.len());
        }
        assert!(Document::from_json(&text.replace("cylinder", "torus")).is_err());
    }

    #[test]
    fn a_file_from_before_shapes_opens_with_cubes() {
        let old = r#"{
            "version": 1, "fps": 30, "last_frame": 120, "size": [1920, 1080],
            "light": {
                "toward": [-0.6, 0.9, 0.6], "color": [1.0, 1.0, 1.0, 1.0],
                "intensity": 0.8, "ambient": 0.25, "softness": 0.02
            },
            "objects": [{
                "id": 1, "name": "Cube", "color": [1.0, 0.5, 0.0, 1.0],
                "position": {"value": [0.0, 0.5, 0.0]},
                "rotation": {"value": [0.0, 0.0, 0.0]},
                "scale": {"value": [1.0, 1.0, 1.0]},
                "drawings": {"top": [{
                    "points": [[10.0, 20.0]], "color": [0.0, 0.0, 0.0, 1.0], "width": 9.0
                }]}
            }],
            "next_id": 2
        }"#;
        let document = Document::from_json(old).unwrap();
        assert_eq!(document.objects[0].shape, Shape::Cube);
        let value = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        assert_eq!(value(&document.to_json()), value(old), "written as it was");
    }

    #[test]
    fn a_stroke_carries_on_round_a_shape() {
        let ball = Object::new(Shape::Sphere, "Ball", Color::WHITE);
        let start = ball.pen(Face::Front, [0.98, 0.5], None);
        assert_eq!(start, [784.0, 200.0]);
        let over = ball.pen(Face::Front, [0.03, 0.5], Some(start));
        assert!((over[0] - 824.0).abs() < 1e-3, "{over:?}");
        let back = ball.pen(Face::Front, [0.99, 0.5], Some(over));
        assert!((back[0] - 792.0).abs() < 1e-3, "{back:?}");
        let turns = |points| turns(&ink(points), ball.paper(Face::Front)).collect::<Vec<_>>();
        assert_eq!(turns(vec![start, over]), [0.0, -800.0]);
        assert_eq!(turns(vec![[400.0, 0.0]]), [0.0]);
        assert_eq!(turns(vec![[2.0, 0.0]]), [800.0, 0.0], "its edge shows");

        let cube = Object::cube("Cube", Color::WHITE);
        let far = cube.pen(Face::Front, [0.03, 0.5], Some([390.0, 200.0]));
        assert_eq!(far, [12.0, 200.0]);
    }

    #[test]
    fn fog_terrain_ssr_and_lights_persist_in_document_and_scene() {
        let mut doc = Document::default();
        let fog = Fog {
            density: 0.05,
            color: Some(Color::rgb(0.8, 0.85, 0.9)),
            ..Fog::default()
        };
        let terrain = Terrain::studio_default();
        let lights = vec![LocalLight::point(
            Vec3::new(1.0, 2.0, 3.0),
            Color::WHITE,
            8.0,
            12.0,
        )];
        doc.apply(Edit::SetFog(Some(fog))).unwrap();
        doc.apply(Edit::SetTerrain(Some(terrain.clone()))).unwrap();
        doc.apply(Edit::SetSsr(0.7)).unwrap();
        doc.apply(Edit::SetLights(lights.clone())).unwrap();
        doc.apply(Edit::SetPost(PostProcess::cinematic())).unwrap();

        let json = doc.to_json();
        let reloaded = Document::from_json(&json).unwrap();
        assert_eq!(reloaded.fog(), Some(fog));
        assert_eq!(reloaded.terrain(), Some(&terrain));
        assert!((reloaded.ssr_strength() - 0.7).abs() < 1e-6);
        assert_eq!(reloaded.lights(), lights.as_slice());
        assert_eq!(reloaded.post(), PostProcess::cinematic());

        let scene = reloaded.scene(0.0, OrbitCamera::default());
        assert_eq!(scene.fog, Some(fog));
        assert_eq!(scene.terrain, Some(terrain));
        assert!((scene.ssr_strength - 0.7).abs() < 1e-6);
        assert_eq!(scene.lights, lights);
        assert_eq!(scene.post, PostProcess::cinematic());
    }

    #[test]
    fn material_preset_persists_in_document_json_and_scene() {
        let mut doc = Document::default();
        doc.apply(Edit::Add(Box::new(Object::cube("Wall", Color::WHITE))))
            .unwrap();
        let cube_id = doc.objects[0].id;
        assert_eq!(doc.objects[0].material, MaterialPreset::None);

        // `None` omits the `material` field in JSON and leaves `surface_paint` empty.
        let bare_json = doc.to_json();
        assert!(!bare_json.contains("\"material\""), "{bare_json}");
        let bare_scene = doc.scene(0.0, OrbitCamera::default());
        assert!(bare_scene.cubes[0].surface_paint.is_empty());

        // Setting a preset persists through JSON round-trip and populates all 6 cube faces
        // using the shared cached procedural PBR surface.
        doc.apply(Edit::SetMaterial(cube_id, MaterialPreset::WoodPlanks))
            .unwrap();
        let painted_json = doc.to_json();
        assert!(painted_json.contains("\"material\""), "{painted_json}");
        let reloaded = Document::from_json(&painted_json).unwrap();
        assert_eq!(reloaded.objects[0].material, MaterialPreset::WoodPlanks);

        let expected = MaterialPreset::WoodPlanks.surface().unwrap();
        let scene = reloaded.scene(0.0, OrbitCamera::default());
        assert_eq!(scene.cubes[0].surface_paint.len(), Face::ALL.len());
        for face in Face::ALL {
            let surface = scene.cubes[0]
                .surface_paint
                .get(&face)
                .expect("every face should receive cached procedural surface");
            assert!(Arc::ptr_eq(surface, &expected));
        }

        // Bones never populate `surface_paint` in `Document::scene`.
        let bone = Object::new(Shape::Bone, "RootBone", Color::WHITE);
        doc.apply(Edit::Add(Box::new(bone))).unwrap();
        let bone_id = doc.objects[1].id;
        doc.apply(Edit::SetMaterial(bone_id, MaterialPreset::BrickWall))
            .unwrap();
        let bone_scene = doc.scene(0.0, OrbitCamera::default());
        assert!(bone_scene.cubes[1].surface_paint.is_empty());

        // Clearing back to `None` omits `"material"` again and empties `surface_paint`.
        doc.apply(Edit::SetMaterial(cube_id, MaterialPreset::None))
            .unwrap();
        doc.apply(Edit::SetMaterial(bone_id, MaterialPreset::None))
            .unwrap();
        let cleared_json = doc.to_json();
        assert!(!cleared_json.contains("\"material\""), "{cleared_json}");
        let cleared_scene = doc.scene(0.0, OrbitCamera::default());
        assert!(cleared_scene.cubes[0].surface_paint.is_empty());

        // Unknown object id returns NoObject.
        let missing = Edit::SetMaterial(ObjectId(999), MaterialPreset::BrickWall);
        assert_eq!(doc.apply(missing), Err(EditError::NoObject));
    }

    #[test]
    fn a_scene_keeps_its_hud_as_part_of_its_file() {
        let mut project = crate::Project::default();
        assert!(!project.document().to_json().contains("hud"));
        let hud: Arc<str> = r#"{"parts":[{"at":"top","part":"count"}]}"#.into();
        project.edit(Edit::SetHud(Some(Arc::clone(&hud)))).unwrap();
        let text = project.document().to_json();
        // It can be read there, and isn't a text in a text.
        assert!(text.contains(r#""part": "count""#), "{text}");
        let again = Document::from_json(&text).unwrap();
        assert_eq!(again.hud(), Some(&hud));
        assert_eq!(&again, project.document());

        for wrong in ["[1]", "{", ""] {
            let refused = project.edit(Edit::SetHud(Some(wrong.into())));
            assert_eq!(refused, Err(EditError::Hud), "{wrong}");
        }
        assert!(
            Document::from_json(&text.replace("\"hud\": {", "\"hud\": 3, \"was\": {")).is_err()
        );
        project.edit(Edit::SetHud(None)).unwrap();
        assert_eq!(project.document().hud(), None);
        project.undo();
        assert_eq!(project.document().hud(), Some(&hud));
    }
}
