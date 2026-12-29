//! What an application's own rules can do to a game while it is played.

use super::rules::whole;
use super::*;

/// Something to choose from, which a game waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// What it is about.
    pub title: String,
    /// What there is to choose from.
    pub options: Vec<String>,
}

/// What the rules want an application to show or do.
#[derive(Default)]
pub struct Told {
    said: Option<String>,
    banner: Option<String>,
    shown: Vec<(String, String)>,
    watched: Vec<(ObjectId, String)>,
    asks: Option<Question>,
    noises: Vec<(String, Option<Vec3>)>,
    goes_to: Option<usize>,
    level: usize,
    numbers: HashMap<String, f32>,
    pressed: Vec<(String, usize)>,
    held: Vec<(String, usize)>,
    pub(super) news: Vec<NewsItem>,
}

impl Told {
    /// Forget what was only for the last step.
    pub fn begin(&mut self) {
        self.said = None;
        self.banner = None;
        self.noises.clear();
    }

    /// Have nobody press or hold anything. The names of what was pressed.
    pub fn take_keys(&mut self) -> Vec<String> {
        self.held.clear();
        self.pressed.drain(..).map(|(name, _)| name).collect()
    }
}

impl Play {
    /// Tell the player something. An application shows it for a while, and a
    /// [`step`](Self::step) forgets it.
    pub fn say(&mut self, words: impl Into<String>) {
        self.told.said = Some(words.into());
    }

    /// What was said last since the last [`step`](Self::step).
    pub fn said(&self) -> Option<&str> {
        self.told.said.as_deref()
    }

    /// What had this name when the game started, even if it is gone, to
    /// [`spawn`](Self::spawn) others like it.
    pub fn original(&self, name: &str) -> Option<ObjectId> {
        let mut all = self.rules.start().0.objects().iter();
        all.find(|object| object.name == name).map(Object::id)
    }

    /// What something is called, which [`find`](Self::find) finds it by.
    pub fn name_of(&self, id: ObjectId) -> Option<&str> {
        self.stage.object(id).map(|object| object.name.as_str())
    }

    /// Have someone look like another model from now on, such as the same person in other
    /// clothes. They go on with what they do, and keep what they hold. `false` when that
    /// has other bones, or isn't as tall, or `who` isn't a character. One that is
    /// [spawned](Self::spawn) and a game that starts over have the first look again.
    ///
    /// Read the [`Model`]s before the game starts, as that takes a moment.
    pub fn wear(&mut self, who: ObjectId, model: &Arc<Model>) -> bool {
        let bones: HashSet<ObjectId> = {
            let up = |o: &Object| self.stage.chain(Some(o.id)).any(|above| above.id == who);
            let parts = self.stage.objects.iter().filter(|o| up(o));
            parts.map(|o| o.id).collect()
        };
        let mut all = self.stage.characters.iter_mut();
        // What they hold can be a character too, and comes later.
        let Some(own) = all.find(|c| c.bones.first().is_some_and(|id| bones.contains(id))) else {
            return false;
        };
        let resized = (model.grown() != own.grown).then(|| model.resized(own.grown));
        let worn = match resized {
            Some(Ok(resized)) => resized.worn_by(&own.model),
            Some(Err(_)) => None,
            None => model.worn_by(&own.model),
        };
        if let Some(worn) = worn {
            own.model = Arc::new(worn);
            return true;
        }
        false
    }

    /// Tell everyone something in large letters in the middle, such as "Round 2". An
    /// application shows it for a while.
    pub fn banner(&mut self, words: impl Into<String>) {
        self.told.banner = Some(words.into());
    }

    /// The banner since the last [`step`](Self::step).
    pub fn bannered(&self) -> Option<&str> {
        self.told.banner.as_deref()
    }

    /// Show a count of your own next to the others, until it is set to something else, or
    /// to nothing with an empty `value`.
    pub fn show(&mut self, name: impl Into<String>, value: impl ToString) {
        let (name, value) = (name.into(), value.to_string());
        let shown = &mut self.told.shown;
        let at = shown.iter().position(|(other, _)| *other == name);
        match at {
            Some(at) if value.is_empty() => {
                shown.remove(at);
            }
            Some(at) => shown[at].1 = value,
            None if value.is_empty() => {}
            None => shown.push((name, value)),
        }
    }

    /// What [`show`](Self::show) shows now, each with its name.
    pub fn shown_counts(&self) -> &[(String, String)] {
        &self.told.shown
    }

    /// Remember a number by a name, such as which wave it is. A game that starts over has
    /// forgotten all of them, which what a closure remembers by itself isn't.
    pub fn set_number(&mut self, name: impl Into<String>, number: f32) {
        self.told.numbers.insert(name.into(), number);
    }

    /// The number with this name, or 0 when there is none.
    pub fn number(&self, name: &str) -> f32 {
        self.told.numbers.get(name).copied().unwrap_or(0.0)
    }

    /// All numbers that are remembered, each with its name, in no order.
    pub fn numbers(&self) -> impl Iterator<Item = (&str, f32)> {
        let all = self.told.numbers.iter();
        all.map(|(name, number)| (name.as_str(), *number))
    }

    /// Show the health of an enemy at the top until it is beaten, as for a boss. `name`
    /// is what it is called there.
    pub fn show_health(&mut self, who: ObjectId, name: impl Into<String>) {
        self.told.watched.retain(|(id, _)| *id != who);
        self.told.watched.push((who, name.into()));
    }

    /// Whose health shows, their names and which part of it is left: heroes who take more
    /// than one hit, and those from [`show_health`](Self::show_health).
    pub fn healths(&self) -> Vec<(ObjectId, String, f32)> {
        let part = |id: ObjectId| {
            let most = self.strength(id).map_or(1.0, |s| s.health);
            (self.health(id) / most).clamp(0.0, 1.0)
        };
        let watched = &self.told.watched;
        let heroes = self.heroes().into_iter().filter(|id| {
            let is_watched = watched.iter().any(|(other, _)| other == id);
            !is_watched && self.strength(*id).is_some_and(|s| s.health > 1.0)
        });
        let heroes = heroes.filter_map(|id| {
            let name = self.stage.object(id)?.name.clone();
            Some((id, name, part(id)))
        });
        let others = watched
            .iter()
            .filter(|(id, _)| self.strength(*id).is_some());
        let others = others.filter(|(id, _)| self.health(*id) > 0.0 || self.is_down(*id));
        heroes
            .chain(others.map(|(id, name)| (*id, name.clone(), part(*id))))
            .collect()
    }

    /// Have the game wait until someone has chosen one of `options`. An application gets
    /// the number of it, from 0, and tells the rules.
    pub fn ask(&mut self, title: impl Into<String>, options: &[&str]) {
        let options: Vec<String> = options.iter().map(ToString::to_string).collect();
        if !options.is_empty() {
            let title = title.into();
            self.told.asks = Some(Question { title, options });
        }
    }

    /// What the game waits for.
    pub fn question(&self) -> Option<&Question> {
        self.told.asks.as_ref()
    }

    /// The question was answered, or doesn't matter any more.
    pub fn take_question(&mut self) -> Option<Question> {
        self.told.asks.take()
    }

    /// Make a sound that the level [has by that name](Self::sound_called), from a place,
    /// or for everyone.
    pub fn make_sound(&mut self, name: impl Into<String>, from: Option<Vec3>) {
        self.told.noises.push((name.into(), from));
    }

    /// Those since the last [`step`](Self::step).
    pub fn made_sounds(&self) -> &[(String, Option<Vec3>)] {
        &self.told.noises
    }

    /// Go to another level of an application that has several, by its number from 0. This
    /// one again starts it over.
    pub fn go_to(&mut self, level: usize) {
        self.told.goes_to = Some(level);
    }

    /// Where [`go_to`](Self::go_to) said to go.
    pub fn goes_to(&self) -> Option<usize> {
        self.told.goes_to
    }

    /// Which level of an application that has several this is, from 0.
    pub fn level(&self) -> usize {
        self.told.level
    }

    /// Say which level this is.
    pub fn set_level(&mut self, level: usize) {
        self.told.level = level;
    }

    /// Say which keys or buttons of an application's own went down and which are down,
    /// each with who did it: their place in [`heroes`](Self::heroes). That is for
    /// [`pressed`](Self::pressed) and [`is_held`](Self::is_held).
    pub fn set_keys(&mut self, pressed: Vec<(String, usize)>, held: Vec<(String, usize)>) {
        self.told.pressed = pressed;
        self.told.held = held;
    }

    /// The heroes whose players pressed what is called `key` since the last step.
    pub fn pressed(&self, key: &str) -> Vec<ObjectId> {
        let heroes = self.heroes();
        let all = self.told.pressed.iter().filter(|(name, _)| name == key);
        all.filter_map(|(_, at)| heroes.get(*at).copied()).collect()
    }

    /// Whether the player of a hero holds down what is called `key`.
    pub fn is_held(&self, who: ObjectId, key: &str) -> bool {
        let at = self.heroes().iter().position(|hero| *hero == who);
        let mut all = self.told.held.iter();
        at.is_some_and(|at| all.any(|(name, by)| name == key && *by == at))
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
        let object = self.stage.objects.iter_mut().find(|o| o.id == id);
        let Some(object) = object.filter(|o| !o.is_planted()) else {
            return false;
        };
        // Its numbers count along what it is attached to.
        // The placement already resolved the parent at exactly this frame.
        let by = at.base.inverse() * by;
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

    /// Take an object away, with all that is attached to it. A coin or an enemy doesn't
    /// count any more then. A hero leaves the game, but the last one can't. Returns whether
    /// it could be: nothing takes an arm off someone.
    pub fn remove(&mut self, id: ObjectId) -> bool {
        if self.walkers.contains(&id) {
            return self.leave(id);
        }
        let group = self.stage.group(id);
        if group.is_empty() || group.iter().any(|id| self.walkers.contains(id)) {
            return false;
        }
        if let Some(bodies) = &mut self.bodies {
            // A part of something loose goes only with all of it.
            if bodies.has(id) && bodies.whole(id) != id {
                return false;
            }
            bodies.forget(&group);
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
            assert!(!play.move_to(own, Vec3::ZERO));
        }
        assert!(!play.remove(hero), "nobody would be left");
        assert!(play.remove(crate_) && play.place_of(crate_).is_none());
        wait(&mut play, 0.1);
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
