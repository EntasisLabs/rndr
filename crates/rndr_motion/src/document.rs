//! What a project holds, and every way to change it.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{EulerRot, Quat, Vec3};
use rndr_core::Color;
use rndr_paint::{Canvas, Cap, Join, Path, Scene, Stroke};
use serde::{Deserialize, Serialize};

use crate::scene::{Cube, Face, FaceCanvas, Floor, Light, OrbitCamera, Scene3d};
use crate::track::{Ease, Track, TrackEdit};

/// Width and height of a face's drawing, in its own units.
pub const DRAWING_SIZE: f32 = 400.0;

const VERSION: u32 = 1;
const FARTHEST: f32 = 10_000.0;
const SMALLEST: f32 = 0.001;
const LONGEST: u32 = 100_000;
const SIDES: std::ops::RangeInclusive<u32> = 16..=4096;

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
    /// What films the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    camera: Option<Camera>,
    objects: Vec<Object>,
    /// Ids are never used twice, so an old one can't name a new object.
    next_id: u64,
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
            camera: None,
            objects: Vec::new(),
            next_id: 1,
        }
    }
}

/// Names an [`Object`] for as long as its document exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub u64);

/// A cube with a name, a place in time, and drawings on its faces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    id: ObjectId,
    /// What people call it.
    pub name: String,
    /// Colour of the bare surface.
    #[serde(with = "color")]
    pub color: Color,
    /// Its centre.
    pub position: Track,
    /// Degrees about X, then Y, then Z. A whole turn is 360, not 0.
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
        Self {
            id: ObjectId(0),
            name: name.into(),
            color,
            position: Track::new(Vec3::Y * 0.5),
            rotation: Track::new(Vec3::ZERO),
            scale: Track::new(Vec3::ONE),
            drawings: BTreeMap::new(),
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

    /// The cube it is at `frame`.
    pub fn cube_at(&self, frame: f32) -> Cube {
        Cube {
            position: self.position.at(frame),
            rotation: quat(self.rotation.at(frame)),
            scale: self.scale.at(frame),
            color: self.color,
            canvases: self
                .drawings
                .iter()
                .map(|(face, drawing)| (*face, drawing.canvas()))
                .collect(),
        }
    }

    fn check(&self) -> Result<(), EditError> {
        for property in Property::ALL {
            if !self.track(property).check(LONGEST, |v| property.allows(v)) {
                return Err(EditError::Value(property));
            }
        }
        check_name(&self.name)?;
        check_color(self.color)?;
        let mut inks = self.drawings.values().flat_map(Drawing::inks);
        inks.try_for_each(Ink::check)
    }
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

/// Strokes on a face, [`DRAWING_SIZE`] units square.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(from = "Vec<Ink>", into = "Vec<Ink>")]
pub struct Drawing {
    inks: Arc<Vec<Ink>>,
    /// Recorded once for each change, so an unchanged drawing isn't repainted.
    recorded: Arc<Scene>,
}

impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        self.inks == other.inks
    }
}

impl From<Vec<Ink>> for Drawing {
    fn from(inks: Vec<Ink>) -> Self {
        let mut canvas = Canvas::new();
        for ink in &inks {
            let Some(first) = ink.points.first() else {
                continue;
            };
            let mut path = Path::builder();
            path.move_to(*first);
            // A tap is a dot, and a path of one point draws nothing.
            path.line_to([first[0] + 0.01, first[1]]);
            for point in &ink.points[1..] {
                path.line_to(*point);
            }
            let stroke = Stroke::solid(ink.width)
                .with_cap(Cap::Round)
                .with_join(Join::Round);
            canvas.stroke(path.build(), ink.color, stroke);
        }
        Self {
            inks: Arc::new(inks),
            recorded: Arc::new(canvas.into_scene()),
        }
    }
}

impl From<Drawing> for Vec<Ink> {
    fn from(drawing: Drawing) -> Self {
        Arc::unwrap_or_clone(drawing.inks)
    }
}

impl Drawing {
    /// The strokes, oldest first.
    pub fn inks(&self) -> &[Ink] {
        &self.inks
    }

    fn canvas(&self) -> FaceCanvas {
        FaceCanvas {
            scene: Arc::clone(&self.recorded),
            size: [DRAWING_SIZE; 2],
            scale: 2.0,
        }
    }
}

/// One change to a [`Document`].
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Put an object at the end. It gets a new id.
    Add(Object),
    /// Take an object out.
    Remove(ObjectId),
    /// Change its name.
    Rename(ObjectId, String),
    /// Change its colour.
    Recolor(ObjectId, Color),
    /// Change a property. If it has keys, this changes or makes the one on
    /// `frame`.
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
    /// Put a key on `frame` with the value the property has there.
    AddKey(ObjectId, Property, u32),
    /// [`Self::AddKey`] for every property.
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
    /// Take the drawing off a face.
    Erase(ObjectId, Face),
    /// Take every drawing off an object.
    EraseAll(ObjectId),
    /// Change the light.
    SetLight(Light),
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
}

/// Why a change was refused. The document is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// No object has that id.
    NoObject,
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
    /// There would be too few or too many frames.
    Length,
    /// The frame rate is out of range.
    Fps,
    /// At that frame rate two keys of a property would be on one frame.
    KeysMeet,
    /// The video would be too small or too large, or a side is odd.
    Size,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoObject => "That object is gone",
            Self::NoCamera => "There is no camera",
            Self::NoKey => "There is no key on that frame",
            Self::Frame => "That frame is after the end",
            Self::Value(Property::Scale) => "Scale must be above 0 and at most 10000",
            Self::Value(_) => "That number is too large",
            Self::Name => "A name needs 1 to 100 characters",
            Self::Color => "That colour is out of range",
            Self::Ink => "That stroke can't be drawn",
            Self::Light => "Strength and fill go from 0 to 100, softness from 0 to 1",
            Self::Length => "The length goes from 1 to 100000 frames",
            Self::Fps => "The frame rate is a whole number from 1 to 240",
            Self::KeysMeet => "Some keys are too close together for that frame rate",
            Self::Size => "Width and height are even numbers from 16 to 4096",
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

    /// What films the video, if there is one.
    pub fn camera(&self) -> Option<&Camera> {
        self.camera.as_ref()
    }

    /// Every object, oldest first.
    pub fn objects(&self) -> &[Object] {
        &self.objects
    }

    /// The object called `id`.
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// The scene at `frame`, seen from `camera`. Its cubes are in the order of
    /// [`Self::objects`].
    pub fn scene(&self, frame: f32, camera: OrbitCamera) -> Scene3d {
        Scene3d {
            camera,
            light: self.light,
            cubes: self.objects.iter().map(|o| o.cube_at(frame)).collect(),
            floor: Floor::Grid,
        }
    }

    /// As text, for a file.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a checked document has only finite numbers")
    }

    /// Read [`Self::to_json`]. What it says is checked as edits are.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let document: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if document.version != VERSION {
            return Err(format!("version {} is not supported", document.version));
        }
        check_fps(document.fps)
            .and_then(|()| check_length(document.last_frame))
            .and_then(|()| check_size(document.size))
            .and_then(|()| check_light(&document.light))
            .map_err(|e| e.to_string())?;
        for part in CameraPart::ALL {
            let track = document.camera.as_ref().map(|c| c.track(part));
            // Its numbers can be what an object's position can.
            if !track.is_none_or(|t| t.check(LONGEST, |v| Property::Position.allows(v))) {
                return Err("the camera has a number or a key that can't be used".into());
            }
        }
        if document.next_id > u64::MAX / 2 {
            return Err("it has run out of object ids".into());
        }
        let mut seen = std::collections::HashSet::new();
        for object in &document.objects {
            if object.id.0 == 0 || object.id.0 >= document.next_id || !seen.insert(object.id) {
                return Err(format!("object id {} can't be used", object.id.0));
            }
            object
                .check()
                .map_err(|e| format!("{}: {e}", object.name))?;
        }
        Ok(document)
    }

    /// The id the next [`Edit::Add`] gives.
    pub(crate) fn next_id(&self) -> ObjectId {
        ObjectId(self.next_id)
    }

    /// Everything is checked before anything changes.
    pub(crate) fn apply(&mut self, edit: Edit) -> Result<(), EditError> {
        match edit {
            Edit::Add(object) => {
                object.check()?;
                let id = self.next_id();
                self.next_id += 1;
                self.objects.push(Object { id, ..object });
            }
            Edit::Remove(id) => {
                self.find(id)?;
                self.objects.retain(|o| o.id != id);
            }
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
            Edit::Set {
                id,
                property,
                frame,
                value,
            } => {
                let track = self.find_track(id, property, frame)?;
                if !property.allows(value) {
                    return Err(EditError::Value(property));
                }
                track.set(frame, value);
            }
            Edit::AddKey(id, property, frame) => {
                let track = self.find_track(id, property, frame)?;
                track.set_key(frame, track.at(frame as f32));
            }
            Edit::AddKeys(id, frame) => {
                for property in Property::ALL {
                    let track = self.find_track(id, property, frame)?;
                    track.set_key(frame, track.at(frame as f32));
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
                ink.check()?;
                let drawing = object.drawings.entry(face).or_default();
                let mut inks = Vec::from(std::mem::take(drawing));
                inks.push(ink);
                *drawing = inks.into();
            }
            Edit::Erase(id, face) => {
                self.find(id)?.drawings.remove(&face);
            }
            Edit::SetLight(light) => {
                check_light(&light)?;
                self.light = light;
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
        }
        Ok(())
    }

    fn set_fps(&mut self, fps: u32) -> Result<(), EditError> {
        check_fps(fps)?;
        let (from, to) = (u64::from(self.fps), u64::from(fps));
        // To the nearest frame. No frame is large enough to overflow.
        let retime = |frame: u32| ((u64::from(frame) * to * 2 + from) / (from * 2)) as u32;
        let last_frame = retime(self.last_frame).max(1);
        check_length(last_frame)?;
        let retime = |track: &mut Track| {
            track.retime(retime);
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
                retime(object.track_mut(property))?;
            }
        }
        let mut camera = self.camera.clone();
        if let Some(camera) = &mut camera {
            for part in CameraPart::ALL {
                retime(camera.track_mut(part))?;
            }
        }
        self.objects = objects;
        self.camera = camera;
        self.last_frame = last_frame;
        self.fps = fps;
        Ok(())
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
