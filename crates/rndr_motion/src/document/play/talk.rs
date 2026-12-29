//! People who talk: what they say, how their faces move, and who looks at whom.

use super::figure::about;
use super::*;
use crate::morph::plain;
use crate::scene::Skin;
use crate::sound::SoundTrack;
use crate::speech::{Mouth, Speech};

#[cfg(test)]
mod tests;

/// Seconds from the end of a recording to the next line, and that anyone gets to read a line,
/// for all of it and for each letter.
const BREATH: f32 = 0.35;
const READS: f32 = 1.3;
const LETTER: f32 = 0.055;
/// What is held down to go somewhere, which doesn't go on to the next line.
const GOES: [&str; 5] = ["up", "left", "down", "right", "run"];
/// A press this soon was meant for something else.
const TOO_SOON: f32 = 0.35;
/// How far a head turns, to the side, up and down.
const NECK: [f32; 3] = [1.1, 0.35, 0.45];
/// How far eyes do, to the side, and up and down.
const EYEBALL: [f32; 2] = [0.4, 0.2];
/// Nobody looks at what is further round than this, or further away, in their heights.
const BEHIND: f32 = 2.3;
const FAR: f32 = 12.0;
/// How soon a head and eyes get there. Eyes are first.
const TURNS: f32 = 9.0;
const DARTS: f32 = 28.0;
/// How much of the way eyes leave to the head, to the side, and up and down.
const LEADS: Vec2 = Vec2::new(0.88, 0.55);
/// Bodies of those who stand turn until they are this far off.
const FACES: f32 = 0.3;

/// How someone feels about what they say, which shows on a face that has shapes for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Feeling {
    /// They smile.
    Happy,
    /// The corners of the mouth go down.
    Sad,
    /// The brows go down.
    Angry,
    /// The brows go up in the middle.
    Worried,
    /// The eyes are wide open.
    Surprised,
}

impl Feeling {
    const ALL: [Self; 5] = [
        Self::Happy,
        Self::Sad,
        Self::Angry,
        Self::Worried,
        Self::Surprised,
    ];
}

/// Something that someone says. See [`Play::talk`].
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    who: ObjectId,
    words: String,
    voice: Option<String>,
    feels: Option<Feeling>,
    to: Option<ObjectId>,
}

impl Line {
    /// `who` says `words`. That can be a hero, an enemy, any other character, or a thing
    /// such as a radio.
    pub fn new(who: ObjectId, words: impl Into<String>) -> Self {
        Self {
            who,
            words: words.into(),
            voice: None,
            feels: None,
            to: None,
        }
    }

    /// Have it be heard, as the sound that the level [has by that
    /// name](Play::sound_called). The mouth goes along with it, and the line lasts as long.
    #[must_use]
    pub fn voice(mut self, sound: impl Into<String>) -> Self {
        self.voice = Some(sound.into());
        self
    }

    /// Have it show on their face how they feel, until their next line.
    #[must_use]
    pub fn feeling(mut self, feeling: Feeling) -> Self {
        self.feels = Some(feeling);
        self
    }

    /// Have them say it to someone, who they look at. Otherwise that is who spoke before.
    #[must_use]
    pub fn to(mut self, whom: ObjectId) -> Self {
        self.to = Some(whom);
        self
    }
}

/// What is being said, for an application to show and to play.
#[derive(Clone, Copy, Debug)]
pub struct Spoken<'a> {
    /// Who says it, and what they are called.
    pub who: ObjectId,
    /// Their name.
    pub name: &'a str,
    /// The words.
    pub words: &'a str,
    /// The recording, if there is one.
    pub voice: Option<&'a SoundTrack>,
    /// How many seconds of it have gone by.
    pub seconds: f32,
    /// Another one for each line.
    pub number: u64,
    /// Whether the game waits for it, and [`Play::next_line`] goes on sooner.
    pub holds: bool,
}

/// Lines that are being said.
struct Now {
    lines: Vec<Line>,
    at: usize,
    holds: bool,
    /// Seconds since this line began, and until it is over.
    passed: f32,
    lasts: f32,
    speech: Speech,
    /// Which side of those who talk the camera stays on.
    side: Vec3,
}

/// Parts of someone that turn when they look at something.
#[derive(Default)]
struct Parts {
    neck: Option<ObjectId>,
    head: Option<ObjectId>,
    eyes: Vec<ObjectId>,
    jaw: Option<ObjectId>,
    /// Which way they face in their file, from +Z.
    front: f32,
}

/// Someone who talks or listens. Angles are to their left and down, from straight ahead.
struct Person {
    who: ObjectId,
    parts: Parts,
    /// Where their eyes are, more or less, and how tall they are.
    at: Vec3,
    tall: f32,
    /// Which way their body faces.
    facing: f32,
    /// Where the head is on the way to, how far it is turned, and the same for the eyes.
    aim: Vec2,
    head: Vec2,
    eyes: Vec2,
    /// How much they speak now, and how much of each feeling shows.
    speaks: f32,
    feels: Option<Feeling>,
    shows: [f32; Feeling::ALL.len()],
}

/// Everything about talking in a game.
#[derive(Default)]
pub(super) struct Talk {
    now: Option<Now>,
    people: Vec<Person>,
    /// How many lines there were.
    count: u64,
    /// Seconds that anyone has talked or listened.
    time: f32,
    /// Where they are filmed from, when that isn't from where the game is.
    pub shot: Option<OrbitCamera>,
}

/// To the side and down, for a way that someone who faces +Z looks.
fn angles(way: Vec3) -> Vec2 {
    let flat = way.x.hypot(way.z);
    if flat.max(way.y.abs()) < 1e-6 {
        return Vec2::ZERO;
    }
    Vec2::new(way.x.atan2(way.z), (-way.y).atan2(flat))
}

fn turned([side, down]: [f32; 2]) -> Quat {
    Quat::from_rotation_y(side) * Quat::from_rotation_x(down)
}

fn near(rate: f32, passed: f32) -> f32 {
    1.0 - (-rate * passed).exp()
}

/// Something that comes and goes and is never quite the same, from -1 to 1.
fn drift(time: f32) -> f32 {
    ((time * 1.9).sin() + (time * 3.1 + 1.0).sin() * 0.7 + (time * 0.7 + 2.0).sin()) / 2.7
}

impl Play {
    /// Have people talk to each other, one line after the other, while the game waits:
    /// heroes stand still, nobody is hurt, and enemies hold back. The camera shows whoever
    /// speaks. Everyone looks at them, and mouths and faces move if they have
    /// [shapes](Document::morphs) for it.
    ///
    /// A line without a [`voice`](Line::voice) stays for as long as it takes to read. Any
    /// button but those for walking goes on to the next one sooner. When all is said, that is a
    /// [`PlayEvent::Talked`].
    ///
    /// It takes the place of what was being said. Lines of who isn't there are left out, and
    /// `false` is returned when that is all of them.
    pub fn talk(&mut self, lines: impl IntoIterator<Item = Line>) -> bool {
        self.begin_talk(lines, true)
    }

    /// Have people say something while the game goes on. The camera stays, and those who
    /// speak look at each other. Otherwise it is as [`talk`](Self::talk), which this doesn't
    /// interrupt: `false` is returned then too.
    pub fn chat(&mut self, lines: impl IntoIterator<Item = Line>) -> bool {
        !self.is_talking() && self.begin_talk(lines, false)
    }

    /// Whether the game waits for people who [`talk`](Self::talk).
    pub fn is_talking(&self) -> bool {
        self.talk.now.as_ref().is_some_and(|now| now.holds) && self.rules.plays()
    }

    /// What is being said now.
    pub fn spoken(&self) -> Option<Spoken<'_>> {
        let now = self.talk.now.as_ref()?;
        let line = &now.lines[now.at];
        let voice = line.voice.as_deref();
        Some(Spoken {
            who: line.who,
            name: self.name_of(line.who)?,
            words: &line.words,
            voice: voice.and_then(|name| self.sound_called(name)),
            seconds: now.passed,
            number: self.talk.count,
            holds: self.is_talking(),
        })
    }

    /// Go on to the next line, or be done after the last one.
    pub fn next_line(&mut self) {
        let Some(now) = &self.talk.now else {
            return;
        };
        let mut at = now.at + 1;
        while now.lines.get(at).is_some_and(|l| !self.can_speak(l.who)) {
            at += 1;
        }
        if at < now.lines.len() {
            self.begin_line(at);
        } else {
            self.stop_talking();
        }
    }

    /// Have nobody say anything any more. It is a [`PlayEvent::Talked`] if anyone did.
    pub fn stop_talking(&mut self) {
        let Some(now) = self.talk.now.take() else {
            return;
        };
        self.talk.shot = None;
        for person in &mut self.talk.people {
            person.feels = None;
        }
        let who = now.lines[now.at].who;
        let at = self.eyes_of(who).unwrap_or_else(|| self.feet());
        self.tell_of(PlayEvent::Talked, at, 1.0, Some(who));
    }

    /// Whether someone is there, and not beaten.
    fn can_speak(&self, who: ObjectId) -> bool {
        match self.who(who) {
            Some(Who::Enemy(at)) => self.enemies.stands(at),
            Some(Who::Hero(_)) => true,
            None => self.stage.object(who).is_some() && !self.walkers.contains(&who),
        }
    }

    fn begin_talk(&mut self, lines: impl IntoIterator<Item = Line>, holds: bool) -> bool {
        // A part of someone speaks for all of them.
        let whole = |who| match self.who(who) {
            Some(Who::Hero(at)) => self.heroes[at].player,
            Some(Who::Enemy(at)) => self.enemies.figure(at).id,
            None => who,
        };
        let mut lines: Vec<Line> = lines.into_iter().collect();
        for line in &mut lines {
            line.who = whole(line.who);
            line.to = line.to.map(whole);
        }
        let Some(first) = lines.iter().position(|l| self.can_speak(l.who)) else {
            return false;
        };
        if !self.rules.plays() {
            return false;
        }
        let mut people: Vec<ObjectId> = Vec::new();
        if holds {
            people.extend(self.heroes());
        }
        people.extend(lines.iter().flat_map(|l| [Some(l.who), l.to]).flatten());
        for who in people {
            let is_new = self.talk.people.iter().all(|p| p.who != who);
            if is_new && self.can_speak(who) {
                let person = self.meet(who);
                self.talk.people.push(person);
            }
        }
        for person in &mut self.talk.people {
            person.feels = None;
        }
        self.talk.now = Some(Now {
            lines,
            at: 0,
            holds,
            passed: 0.0,
            lasts: 0.0,
            speech: Speech::default(),
            side: Vec3::ZERO,
        });
        self.begin_line(first);
        true
    }

    fn begin_line(&mut self, at: usize) {
        let Some(now) = &self.talk.now else {
            return;
        };
        let line = now.lines[at].clone();
        let voice = line.voice.as_deref();
        let voice = voice.and_then(|name| self.sound_called(name));
        let speech = match voice {
            Some(voice) => Speech::of_sound(&voice.sound),
            None => Speech::of_words(&line.words),
        };
        let lasts = match voice {
            Some(_) => speech.seconds() + BREATH,
            None => {
                let reads = READS + LETTER * line.words.chars().count() as f32;
                reads.max(speech.seconds() + BREATH)
            }
        };
        self.talk.count += 1;
        if let Some(person) = self.talk.people.iter_mut().find(|p| p.who == line.who) {
            person.feels = line.feels;
        }
        if let Some(now) = &mut self.talk.now {
            (now.at, now.passed, now.lasts, now.speech) = (at, 0.0, lasts, speech);
        }
        self.film();
    }

    /// Have what is said go on. Whether the game waits for it.
    pub(super) fn speak(&mut self, passed: f32, asked: &[Controls]) -> bool {
        let holds = self.is_talking();
        let mut pressed = asked.iter().any(|asked| asked.jump || asked.punch);
        if holds {
            // What goes on to the next line does nothing else.
            let own = self.told.take_keys();
            pressed |= own.iter().any(|name| !GOES.contains(&name.as_str()));
        }
        let Some(now) = &mut self.talk.now else {
            return false;
        };
        now.passed += passed;
        let goes_on = holds && pressed && now.passed > TOO_SOON;
        let (over, who) = (now.passed >= now.lasts, now.lines[now.at].who);
        if over || goes_on || !self.can_speak(who) {
            self.next_line();
        }
        holds
    }

    /// Get to know someone who is about to talk or listen.
    fn meet(&self, who: ObjectId) -> Person {
        let mut characters = self.stage.characters.iter();
        let character = characters.find(|c| c.bones.first() == Some(&who));
        let parts = match character {
            Some(character) => {
                let model = &character.model;
                let bone = |at: usize| character.bones.get(at).copied();
                let body = model.body();
                let called = |ends: &'static [&'static str]| {
                    let bones = model.bones.iter().zip(&character.bones);
                    let such = bones.filter(move |(bone, _)| {
                        let name = plain(&bone.name);
                        ends.iter().any(|end| name.ends_with(end))
                    });
                    such.map(|(_, id)| *id)
                };
                const EYES: &[&str] = &[
                    "lefteye", "righteye", "eyeleft", "eyeright", "eyel", "eyer", "leye", "reye",
                ];
                Parts {
                    neck: body.as_ref().and_then(|b| bone(*b.neck.last()?)),
                    head: body.as_ref().and_then(|b| bone(b.head?)),
                    eyes: called(EYES).collect(),
                    jaw: called(&["jaw"]).next(),
                    front: match self.who(who) {
                        Some(Who::Hero(at)) => self.heroes[at].cast.as_ref(),
                        Some(Who::Enemy(at)) => self.enemies.figure(at).cast.as_ref(),
                        None => None,
                    }
                    .map_or(0.0, Cast::front),
                }
            }
            None => {
                let own = self.stage.group(who);
                let mut own = self.stage.objects.iter().filter(|o| own.contains(&o.id));
                let is_head = |o: &&Object| o.name.to_lowercase().ends_with("head");
                Parts {
                    head: own.find(is_head).map(|o| o.id),
                    ..Parts::default()
                }
            }
        };
        let mut person = Person {
            who,
            parts,
            at: Vec3::ZERO,
            tall: 1.7,
            facing: 0.0,
            aim: Vec2::ZERO,
            head: Vec2::ZERO,
            eyes: Vec2::ZERO,
            speaks: 0.0,
            feels: None,
            shows: Default::default(),
        };
        let places = self.stage.places(self.shown());
        if let Some((at, facing, tall)) = self.find_person(&person, &places) {
            (person.at, person.facing, person.tall) = (at, facing, tall);
        }
        person
    }

    /// Where the eyes of someone are, which way their body faces, and how tall they are.
    fn find_person(&self, person: &Person, places: &Places) -> Option<(Vec3, f32, f32)> {
        let frame = self.shown();
        let whole = self.stage.object(person.who)?;
        let head = person.parts.head.and_then(|head| self.stage.object(head));
        let cube = |object| self.stage.place(object, frame, places).cube;
        let at = head.map(|head| cube(head).position);
        Some(match self.who(person.who) {
            Some(Who::Hero(hero)) => {
                let hero = &self.heroes[hero];
                let top = hero.feet + Vec3::Y * hero.tall * 0.9;
                (at.unwrap_or(top), hero.facing, hero.tall)
            }
            Some(Who::Enemy(enemy)) => {
                let figure = self.enemies.figure(enemy);
                let top = figure.feet + Vec3::Y * figure.tall * 0.9;
                (at.unwrap_or(top), figure.facing, figure.tall)
            }
            None => {
                let turn = cube(whole).rotation;
                let mut models = self.stage.characters.iter();
                let model = models.find(|c| c.bones.first() == Some(&person.who));
                let tall = match (&model, at) {
                    (Some(of), _) => of.model.size().y,
                    (None, Some(_)) => 1.7,
                    // A thing is as large as it is.
                    (None, None) => reach(&cube(whole)).y * 2.0,
                };
                let at = at.unwrap_or_else(|| cube(whole).position);
                (at, about(turn), tall.max(0.1))
            }
        })
    }

    /// Where someone's eyes are.
    fn eyes_of(&self, who: ObjectId) -> Option<Vec3> {
        let person = self.talk.people.iter().find(|p| p.who == who)?;
        Some(person.at)
    }

    /// Who the one who speaks says it to: who that says, or who spoke before, or who does
    /// next, or the nearest hero.
    fn spoken_to(&self) -> Option<ObjectId> {
        let now = self.talk.now.as_ref()?;
        let line = &now.lines[now.at];
        let is_other = |who: &ObjectId| *who != line.who && self.can_speak(*who);
        let before = now.lines[..now.at].iter().rev().map(|l| l.who);
        let after = now.lines[now.at..].iter().map(|l| l.who);
        let mut said = line.to.into_iter().chain(before).chain(after);
        said.find(is_other).or_else(|| {
            let from = self.eyes_of(line.who)?;
            let heroes = self.heroes().into_iter().filter(is_other);
            let far = |who: &ObjectId| self.feet_of(*who).unwrap_or(from).distance(from);
            heroes.min_by(|a, b| far(a).total_cmp(&far(b)))
        })
    }

    /// Who someone looks at.
    fn looks_at(&self, who: ObjectId) -> Option<ObjectId> {
        let now = self.talk.now.as_ref()?;
        let speaker = now.lines[now.at].who;
        if who == speaker {
            self.spoken_to()
        } else {
            Some(speaker)
        }
    }

    /// Have enemies hold back while the game waits, and look at who talks if it is about
    /// them.
    pub(super) fn hold_back(&mut self, holds: bool) {
        for at in 0..self.enemies.len() {
            let stays = holds.then(|| {
                let id = self.enemies.figure(at).id;
                let is_in = self.talk.people.iter().any(|p| p.who == id);
                let whom = self.looks_at(id).filter(|_| is_in);
                whom.and_then(|whom| self.eyes_of(whom))
            });
            self.enemies.stay(at, stays);
        }
    }

    /// Have heads, eyes and bodies turn, and faces show how people feel.
    pub(super) fn listen(&mut self, passed: f32, holds: bool) {
        if self.talk.people.is_empty() {
            return;
        }
        self.talk.time += passed;
        let mut people = std::mem::take(&mut self.talk.people);
        let places = self.stage.places(self.shown());
        people.retain_mut(|person| {
            let Some((at, facing, tall)) = self.find_person(person, &places) else {
                return false;
            };
            // Breathing doesn't shake the camera.
            let jumps = person.at.distance(at) > tall * 0.3;
            person.at = person
                .at
                .lerp(at, if jumps { 1.0 } else { near(4.0, passed) });
            (person.facing, person.tall) = (facing, tall);
            self.can_speak(person.who)
        });
        self.talk.people = people;
        let aims: Vec<Option<Vec3>> = self.talk.people.iter().map(|p| self.aim_of(p)).collect();
        if holds {
            self.face_each_other(&aims, passed);
        }
        let mut people = std::mem::take(&mut self.talk.people);
        for (person, aim) in people.iter_mut().zip(aims) {
            self.turn_head(person, aim, &places, passed);
        }
        if self.talk.now.is_none() {
            // Once nothing of it is seen any more, they are like anyone else.
            people.retain(|p| {
                let turned = [p.aim, p.head, p.eyes].map(|at| at.abs().max_element());
                let shows = p.shows.into_iter().chain(turned).chain([p.speaks]);
                shows.fold(0.0, f32::max) > 0.004
            });
        }
        self.talk.people = people;
        self.film();
    }

    /// Where someone looks, when they look at anyone.
    fn aim_of(&self, person: &Person) -> Option<Vec3> {
        let is_well = match self.who(person.who) {
            Some(Who::Hero(at)) => self.heroes[at].is_up() && !self.limp(at),
            _ => true,
        };
        let at = self.eyes_of(self.looks_at(person.who).filter(|_| is_well)?)?;
        let far = at.distance(person.at);
        (0.05..FAR * person.tall).contains(&far).then_some(at)
    }

    /// Have the heroes turn to who they look at while the game waits.
    fn face_each_other(&mut self, aims: &[Option<Vec3>], passed: f32) {
        for (person, aim) in self.talk.people.iter().zip(aims) {
            let (Some(Who::Hero(at)), Some(aim)) = (self.who(person.who), aim) else {
                continue;
            };
            let hero = &mut self.heroes[at];
            let way = *aim - hero.feet;
            let off = wrap(way.x.atan2(way.z) - hero.facing);
            let left = off - off.clamp(-FACES, FACES);
            if hero.ground.is_some() && way.with_y(0.0).length() > hero.wide {
                hero.facing += left * near(5.0, passed);
            }
        }
    }

    fn turn_head(&self, person: &mut Person, aim: Option<Vec3>, places: &Places, passed: f32) {
        let speaker = self.talk.now.as_ref().map(|now| (now, &now.lines[now.at]));
        let speaks = speaker.filter(|(_, line)| line.who == person.who);
        let open = speaks.map_or(0.0, |(now, _)| now.speech.at(now.passed).open);
        person.speaks += (open - person.speaks) * near(6.0, passed);
        for (shows, feeling) in person.shows.iter_mut().zip(Feeling::ALL) {
            let much = f32::from(u8::from(person.feels == Some(feeling)));
            *shows += (much - *shows) * near(7.0, passed);
        }

        // How they are without any of this, from straight ahead.
        let back = Quat::from_rotation_y(-person.facing);
        let front = Quat::from_rotation_y(person.parts.front) * Vec3::Z;
        let looks = |id: ObjectId| {
            let object = self.stage.object(id)?;
            let cube = self.stage.place(object, self.shown(), places).cube;
            Some(angles(back * (cube.rotation * front)))
        };
        let head = person.parts.head.and_then(looks).unwrap_or_default();
        let time = self.talk.time + person.who.0 as f32 * 7.3;
        let there = aim.map(|aim| angles(back * (aim - person.at)));
        let there = there.filter(|there| there.x.abs() < BEHIND);
        let [side, up, down] = NECK;
        let mut wanted = Vec2::ZERO;
        if let Some(there) = there {
            let most = Vec2::new(side, down);
            wanted = (there * LEADS).clamp(Vec2::new(-side, -up), most) - head;
        }
        // Nobody who speaks holds still. What can't be seen on a face is in the nods.
        let much = (person.speaks * 2.5).min(1.0);
        wanted += Vec2::new(drift(time) * 0.05, drift(time * 1.7 + 4.0) * 0.06) * much;
        wanted.y += person.speaks
            * if person.parts.eyes.is_empty() {
                0.16
            } else {
                0.05
            };
        person.aim += (wanted - person.aim) * near(TURNS, passed);
        person.head += (person.aim - person.head) * near(TURNS, passed);

        let mut eyes = Vec2::ZERO;
        if let Some(there) = there {
            // They go from one eye of the other to the other one, and to the mouth.
            let glance = (time * 0.8 + drift(time * 0.5)).floor() * 2.4;
            let glance = Vec2::new(glance.sin() * 0.035, (glance * 1.7).cos() * 0.025);
            let own = person.parts.eyes.first().copied().and_then(looks);
            let [side, up] = EYEBALL;
            let most = Vec2::new(side, up);
            let left = (there + glance - head - person.head).clamp(-most, most);
            eyes = left - (own.unwrap_or(head) - head);
        }
        person.eyes += (eyes - person.eyes) * near(DARTS, passed);
    }

    /// Show whoever speaks, past the shoulder of who they talk to, while the game waits.
    fn film(&mut self) {
        self.talk.shot = self.find_shot();
        if let (Some(now), Some(shot)) = (&mut self.talk.now, self.talk.shot) {
            if now.side == Vec3::ZERO {
                now.side = (shot.eye() - shot.target).with_y(0.0);
            }
        }
    }

    fn find_shot(&self) -> Option<OrbitCamera> {
        let now = self.talk.now.as_ref().filter(|_| self.is_talking())?;
        let people = &self.talk.people;
        let speaker = people.iter().find(|p| p.who == now.lines[now.at].who)?;
        let whom = self.spoken_to();
        let whom = people.iter().find(|p| Some(p.who) == whom);
        let ahead = Quat::from_rotation_y(speaker.facing) * Vec3::Z;
        let off = whom.map_or(ahead, |whom| whom.at - speaker.at);
        let toward = off.with_y(0.0).try_normalize().unwrap_or(ahead);
        let across = Vec3::Y.cross(toward);
        let across = if across.dot(now.side) < 0.0 {
            -across
        } else {
            across
        };
        let mut own = self.stage.group(speaker.who);
        if let Some(whom) = whom {
            own.extend(self.stage.group(whom.who));
        }
        let tall = speaker.tall;
        let mut sides = vec![across];
        if now.side == Vec3::ZERO {
            sides.push(-across);
        }
        let shots = sides.into_iter().filter_map(|across| {
            let far = off.with_y(0.0).length();
            // Past a shoulder, unless that is far away or right there.
            let past = whom.is_some() && (tall * 0.45..tall * 1.9).contains(&far);
            let eye = if past {
                // Their head is at the edge of the picture, however far away that is.
                let aside = tall * 0.16 * (far + tall * 0.7) / far;
                speaker.at + off + toward * tall * 0.7 + across * aside
            } else {
                speaker.at + (toward + across * 0.5).normalize() * tall * 0.95
            };
            let eye = eye + Vec3::Y * tall * 0.03;
            // Who speaks isn't quite in the middle, and looks into the picture.
            let target = speaker.at - Vec3::Y * tall * 0.045 + across * tall * 0.04;
            let back = eye - target;
            let wanted = back.length();
            let room = self.room_but(target, back / wanted, wanted, &own);
            let slowly = 1.0 - 0.05 * smooth((now.passed / now.lasts.max(0.1)).min(1.0));
            let least = tall * 0.4;
            let eye = target + back / wanted * room.min(wanted * slowly);
            // Faces are as large from further away.
            let fov_y = 2.0 * (tall * 0.2 / wanted).atan().max(0.15);
            let shot = OrbitCamera::looking(eye, target);
            (room > least).then_some((room / wanted, OrbitCamera { fov_y, ..shot }))
        });
        // The first side is as good as the other when both have room.
        let best = shots.reduce(|best, other| if other.0 > best.0 + 0.05 { other } else { best });
        best.map(|(_, shot)| shot)
    }

    /// Turn the heads of those who talk and listen, and have their faces move.
    pub(super) fn animate_talk(&self, scene: &mut Scene3d) {
        if self.talk.people.is_empty() {
            return;
        }
        let places = self.stage.places(self.shown());
        let index = self.stage.objects.iter().enumerate();
        let index: HashMap<ObjectId, usize> = index.map(|(at, o)| (o.id, at)).collect();
        // How each part turns about its joint, in the scene.
        let mut turns: HashMap<ObjectId, Quat> = HashMap::new();
        for person in &self.talk.people {
            let mouth = self.mouth_of(person.who);
            let first = index.get(&person.who).copied();
            let mut skins = scene.skins.iter_mut();
            let skin = skins.find(|skin| skin.bones.first().copied() == first);
            let opens = skin.is_some_and(|skin| show(skin, mouth, &person.shows));
            let body = Quat::from_rotation_y(person.facing);
            let mut turn = |id: Option<ObjectId>, by: Vec2| {
                if let Some(id) = id {
                    turns.insert(id, body * turned(by.to_array()) * body.inverse());
                }
            };
            let Parts {
                neck, head, jaw, ..
            } = person.parts;
            let on_neck = if neck.is_some() { 0.4 } else { 0.0 };
            turn(neck, person.head * on_neck);
            turn(head, person.head * (1.0 - on_neck));
            for eye in &person.parts.eyes {
                turn(Some(*eye), person.eyes);
            }
            if !opens {
                turn(jaw, Vec2::Y * mouth.open * 0.22);
            }
        }
        // What is on something comes after it, and goes along.
        let mut moves: HashMap<ObjectId, Place> = HashMap::new();
        for (object, _) in self.stage.tree() {
            let on = object.parent.and_then(|on| moves.get(&on).copied());
            let turn = turns.get(&object.id);
            if on.is_none() && turn.is_none() {
                continue;
            }
            let mut place = on.unwrap_or(Place::SCENE);
            if let Some(turn) = turn {
                let joint = self.stage.place(object, self.shown(), &places).joint;
                let joint = place.at + place.turn * joint;
                place = Place {
                    at: joint + *turn * (place.at - joint),
                    turn: *turn * place.turn,
                };
            }
            moves.insert(object.id, place);
            let cube = &mut scene.cubes[index[&object.id]];
            cube.position = place.at + place.turn * cube.position;
            cube.rotation = (place.turn * cube.rotation).normalize();
        }
    }

    fn mouth_of(&self, who: ObjectId) -> Mouth {
        let now = self.talk.now.as_ref();
        let now = now.filter(|now| now.lines[now.at].who == who);
        now.map_or(Mouth::default(), |now| now.speech.at(now.passed))
    }

    /// Whether something is a part of someone who is filmed now.
    pub(super) fn is_filmed(&self, id: ObjectId) -> bool {
        self.talk.shot.is_some() && {
            let mut up = self.stage.chain(Some(id));
            up.any(|part| self.talk.people.iter().any(|p| p.who == part.id))
        }
    }

    /// Lines are counted on when a game starts over.
    pub(super) fn count_lines_from(&mut self, other: &Self) {
        self.talk.count = other.talk.count;
    }
}

/// What one part of a face can be called: the names that go together, by each of the
/// programs that make faces.
type Names = &'static [&'static [&'static str]];

/// Our own people, iPhones, Oculus, VRM and Mixamo.
#[rustfmt::skip]
const OPEN: Names = &[
    &["mouthopen"], &["jawopen"], &["visemeaa"], &["fclmtha"], &["jawdown"], &["aa"], &["a"],
];
#[rustfmt::skip]
const ROUND: Names = &[
    &["pucker"], &["mouthpucker"], &["visemeou"], &["visemeu"], &["fclmthu"],
    &["mouthnarrowleft", "mouthnarrowright"], &["ou"], &["u"],
];
#[rustfmt::skip]
const WIDE: Names = &[
    &["gritteeth"], &["mouthstretchleft", "mouthstretchright"], &["visemee"], &["visemei"],
    &["fclmthi"], &["ih"], &["i"],
];
#[rustfmt::skip]
const SMILE: Names = &[
    &["happy"], &["joy"], &["fclallfun"], &["smile"], &["mouthsmileleft", "mouthsmileright"],
    &["smileleft", "smileright"],
];
#[rustfmt::skip]
const FROWN: Names = &[
    &["sad"], &["sorrow"], &["frown"], &["mouthfrownleft", "mouthfrownright"],
    &["frownleft", "frownright"],
];
#[rustfmt::skip]
const SCOWL: Names = &[
    &["angry"], &["browsdown"], &["browdownleft", "browdownright"],
    &["browsdownleft", "browsdownright"],
];
#[rustfmt::skip]
const SNEER: Names = &[
    &["sneer"], &["nosesneerleft", "nosesneerright"], &["nosescrunchleft", "nosescrunchright"],
];
const SQUINT: Names = &[
    &["squint"],
    &["eyesquintleft", "eyesquintright"],
    &["squintleft", "squintright"],
];
const WORRY: Names = &[&["worried"], &["browinnerup"]];
#[rustfmt::skip]
const BROWS: Names = &[
    &["surprised"], &["browsup"], &["browouterupleft", "browouterupright"],
    &["browsupleft", "browsupright"],
];
const EYES_WIDE: Names = &[
    &["eyeswide"],
    &["eyewideleft", "eyewideright"],
    &["eyeswideleft", "eyeswideright"],
];

/// What each feeling is on a face, in the order of [`Feeling::ALL`]. A mouth that speaks
/// lets go of what is marked with it.
const FEELINGS: [&[(Names, f32, bool)]; Feeling::ALL.len()] = [
    &[(SMILE, 0.7, true), (SQUINT, 0.2, false)],
    &[(FROWN, 0.6, true), (WORRY, 0.6, false)],
    &[
        (SCOWL, 0.85, false),
        (SNEER, 0.3, true),
        (SQUINT, 0.35, false),
    ],
    &[(WORRY, 0.85, false), (FROWN, 0.25, true)],
    &[(BROWS, 0.85, false), (EYES_WIDE, 0.6, false)],
];

/// Have a face show these. Whether it has a shape for an open mouth.
fn show(skin: &mut Skin, mouth: Mouth, feels: &[f32]) -> bool {
    let names: Vec<String> = { skin.model.morphs.iter() }
        .map(|morph| plain(&morph.name))
        .collect();
    let morphs = &mut skin.morphs;
    morphs.resize(names.len(), 0.0);
    let mut show = |shape: Names, much: f32| {
        // Some programs put the name of the mesh in front.
        let fits =
            |name: &str, wanted: &str| name == wanted || wanted.len() > 4 && name.ends_with(wanted);
        let find = |wanted: &&str| names.iter().position(|name| fits(name, wanted));
        let mut known = shape.iter().map(|all| all.iter().filter_map(find));
        let Some(such) = known.find_map(|all| {
            let all: Vec<usize> = all.collect();
            (!all.is_empty()).then_some(all)
        }) else {
            return false;
        };
        for at in such {
            morphs[at] = morphs[at].max(much.clamp(0.0, 1.0));
        }
        true
    };
    let lets_go = 1.0 - 0.6 * mouth.open.max(mouth.round);
    for (shapes, much) in FEELINGS.iter().zip(feels) {
        for (shape, most, speaks) in shapes.iter().filter(|_| *much > 0.001) {
            let left = if *speaks { lets_go } else { 1.0 };
            show(shape, much * most * left);
        }
    }
    show(ROUND, mouth.round * 0.8);
    show(WIDE, mouth.wide * 0.3);
    show(OPEN, mouth.open * 0.7)
}
