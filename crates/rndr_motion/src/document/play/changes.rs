//! What an application's own rules can do to a game while it is played.

use super::rules::whole;
use super::*;

impl Play {
    /// Tell the player something. An application shows it for a while, and a
    /// [`step`](Self::step) forgets it.
    pub fn say(&mut self, words: impl Into<String>) {
        self.said = Some(words.into());
    }

    /// What was said last since the last [`step`](Self::step).
    pub fn said(&self) -> Option<&str> {
        self.said.as_deref()
    }

    /// How long the last [`step`](Self::step) was.
    pub fn passed(&self) -> Duration {
        self.lately
    }

    /// The first object called `name`.
    pub fn find(&self, name: &str) -> Option<ObjectId> {
        let mut all = self.stage.objects.iter();
        all.find(|object| object.name == name).map(|o| o.id)
    }

    /// Every object called `name`.
    pub fn find_all(&self, name: &str) -> Vec<ObjectId> {
        let all = self.stage.objects.iter();
        all.filter(|object| object.name == name)
            .map(|object| object.id)
            .collect()
    }

    /// Where the middle of an object is now. `None` when it is gone.
    pub fn place_of(&self, id: ObjectId) -> Option<Vec3> {
        let placed = self.stage.placed(id, self.shown())?;
        Some(placed.cube.position)
    }

    /// Whether the rules can change it: it is there, and doesn't move by itself.
    fn is_free(&self, id: ObjectId) -> bool {
        let is_loose = self.bodies.as_ref().is_some_and(|b| b.has(id));
        self.stage.object(id).is_some() && !self.walkers.contains(&id) && !is_loose
    }

    /// Have the middle of an object be at `to`, with all that is attached to it. What
    /// the timeline does with it goes on from there. Returns whether it could be:
    /// people and loose things move by themselves.
    pub fn move_to(&mut self, id: ObjectId, to: Vec3) -> bool {
        let at = self.stage.placed(id, self.frame);
        let Some(at) = at.filter(|_| self.is_free(id) && to.is_finite()) else {
            return false;
        };
        let by = to - at.cube.position;
        let places = self.stage.places(self.frame);
        let object = self.stage.objects.iter_mut().find(|o| o.id == id);
        let Some(object) = object.filter(|o| !o.is_planted()) else {
            return false;
        };
        // Its numbers count along what it is attached to.
        let on = object.parent.map_or(Place::SCENE, |on| places[&on]);
        let by = on.turn.inverse() * by;
        object.position.map(|at| at + by);
        true
    }

    /// Give an object another colour. Returns whether it is there. The parts of a
    /// model have none.
    pub fn paint(&mut self, id: ObjectId, color: Color) -> bool {
        let mut all = self.stage.objects.iter_mut();
        let object = all.find(|o| o.id == id && o.shape != Shape::Bone);
        object.map(|object| object.color = color).is_some()
    }

    /// Take an object away, with all that is attached to it. A coin doesn't count any
    /// more then. Returns whether it could be: people and loose things stay.
    pub fn remove(&mut self, id: ObjectId) -> bool {
        let group = self.stage.group(id);
        if group.is_empty() || !group.iter().all(|id| self.is_free(*id)) {
            return false;
        }
        let coins = group.iter();
        let coins = coins.filter(|id| self.stage.role(**id) == Role::Coin);
        let coins: HashSet<_> = coins
            .map(|id| whole(&self.stage, *id, Role::Coin))
            .collect();
        self.take_away(id);
        self.forget_coins(&coins);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Edit, Project};

    fn cube(project: &mut Project, name: &str, at: Vec3, role: Role) -> ObjectId {
        let mut cube = Object::cube(name, Color::WHITE).at(at);
        cube.role = role;
        project.add(cube).unwrap()
    }

    fn wait(play: &mut Play, seconds: f32) -> Vec<PlayEvent> {
        let mut all = Vec::new();
        for _ in 0..(seconds * 60.0) as u32 {
            play.step(Duration::from_secs_f32(1.0 / 60.0), Controls::default());
            all.extend(play.events());
        }
        all
    }

    #[test]
    fn things_are_found_moved_painted_and_taken_away() {
        let mut project = Project::default();
        let hero = cube(&mut project, "Hero", Vec3::Y * 0.5, Role::Solid);
        let wall = cube(&mut project, "Wall", Vec3::new(4.0, 0.5, 0.0), Role::Solid);
        let shelf = cube(&mut project, "Shelf", Vec3::new(4.0, 2.0, 0.0), Role::Solid);
        let attach = Edit::Attach {
            id: shelf,
            to: Some(wall),
            frame: 0,
        };
        project.edit(attach).unwrap();
        let crate_ = cube(&mut project, "Crate", Vec3::new(8.0, 0.5, 0.0), Role::Loose);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        assert_eq!(play.find("Wall"), Some(wall));
        assert_eq!(play.find("Nothing"), None);
        assert!(play.move_to(wall, Vec3::new(4.0, 0.5, 5.0)));
        wait(&mut play, 0.1);
        let at = play.place_of(shelf).unwrap();
        assert!(at.distance(Vec3::new(4.0, 2.0, 5.0)) < 1e-3, "{at}");
        // One that is attached moves by itself.
        assert!(play.move_to(shelf, Vec3::new(0.0, 3.0, 5.0)));
        let at = play.place_of(shelf).unwrap();
        assert!(at.distance(Vec3::new(0.0, 3.0, 5.0)) < 1e-3, "{at}");
        for own in [hero, crate_] {
            assert!(!play.move_to(own, Vec3::ZERO) && !play.remove(own));
        }
        assert!(play.paint(wall, Color::BLACK));
        assert!(play.remove(wall));
        assert_eq!((play.place_of(wall), play.place_of(shelf)), (None, None));
        assert!(!play.remove(wall) && !play.paint(wall, Color::WHITE));
        // Another round has everything again.
        play.start_over();
        assert!(play.place_of(wall).is_some());
    }

    #[test]
    fn taking_the_last_coin_away_locks_nobody_in() {
        let mut project = Project::default();
        cube(&mut project, "Hero", Vec3::Y * 0.5, Role::Solid);
        let coin = cube(&mut project, "Coin", Vec3::new(9.0, 0.5, 0.0), Role::Coin);
        let door = cube(&mut project, "Door", Vec3::new(0.0, 0.5, 9.0), Role::Door);
        cube(&mut project, "Goal", Vec3::new(0.0, 0.5, 12.0), Role::Goal);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        assert!(play.remove(coin));
        assert_eq!((play.score().coins, play.score().all_coins), (0, 0));
        assert_eq!(play.score().phase, Phase::Playing);
        wait(&mut play, 1.0);
        assert!(play.place_of(door).is_none());
    }

    #[test]
    fn rules_open_doors_give_lives_and_end_it() {
        let mut project = Project::default();
        cube(&mut project, "Hero", Vec3::Y * 0.5, Role::Solid);
        cube(&mut project, "Lava", Vec3::new(9.0, 0.5, 0.0), Role::Danger);
        cube(&mut project, "Coin", Vec3::new(9.0, 0.5, 9.0), Role::Coin);
        let door = cube(&mut project, "Door", Vec3::new(0.0, 0.5, 9.0), Role::Door);
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        play.open_doors();
        wait(&mut play, 1.0);
        assert!(play.place_of(door).is_none());
        play.give_life();
        assert_eq!(play.score().lives, Some(4));
        play.win();
        assert_eq!(play.events().last(), Some(&PlayEvent::Won));
        play.lose();
        assert_eq!(play.score().phase, Phase::Won, "it is over already");
        play.start_over();
        play.lose();
        assert_eq!(play.score().phase, Phase::Lost);
        assert!(wait(&mut play, 0.5).is_empty());
    }
}
