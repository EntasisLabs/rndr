//! The animations of a player or an enemy, mixed by how fast it goes.

use super::blocks::{smooth, Limb, Pose, Reel};
use super::*;

/// Poses of an animation in each second.
const RATE: u32 = 30;
/// How long it takes to get into a jump, and out of it.
const LIFT: f32 = 0.1;
const LAND: f32 = 0.16;
/// Seconds of a punch that are used before the fist is drawn back, at most between
/// that and hitting, and after it.
const BACK: f32 = 0.2;
const DRAW: f32 = 0.7;
const AFTER: f32 = 0.35;

/// What [`Cast::perform`] shows for who is hit.
pub const FLINCH: &str = "flinch";

/// Words in the names of animations that go another way than ahead, or that only
/// get from one to the next.
const OTHERS: [&str; 14] = [
    "back",
    "backward",
    "backwards",
    "left",
    "right",
    "strafe",
    "turn",
    "turning",
    "to",
    "start",
    "stop",
    "crouch",
    "crouched",
    "injured",
];

/// A character and what it can do.
pub struct Cast {
    character: Character,
    /// By object, which bone it is.
    bones: HashMap<ObjectId, usize>,
    /// Which way it faces in its file, from +Z.
    front: f32,
    /// How it was before.
    still: Pose,
    /// How strong each shape of its face was then.
    face: Vec<f32>,
    idle: Option<Cycle>,
    walk: Option<Cycle>,
    run: Option<Cycle>,
    jump: Option<Cycle>,
    /// By a word in their names. `None` was looked for and isn't there.
    blows: HashMap<&'static str, Option<Blow>>,
    /// How it holds its arms up, and how much it does now.
    guard: Option<Cycle>,
    guards: f32,
    /// What else it can show, and which of it goes on, for how many seconds already.
    acts: HashMap<String, Option<Cycle>>,
    act: Option<(String, f32)>,
    /// Whether each bone is above the waist, and goes along with a punch on the way.
    upper: Vec<bool>,
    /// Where in `idle` it is, and in its stride, both from 0 to 1.
    rests: f32,
    stride: f32,
    /// How fast it goes.
    speed: f32,
    /// How much it is in the air, and where in the jump.
    air: f32,
    flight: f32,
}

/// A punch, and where in it the fist is furthest back and furthest ahead.
struct Blow {
    cycle: Cycle,
    draws: f32,
    hits: f32,
}

/// An animation on the spot.
struct Cycle {
    poses: Vec<Pose>,
    /// What it does with the face.
    face: face::Reel,
    seconds: f32,
    seamless: bool,
    /// How fast it would go over the floor, and which way.
    pace: f32,
    way: Vec3,
    /// What part of it to begin with, to be in step with another.
    ahead: f32,
    /// The part of it that is off the floor.
    flies: [f32; 2],
    /// Where in it a foot comes down.
    steps: Vec<f32>,
}

impl Cast {
    /// `feet` is where it is in `stage`, on `frame`, and `facing` the way.
    pub fn new(
        stage: &Document,
        character: Character,
        frame: u32,
        feet: Vec3,
        facing: Quat,
    ) -> Self {
        let mut still = stage.held(&character, frame);
        let back = facing.inverse();
        still[0].at = back * (still[0].at - feet);
        still[0].turn = back * still[0].turn;

        let mut slow = stage.clone();
        slow.fps = RATE;
        let words = ["idle", "walk", "run", "jump", "punch", "block"];
        let mut cycles = words.map(|word| find(&slow, &character, word));
        // Some are made facing another way, which their steps tell.
        let ways = [1, 2].map(|at| cycles[at].as_ref().and_then(Cycle::front));
        let front = ways[0].or(ways[1]).unwrap_or(0.0);
        let back = Quat::from_rotation_y(-front);
        let poses = cycles.iter_mut().flatten().flat_map(|c| &mut c.poses);
        for pose in poses.chain([&mut still]) {
            pose[0].at = back * pose[0].at;
            pose[0].turn = back * pose[0].turn;
        }
        let [idle, walk, mut run, jump, punch, guard] = cycles;
        if let (Some(walk), Some(run)) = (&walk, &mut run) {
            run.keep_step(walk, &character);
        }
        let model = &character.model;
        let waist = model.body().and_then(|body| body.spine.first().copied());
        // Bones come after what they are on.
        let mut upper = vec![waist.is_none(); model.bones.len()];
        for bone in 0..upper.len() {
            let on = model.bones[bone].parent;
            upper[bone] |= Some(bone) == waist || on.is_some_and(|on| upper[on]);
        }
        let punch = punch.map(|cycle| Blow::new(cycle, model));
        let bones = character.bones.iter().enumerate();
        let held = bones.filter(|(bone, _)| character.holds(stage, *bone));
        Self {
            bones: held.map(|(bone, id)| (*id, bone)).collect(),
            face: { character.morphs.iter() }
                .map(|track| track.at(frame as f32).x)
                .collect(),
            character,
            front,
            still,
            idle,
            walk,
            run,
            jump,
            blows: HashMap::from([("punch", punch)]),
            guard,
            guards: 0.0,
            acts: HashMap::new(),
            act: None,
            upper,
            rests: 0.0,
            stride: 0.0,
            speed: 0.0,
            air: 0.0,
            flight: 0.0,
        }
    }

    /// Which way it faces in its file, in radians from +Z.
    pub fn front(&self) -> f32 {
        self.front
    }

    pub fn bone(&self, id: ObjectId) -> Option<usize> {
        self.bones.get(&id).copied()
    }

    /// How its bones are in `stage` on `frame`, whatever put them there.
    pub fn held(&self, stage: &Document, frame: f32) -> Pose {
        stage.held(&self.character, frame as u32)
    }

    pub fn mix(&self, from: &Pose, to: &Pose, along: f32) -> Pose {
        self.character.mix(from, to, along)
    }

    pub fn missing(&self) -> Vec<&'static str> {
        let all = [
            ("idle", &self.idle),
            ("walk", &self.walk),
            ("run", &self.run),
            ("jump", &self.jump),
        ];
        let gone = all.into_iter().filter(|(_, cycle)| cycle.is_none());
        gone.map(|(name, _)| name).collect()
    }

    /// How fast it walks and runs, when it can do either.
    pub fn paces(&self) -> Option<[f32; 2]> {
        let tall = self.character.model.size().y;
        // A walk on tiptoe or a leap would make it hard to get anywhere.
        let pace = |cycle: &Cycle| cycle.pace.clamp(tall * 0.4, tall * 3.5);
        let [walk, run] = [&self.walk, &self.run].map(|c| c.as_ref().map(pace));
        let walk = walk.or(run.map(|run| run / 2.4))?;
        Some([walk, run.unwrap_or(walk * 1.8).max(walk * 1.3)])
    }

    /// Let time go by, at a speed over the ground, and with how much of its flight
    /// is behind it when it is in the air. Says when a foot came down, and how hard,
    /// from 0 to 1.
    pub fn go_on(&mut self, passed: f32, speed: f32, flight: Option<f32>) -> Option<f32> {
        if let Some(idle) = &self.idle {
            self.rests = (self.rests + passed / idle.seconds).fract();
        }
        if let Some((name, at)) = &mut self.act {
            *at += passed;
            let long = self.acts.get(name).and_then(Option::as_ref);
            let is_over = long.is_none_or(|act| *at >= act.seconds);
            let tall = self.character.model.size().y;
            if is_over || speed > tall * 0.3 || flight.is_some() {
                self.act = None;
            }
        }
        match flight {
            Some(flight) => {
                self.flight = flight;
                self.air = (self.air + passed / LIFT).min(1.0);
                None
            }
            None => {
                self.speed = speed;
                self.air = (self.air - passed / LAND).max(0.0);
                let [walk, run] = self.paces()?;
                let long = |cycle: &Option<Cycle>, pace: f32| {
                    cycle.as_ref().map(|cycle| cycle.seconds * pace)
                };
                let [walks, runs] = [long(&self.walk, walk), long(&self.run, run)];
                let along = ((speed - walk) / (run - walk)).clamp(0.0, 1.0);
                let long = match (walks, runs) {
                    (Some(walks), Some(runs)) => walks + (runs - walks) * along,
                    (one, other) => one.or(other).unwrap_or(1.0),
                };
                let by = passed * speed / long;
                let was = self.stride;
                self.stride = (was + by).fract();
                let runs = along > 0.5 && self.run.is_some();
                let cycle = if runs { &self.run } else { &self.walk };
                let cycle = cycle.as_ref().or(self.run.as_ref())?;
                // Shuffling into place isn't walking.
                let trod = speed > walk * 0.4 && cycle.treads(was + cycle.ahead, by);
                trod.then_some(0.5 + 0.5 * along)
            }
        }
    }

    /// Whether an animation shows its hits.
    pub fn can_strike(&self) -> bool {
        self.blows.values().any(Option::is_some)
    }

    /// Whether it has a hit of its own by that word.
    pub fn knows(&self, word: &str) -> bool {
        self.blows.get(word).is_some_and(Option::is_some)
    }

    /// Turn an animation to the way it goes.
    fn turned(&self, mut cycle: Cycle) -> Cycle {
        let back = Quat::from_rotation_y(-self.front);
        for pose in &mut cycle.poses {
            pose[0].at = back * pose[0].at;
            pose[0].turn = back * pose[0].turn;
        }
        cycle
    }

    fn look_for(&self, stage: &Document, word: &str) -> Option<Cycle> {
        let mut slow = stage.clone();
        slow.fps = RATE;
        Some(self.turned(find(&slow, &self.character, word)?))
    }

    /// Get ready to hit by the animation with `word` in its name.
    pub fn learn(&mut self, stage: &Document, word: &'static str) {
        if !self.blows.contains_key(word) {
            let cycle = self.look_for(stage, word);
            let blow = cycle.map(|cycle| Blow::new(cycle, &self.character.model));
            self.blows.insert(word, blow);
        }
    }

    /// Show the animation with `word` in its name once. Whether there is one.
    pub fn perform(&mut self, stage: &Document, word: &str) -> bool {
        if !self.acts.contains_key(word) {
            let cycle = self.look_for(stage, word);
            self.acts.insert(word.to_owned(), cycle);
        }
        let has = self.acts[word].is_some();
        if has {
            self.act = Some((word.to_owned(), 0.0));
        }
        has
    }

    /// Whether it shows one now.
    pub fn performs(&self) -> bool {
        self.act.is_some()
    }

    /// Hold the arms up, or not any more.
    pub fn guard(&mut self, guards: bool, passed: f32) {
        let to = if guards { 1.0 } else { 0.0 };
        self.guards += (to - self.guards).clamp(-passed * 8.0, passed * 8.0);
    }

    fn blow(&self, word: &str) -> Option<&Blow> {
        let own = self.blows.get(word).and_then(Option::as_ref);
        own.or_else(|| self.blows.get("punch")?.as_ref())
    }

    /// Mix a hit into `pose`. How far it is goes from 0 to 1 while the fist is drawn
    /// back, is 2 when it hits, and 3 at the end. On the way somewhere, the legs go
    /// on walking, unless it is a kick.
    pub fn strike(&self, pose: &mut Pose, (word, along): Swing) {
        let (Some(blow), Some(limbs)) = (self.blow(word), self.upper.get(..pose.len())) else {
            return;
        };
        let much = Blow::much(along);
        let walks = self.paces().map_or(0.0, |[walk, _]| self.speed / walk);
        let walks = if word == "punch" { walks } else { 0.0 };
        let legs = much * (1.0 - walks.max(self.air)).clamp(0.0, 1.0);
        let blow = blow.cycle.plain(blow.part(along), &self.character);
        for ((limb, blow), upper) in pose.iter_mut().zip(&blow).zip(limbs) {
            *limb = limb.to(*blow, if *upper { much } else { legs });
        }
    }

    /// How strong the shapes of its face are now that any of its animations move. One that
    /// has nothing to say about a shape leaves it to the others, so who blinks when standing
    /// does so on the way too.
    fn feels(&self, swing: Option<Swing>) -> impl Iterator<Item = (usize, f32)> {
        let mut face = self.face.clone();
        let mut moved = vec![false; face.len()];
        let mut mix = |cycle: &Cycle, along: f32, much: f32| {
            for (shape, strength) in cycle.face.part(along) {
                face[shape] += (strength - face[shape]) * much;
                moved[shape] = true;
            }
        };
        if let Some(idle) = &self.idle {
            mix(idle, self.rests, 1.0);
        }
        if let Some([walk, run]) = self.paces() {
            let slow = (self.speed / walk).clamp(0.0, 1.0);
            let fast = ((self.speed - walk) / (run - walk)).clamp(0.0, 1.0);
            let both = [(&self.walk, slow), (&self.run, slow * fast)];
            for (cycle, much) in both {
                if let Some(cycle) = cycle {
                    mix(cycle, (self.stride + cycle.ahead).fract(), much);
                }
            }
        }
        if let Some(jump) = &self.jump {
            let [from, to] = jump.flies;
            mix(
                jump,
                from + (to - from) * self.flight.min(0.999),
                smooth(self.air),
            );
        }
        for (name, act) in &self.acts {
            let Some(act) = act else { continue };
            // What is over leaves a face as it was.
            let at = self.act.as_ref().filter(|(now, _)| now == name);
            let much = at.map_or(0.0, |(_, at)| shown(act, *at));
            mix(act, at.map_or(0.0, |(_, at)| at / act.seconds), much);
        }
        if let Some(guard) = &self.guard {
            mix(guard, 0.4, smooth(self.guards));
        }
        let hits = swing.and_then(|(word, along)| Some((self.blow(word)?, along)));
        for blow in self.blows.values().flatten() {
            mix(&blow.cycle, 0.0, 0.0);
        }
        if let Some((blow, along)) = hits {
            mix(&blow.cycle, blow.part(along), Blow::much(along));
        }
        { face.into_iter().enumerate() }.filter(move |(shape, _)| moved[*shape])
    }

    /// Have its face in `stage` be as it is now.
    pub fn show_face(&self, stage: &mut Document, swing: Option<Swing>) {
        let bones = &self.character.bones;
        let mut all = stage.characters.iter_mut();
        let Some(shown) = all.find(|other| other.bones == *bones) else {
            return;
        };
        for (shape, strength) in self.feels(swing) {
            if let Some(track) = shown.morphs.get_mut(shape) {
                *track = face::still(strength.clamp(0.0, 1.0));
            }
        }
    }

    /// How it is now. The first bone is from the feet, facing +Z.
    pub fn pose(&self) -> Pose {
        let character = &self.character;
        let mix = |from: &Pose, to: &Pose, along: f32| character.mix(from, to, along);
        let idle = self
            .idle
            .as_ref()
            .map(|idle| idle.at(self.rests, character));
        let mut pose = idle.unwrap_or_else(|| self.still.clone());
        if let Some([walk, run]) = self.paces() {
            let step = |cycle: &Option<Cycle>| {
                let cycle = cycle.as_ref()?;
                Some(cycle.at(self.stride + cycle.ahead, character))
            };
            let slow = (self.speed / walk).clamp(0.0, 1.0);
            let fast = ((self.speed - walk) / (run - walk)).clamp(0.0, 1.0);
            let [walks, runs] = [step(&self.walk), step(&self.run)];
            let moves = match (walks, runs) {
                (Some(walks), Some(runs)) => Some(mix(&walks, &runs, fast)),
                (one, other) => one.or(other),
            };
            if let Some(moves) = moves {
                pose = mix(&pose, &moves, slow);
            }
        }
        if let Some(jump) = self.jump.as_ref().filter(|_| self.air > 0.0) {
            let [from, to] = jump.flies;
            let leap = jump.at(from + (to - from) * self.flight.min(0.999), character);
            pose = mix(&pose, &leap, smooth(self.air));
        }
        if let Some((name, at)) = &self.act {
            if let Some(act) = self.acts.get(name).and_then(Option::as_ref) {
                let much = shown(act, *at);
                let act = act.plain((at / act.seconds).clamp(0.0, 1.0), character);
                pose = mix(&pose, &act, much);
            }
        }
        if let Some(guard) = self.guard.as_ref().filter(|_| self.guards > 0.0) {
            // Once they are up in it.
            let held = guard.plain(0.4, character);
            for ((limb, held), upper) in pose.iter_mut().zip(&held).zip(&self.upper) {
                if *upper {
                    *limb = limb.to(*held, smooth(self.guards));
                }
            }
        }
        pose
    }
}

/// How much an animation that is `at` seconds in has taken over from what was before.
fn shown(act: &Cycle, at: f32) -> f32 {
    let soon = BLEND.min(act.seconds * 0.3).max(1e-3);
    smooth((at / soon).min((act.seconds - at) / soon).clamp(0.0, 1.0))
}

impl Blow {
    /// How much of it is seen when it is that far.
    fn much(along: f32) -> f32 {
        smooth((along * 2.5).clamp(0.0, 1.0)) * smooth((3.0 - along).clamp(0.0, 1.0))
    }

    fn new(cycle: Cycle, model: &Model) -> Self {
        let count = cycle.poses.len() - 1;
        let joints: Vec<Vec<Vec3>> = cycle.poses.iter().map(|p| joints(model, p)).collect();
        let ahead = |at: usize, bone: usize| joints[at][bone].z;
        let bones = 0..model.bones.len();
        let all = (0..=count).flat_map(|at| bones.clone().map(move |bone| (at, bone)));
        let furthest = all.max_by(|a, b| ahead(a.0, a.1).total_cmp(&ahead(b.0, b.1)));
        let (hits, fist) = furthest.unwrap_or_default();
        let before = hits.saturating_sub((DRAW * RATE as f32) as usize)..=hits;
        let draws = before.min_by(|a, b| ahead(*a, fist).total_cmp(&ahead(*b, fist)));
        let draws = draws.unwrap_or(0);
        let far = ahead(hits, fist) - ahead(draws, fist);
        // One that never reaches out hits somewhere on the way.
        let clear = far > model.size().y * 0.1 && hits < count;
        let [draws, hits] = if clear {
            [draws, hits].map(|at| at as f32 / count as f32)
        } else {
            [0.15, 0.4]
        };
        Self { cycle, draws, hits }
    }

    /// What part of the animation that is.
    fn part(&self, along: f32) -> f32 {
        let part = |seconds: f32| seconds / self.cycle.seconds;
        let stops = [
            (self.draws - part(BACK)).max(0.0),
            self.draws,
            self.hits,
            (self.hits + part(AFTER)).min(1.0),
        ];
        let along = along.clamp(0.0, 3.0);
        let from = (along as usize).min(2);
        stops[from] + (stops[from + 1] - stops[from]) * (along - from as f32)
    }
}

impl Cycle {
    /// With `leaps`, its way up is left out, since jumping does that.
    fn new(stage: &Document, character: &Character, clip: usize, leaps: bool) -> Option<Self> {
        let Reel {
            mut poses,
            step,
            seamless,
        } = stage.reel(character, clip).ok()?;
        let face = character.clips().nth(clip)?.1;
        let face = character.face_reel(face, stage.fps).ok()?;
        let joint = stage.joints(character).ok()?[0];
        let count = poses.len() - 1;
        let seconds = count as f32 / RATE as f32;
        // Take out how it gets ahead, and how it turns on the way.
        for (at, pose) in poses.iter_mut().enumerate() {
            let along = at as f32 / count as f32;
            let back = Quat::IDENTITY.slerp(step.turn, along).inverse();
            let root = &mut pose[0];
            root.at = back * (root.at - step.at * along);
            root.turn = back * root.turn;
        }
        // It sways about the middle of what bumps into things.
        let sum: Vec3 = poses[..count].iter().map(|pose| pose[0].at).sum();
        let off = (joint - sum / count as f32).with_y(0.0);
        for pose in &mut poses {
            pose[0].at += off;
        }

        let model = &character.model;
        let rest = model.bones.iter().map(|bone| bone.joint.y);
        let rest = rest.fold(f32::INFINITY, f32::min);
        let joints: Vec<Vec<Vec3>> = poses.iter().map(|p| joints(model, p)).collect();
        let lowest = |joints: &Vec<Vec3>| {
            let all = 0..joints.len();
            all.min_by(|a, b| joints[*a].y.total_cmp(&joints[*b].y))
        };
        let lowest: Vec<usize> = joints.iter().map(lowest).collect::<Option<_>>()?;
        // The foot that is down goes back as fast as the rest would go ahead.
        let steps = joints.windows(2).zip(&lowest);
        let slid = steps.map(|(at, low)| (at[0][*low] - at[1][*low]).with_y(0.0));
        let went = step.at.length();
        let (pace, way) = if went > model.size().y * 0.2 {
            (went / seconds, step.at)
        } else {
            let slid: Vec<Vec3> = slid.collect();
            let long: f32 = slid.iter().map(|slid| slid.length()).sum();
            (long / seconds, slid.into_iter().sum())
        };
        let ups = joints
            .iter()
            .zip(&lowest)
            .map(|(at, low)| at[*low].y - rest);
        let ups: Vec<f32> = ups.collect();
        let flies = |up: &f32| *up > model.size().y * 0.04;
        let first = ups.iter().position(flies);
        let last = ups.iter().rposition(flies);
        let flies = match (first, last) {
            (Some(first), Some(last)) if last > first => {
                [first, last].map(|at| at as f32 / count as f32)
            }
            _ => [0.3, 0.7],
        };
        if leaps {
            for (pose, up) in poses.iter_mut().zip(&ups) {
                pose[0].at.y -= up.max(0.0);
            }
        }
        Some(Self {
            poses,
            face,
            seconds,
            seamless,
            pace,
            way,
            ahead: 0.0,
            flies,
            steps: treads(model, &joints),
        })
    }

    /// Whether a foot comes down in the part of it from `from` on that is `by` long.
    fn treads(&self, from: f32, by: f32) -> bool {
        let mut steps = self.steps.iter();
        steps.any(|step| (step - from).rem_euclid(1.0) < by)
    }

    /// Which way it goes: ahead, back or to a side. `None` when it isn't clear.
    fn front(&self) -> Option<f32> {
        const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
        let clear = self.way.length() > self.pace * self.seconds * 0.5;
        let angle = self.way.x.atan2(self.way.z);
        (clear && angle.is_finite()).then(|| (angle / QUARTER).round() * QUARTER)
    }

    /// Its pose at a part of it. Whole numbers don't count.
    fn at(&self, along: f32, character: &Character) -> Pose {
        let along = along.rem_euclid(1.0);
        let pose = self.plain(along, character);
        // One that ends in another pose than it starts in gets back to that.
        let left = (1.0 - along) * self.seconds;
        let back = BLEND.min(self.seconds * 0.5);
        if self.seamless || left >= back {
            return pose;
        }
        character.mix(&pose, &self.poses[0], smooth(1.0 - left / back))
    }

    /// The same, however it ends.
    fn plain(&self, along: f32, character: &Character) -> Pose {
        let count = self.poses.len() - 1;
        let at = along * count as f32;
        let from = (at as usize).min(count - 1);
        character.mix(&self.poses[from], &self.poses[from + 1], at - from as f32)
    }

    /// Begin with the part where the limbs are most as they are when `other`
    /// begins, so that mixing the two doesn't cross the legs.
    fn keep_step(&mut self, other: &Self, character: &Character) {
        const TRIES: usize = 24;
        const LOOKS: usize = 8;
        let looks = |cycle: &Self, count: usize| -> Vec<Pose> {
            let at = (0..count).map(|i| i as f32 / count as f32);
            at.map(|at| cycle.at(at, character)).collect()
        };
        let (own, others) = (looks(self, TRIES), looks(other, LOOKS));
        let off = |ahead: usize| -> f32 {
            let pairs = others.iter().enumerate();
            let pairs = pairs.flat_map(|(look, pose)| {
                let own = &own[(ahead + look * TRIES / LOOKS) % TRIES];
                own.iter().zip(pose)
            });
            pairs
                .map(|(a, b): (&Limb, &Limb)| a.turn.angle_between(b.turn))
                .sum()
        };
        let best = (0..TRIES).min_by(|a, b| off(*a).total_cmp(&off(*b)));
        self.ahead = best.unwrap_or(0) as f32 / TRIES as f32;
    }
}

/// Where in an animation each foot comes down. Without legs that anyone can find,
/// or that are lifted, there are two steps in it.
fn treads(model: &Model, joints: &[Vec<Vec3>]) -> Vec<f32> {
    let count = joints.len() - 1;
    let body = model.body();
    let sides = body.iter().flat_map(|body| &body.sides);
    let steps = sides.filter_map(|side| {
        let foot = side.toes.unwrap_or(side.leg[2]);
        let high = |at: usize| {
            joints[at % count][foot]
                .y
                .min(joints[at % count][side.leg[2]].y)
        };
        let all = (0..count).map(high);
        let (low, top) = all.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, top), y| {
            (low.min(y), top.max(y))
        });
        let line = low + (top - low) * 0.2;
        // One that is never lifted takes no step.
        let lifts = top - low > model.size().y * 0.02;
        let down = (1..=count).find(|at| lifts && high(at - 1) > line && high(*at) <= line);
        Some((down? % count) as f32 / count as f32)
    });
    let steps: Vec<f32> = steps.collect();
    if steps.is_empty() {
        return vec![0.0, 0.5];
    }
    steps
}

/// Where the joints are in a pose.
fn joints(model: &Model, pose: &Pose) -> Vec<Vec3> {
    let mut places: Vec<Place> = Vec::new();
    for (bone, limb) in model.bones.iter().zip(pose) {
        let on = bone.parent.map_or(Place::SCENE, |on| places[on]);
        places.push(on.on(limb.at, limb.turn));
    }
    places.into_iter().map(|place| place.at).collect()
}

/// The animation that does best for `word`.
fn find(stage: &Document, character: &Character, word: &str) -> Option<Cycle> {
    let names = character.clips().enumerate();
    let fits = names.filter_map(|(at, (name, _, _))| Some((rank(name, word)?, at)));
    let mut fits: Vec<(usize, usize)> = fits.collect();
    fits.sort_unstable();
    let mut reels = fits.into_iter();
    reels.find_map(|(_, clip)| Cycle::new(stage, character, clip, word == "jump"))
}

/// How well an animation called `name` does for `word`. Less is better.
fn rank(name: &str, word: &str) -> Option<usize> {
    let mut words: Vec<String> = vec![String::new()];
    let mut last = ' ';
    for c in name.chars() {
        // "WalkingBack" is two words.
        if !c.is_alphabetic() || c.is_uppercase() && last.is_lowercase() {
            words.push(String::new());
        }
        if let (true, Some(word)) = (c.is_alphabetic(), words.last_mut()) {
            word.extend(c.to_lowercase());
        }
        last = c;
    }
    words.retain(|word| !word.is_empty());
    // Those of who is hit are something else.
    let gets = |w: &String| {
        w.contains("react") || ["get", "receive", "recieve", "hurt"].contains(&w.as_str())
    };
    let is_hit = words.iter().any(gets);
    if word == "punch" {
        let known = ["punch", "attack", "hit"];
        let which = known
            .iter()
            .position(|k| words.iter().any(|w| w.starts_with(k)))?;
        return (!is_hit).then_some(which * 100 + words.len());
    }
    if word == FLINCH {
        // One that is only called "Hit" can be either.
        let only = words.first().is_some_and(|w| w == "hit") && {
            words[1..].iter().all(|w| w.len() == 1)
        };
        return is_hit
            .then_some(words.len())
            .or(only.then_some(100 + words.len()));
    }
    if !["idle", "walk", "run", "jump"].contains(&word) {
        let word = word.trim().to_lowercase().replace(['_', '-'], " ");
        let known = [word.as_str(), if word == "block" { "guard" } else { &word }];
        let which = known.iter().position(|k| {
            let is_one = words.iter().any(|w| w.starts_with(k));
            !k.is_empty() && (is_one || words.join(" ").contains(k))
        })?;
        return Some(which * 100 + words.len());
    }
    let known: &[&str] = match word {
        "idle" => &["idle", "stand", "standing", "breathing"],
        "walk" => &["walk", "walking", "walkcycle"],
        "run" => &["run", "running", "jog", "jogging", "sprint", "runcycle"],
        _ => &["jump", "jumping", "leap"],
    };
    let which = known.iter().position(|k| words.iter().any(|w| w == k))?;
    let other = words.iter().any(|w| OTHERS.contains(&w.as_str()));
    // The jump of "Running Jump" isn't a run.
    let jump = word != "jump" && words.iter().any(|w| w.starts_with("jump"));
    (!other && !jump).then_some(words.len() * 10 + which)
}

#[cfg(test)]
mod tests {
    use super::{rank, FLINCH};

    #[test]
    fn animations_are_known_by_the_words_in_their_names() {
        let best = |word: &str, names: &[&'static str]| {
            let known = names.iter().filter_map(|n| Some((rank(n, word)?, *n)));
            known.min().map(|(_, name)| name)
        };
        let names = [
            "Idle To Walk",
            "WalkingBack",
            "Armature|Walking_01",
            "Walk",
            "Drunk Run Forward",
            "Running",
            "Running Jump",
            "Left Strafe Walk",
            "Breathing Idle",
            "Trunk",
        ];
        assert_eq!(best("idle", &names), Some("Breathing Idle"));
        assert_eq!(best("walk", &names), Some("Walk"));
        assert_eq!(best("walk", &names[..3]), Some("Armature|Walking_01"));
        assert_eq!(best("run", &names), Some("Running"));
        assert_eq!(best("jump", &names), Some("Running Jump"));
        assert_eq!(best("punch", &names), None);
        let names = ["Hit React", "HitReaction", "Sword_Attack1", "Get Punched"];
        assert_eq!(best("punch", &names), Some("Sword_Attack1"));
        let names = ["Attack", "Punch_Left", "Robot|Punch"];
        assert_eq!(best("punch", &names[..2]), Some("Punch_Left"));
        // As one free pack has them.
        let names = [
            "Hit_A",
            "Melee_1H_Attack_Slice_Horizontal",
            "Melee_Unarmed_Attack_Punch_A",
        ];
        assert_eq!(best("punch", &names), Some(names[2]));
        assert_eq!(best("slice_horizontal", &names), Some(names[1]));
        assert_eq!(best(FLINCH, &names), Some("Hit_A"));
        assert_eq!(
            best(FLINCH, &["Hit_A", "Hit React", "01"]),
            Some("Hit React")
        );
        assert_eq!(best("run", &["Trunk", "Prune", "Dying"]), None);
        let names = ["Roundhouse Kick", "SwordSlash", "RecieveHit", "Guard_Up"];
        assert_eq!(best("kick", &names), Some("Roundhouse Kick"));
        assert_eq!(best("sword slash", &names), Some("SwordSlash"));
        assert_eq!(best("block", &names), Some("Guard_Up"));
        assert_eq!(best(FLINCH, &names), Some("RecieveHit"));
        assert_eq!(best("dance", &names), None);
        assert_eq!(
            best("walk", &["CharacterArmature|Walk"]),
            Some("CharacterArmature|Walk")
        );
    }
}
