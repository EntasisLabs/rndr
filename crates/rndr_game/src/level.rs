use std::path::Path;
use std::sync::Arc;

use rndr_core::Color;
use rndr_motion::glam::Vec3;
use rndr_motion::{
    Document, Edit, Model, Moment, Motions, Object, ObjectId, Project, Role, Shift, SkyKind, Sound,
    SoundTrack,
};
use rndr_motion_ui::{figure, Piece, Player};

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
}

impl Default for Level {
    fn default() -> Self {
        Self::new()
    }
}

impl Level {
    /// An empty level, with a hero made of simple shapes, who walks without animations.
    pub fn new() -> Self {
        let mut project = Project::new(Document::default());
        let hero = done(project.add_group(figure("Hero", Color::rgb(0.36, 0.55, 0.94))));
        let start = Vec3::ZERO;
        Self {
            project,
            hero,
            start,
        }
    }

    /// An empty level, whose hero is the character in a `.glb` or `.fbx` file. They walk
    /// by the animations in it, and those from [`Self::learn`]. Pieces fit their size.
    pub fn with_hero(file: impl AsRef<Path>) -> Result<Self, String> {
        let mut project = Project::new(Document::default());
        let model = Arc::new(load(file.as_ref(), Model::read)?);
        let hero = project.add_model(model, "Hero", Vec3::ZERO);
        let hero = hero.map_err(|e| e.to_string())?;
        let start = Vec3::ZERO;
        Ok(Self {
            project,
            hero,
            start,
        })
    }

    /// The hero.
    pub fn hero(&self) -> ObjectId {
        self.hero
    }

    /// Have the hero start there.
    pub fn start_at(&mut self, place: impl Into<Vec3>) {
        let place = place.into();
        self.shift(vec![self.hero], place - self.start, 0.0);
        self.start = place;
    }

    /// Give a character that came from a file the animations in another one. Those called
    /// idle, walk, run, jump and punch are for going around.
    pub fn learn(&mut self, who: ObjectId, file: impl AsRef<Path>) -> Result<(), String> {
        let file = file.as_ref();
        let motions = Arc::new(load(file, Motions::read)?);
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
        let mut parts = figure("Enemy", Color::rgb(0.85, 0.3, 0.26));
        parts[0].0.role = Role::Enemy;
        self.add_parts(parts, place.into(), 0.0)
    }

    /// Put an enemy there, who is the character in a `.glb` or `.fbx` file.
    pub fn enemy_from(
        &mut self,
        file: impl AsRef<Path>,
        place: impl Into<Vec3>,
    ) -> Result<ObjectId, String> {
        let model = Arc::new(load(file.as_ref(), Model::read)?);
        let id = self.project.add_model(model, "Enemy", place.into());
        let id = id.map_err(|e| e.to_string())?;
        done(self.project.edit(Edit::SetRole(id, Role::Enemy)));
        Ok(id)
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

    /// Play a `.wav`, `.mp3` or `.m4a` file at a moment, in place of the usual sound.
    /// [`Moment::Music`] goes on and on, and is half as loud as the file.
    pub fn sound(&mut self, moment: Moment, file: impl AsRef<Path>) -> Result<(), String> {
        let file = file.as_ref();
        let sound = Arc::new(load(file, Sound::read)?);
        let volume = if moment == Moment::Music { 0.5 } else { 1.0 };
        let track = SoundTrack::whole(name_of(file), sound, volume);
        let edit = Edit::SetSoundOf(moment, Some(track));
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

    /// The game, to give rules of its own and then to [`run`](Player::run).
    pub fn play(&self, title: impl Into<String>) -> Player {
        Player::new(title, self.document(), Some(self.hero))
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

#[track_caller]
fn done<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("can't change the level: {error}"))
}

/// Which file it was about is in the error.
fn load<T>(file: &Path, read: fn(Vec<u8>) -> Result<T, String>) -> Result<T, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string());
    let read = bytes.and_then(read);
    read.map_err(|error| format!("{}: {error}", file.display()))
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
}
