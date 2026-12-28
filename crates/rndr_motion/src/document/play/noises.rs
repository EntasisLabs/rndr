//! What is heard in a game that nothing follows from, and from where.

use super::rules::whole;
use super::*;
use crate::SoundTrack;

/// What swings by faster than this can be heard, in the player's heights a second.
const FAST: f32 = 1.2;
/// It has been at its fastest when it has lost this much of that.
const PAST: f32 = 0.95;
/// How far away the player hears something as if it were near, in heights, and at
/// how much more than that it is half as loud.
const NEAR: f32 = 2.0;
const HALF: f32 = 5.0;
/// The most that something goes to one side.
const ASIDE: f32 = 0.7;

/// Dangers that move.
#[derive(Default)]
pub struct Swings {
    /// Where each part was.
    places: HashMap<ObjectId, Vec3>,
    /// The fastest that each whole one has been in this swing. That is `None` from when
    /// it was told until it slows down.
    most: HashMap<ObjectId, Option<f32>>,
}

/// A moment that has a sound of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Moment {
    /// All of the game. It goes on again from its start when it is over.
    Music,
    /// Each time this happens.
    On(PlayEvent),
}

impl Play {
    /// Notice the dangers that swing by.
    pub(super) fn swish(&mut self, passed: f32, others: &[Solid]) {
        if passed <= 0.0 {
            return;
        }
        // The parts of one thing are heard as one: the fastest of them.
        let mut fastest: HashMap<ObjectId, (Vec3, f32)> = HashMap::new();
        for solid in others {
            if self.stage.role(solid.id) != Role::Danger {
                continue;
            }
            let was = self.swings.places.insert(solid.id, solid.at);
            let far = was.map_or(0.0, |was| was.distance(solid.at));
            let speed = far / passed / self.lead().tall;
            let whole = whole(&self.stage, solid.id, Role::Danger);
            let part = fastest.entry(whole).or_insert((solid.at, speed));
            if part.1 < speed {
                *part = (solid.at, speed);
            }
        }
        for (id, (at, speed)) in fastest {
            let most = self.swings.most.entry(id).or_insert(Some(0.0));
            match *most {
                Some(top) if top > FAST && speed < top * PAST => {
                    *most = None;
                    self.tell_of(PlayEvent::Swung, at, top / (FAST * 4.0), None);
                }
                Some(top) => *most = Some(top.max(speed)),
                None if speed < FAST * 0.5 => *most = Some(speed),
                None => {}
            }
        }
    }

    /// How loud something at a place is on the left and on the right, from 0 to 1. It is
    /// heard from where the nearest hero is, and as the camera is turned.
    pub fn ears(&self, at: Vec3) -> [f32; 2] {
        let [_, right] = self.ways();
        let middle = |who: usize| self.stands(who) + Vec3::Y * self.lead().tall * 0.5;
        let ways = self.here().into_iter().map(|who| at - middle(who));
        let near = |a: &Vec3, b: &Vec3| a.length().total_cmp(&b.length());
        let from = ways.min_by(near).unwrap_or_default();
        let far = from.length() / self.lead().tall;
        let past = (far - NEAR).max(0.0) / HALF;
        let loud = 1.0 / (1.0 + past * past);
        let side = from.normalize_or_zero().dot(right) * (far / NEAR).min(1.0) * ASIDE;
        [1.0 - side, 1.0 + side].map(|one| one.min(1.0) * loud)
    }

    /// The sound that the game has for a moment, in place of the usual one.
    pub fn sound_of(&self, moment: Moment) -> Option<&SoundTrack> {
        self.stage.sound_of(moment)
    }

    /// The sound for its rules that has this name, which [`make_sound`](Self::make_sound)
    /// makes.
    pub fn sound_called(&self, name: &str) -> Option<&SoundTrack> {
        self.stage.sound_called(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;

    const STILL: Controls = Controls {
        go: Vec2::ZERO,
        run: false,
        jump: false,
        punch: false,
        block: false,
    };

    /// What happens in so many seconds, with when.
    fn hear(play: &mut Play, seconds: f32, controls: Controls) -> Vec<(f32, Happening)> {
        let mut all = Vec::new();
        for frame in 0..(seconds * 60.0) as u32 {
            play.step(Duration::from_secs_f32(1.0 / 60.0), controls);
            let now = play.happened().iter();
            all.extend(now.map(|it| (frame as f32 / 60.0, *it)));
        }
        all
    }

    fn only(all: &[(f32, Happening)], event: PlayEvent) -> Vec<(f32, Happening)> {
        let all = all.iter().filter(|(_, it)| it.event == event);
        all.copied().collect()
    }

    #[test]
    fn a_walking_character_takes_steps_and_a_standing_one_none() {
        let project = play::tests::character("Rig|Walk");
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let steps = |play: &mut Play, controls| {
            hear(play, 0.5, controls);
            only(&hear(play, 4.0, controls), PlayEvent::Stepped)
        };
        assert!(steps(&mut play, STILL).is_empty());
        let go = Controls {
            go: Vec2::Y,
            ..STILL
        };
        let walked = steps(&mut play, go);
        assert!((3..=16).contains(&walked.len()), "{}", walked.len());
        let ran = steps(&mut play, Controls { run: true, ..go });
        assert!(ran.len() >= walked.len());
        assert!(ran[0].1.hard > walked[0].1.hard);
    }

    #[test]
    fn a_crate_that_falls_is_heard_and_then_lies_still() {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let mut crate_ = Object::cube("Crate", Color::WHITE).at(Vec3::new(3.0, 4.0, 0.0));
        crate_.role = Role::Loose;
        project.add(crate_).unwrap();
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let heard = only(&hear(&mut play, 3.0, STILL), PlayEvent::Bumped);
        let (when, first) = heard[0];
        assert!((0.8..1.4).contains(&when), "{when}");
        assert!(first.hard > 0.5 && heard.len() < 6, "{heard:?}");
        assert!((first.at.x - 3.0).abs() < 0.2);
        assert!(only(&hear(&mut play, 3.0, STILL), PlayEvent::Bumped).is_empty());
    }

    #[test]
    fn a_hammer_is_heard_once_on_each_way() {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let mut hammer = Object::cube("Hammer", Color::WHITE);
        hammer.role = Role::Danger;
        let key = |frame, x| crate::Key {
            frame,
            value: Vec3::new(x, 1.0, 6.0),
            ease: crate::Ease::Smooth,
        };
        hammer.position = Track::with_keys([key(0, -3.0), key(30, 3.0), key(60, -3.0)]);
        let on = project.add(hammer).unwrap();
        let mut head = Object::cube("Head", Color::WHITE).at(Vec3::new(-3.0, 2.0, 6.0));
        head.role = Role::Danger;
        let id = project.add(head).unwrap();
        let (to, frame) = (Some(on), 0);
        project.edit(Edit::Attach { id, to, frame }).unwrap();
        project.edit(Edit::SetLastFrame(60)).unwrap();
        let mut play = Play::new(project.document(), None, 0.0).unwrap();
        let heard = only(&hear(&mut play, 4.0, STILL), PlayEvent::Swung);
        assert_eq!(heard.len(), 4, "{heard:?}");
        assert!(heard.iter().all(|(_, it)| it.at.x.abs() < 1.5));
    }

    #[test]
    fn what_is_beside_is_heard_on_that_side_and_less_from_afar() {
        let mut project = Project::default();
        project.add(Object::cube("Hero", Color::WHITE)).unwrap();
        let play = Play::new(project.document(), None, 0.0).unwrap();
        let [ahead, right] = play.ways();
        let [left, both] = play.ears(play.feet());
        assert!(left > 0.99 && both > 0.99);
        let [l, r] = play.ears(play.feet() + right * 2.0);
        assert!(l < r * 0.5 && r > 0.9, "{l} {r}");
        let [l, r] = play.ears(play.feet() + ahead * 20.0);
        assert!((l - r).abs() < 1e-3 && l < 0.2, "{l} {r}");
    }
}
