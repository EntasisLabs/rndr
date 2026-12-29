//! What makes a scene a game: coins to take, dangers to avoid, and a goal.

use serde::{Deserialize, Serialize};

use super::*;

#[cfg(test)]
mod tests;

/// How often it can get hurt before the game is lost.
const LIVES: u32 = 3;
/// Seconds from getting hurt to going on, and how long nothing hurts then.
const DOWN: f32 = 2.0;
const SAFE: f32 = 2.0;
/// How long a door takes to get out of the way.
const OPENING: f32 = 0.8;
/// Seconds between showing and not showing who can't be hurt. More than three
/// flashes a second can harm people.
pub const BLINK: f32 = 0.18;
/// How fast it is thrown back and up by what hurts, in heights a second.
const BACK: f32 = 2.2;
const UP: f32 = 1.9;
/// Seconds from beating the last enemy to having won by that. It is worth seeing.
const SAVOUR: f32 = 1.4;
/// Seconds in the air that are a fall, and not a step down.
const FALL: f32 = 0.12;

/// Whether a game still goes on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// It does.
    #[default]
    Playing,
    /// The goal was reached. Without one, the last coin was taken, and without coins
    /// the last enemy was beaten.
    Won,
    /// No lives are left.
    Lost,
}

/// Something that happened in a [`Play::step`]. There can be more of them later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum PlayEvent {
    /// A coin was taken.
    Coin,
    /// A hero was knocked out by a danger or an enemy, which cost a life.
    Hurt,
    /// A checkpoint was reached that wasn't the last one already.
    Checkpoint,
    /// The last coin opened a door, or several.
    Door,
    /// The goal was reached.
    Won,
    /// The last life was lost, a moment ago.
    Lost,
    /// The player jumped.
    Jumped,
    /// The player came down on something.
    Landed,
    /// The player threw a punch, which may hit nobody.
    Punched,
    /// An enemy was hit.
    Struck,
    /// An enemy was hit for the last time.
    Beaten,
    /// An enemy saw the player.
    Noticed,
    /// A foot of a character came down, of the player or of an enemy.
    Stepped,
    /// Something loose hit something, or someone limp did.
    Bumped,
    /// A danger that the timeline moves was at its fastest, as a hammer is on its way
    /// through the middle.
    Swung,
    /// A hero was hit, and has some health left.
    Hit,
    /// A hero kept most of a hit off.
    Blocked,
    /// A hero who was knocked out goes on.
    Revived,
    /// People have [said](Play::talk) all they had to say.
    Talked,
}

impl PlayEvent {
    /// Every one there is.
    pub const ALL: [Self; 19] = [
        Self::Coin,
        Self::Hurt,
        Self::Checkpoint,
        Self::Door,
        Self::Won,
        Self::Lost,
        Self::Jumped,
        Self::Landed,
        Self::Punched,
        Self::Struck,
        Self::Beaten,
        Self::Noticed,
        Self::Stepped,
        Self::Bumped,
        Self::Swung,
        Self::Hit,
        Self::Blocked,
        Self::Revived,
        Self::Talked,
    ];
}

/// A [`PlayEvent`] with more about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Happening {
    /// What it was.
    pub event: PlayEvent,
    /// Where it was: the middle of what was taken or hit, or the feet of who did it.
    pub at: Vec3,
    /// How hard it was, from 0 to 1.
    pub hard: f32,
    /// Which hero or enemy did it, or had it done to them, if anyone.
    pub who: Option<ObjectId>,
}

/// How a game stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Score {
    /// How many coins were taken.
    pub coins: u32,
    /// How many there were at the start.
    pub all_coins: u32,
    /// How many enemies were beaten.
    pub beaten: u32,
    /// How many there were at the start.
    pub all_enemies: u32,
    /// Lives that are left. A scene without dangers and enemies has none to lose.
    pub lives: Option<u32>,
    /// Whether it is won or lost.
    pub phase: Phase,
    /// How long it took until now, or until it ended.
    pub seconds: f32,
    /// Whether there is anything to take, beat, avoid or reach. If not, the scene is
    /// only for walking around in.
    pub is_game: bool,
}

/// Where to go on from.
#[derive(Clone, Copy)]
struct Spot {
    /// Where its feet were.
    feet: Vec3,
    facing: f32,
    /// What that was at, and how far from its middle. It may have moved since.
    by: Option<(ObjectId, Vec3)>,
    /// It could stand there. Otherwise a better place may come.
    stood: bool,
}

pub(super) struct Rules {
    /// The document, what was picked and the frame, to start over from.
    start: (Document, Option<ObjectId>, f32),
    score: Score,
    events: Vec<PlayEvent>,
    /// The same, with more about each.
    happened: Vec<Happening>,
    /// The coins that are left, each as what the rest of it is attached to.
    coins: HashSet<ObjectId>,
    /// Without a goal, the last coin wins.
    has_goal: bool,
    doors: Vec<ObjectId>,
    /// Doors on their way down, with how far they still go.
    opening: Vec<(ObjectId, f32)>,
    /// How far down each door goes in a second.
    speeds: HashMap<ObjectId, f32>,
    checkpoint: Option<ObjectId>,
    spot: Spot,
    /// Seconds until it is won.
    wins: Option<f32>,
    /// Only the application says when it is won.
    keeps_going: bool,
    /// The application said how many lives there are.
    own_lives: bool,
}

impl Rules {
    pub fn new(
        start: (Document, Option<ObjectId>, f32),
        own: &HashSet<ObjectId>,
        enemies: usize,
        feet: Vec3,
        facing: f32,
    ) -> Self {
        let stage = &start.0;
        let all = |role: Role| -> HashSet<ObjectId> {
            let there = stage.objects.iter().map(|o| o.id);
            let there = there.filter(|id| !own.contains(id) && is_body(stage, *id));
            let such = there.filter(|id| stage.role(*id) == role);
            such.map(|id| whole(stage, id, role)).collect()
        };
        let coins = all(Role::Coin);
        let dangers = enemies > 0 || !all(Role::Danger).is_empty();
        let has_goal = !all(Role::Goal).is_empty();
        let score = Score {
            all_coins: coins.len() as u32,
            all_enemies: enemies as u32,
            lives: dangers.then_some(LIVES),
            is_game: dangers || !coins.is_empty() || has_goal,
            ..Score::default()
        };
        Self {
            score,
            events: Vec::new(),
            happened: Vec::new(),
            doors: all(Role::Door).into_iter().collect(),
            coins,
            has_goal,
            opening: Vec::new(),
            speeds: HashMap::new(),
            checkpoint: None,
            spot: Spot {
                feet,
                facing,
                by: None,
                stood: true,
            },
            wins: None,
            keeps_going: false,
            own_lives: false,
            start,
        }
    }

    /// Forget what happened in the last step.
    pub fn begin(&mut self) {
        self.events.clear();
        self.happened.clear();
    }

    /// There is one more to beat.
    pub fn expect_enemy(&mut self) {
        self.score.all_enemies += 1;
        self.wins = None;
        self.expect_danger();
    }

    /// There is something that costs lives.
    pub fn expect_danger(&mut self) {
        self.score.is_game = true;
        if !self.own_lives {
            self.score.lives = self.score.lives.or(Some(LIVES));
        }
    }

    /// There is a goal, so the last coin or enemy doesn't win.
    pub fn expect_goal(&mut self) {
        self.has_goal = true;
        self.score.is_game = true;
        self.wins = None;
    }

    /// There is one more door for the last coin to open.
    pub fn expect_door(&mut self, door: ObjectId) {
        self.doors.push(door);
    }

    /// One wasn't beaten, and is gone. The others may have been beaten already.
    pub fn forget_enemy(&mut self) {
        self.score.all_enemies = self.score.all_enemies.saturating_sub(1);
        if self.score.beaten > 0 {
            self.count_beaten();
        }
    }

    /// Have it be won soon, if the last enemy was beaten and that is what wins.
    fn count_beaten(&mut self) {
        let is_last = self.score.beaten == self.score.all_enemies && !self.keeps_going;
        if is_last && !self.has_goal && self.score.all_coins == 0 && !self.is_over() {
            self.wins = Some(SAVOUR);
        }
    }

    /// There is one more to take.
    pub fn expect_coin(&mut self, coin: ObjectId) {
        if self.coins.insert(coin) {
            self.score.all_coins += 1;
            self.score.is_game = true;
            self.wins = None;
        }
    }

    /// What it was made from.
    pub fn start(&self) -> &(Document, Option<ObjectId>, f32) {
        &self.start
    }

    /// Whether it goes on.
    pub fn plays(&self) -> bool {
        self.score.phase == Phase::Playing
    }

    /// Whether it is won or lost, or will be in a moment.
    pub fn is_over(&self) -> bool {
        self.score.phase != Phase::Playing || self.wins.is_some()
    }
}

/// Whether the player can touch it. The body of a character is found by its first
/// bone.
pub fn is_body(stage: &Document, id: ObjectId) -> bool {
    let bone = stage.object(id).is_none_or(|o| o.shape == Shape::Bone);
    !bone || stage.characters.iter().any(|c| c.bones[0] == id)
}

/// All that is one coin or one door with `id` is attached to this.
pub fn whole(stage: &Document, id: ObjectId, role: Role) -> ObjectId {
    // A bone can't go without the rest of its character.
    let free = |o: &&Object| o.shape != Shape::Bone || is_body(stage, o.id);
    let own = stage.chain(Some(id)).filter(|o| o.role == role);
    let held = stage.chain(Some(id)).take_while(free);
    let top = own.filter(free).last().or(held.last());
    top.map_or(id, |o| o.id)
}

impl Play {
    /// How the game stands.
    pub fn score(&self) -> Score {
        self.rules.score
    }

    /// What happened in the last [`step`](Self::step), in order.
    pub fn events(&self) -> &[PlayEvent] {
        &self.rules.events
    }

    /// Play again from the start, with everything back where it was.
    pub fn start_over(&mut self) {
        let (document, picked, frame) = &self.rules.start;
        // It is what it was made from, so it can be made again.
        if let Some(mut new) = Self::new(document, *picked, *frame) {
            new.away = self.away;
            new.set_level(self.level());
            new.count_lines_from(self);
            *self = new;
        }
    }

    /// The same as [`Self::events`], each with where it was and how hard.
    pub fn happened(&self) -> &[Happening] {
        &self.rules.happened
    }

    pub(super) fn tell(&mut self, event: PlayEvent, at: Vec3) {
        self.tell_of(event, at, 1.0, None);
    }

    pub(super) fn tell_of(&mut self, event: PlayEvent, at: Vec3, hard: f32, who: Option<ObjectId>) {
        let hard = hard.clamp(0.0, 1.0);
        self.rules.events.push(event);
        self.rules.happened.push(Happening {
            event,
            at,
            hard,
            who,
        });
    }

    /// The sound on the timeline.
    pub fn sound(&self) -> Option<&SoundTrack> {
        self.stage.sound()
    }

    /// The second of the timeline that it is, and the one at which that starts
    /// over.
    pub fn playhead(&self) -> [f64; 2] {
        let fps = f64::from(self.stage.fps);
        [f64::from(self.frame), f64::from(self.stage.last_frame)].map(|frame| frame / fps)
    }

    /// Without a checkpoint it goes on from here, on what the first hero stands on.
    pub(super) fn mark_start(&mut self) {
        let feet = self.heroes[0].feet;
        self.rules.spot.feet = feet;
        let on = self.heroes[0]
            .ground
            .as_ref()
            .and_then(|on| Some(on.as_ref()?.id));
        let placed = on.and_then(|on| self.stage.placed(on, self.frame));
        let by = on.zip(placed.map(|on| feet - on.cube.position));
        self.rules.spot.by = by;
    }

    /// While nothing can hurt a hero, a danger is as solid for them as it looks.
    /// Otherwise it could be walked through then.
    pub(super) fn fence(&self, at: usize, solids: &mut Vec<Solid>, others: &[Solid]) {
        if !self.can_be_hurt(at) {
            let dangers = others.iter().filter(|o| self.is(o.id, Role::Danger));
            solids.extend(dangers.cloned());
        }
    }

    fn is(&self, id: ObjectId, role: Role) -> bool {
        self.stage.role(id) == role
    }

    /// What follows from where the heroes are now, `passed` seconds after the last
    /// time. `others` is all that isn't solid.
    pub(super) fn judge(&mut self, passed: f32, others: &[Solid]) {
        // Nothing happens before the first step.
        if passed <= 0.0 {
            return;
        }
        for at in self.here() {
            let hero = &mut self.heroes[at];
            if hero.ground.is_none() {
                hero.air += passed;
            } else if std::mem::take(&mut hero.air) > FALL {
                let (feet, who) = (hero.feet, Some(hero.player));
                self.tell_of(PlayEvent::Landed, feet, 1.0, who);
            }
        }
        self.lower_doors(passed);
        if self.rules.score.phase != Phase::Playing {
            return;
        }
        if self.is_talking() {
            // The rest of it waits.
            for at in self.here() {
                self.recovers(at, passed);
            }
            return;
        }
        if let Some(left) = &mut self.rules.wins {
            *left -= passed;
            if *left <= 0.0 {
                self.win();
            }
            return;
        }
        self.rules.score.seconds += passed;
        for at in self.here() {
            if self.rules.score.phase == Phase::Playing && self.recovers(at, passed) {
                self.judge_one(at, others);
            }
        }
    }

    /// Have a hero get over what happened to them. Whether they are up and about.
    fn recovers(&mut self, at: usize, passed: f32) -> bool {
        let health = &mut self.heroes[at].health;
        match health {
            Health::Hurt(left) => {
                *left -= passed;
                if *left <= 0.0 {
                    self.get_up(at);
                }
                return false;
            }
            Health::Out => return false,
            Health::Safe(left) | Health::Reels(left) => {
                *left -= passed;
                if *left <= 0.0 {
                    *health = Health::Well;
                }
            }
            Health::Well => {}
        }
        true
    }

    fn judge_one(&mut self, at: usize, others: &[Solid]) {
        let touching = self.heroes[at].touching.clone();
        let who = Some(self.heroes[at].player);
        let coins = touching.iter().filter(|id| self.is(**id, Role::Coin));
        let coins: Vec<_> = coins
            .map(|id| whole(&self.stage, *id, Role::Coin))
            .collect();
        for coin in coins {
            // Two parts of it can be touched at once.
            if self.rules.coins.remove(&coin) {
                let placed = self.stage.placed(coin, self.frame);
                let place = placed.map_or(self.heroes[at].feet, |placed| placed.cube.position);
                self.take_away(coin);
                self.rules.score.coins += 1;
                self.tell_of(PlayEvent::Coin, place, 1.0, who);
                if self.rules.coins.is_empty() {
                    self.open_doors();
                    if !self.rules.has_goal && !self.rules.keeps_going {
                        self.win();
                    }
                }
            }
        }
        for id in touching {
            match self.stage.role(id) {
                Role::Checkpoint => self.remember(at, id),
                Role::Goal if self.rules.score.phase == Phase::Playing => {
                    self.win();
                }
                _ => {}
            }
        }
        if self.can_be_hurt(at) {
            let hero = &self.heroes[at];
            let hurts = hero.touching.iter().find(|id| self.is(**id, Role::Danger));
            let danger = others.iter().find(|o| Some(&o.id) == hurts);
            if let Some(danger) = danger {
                let out = danger.away_from(hero.feet, hero.ends(), hero.wide);
                self.knock_out(at, out.unwrap_or_default());
            }
        }
    }

    /// Out of the picture, the shadows and the way, with all that is attached.
    pub(super) fn take_away(&mut self, id: ObjectId) {
        // It fails only for what isn't there, or for a bone of someone else.
        let _ = self.stage.apply(Edit::Remove(id));
    }

    /// Have it be won, unless it is over already.
    pub fn win(&mut self) {
        if self.rules.score.phase != Phase::Playing {
            return;
        }
        self.rules.score.phase = Phase::Won;
        self.tell(PlayEvent::Won, self.lead().feet);
    }

    /// Have it be lost, unless it is over already.
    pub fn lose(&mut self) {
        if self.rules.score.phase == Phase::Playing {
            self.rules.score.phase = Phase::Lost;
            self.tell(PlayEvent::Lost, self.lead().feet);
        }
    }

    /// Have it only be won by [`win`](Self::win) or a goal, and not by the last coin or
    /// enemy. Then more can come.
    pub fn keep_going(&mut self) {
        self.rules.keeps_going = true;
        self.rules.score.is_game = true;
        self.rules.wins = None;
    }

    /// How often a hero can be knocked out until the last time. All of them share those
    /// lives. `None` is always.
    pub fn set_lives(&mut self, lives: Option<u32>) {
        self.rules.score.lives = lives;
        self.rules.own_lives = true;
        self.rules.score.is_game = true;
    }

    /// Give the heroes one more life, in a game that has lives.
    pub fn give_life(&mut self) {
        if let Some(lives) = &mut self.rules.score.lives {
            *lives = lives.saturating_add(1);
        }
    }

    /// These coins are gone, and nobody took them.
    pub(super) fn forget_coins(&mut self, gone: &HashSet<ObjectId>) {
        let rules = &mut self.rules;
        let before = rules.coins.len();
        rules.coins.retain(|coin| !gone.contains(coin));
        rules.score.all_coins -= (before - rules.coins.len()) as u32;
        if before > 0 && rules.coins.is_empty() {
            // One that is only there to make more of wins nothing.
            let wins = !rules.has_goal && !rules.keeps_going && rules.score.coins > 0;
            self.open_doors();
            if wins {
                self.win();
            }
        }
    }

    fn remember(&mut self, at: usize, id: ObjectId) {
        let whole = whole(&self.stage, id, Role::Checkpoint);
        let new = self.rules.checkpoint != Some(whole);
        if new {
            self.rules.checkpoint = Some(whole);
            let (feet, who) = (self.heroes[at].feet, Some(self.heroes[at].player));
            self.tell_of(PlayEvent::Checkpoint, feet, 1.0, who);
        }
        if !new && self.rules.spot.stood {
            return;
        }
        let Some(placed) = self.stage.placed(id, self.frame) else {
            return;
        };
        let middle = placed.cube.position;
        let stood = self.heroes[at].ground.is_some();
        // Passing it in the air, the way down from its middle is best.
        let feet = if stood {
            self.heroes[at].feet
        } else {
            middle.with_y(self.heroes[at].feet.y)
        };
        self.rules.spot = Spot {
            feet,
            facing: self.heroes[at].facing,
            by: Some((id, feet - middle)),
            stood,
        };
    }

    /// An enemy at `at` was hit for the last time.
    pub(super) fn beaten(&mut self, at: Vec3, who: Option<ObjectId>) {
        self.tell_of(PlayEvent::Beaten, at, 1.0, who);
        self.rules.score.beaten += 1;
        self.rules.count_beaten();
    }

    /// Have a hero be knocked out and thrown `out`, or back when that is no way at all.
    pub(super) fn knock_out(&mut self, at: usize, out: Vec3) {
        let hero = &mut self.heroes[at];
        let out = out.with_y(0.0).try_normalize();
        hero.speed = (out.unwrap_or(-hero.front()) * BACK).with_y(UP) * hero.tall;
        hero.ground = None;
        hero.health = Health::Hurt(DOWN);
        hero.left = 0.0;
        hero.guards = false;
        let (feet, who) = (hero.feet, Some(hero.player));
        if let Some(lives) = &mut self.rules.score.lives {
            *lives = lives.saturating_sub(1);
        }
        self.tell_of(PlayEvent::Hurt, feet, 1.0, who);
        self.go_limp(at);
    }

    /// The moment after getting hurt is over.
    fn get_up(&mut self, at: usize) {
        if self.rules.score.lives == Some(0) {
            self.heroes[at].health = Health::Out;
            // Another one may win it, or help.
            let mut here = self.here().into_iter();
            if here.all(|at| self.heroes[at].health == Health::Out) {
                self.lose();
            }
            return;
        }
        // Next to someone who still stands, or else at the checkpoint.
        let mut others = self.here().into_iter().filter(|other| *other != at);
        let friend = others.find(|other| self.heroes[*other].is_up());
        let spot = self.rules.spot;
        let by = spot.by.and_then(|(id, off)| {
            let placed = self.stage.placed(id, self.frame)?;
            Some(placed.cube.position + off)
        });
        let (feet, facing) = match friend.map(|other| &self.heroes[other]) {
            Some(friend) => (friend.feet, friend.facing),
            None => (by.unwrap_or(spot.feet), spot.facing),
        };
        let hero = &mut self.heroes[at];
        hero.feet = feet.with_y(feet.y.max(0.0));
        hero.facing = facing;
        self.stand_up(at);
        if self.heroes.len() == 1 {
            let hero = &self.heroes[at];
            self.camera.yaw = hero.facing + std::f32::consts::PI;
            self.camera.target = hero.feet + Vec3::Y * hero.tall * EYES;
            self.turned = f32::INFINITY;
        }
    }

    /// Have a hero who lies there go on where their feet are.
    pub(super) fn stand_up(&mut self, at: usize) {
        self.get_well(at);
        let hero = &mut self.heroes[at];
        hero.health = Health::Safe(SAFE);
        hero.left = hero.strength.health;
        hero.air = 0.0;
        hero.off_ground = 0.0;
        hero.touching.clear();
        let (feet, who) = (hero.feet, Some(hero.player));
        self.tell_of(PlayEvent::Revived, feet, 1.0, who);
    }

    /// Have every door go down into the floor, as the last coin does.
    pub fn open_doors(&mut self) {
        let mut doors = std::mem::take(&mut self.rules.doors);
        // Some may have been taken out.
        doors.retain(|door| self.stage.object(*door).is_some());
        if doors.is_empty() {
            return;
        }
        self.tell(PlayEvent::Door, self.lead().feet);
        let places = self.stage.places(self.frame);
        for door in doors {
            let parts = self.stage.group(door);
            let [mut low, mut high] = [f32::INFINITY, f32::NEG_INFINITY];
            for object in &mut self.stage.objects {
                if !parts.contains(&object.id) {
                    continue;
                }
                let cube = object.placed(self.frame, places[&object.id], Quat::IDENTITY);
                let solid = Solid::new(object.id, &cube.cube);
                low = low.min(solid.at.y - solid.reach().y);
                high = high.max(solid.at.y + solid.reach().y);
                // It neither takes anyone along nor lands on them.
                if object.role == Role::Door {
                    object.role = Role::Scenery;
                }
            }
            let far = (high - low).max(0.01);
            self.rules.speeds.insert(door, far / OPENING);
            self.rules.opening.push((door, far));
        }
    }

    fn lower_doors(&mut self, passed: f32) {
        if self.rules.opening.is_empty() {
            return;
        }
        let places = self.stage.places(self.frame);
        for (id, left) in std::mem::take(&mut self.rules.opening) {
            let by = passed * self.rules.speeds[&id];
            if by >= left {
                self.take_away(id);
                continue;
            }
            let door = self.stage.objects.iter_mut().find(|o| o.id == id);
            if let Some(door) = door {
                // Its numbers count along what it is attached to.
                let on = door.parent.map_or(Place::SCENE, |p| places[&p]);
                let down = on.turn.inverse() * Vec3::NEG_Y * by;
                door.position.map(|at| at + down);
                self.rules.opening.push((id, left - by));
            }
        }
    }

    /// Whether a hero is seen, which goes on and off while nothing hurts them.
    fn is_shown(&self, at: usize) -> bool {
        match self.heroes[at].health {
            Health::Safe(left) if self.rules.score.phase == Phase::Playing => {
                (((SAFE - left) / BLINK) as u32).is_multiple_of(2)
            }
            _ => true,
        }
    }

    /// Leave a hero out of the picture for a moment, when they blink.
    /// The same goes for enemies that are about to be gone.
    pub(super) fn blink(&self, scene: &mut Scene3d) {
        let mut hidden: HashSet<ObjectId> = self.enemies.hidden().collect();
        for at in self.here().into_iter().filter(|at| !self.is_shown(*at)) {
            hidden.extend(&self.heroes[at].own);
        }
        if hidden.is_empty() {
            return;
        }
        let mut own = Vec::new();
        for (at, object) in self.stage.objects.iter().enumerate() {
            if hidden.contains(&object.id) {
                // A bone itself is never seen.
                scene.cubes[at].shape = Shape::Bone;
                own.push(at);
            }
        }
        scene.skins.retain(|skin| !own.contains(&skin.bones[0]));
    }
}
