//! The keys that animations make for the shapes of a character's face.
//!
//! These follow the same rules as the keys of its bones in `blocks.rs`. A block
//! that has nothing to say about the face, or only about the face, leaves the other
//! alone, so that someone can talk while walking.

use super::blocks::smooth;
use super::*;
use crate::clip::thin;

/// How far a value can be from another without anyone seeing it.
const SAME: f32 = 0.004;
/// How far a shape can go from one frame to the next as if it were moving.
const JUMP: f32 = 0.05;

/// The frames of a second, and how many it takes to turn into something else.
#[derive(Clone, Copy)]
pub(super) struct Pace {
    pub fps: u32,
    pub blend: u32,
}

/// What an animation does with the face, on every frame.
pub(super) struct Reel {
    /// How strong each shape is.
    frames: Vec<Vec<f32>>,
    /// Which of them it moves. It says nothing about the rest, or that they are as
    /// they were made.
    moves: Vec<bool>,
}

/// By which of [`Document::clips`] they are.
pub(super) type Reels = HashMap<usize, Reel>;

/// What was done by hand to the keys of a block.
pub(super) struct Touch {
    fps: u32,
    /// The frame of the animation that the first is for.
    skip: u32,
    /// For each frame, how much stronger each shape is.
    changes: Vec<Vec<f32>>,
    /// The shapes that no animation moves there, but keys by hand do.
    keyed: Vec<bool>,
}

pub(super) type Touches = HashMap<BlockId, Touch>;

/// A track that holds still at `weight`.
pub(super) fn still(weight: f32) -> Track {
    Track::new(Vec3::X * weight)
}

/// Whether a track of a shape can have `value`. It only uses the first number.
pub(super) fn allows(value: Vec3) -> bool {
    (0.0..=1.0).contains(&value.x) && value.y == 0.0 && value.z == 0.0
}

impl Reel {
    /// Which shapes it moves, and how strong each is a part of the way through it.
    pub(super) fn part(&self, along: f32) -> impl Iterator<Item = (usize, f32)> + '_ {
        let at = along.clamp(0.0, 1.0) * (self.frames.len() - 1) as f32;
        let from = (at as usize).min(self.frames.len() - 2);
        let (now, next) = (&self.frames[from], &self.frames[from + 1]);
        let moved = (0..self.moves.len()).filter(|shape| self.moves[*shape]);
        moved.map(move |shape| (shape, mix(now[shape], next[shape], at - from as f32)))
    }

    fn at(&self, frame: u32, last: bool) -> &[f32] {
        let long = self.frames.len() as u32 - 1;
        let rest = frame % long;
        let over = last && rest == 0 && frame > 0;
        &self.frames[if over { long } else { rest } as usize]
    }

    /// How strong a shape is `frame` frames into the animation. When it ends another
    /// way than it starts, it gets back there before it starts over. `end` is where
    /// it stops.
    fn strength(&self, shape: usize, frame: u32, end: u32, blend: u32) -> f32 {
        let now = self.at(frame, frame == end)[shape];
        let long = self.frames.len() as u32 - 1;
        let blend = blend.min(long / 2);
        let left = long - frame % long;
        let over = frame - frame % long + long < end;
        if frame != end && over && left < blend {
            let first = self.frames[0][shape];
            return mix(now, first, smooth(1.0 - left as f32 / blend as f32));
        }
        now
    }
}

impl Touch {
    /// Have it be about other shapes. `floats` and `flags` pick those from what is known of
    /// the ones it was about.
    pub(super) fn pick(
        &mut self,
        floats: impl Fn(&[f32]) -> Vec<f32>,
        flags: impl Fn(&[bool]) -> Vec<bool>,
    ) {
        for all in &mut self.changes {
            *all = floats(all);
        }
        self.keyed = flags(&self.keyed);
    }

    /// How much stronger a shape is on a frame of the animation.
    fn change(&self, shape: usize, frame: u32, fps: u32) -> f32 {
        let at = retime(frame, fps, self.fps).saturating_sub(self.skip) as usize;
        let change = self.changes.get(at).or(self.changes.last());
        change.map_or(0.0, |change| change[shape])
    }
}

fn mix(from: f32, to: f32, along: f32) -> f32 {
    from + (to - from) * along
}

/// Blocks that are next to each other or overlap, and the frame the last ends on.
fn runs(blocks: &[Block]) -> Vec<(&[Block], u32)> {
    let mut runs = Vec::new();
    let mut first = 0;
    while first < blocks.len() {
        let (mut next, mut end) = (first + 1, blocks[first].end());
        while next < blocks.len() && blocks[next].frame <= end {
            end = end.max(blocks[next].end());
            next += 1;
        }
        runs.push((&blocks[first..next], end));
        first = next;
    }
    runs
}

impl Character {
    /// Give it back the face it was made with, if a file says nothing about it.
    /// `false` when what the file says can't be used.
    pub(super) fn check_face(&mut self) -> bool {
        let shapes = &self.model.morphs;
        if self.morphs.is_empty() {
            self.morphs = shapes.iter().map(|shape| still(shape.rest)).collect();
        }
        let fits = |track: &Track| track.check(LONGEST, allows);
        self.morphs.len() == shapes.len() && self.morphs.iter().all(fits)
    }

    /// Whether the animations are made for a face like this one.
    pub(super) fn has_face_for(&self, motions: &Motions) -> bool {
        let mut clips = motions.clips().iter();
        clips.any(|clip| clip.has_face(&self.model.morphs))
    }

    pub(super) fn face_reels<'a>(
        &self,
        blocks: impl IntoIterator<Item = &'a Block>,
        fps: u32,
    ) -> Result<Reels, EditError> {
        let mut reels = Reels::new();
        for block in blocks {
            if let std::collections::hash_map::Entry::Vacant(free) = reels.entry(block.clip) {
                let clip = self.clips().nth(block.clip).ok_or(EditError::NoClip)?.1;
                free.insert(self.face_reel(clip, fps)?);
            }
        }
        Ok(reels)
    }

    pub(super) fn face_reel(&self, clip: &Clip, fps: u32) -> Result<Reel, EditError> {
        let shapes = &self.model.morphs;
        let found: Vec<_> = shapes.iter().map(|shape| clip.weight(shape)).collect();
        let count = blocks::frames_in(clip.seconds(), fps);
        if count > LONGEST {
            return Err(EditError::Length);
        }
        let frame = |frame: u32| {
            let seconds = clip.seconds() * frame as f32 / count as f32;
            let all = found.iter().zip(shapes);
            let strength = |(weight, shape): (&Option<_>, &crate::morph::Morph)| {
                weight.map_or(shape.rest, |weight| clip.strength(weight, seconds))
            };
            all.map(strength).collect()
        };
        Ok(Reel {
            frames: (0..=count).map(frame).collect(),
            moves: found.iter().map(|w| w.is_some_and(|w| w.moves)).collect(),
        })
    }

    /// Take away every key in a block that is about the face.
    pub(super) fn strip_face(&mut self) {
        for block in self.faces() {
            for track in &mut self.morphs {
                track.replace(block.frame, block.end(), []);
            }
        }
    }

    /// What was done by hand to the keys of each block.
    pub(super) fn face_touches(&self, reels: &Reels, pace: Pace) -> Touches {
        let blocks = self.faces();
        let mut touches = Touches::new();
        if blocks.is_empty() {
            return touches;
        }
        let mut plain = self.clone();
        plain.strip_face();
        plain.bake_face(reels, &Touches::new(), pace);
        for (run, _) in runs(&blocks) {
            let moved = |shape: usize| run.iter().any(|b| reels[&b.clip].moves[shape]);
            let moved: Vec<bool> = (0..self.morphs.len()).map(moved).collect();
            for block in run {
                let keyed = |shape: usize| {
                    let mut keys = self.morphs[shape].keys().iter();
                    let range = block.frame..=block.end();
                    !moved[shape] && keys.any(|key| range.contains(&key.frame))
                };
                let keyed: Vec<bool> = (0..self.morphs.len()).map(keyed).collect();
                let other =
                    |shape: usize| moved[shape] && self.morphs[shape] != plain.morphs[shape];
                if !keyed.contains(&true) && !(0..self.morphs.len()).any(other) {
                    continue;
                }
                let reel = &reels[&block.clip];
                let change = |frame: u32| {
                    let at = (block.frame + frame) as f32;
                    let change = |(shape, track): (usize, &Track)| {
                        let was = if moved[shape] {
                            plain.morphs[shape].at(at).x
                        } else {
                            let (frame, end) = (block.skip + frame, block.skip + block.frames);
                            reel.strength(shape, frame, end, pace.blend)
                        };
                        track.at(at).x - was
                    };
                    self.morphs.iter().enumerate().map(change).collect()
                };
                let touch = Touch {
                    fps: pace.fps,
                    skip: block.skip,
                    changes: (0..=block.frames).map(change).collect(),
                    keyed,
                };
                touches.insert(block.id, touch);
            }
        }
        touches
    }

    /// Make the keys of every block, after [`Self::strip_face`].
    pub(super) fn bake_face(&mut self, reels: &Reels, touches: &Touches, pace: Pace) {
        let blocks = self.faces();
        for (run, end) in runs(&blocks) {
            for shape in 0..self.morphs.len() {
                let moved = run.iter().any(|b| reels[&b.clip].moves[shape]);
                let keyed = |b: &Block| touches.get(&b.id).is_some_and(|t| t.keyed[shape]);
                if !moved && !run.iter().any(keyed) {
                    continue;
                }
                let track = &mut self.morphs[shape];
                let before = track.at(run[0].frame as f32).x;
                let mut values = vec![before];
                for block in run {
                    let (reel, touch) = (&reels[&block.clip], touches.get(&block.id));
                    let strength = |frame: u32| {
                        let at = block.skip + frame;
                        let end = block.skip + block.frames;
                        let change = touch.map_or(0.0, |t| t.change(shape, at, pace.fps));
                        let strength = reel.strength(shape, at, end, pace.blend);
                        (strength + change).clamp(0.0, 1.0)
                    };
                    let from = (block.frame - run[0].frame) as usize;
                    let last = values.len() - 1;
                    let under = |frame: u32| (from + frame as usize).min(last);
                    // Another one goes on after this, so it turns back into that.
                    let inside = from + (block.frames as usize) < last;
                    let least = pace.blend.min(block.frames / 2);
                    let near = |a: f32, b: f32| (a - b).abs() < JUMP;
                    let (mut fade, mut back) = (0, 0);
                    if inside {
                        (fade, back) = (least, least);
                    } else if moved {
                        let there = block.frame == 0 || near(values[under(0)], strength(0));
                        let least = if there { 0 } else { pace.blend };
                        fade = (last - from) as u32;
                        fade = fade.max(least).min(block.frames);
                    }
                    for frame in 0..=block.frames {
                        let (mut value, left) = (strength(frame), block.frames - frame);
                        let below = values[under(frame)];
                        if frame < fade {
                            value = mix(below, value, smooth(frame as f32 / fade as f32));
                        } else if left < back {
                            value = mix(below, value, smooth(left as f32 / back as f32));
                        }
                        match values.get_mut(from + frame as usize) {
                            Some(at) => *at = value,
                            None => values.push(value),
                        }
                    }
                }
                let holds = track.keys().is_empty();
                if holds && values.iter().all(|value| (value - before).abs() < SAME) {
                    continue;
                }
                let keep = thin(values.len() - 1, |from, to, at| {
                    let along = (at - from) as f32 / (to - from) as f32;
                    (mix(values[from], values[to], along) - values[at]).abs() / SAME
                });
                let start = run[0].frame;
                let keys = keep.into_iter().map(|at| Key {
                    frame: start + at as u32,
                    value: Vec3::X * values[at],
                    ease: Ease::Linear,
                });
                track.replace(start, end, keys);
            }
        }
    }

    /// Whether nobody sees the face jump from the end of one animation to the start
    /// of another.
    pub(super) fn is_face_near(&self, reels: &Reels, last: &Block, next: &Block) -> bool {
        let ends = reels[&last.clip].at(last.skip + last.frames, true);
        let starts = reels[&next.clip].at(next.skip, false);
        let mut all = ends.iter().zip(starts);
        all.all(|(a, b)| (a - b).abs() < JUMP)
    }
}

impl Document {
    /// The shapes that the face of the character that `id` is a bone of can take, by
    /// name. Most have none.
    pub fn morphs(&self, id: ObjectId) -> Vec<&str> {
        let character = self.characters.iter().find(|c| c.bones.contains(&id));
        let shapes = character.map_or(&[][..], |c| &c.model.morphs);
        shapes.iter().map(|shape| shape.name.as_str()).collect()
    }

    /// How strong one of [`Self::morphs`] is. That is the first number of the track,
    /// from 0 to 1, and the others are 0.
    pub fn morph(&self, id: ObjectId, shape: usize) -> Option<&Track> {
        let character = self.characters.iter().find(|c| c.bones.contains(&id));
        character?.morphs.get(shape)
    }

    pub(super) fn edit_morph(
        &mut self,
        id: ObjectId,
        shape: usize,
        edit: TrackEdit,
    ) -> Result<(), EditError> {
        self.check_frame(edit.frame())?;
        let mut all = self.characters.iter_mut();
        let character = all.find(|c| c.bones.contains(&id));
        let track = character.and_then(|c| c.morphs.get_mut(shape));
        let track = track.ok_or(EditError::NoMorph)?;
        if matches!(edit, TrackEdit::Set { value, .. } if !allows(value)) {
            return Err(EditError::Morph);
        }
        track.edit(edit).ok_or(EditError::NoKey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::person::{self, face};
    use crate::{Block, OrbitCamera, Project};

    fn project(file: Vec<u8>) -> Project {
        let mut project = Project::default();
        let model = Arc::new(Model::read(file).unwrap());
        project.add_model(model, "Ann", Vec3::ZERO).unwrap();
        project
    }

    const ANN: ObjectId = ObjectId(1);

    fn clip(project: &Project, name: &str) -> usize {
        let mut clips = project.document().clips(ANN).into_iter();
        clips.position(|clip| clip.0 == name).expect(name)
    }

    fn perform(project: &mut Project, name: &str, frame: u32) -> BlockId {
        let clip = clip(project, name);
        let edit = Edit::Perform {
            id: ANN,
            clip,
            frame,
            repeat: false,
        };
        project.edit(edit).unwrap();
        let blocks = project.document().blocks(ANN);
        let block = blocks.iter().find(|b| b.clip == clip && b.frame == frame);
        block.unwrap().id
    }

    fn set(project: &mut Project, block: Block) {
        project.edit(Edit::SetBlock(block)).unwrap();
    }

    fn block(project: &Project, id: BlockId) -> Block {
        let blocks = project.document().blocks(ANN).iter();
        *blocks.clone().find(|b| b.id == id).unwrap()
    }

    fn morph(project: &mut Project, shape: usize, edit: TrackEdit) {
        let edit = Edit::Morph {
            id: ANN,
            shape,
            edit,
        };
        project.edit(edit).unwrap();
    }

    fn set_to(project: &mut Project, shape: usize, frame: u32, weight: f32) {
        let value = Vec3::X * weight;
        morph(project, shape, TrackEdit::Set { frame, value });
    }

    fn at(project: &Project, shape: usize, frame: u32) -> f32 {
        let track = project.document().morph(ANN, shape).unwrap();
        track.at(frame as f32).x
    }

    fn keys(project: &Project, shape: usize) -> usize {
        project.document().morph(ANN, shape).unwrap().keys().len()
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.02, "{a} {b}");
    }

    /// Where the hips are.
    fn hips(project: &Project, frame: u32) -> Vec3 {
        let placed = project.document().placed(ANN, frame as f32);
        placed.unwrap().joint
    }

    #[test]
    fn a_shape_is_set_keyed_and_saved() {
        let mut project = project(face::glb());
        assert_eq!(project.document().morphs(ANN), ["smile", "blink", "Hat 1"]);
        assert_eq!(at(&project, 1, 0), 0.25);
        let old = project.document().to_json();
        set_to(&mut project, 0, 0, 0.5);
        assert_eq!(at(&project, 0, 30), 0.5);
        morph(&mut project, 0, TrackEdit::AddKey(10));
        set_to(&mut project, 0, 20, 1.0);
        near(at(&project, 0, 15), 0.75);
        let skins = project.document().scene(20.0, OrbitCamera::default()).skins;
        assert_eq!(skins[0].morphs, [1.0, 0.25, 0.0]);

        let json = project.document().to_json();
        let read = Document::from_json(&json).unwrap();
        assert_eq!(read.morph(ANN, 0), project.document().morph(ANN, 0));
        for _ in 0..3 {
            project.undo();
        }
        assert_eq!(project.document().to_json(), old);

        // What was saved before there were faces.
        let mut json: serde_json::Value = serde_json::from_str(&json).unwrap();
        let character = json["characters"][0].as_object_mut().unwrap();
        let saved = character.remove("morphs").unwrap();
        let read = Document::from_json(&json.to_string()).unwrap();
        assert_eq!(read.morph(ANN, 1).unwrap().at(0.0).x, 0.25);
        // What nobody could have saved.
        let mut wrong = vec![serde_json::json!([]); 3];
        wrong[0] = saved.as_array().unwrap()[1..].to_vec().into();
        wrong[1] = saved.clone();
        wrong[1][0]["value"][0] = 1.5.into();
        wrong[2] = saved;
        wrong[2][0]["keys"][0]["value"][1] = 0.5.into();
        for wrong in wrong {
            json["characters"][0]["morphs"] = wrong;
            assert!(Document::from_json(&json.to_string()).is_err());
        }
    }

    #[test]
    fn a_wrong_change_is_refused() {
        let mut project = project(face::glb());
        let mut edit = |id, shape, edit| project.edit(Edit::Morph { id, shape, edit });
        let set = |value| TrackEdit::Set { frame: 0, value };
        let hand = ObjectId(7);
        assert_eq!(edit(hand, 0, set(Vec3::X)), Ok(()));
        for value in [Vec3::X * 1.1, Vec3::X * -0.1, Vec3::ONE, Vec3::X * f32::NAN] {
            assert_eq!(edit(ANN, 0, set(value)), Err(EditError::Morph));
        }
        assert_eq!(edit(ANN, 3, set(Vec3::X)), Err(EditError::NoMorph));
        assert_eq!(edit(ObjectId(99), 0, set(Vec3::X)), Err(EditError::NoMorph));
        let gone = TrackEdit::RemoveKey(3);
        assert_eq!(edit(ANN, 0, gone), Err(EditError::NoKey));
        let late = TrackEdit::AddKey(LONGEST + 1);
        assert!(edit(ANN, 0, late).is_err());
    }

    #[test]
    fn a_key_for_everything_is_for_the_face_too() {
        let mut project = project(face::glb());
        project.edit(Edit::AddKeys(ANN, 5)).unwrap();
        assert_eq!(keys(&project, 0), 1);
        // Only a hand.
        project.edit(Edit::AddKeys(ObjectId(7), 9)).unwrap();
        assert_eq!(keys(&project, 0), 1);
        project.edit(Edit::SetFps(60)).unwrap();
        let track = project.document().morph(ANN, 0).unwrap();
        assert_eq!(track.keys()[0].frame, 10);
    }

    #[test]
    fn an_animation_moves_the_face_and_nothing_else() {
        let mut project = project(face::glb());
        let clips = project.document().clips(ANN);
        let clips: Vec<&str> = clips.iter().map(|clip| clip.0).collect();
        assert_eq!(clips, ["Wave", "Talk", "Greet"]);
        let hand = |project: &Project| {
            let track = project
                .document()
                .objects()
                .iter()
                .map(|o| o.rotation.clone());
            track.collect::<Vec<_>>()
        };
        let before = hand(&project);
        perform(&mut project, "Talk", 30);
        assert_eq!(hand(&project), before);
        for (frame, weight) in [(0, 0.0), (30, 0.0), (45, 1.0), (52, 0.53), (60, 0.0)] {
            near(at(&project, 0, frame), weight);
        }
        // A few keys will do, and what stays as it is needs none.
        assert!(keys(&project, 0) <= 5, "{}", keys(&project, 0));
        assert_eq!((keys(&project, 1), keys(&project, 2)), (0, 0));
        let read = Document::from_json(&project.document().to_json()).unwrap();
        assert_eq!(read.morph(ANN, 0), project.document().morph(ANN, 0));
        project.undo();
        assert_eq!(keys(&project, 0), 0);
    }

    #[test]
    fn someone_can_talk_while_walking() {
        let mut project = project(face::glb());
        let wave = perform(&mut project, "Wave", 0);
        let long = Block {
            frames: 90,
            ..block(&project, wave)
        };
        set(&mut project, long);
        let walk: Vec<Vec3> = (0..=90).map(|frame| hips(&project, frame)).collect();
        let talk = perform(&mut project, "Talk", 30);
        assert_eq!(block(&project, wave), long);
        near(at(&project, 0, 45), 1.0);
        let now: Vec<Vec3> = (0..=90).map(|frame| hips(&project, frame)).collect();
        assert_eq!(now, walk);
        project.edit(Edit::RemoveBlock(talk)).unwrap();
        assert_eq!(keys(&project, 0), 0);
        assert_eq!(block(&project, wave), long);
    }

    #[test]
    fn a_face_goes_back_to_what_it_did_under_another() {
        let mut project = project(face::glb());
        let greet = perform(&mut project, "Greet", 0);
        let long = Block {
            frames: 120,
            ..block(&project, greet)
        };
        set(&mut project, long);
        near(at(&project, 0, 60), 0.5);
        perform(&mut project, "Talk", 40);
        assert_eq!(block(&project, greet), long);
        near(at(&project, 0, 30), 0.5);
        near(at(&project, 0, 40), 0.5);
        near(at(&project, 0, 55), 1.0);
        near(at(&project, 0, 70), 0.5);
        near(at(&project, 0, 100), 0.5);
        // Never a jump.
        for frame in 0..120 {
            let step = at(&project, 0, frame + 1) - at(&project, 0, frame);
            assert!(step.abs() < 0.2, "{frame} {step}");
        }
    }

    #[test]
    fn faces_blend_where_animations_overlap() {
        let mut project = project(face::glb());
        let greet = perform(&mut project, "Greet", 0);
        // It moves the body too, so the first one ends with it.
        let other = perform(&mut project, "Greet", 20);
        let [greet, other] = [greet, other].map(|id| block(&project, id));
        assert!(greet.end() > other.frame && greet.end() <= other.end());
        perform(&mut project, "Talk", 60);
        near(at(&project, 0, 25), 0.5);
        near(at(&project, 0, 75), 1.0);
    }

    #[test]
    fn a_change_by_hand_stays_with_its_block() {
        let mut project = project(face::glb());
        let talk = perform(&mut project, "Talk", 30);
        set_to(&mut project, 0, 45, 0.6);
        // One that the animation has nothing to say about.
        morph(&mut project, 1, TrackEdit::AddKey(32));
        set_to(&mut project, 1, 40, 1.0);
        morph(&mut project, 1, TrackEdit::AddKey(48));
        let was: Vec<[f32; 2]> = (30..=60)
            .map(|f| [0, 1].map(|s| at(&project, s, f)))
            .collect();
        near(was[15][0], 0.6);
        let moved = Block {
            frame: 50,
            ..block(&project, talk)
        };
        set(&mut project, moved);
        for (frame, was) in (50..).zip(was) {
            let now = [0, 1].map(|shape| at(&project, shape, frame));
            near(now[0], was[0]);
            near(now[1], was[1]);
        }
        project.edit(Edit::SetFps(60)).unwrap();
        near(at(&project, 0, 130), 0.6);
        near(at(&project, 1, 120), 1.0);
    }

    #[test]
    fn a_face_repeats_and_is_trimmed() {
        let mut project = project(face::glb());
        let talk = perform(&mut project, "Talk", 0);
        let long = Block {
            frames: 75,
            ..block(&project, talk)
        };
        set(&mut project, long);
        for (frame, weight) in [(15, 1.0), (30, 0.0), (45, 1.0), (75, 1.0)] {
            near(at(&project, 0, frame), weight);
        }
        let start = Block {
            frame: 15,
            skip: 15,
            frames: 15,
            ..long
        };
        set(&mut project, start);
        near(at(&project, 0, 30), 0.0);
        near(at(&project, 0, 24), 0.4);
    }

    #[test]
    fn the_face_of_another_file_is_borrowed() {
        let mut project = project(face::glb());
        let motions = |file| Arc::new(Motions::read(file).unwrap());
        let borrow = |project: &mut Project, file| {
            let motions = motions(file);
            project.edit(Edit::Borrow {
                id: ANN,
                name: "More".into(),
                motions,
            })
        };
        borrow(&mut project, face::talk()).unwrap();
        let clips = project.document().clips(ANN).len();
        assert_eq!(clips, 4);
        let edit = Edit::Perform {
            id: ANN,
            clip: 3,
            frame: 0,
            repeat: false,
        };
        project.edit(edit).unwrap();
        near(at(&project, 0, 15), 1.0);
        let read = Document::from_json(&project.document().to_json()).unwrap();
        assert_eq!(read.clips(ANN).len(), 4);

        borrow(&mut project, face::fbx()).unwrap();
        let clip = 4;
        let edit = Edit::Perform {
            id: ANN,
            clip,
            frame: 60,
            repeat: false,
        };
        project.edit(edit).unwrap();
        near(at(&project, 0, 90), 1.0);
        assert!(hips(&project, 90).distance(hips(&project, 60)) > 0.5);

        // Someone who has no face, and other bones.
        let mut other = self::project(person::glb());
        assert_eq!(borrow(&mut other, face::talk()), Err(EditError::OtherBones));
        borrow(&mut other, face::fbx()).unwrap();
    }

    #[test]
    fn an_fbx_moves_the_face() {
        let mut project = project(face::fbx());
        perform(&mut project, "Wave", 0);
        for frame in [15, 21, 30] {
            near(at(&project, 0, frame), frame as f32 / 30.0);
        }
        near(at(&project, 1, 20), 0.25);
    }

    #[test]
    fn a_shape_is_picked_where_it_is() {
        let mut project = project(face::glb());
        let pick = |project: &Project| {
            let camera = OrbitCamera {
                target: Vec3::new(0.25, 1.65, 0.0),
                yaw: 0.0,
                pitch: 0.0,
                ..OrbitCamera::default()
            };
            let scene = project.document().scene(0.0, camera);
            scene.pick([0.5; 2], 1.0)
        };
        assert!(pick(&project).is_none());
        set_to(&mut project, 0, 0, 1.0);
        assert!(pick(&project).is_some());
    }
}
