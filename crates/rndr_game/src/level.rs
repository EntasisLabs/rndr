use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rndr_core::Color;
use rndr_motion::glam::{EulerRot, Quat, Vec3};
use rndr_motion::{
    Document, Edit, Light, LocalLight, Look, Model, Moment, Motions, Object, ObjectId, Project,
    Role, Shift, SkyKind, Sound, SoundTrack, Track,
};
use rndr_motion_ui::{figure, Piece, Player, Stage};

/// A level to build in code, with someone to play as.
///
/// Places are `[x, y, z]` with Y up, on a floor at 0. What is put there stands on that
/// place. The hero looks along +Z, and so the camera does too.
///
/// It is made of the same objects as a scene in the editor. [`Self::save`] writes a file
/// that the editor opens, and [`Self::project`] reaches everything that has no method
/// here.
///
/// # Panics
///
/// What adds or moves something panics when a number isn't finite or is far too large,
/// or the level is full. What reads a file returns why it can't instead.
pub struct Level {
    project: Project,
    hero: ObjectId,
    /// Where they start.
    start: Vec3,
    /// How many are played.
    heroes: usize,
    /// Those that are only there to spawn others like them.
    held: Vec<ObjectId>,
    /// The models of files that were read before.
    models: HashMap<PathBuf, Arc<Model>>,
    /// The same for animations.
    motions: HashMap<PathBuf, Arc<Motions>>,
    /// How many times as large something was made. What is in its hands has to fit.
    grown: HashMap<ObjectId, f32>,
}

/// Which hand something is in. See [`Level::give`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    /// The one that punches with most animations.
    Right,
    /// The one for a shield.
    Left,
}

impl Hand {
    /// How likely it is that a bone called this is what holds things. `None` when it
    /// isn't this hand.
    fn fits(self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        let [side, letter] = match self {
            Self::Right => ["right", "r"],
            Self::Left => ["left", "l"],
        };
        let mut words = name.split(|c: char| !c.is_alphanumeric());
        if !name.contains(side) && !words.any(|word| word == letter) {
            return None;
        }
        // Some have a bone just for that. The hand comes before its fingers.
        let kinds = ["handslot", "hand_slot", "weapon", "hand", "wrist"];
        let kind = kinds.iter().position(|kind| name.contains(kind))?;
        Some(kind * 100 + name.len())
    }
}

/// What the heroes wear who are made of simple shapes.
const SHIRTS: [Color; 4] = [
    Color::rgb(0.36, 0.55, 0.94), // design-lint: The colour of a thing in the scene.
    Color::rgb(0.96, 0.62, 0.26), // design-lint: The colour of a thing in the scene.
    Color::rgb(0.38, 0.78, 0.45), // design-lint: The colour of a thing in the scene.
    Color::rgb(0.72, 0.47, 0.9),  // design-lint: The colour of a thing in the scene.
];

impl Default for Level {
    fn default() -> Self {
        Self::new()
    }
}

impl Level {
    /// An empty level, with a hero made of simple shapes, who walks without animations.
    pub fn new() -> Self {
        let mut project = Project::new(Document::default());
        let mut parts = figure("Hero", SHIRTS[0]);
        parts[0].0.role = Role::Hero;
        let hero = done(project.add_group(parts));
        Self::with(project, hero)
    }

    fn with(project: Project, hero: ObjectId) -> Self {
        Self {
            project,
            hero,
            start: Vec3::ZERO,
            heroes: 1,
            held: Vec::new(),
            models: HashMap::new(),
            motions: HashMap::new(),
            grown: HashMap::new(),
        }
    }

    /// An empty level, whose hero is the character in a `.glb`, `.gltf` or `.fbx` file.
    /// Pictures and `.bin` files that it names are looked for next to it. They walk by the
    /// animations in it, and those from [`Self::learn`]. Pieces fit their size.
    pub fn with_hero(file: impl AsRef<Path>) -> Result<Self, String> {
        let mut project = Project::new(Document::default());
        let file = file.as_ref();
        let model = Arc::new(named(file, Model::open(file))?);
        let hero = project.add_model(Arc::clone(&model), "Hero", Vec3::ZERO);
        let hero = hero.map_err(|e| e.to_string())?;
        let mut level = Self::with(project, hero);
        level.role(hero, Role::Hero);
        level.models.insert(file.into(), model);
        Ok(level)
    }

    /// The hero.
    pub fn hero(&self) -> ObjectId {
        self.hero
    }

    /// Have someone else to play as, for the next player, made of simple shapes in
    /// another colour. They start there.
    pub fn add_hero(&mut self, place: impl Into<Vec3>) -> ObjectId {
        self.heroes += 1;
        let shirt = SHIRTS[(self.heroes - 1) % SHIRTS.len()];
        let mut parts = figure(format!("Hero {}", self.heroes), shirt);
        parts[0].0.role = Role::Hero;
        self.add_parts(parts, place.into(), 0.0)
    }

    /// The same, as the character in a file.
    pub fn add_hero_from(
        &mut self,
        file: impl AsRef<Path>,
        place: impl Into<Vec3>,
    ) -> Result<ObjectId, String> {
        let name = format!("Hero {}", self.heroes + 1);
        let id = self.add_model(file.as_ref(), name, place.into(), Role::Hero)?;
        self.heroes += 1;
        Ok(id)
    }

    /// Have the hero start there.
    pub fn start_at(&mut self, place: impl Into<Vec3>) {
        let place = place.into();
        self.shift(vec![self.hero], place - self.start, 0.0);
        self.start = place;
    }

    /// Give a character that came from a file the animations in another one. Those called
    /// idle, walk, run, jump and punch are for going around, and kick, spin, block, hurt
    /// or any word of an [`Attack`](rndr_motion::Attack) for fighting.
    pub fn learn(&mut self, who: ObjectId, file: impl AsRef<Path>) -> Result<(), String> {
        let file = file.as_ref();
        let motions = match self.motions.get(file) {
            Some(motions) => Arc::clone(motions),
            None => Arc::new(named(file, Motions::open(file))?),
        };
        self.motions.insert(file.into(), Arc::clone(&motions));
        let (id, name) = (who, name_of(file));
        let borrow = Edit::Borrow { id, name, motions };
        self.project.edit(borrow).map_err(|e| e.to_string())
    }

    /// Put a piece there, and return its first object.
    pub fn put(&mut self, piece: Piece, place: impl Into<Vec3>) -> ObjectId {
        self.put_turned(piece, place, 0.0)
    }

    /// [`Self::put`] it there, turned by so many `degrees` from +Z toward +X.
    pub fn put_turned(&mut self, piece: Piece, place: impl Into<Vec3>, degrees: f32) -> ObjectId {
        let parts = piece.objects(self.document());
        self.add_parts(parts, place.into(), degrees)
    }

    /// Put an object there, which can be anything. Its [`Role`] says what it is in the
    /// game. The place is for its middle.
    pub fn add(&mut self, object: Object, place: impl Into<Vec3>) -> ObjectId {
        done(self.project.add(object.at(place.into())))
    }

    /// Put an enemy there, who is made of simple shapes and goes after the hero.
    pub fn enemy(&mut self, place: impl Into<Vec3>) -> ObjectId {
        let mut parts = figure("Enemy", Color::rgb(0.85, 0.3, 0.26)); // design-lint: The colour of a thing in the scene.
        parts[0].0.role = Role::Enemy;
        self.add_parts(parts, place.into(), 0.0)
    }

    /// Put a thing from a file there, such as a tree, a wall or a crate. It is in the way
    /// like a box around it, unless [`Self::role`] says otherwise. One file can be put in
    /// many places, and is only read once.
    pub fn prop(
        &mut self,
        file: impl AsRef<Path>,
        place: impl Into<Vec3>,
    ) -> Result<ObjectId, String> {
        let file = file.as_ref();
        self.add_model(file, name_of(file), place.into(), Role::Solid)
    }

    /// Put a wall there that can't be seen, of this width, height and depth. The place is
    /// for the middle of its underside.
    pub fn invisible(&mut self, place: impl Into<Vec3>, size: impl Into<Vec3>) -> ObjectId {
        let (place, size) = (place.into(), size.into());
        let mut wall = Object::cube("Invisible", Color::WHITE);
        wall.scale = Track::new(size);
        wall.look = Some(Look {
            opacity: 0.0,
            ..Look::default()
        });
        self.add(wall, place + Vec3::Y * size.y * 0.5)
    }

    /// Say what something is in the game.
    pub fn role(&mut self, id: ObjectId, role: Role) {
        done(self.project.edit(Edit::SetRole(id, role)));
    }

    /// Make something so many units `tall`, with its width and depth. It stays standing
    /// where it is.
    pub fn resize(&mut self, id: ObjectId, tall: f32) {
        let [low, high] = self.around(id);
        let grow = tall / (high.y - low.y).max(1e-4);
        self.change(id, |shift| Shift { grow, ..shift });
        *self.grown.entry(id).or_insert(1.0) *= grow;
    }

    /// Put a thing from a file into someone's hand, such as a sword. It goes along with
    /// the hand from then on, also when they are [spawned](rndr_motion::Play::spawn). It
    /// is only seen: how far they hit is in the
    /// [`reach`](rndr_motion::Attack::reach) of an attack.
    ///
    /// In the file, the grip is where the axes meet and the blade goes up along +Y, as in
    /// most packs of weapons. [`Self::adjust`] helps when it isn't.
    pub fn give(
        &mut self,
        who: ObjectId,
        file: impl AsRef<Path>,
        hand: Hand,
    ) -> Result<ObjectId, String> {
        let file = file.as_ref();
        let scene = self.document();
        let parts = scene.objects().iter().filter(|o| {
            let up = |o: &&Object| o.parent().and_then(|id| scene.object(id));
            std::iter::successors(Some(*o), up).any(|o| o.id() == who)
        });
        let fits = parts.filter_map(|o| Some((hand.fits(&o.name)?, o.id())));
        let (_, holds) = fits
            .min()
            .ok_or("they have no bone that is called a hand")?;
        let at = scene.placed(holds, 0.0).ok_or("it isn't there")?;
        // A bone just for holding is in the palm. Others start at the wrist.
        let only_holds = scene.object(holds).is_some_and(|o| {
            let name = o.name.to_lowercase();
            name.contains("slot") || name.contains("weapon")
        });
        let palm = if only_holds {
            at.joint
        } else {
            at.cube.position
        };
        // With the arms out and the palms down, a blade points ahead.
        let half = std::f32::consts::PI;
        let blade = Quat::from_rotation_z(half) * Quat::from_rotation_x(half * 0.5);
        let id = self.add_model(file, name_of(file), Vec3::ZERO, Role::Scenery)?;
        let grow = self.grown.get(&who).copied().unwrap_or(1.0);
        self.about_grip(id, palm, at.cube.rotation * blade, grow);
        done(self.project.edit(Edit::Attach {
            id,
            to: Some(holds),
            frame: 0,
        }));
        Ok(id)
    }

    /// Turn what someone [holds](Self::give) by so many degrees about the scene's X, Y and
    /// Z axes, and make it so many times as `large`. Its grip stays in the hand.
    pub fn adjust(&mut self, held: ObjectId, degrees: impl Into<Vec3>, large: f32) {
        let turn = degrees.into() * (std::f32::consts::PI / 180.0);
        let turn = Quat::from_euler(EulerRot::ZYX, turn.z, turn.y, turn.x);
        let grip = self.document().placed(held, 0.0).map(|at| at.joint);
        self.about_grip(held, grip.unwrap_or_default(), turn, large);
    }

    /// Bring the grip of something to a place, and turn it there.
    fn about_grip(&mut self, id: ObjectId, to: Vec3, turn: Quat, grow: f32) {
        let grip = self.document().placed(id, 0.0).map(|at| at.joint);
        let about = grip.unwrap_or_default();
        let (z, y, x) = turn.to_euler(EulerRot::ZYX);
        let turn = Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI);
        let shift = Shift::by(vec![id], to - about, 0);
        done(self.project.edit(Edit::Shift(Shift {
            turn,
            grow,
            about,
            ..shift
        })));
    }

    /// Turn something where it stands, by so many `degrees` from +Z toward +X.
    pub fn turn(&mut self, id: ObjectId, degrees: f32) {
        let turn = Vec3::Y * degrees;
        self.change(id, |shift| Shift { turn, ..shift });
    }

    /// Have something not be there when the game starts, but only to be
    /// [spawned](rndr_motion::Play::spawn) later, as often as you like.
    pub fn hold(&mut self, id: ObjectId) -> ObjectId {
        self.held.push(id);
        id
    }

    /// Put an enemy there, who is the character in a file, as in [`Self::with_hero`].
    pub fn enemy_from(
        &mut self,
        file: impl AsRef<Path>,
        place: impl Into<Vec3>,
    ) -> Result<ObjectId, String> {
        self.add_model(file.as_ref(), "Enemy".into(), place.into(), Role::Enemy)
    }

    /// Call something by a name, to find it with [`Play::find`](rndr_motion::Play::find) while
    /// it is played.
    pub fn name(&mut self, id: ObjectId, name: impl Into<String>) {
        done(self.project.edit(Edit::Rename(id, name.into())));
    }

    /// What is behind everything, with the light that suits it.
    pub fn sky(&mut self, sky: SkyKind) {
        done(self.project.edit(Edit::PickSky(Some(sky))));
    }

    /// Take the sun away, as for a room without windows. What no light reaches is as bright as
    /// `least`, where 0 is black and 1 is day. A sky from [`Self::sky`] is taken away too.
    pub fn dark(&mut self, least: f32) {
        let light = Light {
            intensity: 0.0,
            ambient: least,
            ..Light::default()
        };
        done(
            self.project
                .edit(Edit::All(vec![Edit::PickSky(None), Edit::SetLight(light)])),
        );
    }

    /// Hang up a lamp, a spot or a panel that shines. It is only the light, without a thing to
    /// see. What is in its way casts a shadow, but not a shape that glows around it.
    pub fn light(&mut self, light: LocalLight) {
        let mut all = self.document().lights().to_vec();
        all.push(light);
        done(self.project.edit(Edit::SetLights(all)));
    }

    /// Play a `.wav`, `.mp3` or `.m4a` file at a moment, in place of the usual sound.
    /// [`Moment::Music`] goes on and on, and is half as loud as the file.
    pub fn sound(&mut self, moment: Moment, file: impl AsRef<Path>) -> Result<(), String> {
        let volume = if moment == Moment::Music { 0.5 } else { 1.0 };
        let track = read_sound(file.as_ref(), volume)?;
        let edit = Edit::SetSoundOf(moment, Some(track));
        self.project.edit(edit).map_err(|e| e.to_string())
    }

    /// Have a sound for your rules, which
    /// [`make_sound`](rndr_motion::Play::make_sound) makes by its name.
    pub fn sound_called(
        &mut self,
        name: impl Into<String>,
        file: impl AsRef<Path>,
    ) -> Result<(), String> {
        let track = read_sound(file.as_ref(), 1.0)?;
        let edit = Edit::SetSoundCalled(name.into(), Some(track));
        self.project.edit(edit).map_err(|e| e.to_string())
    }

    /// What it is made of.
    pub fn document(&self) -> &Document {
        self.project.document()
    }

    /// The same, for any [`Edit`]. The hero has to stay.
    pub fn project(&mut self) -> &mut Project {
        &mut self.project
    }

    /// Write it to a `.motion.json` file, which the editor opens and
    /// [`Player::open`] plays.
    pub fn save(&self, file: impl AsRef<Path>) -> Result<(), String> {
        std::fs::write(file, self.document().to_json()).map_err(|e| e.to_string())
    }

    /// The game, to give rules of its own and then to [`run`](Player::run). More levels
    /// come after it with [`then`](Player::then).
    pub fn play(&self, title: impl Into<String>) -> Player {
        Player::of(title, self)
    }

    fn add_model(
        &mut self,
        file: &Path,
        name: String,
        place: Vec3,
        role: Role,
    ) -> Result<ObjectId, String> {
        let model = match self.models.get(file) {
            Some(model) => Arc::clone(model),
            None => Arc::new(named(file, Model::open(file))?),
        };
        self.models.insert(file.into(), Arc::clone(&model));
        let id = self.project.add_model(model, name, place);
        let id = id.map_err(|e| e.to_string())?;
        self.role(id, role);
        Ok(id)
    }

    /// The corners of a box around something and all that is attached to it.
    fn around(&self, id: ObjectId) -> [Vec3; 2] {
        self.document().bounds(&[id], 0.0).unwrap_or_default()
    }

    /// Change something about the middle of its underside.
    fn change(&mut self, id: ObjectId, how: impl FnOnce(Shift) -> Shift) {
        let [low, high] = self.around(id);
        let about = ((low + high) * 0.5).with_y(low.y);
        let shift = Shift::by(vec![id], Vec3::ZERO, 0);
        done(
            self.project
                .edit(Edit::Shift(how(Shift { about, ..shift }))),
        );
    }

    fn add_parts(
        &mut self,
        parts: Vec<(Object, Option<usize>)>,
        place: Vec3,
        degrees: f32,
    ) -> ObjectId {
        let first = done(self.project.add_group(parts));
        // Ids only ever go up.
        let all = self.document().objects().iter().map(Object::id);
        let all = all.filter(|id| id.0 >= first.0).collect();
        self.shift(all, place, degrees);
        first
    }

    /// Move what stands where the axes meet, with its keys.
    fn shift(&mut self, ids: Vec<ObjectId>, by: Vec3, degrees: f32) {
        let turn = Vec3::Y * degrees;
        let shift = Shift::by(ids, by, 0);
        done(self.project.edit(Edit::Shift(Shift { turn, ..shift })));
    }
}

impl From<&Level> for Stage {
    fn from(level: &Level) -> Self {
        let held = level.held.iter().copied();
        Self::new(level.document().clone(), Some(level.hero)).hold(held)
    }
}

impl From<Level> for Stage {
    fn from(level: Level) -> Self {
        Self::from(&level)
    }
}

#[track_caller]
fn done<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("can't change the level: {error}"))
}

/// Which file it was about is in the error.
fn named<T>(file: &Path, read: Result<T, String>) -> Result<T, String> {
    read.map_err(|error| format!("{}: {error}", file.display()))
}

fn read_sound(file: &Path, volume: f32) -> Result<SoundTrack, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string());
    let sound = named(file, bytes.and_then(Sound::read))?;
    Ok(SoundTrack::whole(name_of(file), Arc::new(sound), volume))
}

fn name_of(file: &Path) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    name.chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rndr_motion::{Controls, Play, PlayEvent};

    use super::*;

    fn stands_at(level: &Level) -> Vec3 {
        let play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        play.feet()
    }

    #[test]
    fn the_hero_starts_where_it_was_said_last() {
        let mut level = Level::new();
        level.start_at([3.0, 0.0, 1.0]);
        level.start_at([-2.0, 0.0, 5.0]);
        assert!(stands_at(&level).distance(Vec3::new(-2.0, 0.0, 5.0)) < 0.05);
    }

    #[test]
    fn pieces_stand_and_turn_where_they_are_put() {
        let mut level = Level::new();
        let crates = level.put(Piece::Crates, [5.0, 0.0, 2.0]);
        let at = |level: &Level, id| level.document().placed(id, 0.0).unwrap().cube.position;
        assert!(at(&level, crates).distance(Vec3::new(4.5, 0.45, 2.0)) < 1e-3);
        // A quarter from +Z toward +X.
        let turned = level.put_turned(Piece::Crates, [5.0, 0.0, 2.0], 90.0);
        assert!(at(&level, turned).distance(Vec3::new(5.0, 0.45, 2.5)) < 1e-3);
        assert_eq!(at(&level, crates).x, 4.5);
    }

    /// The rider goes along a rail, and that is all in its keys.
    #[test]
    fn a_piece_that_moves_does_so_where_it_is_put() {
        let mut level = Level::new();
        level.put(Piece::Mover, [10.0, 0.0, 0.0]);
        let document = level.document();
        let moves = |id: ObjectId| {
            let at = [0.0, 30.0].map(|frame| document.placed(id, frame).unwrap().cube.position);
            assert!(at[0].x > 5.0 && at[1].x > 5.0);
            at[0].distance(at[1]) > 0.5
        };
        assert!(document.objects().iter().skip(15).any(|o| moves(o.id())));
    }

    #[test]
    fn a_level_is_played_as_its_hero_and_saved() {
        let mut level = Level::new();
        level.enemy([0.0, 0.0, 30.0]);
        let coin = level.put(Piece::CoinRow, [0.0, 0.0, 4.0]);
        level.name(coin, "Treasure");
        level.sky(SkyKind::Sunset);
        let mut play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        assert_eq!(play.player(), level.hero());
        assert_eq!(play.find("Treasure"), Some(coin));
        assert_eq!((play.score().all_coins, play.score().all_enemies), (5, 1));
        // Ahead is where the hero looks.
        let ahead = Controls {
            go: rndr_motion::glam::Vec2::Y,
            ..Controls::default()
        };
        let mut taken = 0;
        for _ in 0..240 {
            play.step(Duration::from_millis(16), ahead);
            let events = play.events().iter();
            taken += events.filter(|e| **e == PlayEvent::Coin).count();
        }
        assert!(play.feet().z > 4.0 && taken > 0, "{} {taken}", play.feet());

        let file = std::env::temp_dir().join(format!("level-{}.motion.json", std::process::id()));
        level.save(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(&Document::from_json(&text).unwrap(), level.document());
        assert_eq!(Player::open("Saved", &file).trouble(), None);
        std::fs::remove_file(file).unwrap();
    }

    /// Write a stick to a file, 1 m long along +Y and 0.2 m wide, with its grip 0.25 m
    /// above its end.
    fn stick(name: &str) -> PathBuf {
        let corners = (0..8_u8).flat_map(|n| {
            let side = |bit: u8, low, high| if n >> bit & 1 == 1 { high } else { low };
            [side(0, -0.1, 0.1), side(1, -0.25, 0.75), side(2, -0.1, 0.1)]
        });
        let corners: Vec<f32> = corners.collect();
        let faces = [
            0_u8, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0,
            6, 4, 1, 5, 7, 1, 7, 3,
        ];
        let folder = std::env::temp_dir().join(format!("rndr-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = corners.iter().flat_map(|n| n.to_le_bytes()).chain(faces);
        std::fs::write(folder.join("stick.bin"), bytes.collect::<Vec<_>>()).unwrap();
        let text = r#"{"asset":{"version":"2.0"},
            "buffers":[{"byteLength":132,"uri":"stick.bin"}],
            "bufferViews":[{"buffer":0,"byteLength":96},
                {"buffer":0,"byteOffset":96,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":8,"type":"VEC3",
                    "min":[-0.1,-0.25,-0.1],"max":[0.1,0.75,0.1]},
                {"bufferView":1,"componentType":5121,"count":36,"type":"SCALAR"}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
            "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0}"#;
        let file = folder.join("stick.gltf");
        std::fs::write(&file, text).unwrap();
        file
    }

    /// Where the hero gets to by walking on for some seconds.
    fn walks(level: &Level, seconds: f32) -> Vec3 {
        let mut play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        let ahead = Controls {
            go: rndr_motion::glam::Vec2::Y,
            ..Controls::default()
        };
        for _ in 0..(seconds * 60.0) as usize {
            play.step(Duration::from_secs_f32(1.0 / 60.0), ahead);
        }
        play.feet()
    }

    #[test]
    fn a_thing_from_a_file_stands_there_and_is_in_the_way() {
        let file = stick("prop");
        let mut level = Level::new();
        let id = level.prop(&file, [0.0, 0.0, 3.0]).unwrap();
        level.resize(id, 2.0);
        let near = |a: Vec3, b: [f32; 3]| assert!(a.distance(Vec3::from(b)) < 1e-3, "{a}");
        let [low, high] = level.around(id);
        near(low, [-0.2, 0.0, 2.8]);
        near(high, [0.2, 2.0, 3.2]);
        let z = walks(&level, 4.0).z;
        assert!((1.5..2.8).contains(&z), "{z}");
        level.role(id, Role::Scenery);
        assert!(walks(&level, 4.0).z > 4.0);
        // The same file again, turned.
        let other = level.prop(&file, [5.0, 0.0, 0.0]).unwrap();
        level.turn(other, 45.0);
        let [low, high] = level.around(other);
        near(low, [5.0 - 0.02_f32.sqrt(), 0.0, -0.02_f32.sqrt()]);
        near(high, [5.0 + 0.02_f32.sqrt(), 1.0, 0.02_f32.sqrt()]);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_wall_that_isnt_seen_is_in_the_way() {
        let mut level = Level::new();
        let id = level.invisible([0.0, 0.0, 3.0], [6.0, 3.0, 0.5]);
        assert_eq!(level.around(id)[0], Vec3::new(-3.0, 0.0, 2.75));
        let z = walks(&level, 4.0).z;
        assert!((1.5..2.75).contains(&z), "{z}");
    }

    #[test]
    fn what_someone_holds_points_ahead_and_goes_with_them() {
        let file = stick("held");
        let mut level = Level::new();
        level.start_at([2.0, 0.0, 0.0]);
        let who = level.hero();
        level.resize(who, 3.0);
        let id = level.give(who, &file, Hand::Right).unwrap();
        let other = level.give(who, &file, Hand::Left).unwrap();
        let grip = |level: &Level, id| level.document().placed(id, 0.0).unwrap().joint;
        assert!(grip(&level, id).x < 2.0 && grip(&level, other).x > 2.0);
        let ahead = |level: &Level| level.around(id)[1].z - grip(level, id).z;
        // It fits who is larger than they were. An arm of simple shapes is a bit bent.
        let grew = level.grown[&who];
        assert!(
            (ahead(&level) / grew - 0.75).abs() < 0.03,
            "{}",
            ahead(&level)
        );
        let was = (grip(&level, id), ahead(&level));
        level.adjust(id, [0.0; 3], 2.0);
        assert!(grip(&level, id).distance(was.0) < 1e-3);
        assert!((ahead(&level) / was.1 - 2.0).abs() < 1e-3);
        // It isn't in their own way.
        assert!(walks(&level, 2.0).z > 1.0);
        level.start_at([0.0, 0.0, 5.0]);
        let gone = grip(&level, id) - was.0;
        assert!(gone.distance(Vec3::new(-2.0, 0.0, 5.0)) < 1e-3, "{gone}");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn hands_have_many_names() {
        let right = |names: &[&str]| {
            let best = names
                .iter()
                .filter_map(|n| Some((Hand::Right.fits(n)?, *n)));
            best.min().map(|(_, name)| name.to_owned())
        };
        let mixamo = [
            "mixamorig:LeftHand",
            "mixamorig:RightHandIndex1",
            "mixamorig:RightHand",
        ];
        assert_eq!(right(&mixamo).unwrap(), "mixamorig:RightHand");
        assert_eq!(
            right(&["hand.r", "handslot.l", "handslot.r"]).unwrap(),
            "handslot.r"
        );
        assert_eq!(right(&["Wrist.R", "Fist.R"]).unwrap(), "Wrist.R");
        assert_eq!(right(&["Head", "hand.l"]), None);
    }

    #[test]
    fn more_heroes_start_where_they_are_put_and_those_held_dont() {
        let mut level = Level::new();
        let other = level.add_hero([2.0, 0.0, 1.0]);
        let enemy = level.enemy([0.0, 0.0, 9.0]);
        assert_eq!(level.hold(enemy), enemy);
        let game = level.play("Two").rehearse();
        assert_eq!(game.game().heroes(), [level.hero(), other]);
        let at = game.game().feet_of(other).unwrap();
        assert!(
            at.with_y(0.0).distance(Vec3::new(2.0, 0.0, 1.0)) < 0.05,
            "{at}"
        );
        assert_eq!(game.game().enemies().len(), 0);
    }

    #[test]
    fn a_file_that_is_missing_is_named() {
        let error = Level::with_hero("nobody.glb").err().unwrap();
        assert!(error.starts_with("nobody.glb: "), "{error}");
        let error = Level::new().sound(Moment::Music, "none.mp3").unwrap_err();
        assert!(error.starts_with("none.mp3: "), "{error}");
        let level = &mut Level::new();
        let hero = level.hero();
        assert!(level.learn(hero, "none.glb").is_err());
    }

    #[test]
    fn imported_scenery_fades_between_the_eye_and_the_hero() {
        let file = stick("fade-imported-scenery");
        let mut level = Level::new();
        let id = level.prop(&file, [0.0, 0.0, -2.0]).unwrap();
        level.resize(id, 4.0);
        level.role(id, Role::Scenery);
        let mut play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();

        let alpha = |play: &Play| {
            let scene = play.scene();
            assert_eq!(scene.skins.len(), 1);
            let skin = &scene.skins[0];
            assert_eq!(skin.bones.len(), 1);
            scene.cubes[skin.bones[0]].look.opacity
        };
        let tick = |play: &mut Play| {
            play.step(Duration::from_millis(16), Controls::default());
        };
        // Establish the view before stepping to isolate shape detection from timing.
        play.view_from(Some(Vec3::new(0.0, 1.0, -5.0)));
        assert_eq!(alpha(&play), 1.0);
        tick(&mut play);
        let first = alpha(&play);
        assert!(first > 0.22 && first < 1.0, "first blocked frame {first}");
        for _ in 1..60 {
            tick(&mut play);
        }
        assert!(alpha(&play) < 0.30, "still opaque {}", alpha(&play));
        play.view_from(Some(Vec3::new(0.0, 1.0, 5.0)));
        for _ in 0..60 {
            tick(&mut play);
        }
        assert_eq!(alpha(&play), 1.0);
    }

    /// A thing from a file that is made of boxes, each with its middle and its size.
    fn boxes(name: &str, all: &[([f32; 3], [f32; 3])]) -> PathBuf {
        let file = stick(name);
        let nodes = all.iter().map(|(at, size)| {
            // The stick is 0.2 wide and 1 high, with its middle at 0.25.
            let [x, y, z] = [size[0] * 5.0, size[1], size[2] * 5.0];
            let up = at[1] - 0.25 * y;
            format!(
                r#"{{"mesh":0,"translation":[{},{up},{}],"scale":[{x},{y},{z}]}}"#,
                at[0], at[2]
            )
        });
        let nodes = nodes.collect::<Vec<_>>().join(",");
        let which: Vec<usize> = (0..all.len()).collect();
        let text = std::fs::read_to_string(&file).unwrap();
        let text = text.replace(r#"[{"mesh":0}]"#, &format!("[{nodes}]"));
        let text = text.replace(r#""nodes":[0]"#, &format!(r#""nodes":{which:?}"#));
        std::fs::write(&file, text).unwrap();
        file
    }

    /// How much is left of each thing from a file, seen for a while from `eye`.
    fn left(level: &Level, eye: [f32; 3]) -> Vec<f32> {
        let mut play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        play.view_from(Some(eye.into()));
        for _ in 0..60 {
            play.step(Duration::from_millis(16), Controls::default());
        }
        let scene = play.scene();
        let whole = scene.skins.iter().map(|skin| skin.bones[0]);
        whole.map(|at| scene.cubes[at].look.opacity).collect()
    }

    fn scenery(file: &Path, places: &[[f32; 3]]) -> (Level, Vec<ObjectId>) {
        let mut level = Level::new();
        let all = places.iter().map(|at| {
            let id = level.prop(file, *at).unwrap();
            level.role(id, Role::Scenery);
            id
        });
        let all = all.collect();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        (level, all)
    }

    #[test]
    fn only_the_thing_that_hides_the_hero_fades() {
        let file = boxes("fade-machine", &[([0.0, 1.0, 0.0], [1.0, 2.0, 0.6])]);
        // The same file three times: before the hero, behind, and to the side.
        let (level, _) = scenery(
            &file,
            &[[0.0, 0.0, -2.0], [0.0, 0.0, 2.0], [3.0, 0.0, -2.0]],
        );
        let from = |z| left(&level, [0.0, 1.0, z]);
        let [before, after] = [-5.0, 5.0].map(from);
        assert!(before[0] < 0.23 && before[1..] == [1.0, 1.0], "{before:?}");
        assert!(
            after[1] < 0.23 && [after[0], after[2]] == [1.0, 1.0],
            "{after:?}"
        );
    }

    #[test]
    fn a_turned_thing_hides_what_is_behind_it_now() {
        // A long board that is seen past until it is turned across.
        let file = boxes("fade-board", &[([0.0, 1.0, 0.0], [0.2, 2.0, 3.0])]);
        let (mut level, ids) = scenery(&file, &[[1.2, 0.0, -2.5]]);
        let eye = [0.0, 1.0, -7.0];
        assert_eq!(left(&level, eye), [1.0]);
        level.turn(ids[0], 90.0);
        assert!(left(&level, eye)[0] < 0.23);
        // What it is like of itself stays as it was.
        let look = Some(Look {
            opacity: 0.5,
            ..Look::default()
        });
        level.project().edit(Edit::SetLook(ids[0], look)).unwrap();
        let half = left(&level, eye)[0];
        assert!((0.1..0.12).contains(&half), "{half}");
        assert_eq!(left(&level, [0.0, 1.0, 7.0]), [0.5]);
    }

    #[test]
    fn a_gate_is_looked_through_and_its_post_is_not() {
        let post = |x| ([x, 1.5, 0.0], [0.6, 3.0, 0.4]);
        let beam = ([0.0, 3.2, 0.0], [5.0, 0.4, 0.4]);
        let file = boxes("fade-gate", &[post(-2.0), post(2.0), beam]);
        let (level, _) = scenery(&file, &[[0.0, 0.0, -2.0]]);
        assert_eq!(left(&level, [0.0, 1.0, -6.0]), [1.0]);
        let file = boxes("fade-gate-2", &[post(-2.0), post(2.0), beam]);
        let (level, _) = scenery(&file, &[[2.0, 0.0, -2.0]]);
        assert!(left(&level, [0.0, 1.0, -6.0])[0] < 0.23);
    }

    #[test]
    fn a_street_that_is_one_thing_does_not_vanish() {
        let house = |x, z| ([x, 2.0, z], [2.0, 4.0, 2.0]);
        let ground = ([0.0, -0.05, 0.0], [30.0, 0.1, 30.0]);
        let file = boxes("fade-street", &[ground, house(0.0, -3.0), house(0.0, 4.0)]);
        let (level, _) = scenery(&file, &[[0.0, -0.1, 0.0]]);
        assert_eq!(left(&level, [0.0, 1.0, -8.0]), [1.0]);
    }

    /// How far the camera ends up from where it looks when one is played, and what it
    /// is when it turned around after that.
    fn camera_room(level: &Level) -> [f32; 2] {
        let mut play = Play::new(level.document(), Some(level.hero()), 0.0).unwrap();
        [0.0, std::f32::consts::PI].map(|turn| {
            play.look(turn, 0.0);
            for _ in 0..120 {
                play.step(Duration::from_millis(16), Controls::default());
            }
            play.camera().distance
        })
    }

    #[test]
    fn the_camera_stays_on_this_side_of_a_solid_thing_from_a_file() {
        let [free, _] = camera_room(&Level::new());
        let size = [3.0, 3.0, 0.6];
        let file = boxes("room-block", &[([0.0, 1.5, 0.0], size)]);
        let mut level = Level::new();
        level.prop(&file, [0.0, 0.0, -2.0]).unwrap();
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        let [near, turned] = camera_room(&level);
        assert!(near < free - 1.0, "{near} {free}");
        assert!((turned - free).abs() < 0.01, "{turned} {free}");
        // Just as it is with a cube there.
        let mut level = Level::new();
        let mut cube = Object::cube("Block", Color::WHITE);
        cube.scale = Track::new(size.into());
        level.add(cube, [0.0, 1.5, -2.0]);
        let [cube, _] = camera_room(&level);
        assert!((near - cube).abs() < 0.01, "{near} {cube}");
    }

    #[test]
    fn the_camera_goes_through_a_gate_but_not_its_post() {
        let post = |x| ([x, 2.0, 0.0], [0.6, 4.0, 0.4]);
        let beam = ([0.0, 4.2, 0.0], [5.0, 0.4, 0.4]);
        let [free, _] = camera_room(&Level::new());
        let near = [0.0, 2.0].map(|x| {
            let file = boxes("room-gate", &[post(-2.0), post(2.0), beam]);
            let mut level = Level::new();
            level.prop(&file, [x, 0.0, -2.0]).unwrap();
            std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
            camera_room(&level)[0]
        });
        assert!((near[0] - free).abs() < 0.01, "{near:?} {free}");
        assert!(near[1] < free - 1.0, "{near:?} {free}");
    }
}
