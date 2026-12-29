//! Animations on the timeline of a character, and the keys they make.
//!
//! The keys of the bones are always there to be seen and changed. When a block
//! changes, its keys are made again, and what was changed by hand goes on top.

use std::collections::{HashMap, HashSet};

use super::face::Pace;
use super::*;
use crate::clip::thin;

/// What [`Block`]s are called by. It is never used twice in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BlockId(pub u64);

/// An animation at a place on the timeline of a character.
///
/// Where one starts before the last has ended, the last turns into it for as
/// long as they are both there. It goes on from where that one has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// What it is called by.
    pub id: BlockId,
    /// Which of [`Document::clips`].
    pub clip: usize,
    /// The frame it starts on.
    pub frame: u32,
    /// How many frames it takes. Past its end the animation starts over.
    pub frames: u32,
    /// How many frames of the animation are left out at the start.
    #[serde(default)]
    pub skip: u32,
}

impl Block {
    /// The frame it ends on.
    pub fn end(&self) -> u32 {
        self.frame.saturating_add(self.frames)
    }
}

/// A bone on the one it is attached to, or the first one in the scene.
#[derive(Clone, Copy)]
pub(super) struct Limb {
    pub at: Vec3,
    pub turn: Quat,
    pub size: Vec3,
}

impl Limb {
    pub fn to(self, other: Self, along: f32) -> Self {
        Self {
            at: self.at.lerp(other.at, along),
            turn: self.turn.slerp(other.turn, along),
            size: self.size.lerp(other.size, along),
        }
    }
}

pub(super) type Pose = Vec<Limb>;

/// An animation as a character does it, on every frame.
pub(super) struct Reel {
    pub poses: Vec<Pose>,
    /// How it has got ahead, each time it starts over.
    pub step: Place,
    /// Whether it ends in the pose it starts in.
    pub seamless: bool,
}

/// What an animation has a say in. Two blocks only get in each other's way when
/// they share something.
#[derive(Clone, Copy)]
struct Says {
    bones: bool,
    face: bool,
}

/// By which of [`Document::clips`] they are.
type Reels = HashMap<usize, Reel>;

/// What was done by hand to the keys of a block.
pub(super) struct Touch {
    /// The frame rate then.
    fps: u32,
    /// The frame of the animation that the first is for.
    skip: u32,
    /// For each frame, how each bone differs: a way and a turn to add, and a size
    /// to multiply by.
    changes: Vec<Pose>,
}

impl Touch {
    /// Change every one of the poses it is made of.
    pub(super) fn each(&mut self, change: impl FnMut(&mut Pose)) {
        self.changes.iter_mut().for_each(change);
    }
}

/// Blocks that are next to each other or overlap.
struct Run {
    start: u32,
    poses: Vec<Pose>,
    /// How high the floor is.
    floor: f32,
}

impl Run {
    fn end(&self) -> u32 {
        self.start + self.poses.len() as u32 - 1
    }
}

impl Character {
    /// Whether a bone goes where its animation says. One that has been attached to
    /// something else doesn't, and a planted one stays where it is.
    pub(super) fn holds(&self, document: &Document, bone: usize) -> bool {
        let object = document.object(self.bones[bone]);
        let on = self.model.bones[bone].parent.map(|on| self.bones[on]);
        object.is_some_and(|o| !o.is_planted() && (on.is_none() || o.parent == on))
    }

    pub(super) fn mix(&self, from: &Pose, to: &Pose, along: f32) -> Pose {
        let limbs = from.iter().zip(to);
        limbs.map(|(from, to)| from.to(*to, along)).collect()
    }

    /// Whether nobody sees one pose jump to the other. The first bone can be
    /// anywhere, unless `whole`.
    fn is_near(&self, a: &Pose, b: &Pose, whole: bool) -> bool {
        let near = self.model.size().max_element();
        a.iter().zip(b).enumerate().all(|(bone, (a, b))| {
            let (mut other, mut turn) = (b.at, b.turn);
            if bone == 0 && !whole {
                other = other.with_x(a.at.x).with_z(a.at.z);
                turn = heading(a.turn) * heading(b.turn).inverse() * b.turn;
            }
            let least = b.size.max(Vec3::splat(SMALLEST));
            a.at.distance(other) < near * 0.005
                && a.turn.angle_between(turn) < 0.08
                && ((a.size - b.size).abs() / least).max_element() < 0.05
        })
    }

    /// What each of its animations has a say in.
    fn says(&self) -> Vec<Says> {
        let says = |(_, clip, from): (&str, &Clip, Option<&Motions>)| {
            let face = clip.has_face(&self.model.morphs);
            let fits = |from: &Motions| from.fit(&self.model).is_some();
            let bones = !face || !clip.moves.is_empty() && from.is_none_or(fits);
            Says { bones, face }
        };
        self.clips().map(says).collect()
    }

    fn blocks_that(&self, say: impl Fn(Says) -> bool) -> Vec<Block> {
        let says = self.says();
        let blocks = self.blocks.iter().copied();
        blocks.filter(|b| say(says[b.clip])).collect()
    }

    /// The blocks that move bones.
    fn bodies(&self) -> Vec<Block> {
        self.blocks_that(|says| says.bones)
    }

    /// The blocks that move the face.
    pub(super) fn faces(&self) -> Vec<Block> {
        self.blocks_that(|says| says.face)
    }

    /// Put them in order, and end what is still going on when the next one ends. What
    /// moves the bones goes on when the next one only moves the face.
    pub(super) fn arrange(&mut self) {
        let says = self.says();
        self.blocks.sort_by_key(|b| (b.frame, b.id.0));
        let (mut bones, mut face) = (u32::MAX, u32::MAX);
        for block in self.blocks.iter_mut().rev() {
            let says = says[block.clip];
            let end = if says.bones { bones } else { face };
            block.frames = block.end().min(end) - block.frame;
            if says.bones {
                bones = bones.min(block.end());
            }
            if says.face {
                face = face.min(block.end());
            }
        }
    }

    pub(super) fn check_blocks(&self) -> Result<(), EditError> {
        let count = self.clips().count();
        for block in &self.blocks {
            if block.clip >= count {
                return Err(EditError::NoClip);
            }
            let end = block.frame.checked_add(block.frames);
            if block.frames == 0 || block.skip > LONGEST || end.is_none_or(|end| end > LONGEST) {
                return Err(EditError::Length);
            }
        }
        Ok(())
    }
}

impl Document {
    /// The animations on the timeline of the model that `id` is a bone of, in
    /// the order they start.
    pub fn blocks(&self, id: ObjectId) -> &[Block] {
        let mut characters = self.characters.iter();
        let character = characters.find(|c| c.bones.contains(&id));
        character.map_or(&[], |c| &c.blocks)
    }

    /// How many frames an animation that takes `seconds` has.
    pub fn frames_in(&self, seconds: f32) -> u32 {
        frames_in(seconds, self.fps)
    }

    /// How many frames it takes to get from one pose to another.
    fn blend(&self) -> u32 {
        (BLEND * self.fps as f32).ceil() as u32
    }

    pub(super) fn pace(&self) -> Pace {
        Pace {
            fps: self.fps,
            blend: self.blend(),
        }
    }

    pub(super) fn perform(
        &mut self,
        id: ObjectId,
        clip: usize,
        frame: u32,
        repeat: bool,
    ) -> Result<(), EditError> {
        self.find(id)?;
        self.check_frame(frame)?;
        let at = self.characters.iter().position(|c| c.bones.contains(&id));
        let at = at.ok_or(EditError::NoClip)?;
        let character = self.characters[at].clone();
        let (_, found, _) = character.clips().nth(clip).ok_or(EditError::NoClip)?;
        let mut frames = self.frames_in(found.seconds());
        if repeat {
            frames = frames.max(self.last_frame - frame);
        }
        let mut block = Block {
            id: BlockId(self.next_id),
            clip,
            frame,
            frames,
            skip: 0,
        };
        let blend = self.blend();
        let mut blocks = character.blocks.clone();
        // It is in place of what it covers.
        let says = character.says();
        let new = says[clip];
        let shares = |b: &Block| match says[b.clip].bones {
            true => new.bones,
            false => new.face,
        };
        blocks.retain(|b| b.frame < frame || b.end() > block.end() || !shares(b));
        let last = blocks.iter_mut().rfind(|b| b.frame < frame && shares(b));
        if let Some(last) = last {
            if last.end() > frame {
                last.frames = last.frames.min(frame + blend - last.frame);
            } else if frame - last.end() < blend {
                // Right after another, they need some time for one to turn into the
                // other, unless they fit as they are.
                let fits = if new.bones && says[last.clip].bones {
                    let reels = self.reels(&character, [&*last, &block])?;
                    let [ends, starts] = [&reels[&last.clip], &reels[&clip]];
                    let ends = ends.at(last.skip + last.frames, true);
                    character.is_near(&ends, &starts.poses[0], false)
                } else {
                    let reels = character.face_reels([&*last, &block], self.fps)?;
                    character.is_face_near(&reels, last, &block)
                };
                let overlap = if fits { 0 } else { blend.min(last.frames - 1) };
                block.frame = last.end() - overlap;
            }
        }
        blocks.push(block);
        self.next_id += 1;
        self.last_frame = self.last_frame.max(block.end().min(LONGEST));
        self.set_blocks(at, blocks)
    }

    fn block_at(&self, id: BlockId) -> Result<(usize, usize), EditError> {
        let mut all = self.characters.iter().enumerate();
        all.find_map(|(at, c)| Some((at, c.blocks.iter().position(|b| b.id == id)?)))
            .ok_or(EditError::NoBlock)
    }

    pub(super) fn set_block(&mut self, block: Block) -> Result<(), EditError> {
        let (character, at) = self.block_at(block.id)?;
        let mut blocks = self.characters[character].blocks.clone();
        blocks[at] = block;
        self.set_blocks(character, blocks)
    }

    pub(super) fn remove_block(&mut self, id: BlockId) -> Result<(), EditError> {
        let (character, at) = self.block_at(id)?;
        let mut blocks = self.characters[character].blocks.clone();
        blocks.remove(at);
        self.set_blocks(character, blocks)
    }

    /// Change the blocks of the character that is `at`, and the keys to fit.
    fn set_blocks(&mut self, at: usize, blocks: Vec<Block>) -> Result<(), EditError> {
        let mut next = self.characters[at].clone();
        next.blocks = blocks;
        next.check_blocks()?;
        next.arrange();
        self.set_face_blocks(at, &mut next)?;
        let (was, now) = (self.characters[at].bodies(), next.bodies());
        if was == now {
            self.characters[at] = next;
            return Ok(());
        }
        // It takes a while to get the poses, and the same ones do for both.
        let blocks = was.iter().chain(&now);
        let reels = self.reels(&next, blocks)?;
        let touches = self.touches(at, &reels)?;
        // The turns of an animation are all there is to its limbs.
        let first = now.first().map_or(0, |b| b.frame);
        self.let_go_all(&next, first.min(self.last_frame))?;
        self.strip(at);
        self.characters[at] = next;
        self.bake(at, &reels, &touches)
    }

    /// Make the keys for the face of `next`, which is the character that is `at` with
    /// other blocks.
    fn set_face_blocks(&self, at: usize, next: &mut Character) -> Result<(), EditError> {
        let last = &self.characters[at];
        let (was, now) = (last.faces(), next.faces());
        if was != now {
            let reels = next.face_reels(was.iter().chain(&now), self.fps)?;
            let touches = last.face_touches(&reels, self.pace());
            let mut face = last.clone();
            face.strip_face();
            next.morphs = face.morphs;
            next.bake_face(&reels, &touches, self.pace());
        }
        Ok(())
    }

    /// Let go of the feet of a character.
    fn let_go_all(&mut self, character: &Character, frame: u32) -> Result<(), EditError> {
        let bones: HashSet<ObjectId> = character.bones.iter().copied().collect();
        let planted = self.objects.iter().filter(|o| o.is_planted());
        let planted = planted.filter(|end| {
            let mut limb = self.chain(Some(end.id)).take(3);
            limb.any(|part| bones.contains(&part.id))
        });
        let planted: Vec<ObjectId> = planted.map(|o| o.id).collect();
        let mut all = planted.into_iter();
        all.try_for_each(|end| self.let_go(end, frame))
    }

    /// Before the frame rate changes to `fps`, take the keys of all blocks away.
    /// Give what this returns to [`Self::bake_all`] when it has changed.
    pub(super) fn strip_all(&mut self, fps: u32) -> Result<Touches, EditError> {
        let mut touches = Vec::new();
        for at in 0..self.characters.len() {
            let character = &self.characters[at];
            let reels = self.reels(character, &character.bodies())?;
            let faces = character.face_reels(&character.faces(), self.fps)?;
            let face = character.face_touches(&faces, self.pace());
            touches.push((self.touches(at, &reels)?, face));
            self.strip(at);
            self.characters[at].strip_face();
            let was = self.fps;
            let long: Vec<f32> = self.characters[at]
                .clips()
                .map(|(_, clip, _)| clip.seconds())
                .collect();
            for block in &mut self.characters[at].blocks {
                let [old, new] =
                    [was, fps].map(|fps| (long[block.clip] * fps as f32).round().max(1.0) as u32);
                let retime = |frame| retime(frame, was, fps);
                let (end, whole) = (block.end(), block.skip + block.frames);
                block.frame = retime(block.frame);
                block.skip = retime(block.skip);
                // One that goes on to the end of its animation still does.
                block.frames = if whole.is_multiple_of(old) {
                    (whole / old * new).saturating_sub(block.skip)
                } else {
                    retime(end).saturating_sub(block.frame)
                };
                block.frames = block.frames.max(1);
            }
            self.characters[at].arrange();
            self.characters[at].check_blocks()?;
        }
        Ok(Touches(touches))
    }

    pub(super) fn bake_all(&mut self, touches: &Touches) -> Result<(), EditError> {
        let pace = self.pace();
        for (at, (touches, face)) in touches.0.iter().enumerate() {
            let character = &mut self.characters[at];
            let faces = character.face_reels(&character.faces(), pace.fps)?;
            character.bake_face(&faces, face, pace);
            let reels = self.reels(&self.characters[at], &self.characters[at].bodies())?;
            self.bake(at, &reels, touches)?;
        }
        Ok(())
    }

    /// What was done by hand to the keys that move the bones of one character.
    pub(super) fn body_touches(&self, at: usize) -> Result<HashMap<BlockId, Touch>, EditError> {
        let character = &self.characters[at];
        self.touches(at, &self.reels(character, &character.bodies())?)
    }

    /// Make the keys that move the bones of one character, after [`Self::strip`].
    pub(super) fn bake_body(
        &mut self,
        at: usize,
        touches: &HashMap<BlockId, Touch>,
    ) -> Result<(), EditError> {
        let reels = self.reels(&self.characters[at], &self.characters[at].bodies())?;
        self.bake(at, &reels, touches)
    }

    /// Take away every key in a block.
    pub(super) fn strip(&mut self, at: usize) {
        let character = self.characters[at].clone();
        let blocks = character.bodies();
        for bone in 0..character.bones.len() {
            if !character.holds(self, bone) {
                continue;
            }
            let id = character.bones[bone];
            for object in self.objects.iter_mut().filter(|o| o.id == id) {
                for property in Property::ALL {
                    for block in &blocks {
                        let track = object.track_mut(property);
                        track.replace(block.frame, block.end(), []);
                    }
                }
            }
        }
    }

    /// What was done by hand to the keys of each block.
    fn touches(&self, at: usize, reels: &Reels) -> Result<HashMap<BlockId, Touch>, EditError> {
        let character = &self.characters[at];
        let mut touches = HashMap::new();
        let blocks = character.bodies();
        if blocks.is_empty() {
            return Ok(touches);
        }
        let mut plain = self.clone();
        plain.let_go_all(character, 0)?;
        plain.strip(at);
        plain.bake(at, reels, &HashMap::new())?;
        // Keys that are the same need no closer look.
        let same = |id: &ObjectId| {
            let [now, was] = [self, &plain].map(|d| d.object(*id));
            now.zip(was).is_some_and(|(now, was)| {
                let tracks = Property::ALL.map(|p| now.track(p) == was.track(p));
                tracks == [true; 3]
            })
        };
        if character.bones.iter().all(same) {
            return Ok(touches);
        }
        for block in &blocks {
            let change = |frame: u32| {
                let [now, was] = [self, &plain].map(|d| d.held(character, frame));
                let limbs = now.iter().zip(&was).enumerate();
                let limbs = limbs.map(|(bone, (now, was))| {
                    let mut at = now.at - was.at;
                    if bone == 0 {
                        at = heading(was.turn).inverse() * at;
                    }
                    Limb {
                        at,
                        turn: (was.turn.inverse() * now.turn).normalize(),
                        size: now.size / was.size.max(Vec3::splat(SMALLEST)),
                    }
                });
                limbs.collect()
            };
            let touch = Touch {
                fps: self.fps,
                skip: block.skip,
                changes: (block.frame..=block.end()).map(change).collect(),
            };
            touches.insert(block.id, touch);
        }
        Ok(touches)
    }

    /// How the bones are on `frame`. A planted foot turns those of its leg.
    pub(super) fn held(&self, character: &Character, frame: u32) -> Pose {
        let at = frame as f32;
        let mut bones = character.bones.iter();
        let planted = bones.any(|id| self.object(*id).is_some_and(Object::is_planted));
        let places = planted.then(|| self.places(at));
        let limb = |id: &ObjectId| {
            let object = self.object(*id);
            let mut limb = object.map_or(
                Limb {
                    at: Vec3::ZERO,
                    turn: Quat::IDENTITY,
                    size: Vec3::ONE,
                },
                |o| Limb {
                    at: o.position.at(at),
                    turn: quat(o.rotation.at(at)),
                    size: o.scale.at(at),
                },
            );
            if let Some(places) = &places {
                let on = object.and_then(|o| o.parent);
                let on = on.map_or(Place::SCENE, |on| places[&on]);
                let back = on.turn.inverse();
                limb.at = back * (places[id].at - on.at);
                limb.turn = back * places[id].turn;
            }
            limb
        };
        character.bones.iter().map(limb).collect()
    }

    /// Make the keys of every block, after [`Self::strip`].
    fn bake(
        &mut self,
        at: usize,
        reels: &Reels,
        touches: &HashMap<BlockId, Touch>,
    ) -> Result<(), EditError> {
        let character = self.characters[at].clone();
        let mut run: Option<Run> = None;
        for block in &character.bodies() {
            if let Some(done) = run.take_if(|run| run.end() < block.frame) {
                self.write(&character, done)?;
            }
            let reel = &reels[&block.clip];
            let floor = match &run {
                Some(run) => run.floor,
                None => self.floor(&character, block.frame),
            };
            let before = match &run {
                Some(run) => run.poses[(block.frame - run.start) as usize].clone(),
                None => self.held(&character, block.frame),
            };
            // Start from where it is, and the way that faces.
            let first = reel.at(block.skip, false);
            let mut turn = heading(before[0].turn);
            let root = self.object(character.bones[0]).ok_or(EditError::NoObject)?;
            let mut keys = root.rotation.keys().iter();
            if run.is_some() || keys.any(|key| key.frame < block.frame) {
                // It carries on from another one, which could have turned it.
                turn *= heading(first[0].turn).inverse();
            }
            let mut by = before[0].at - turn * first[0].at;
            by.y = floor;
            let on = Place { at: by, turn };

            let touch = touches.get(&block.id);
            let poses = (0..=block.frames).map(|frame| {
                let at = block.skip + frame;
                let mut pose = reel.at(at, frame == block.frames);
                if !reel.seamless {
                    // It gets back to its first pose before it starts over.
                    let long = reel.poses.len() as u32 - 1;
                    let blend = self.blend().min(long / 2);
                    let left = long - at % long;
                    let over = at - at % long + long < block.skip + block.frames;
                    if over && left < blend {
                        let mut next = reel.at(at + left, false);
                        // It keeps its speed over the floor.
                        next[0].at = next[0].at.with_x(pose[0].at.x).with_z(pose[0].at.z);
                        let ahead = heading(pose[0].turn) * heading(next[0].turn).inverse();
                        next[0].turn = ahead * next[0].turn;
                        let along = smooth(1.0 - left as f32 / blend as f32);
                        pose = character.mix(&pose, &next, along);
                    }
                }
                let root = on.on(pose[0].at, pose[0].turn);
                (pose[0].at, pose[0].turn) = (root.at, root.turn);
                if let Some(touch) = touch {
                    touch.apply(at, self.fps, &mut pose);
                }
                pose
            });
            let poses: Vec<Pose> = poses.collect();

            let run = run.get_or_insert_with(|| Run {
                start: block.frame,
                poses: vec![before.clone()],
                floor,
            });
            // Without anything to turn into it, the last pose does for a moment.
            let there = block.frame == 0 || character.is_near(&before, &poses[0], true);
            let least = if there { 0 } else { self.blend() };
            let fade = (run.end() - block.frame).max(least).min(block.frames);
            let from = (block.frame - run.start) as usize;
            let last = run.poses.len() - 1;
            for (frame, pose) in poses.into_iter().enumerate() {
                let under = &run.poses[(from + frame).min(last)];
                let pose = if (frame as u32) < fade {
                    character.mix(under, &pose, smooth(frame as f32 / fade as f32))
                } else {
                    pose
                };
                match run.poses.get_mut(from + frame) {
                    Some(at) => *at = pose,
                    None => run.poses.push(pose),
                }
            }
        }
        if let Some(done) = run {
            self.write(&character, done)?;
        }
        for id in &character.bones {
            self.find(*id)?.check()?;
        }
        Ok(())
    }

    /// Turn poses into keys.
    fn write(&mut self, character: &Character, run: Run) -> Result<(), EditError> {
        let model = &character.model;
        let near = model.size().max_element();
        let joints = self.joints(character)?;
        let (start, end) = (run.start, run.end());
        for (bone, id) in character.bones.iter().enumerate() {
            if !character.holds(self, bone) {
                continue;
            }
            let on = model.bones[bone].parent;
            let object = self.object(*id).ok_or(EditError::NoObject)?;
            let was = object.rotation.at(start as f32);
            let mut degrees = was;
            let (mut places, mut turns, mut sizes) = (Vec::new(), Vec::new(), Vec::new());
            for pose in &run.poses {
                degrees = degrees_near(pose[bone].turn, degrees);
                places.push(pose[bone].at);
                turns.push(degrees);
                sizes.push(pose[bone].size.max(Vec3::splat(SMALLEST)));
            }
            // What an animation leaves alone stays as it was made.
            let rest = joints[bone] - on.map_or(Vec3::ZERO, |on| joints[on]);
            for (property, values, rest) in [
                (Property::Position, places, rest),
                (Property::Scale, sizes, model.bones[bone].size),
                (Property::Rotation, turns, was),
            ] {
                let track = self.find(*id)?.track_mut(property);
                let mut all = values.iter();
                let still =
                    track.keys().is_empty() && all.all(|v| miss(property, *v, rest, near) <= 1.0);
                if still && !(bone == 0 && property == Property::Position) {
                    continue;
                }
                let keep = thin(values.len() - 1, |from, to, i| {
                    let along = (i - from) as f32 / (to - from) as f32;
                    let line = values[from].lerp(values[to], along);
                    miss(property, line, values[i], near)
                });
                let keys = keep.into_iter().map(|i| Key {
                    frame: start + i as u32,
                    value: values[i],
                    ease: Ease::Linear,
                });
                track.replace(start, end, keys);
            }
        }
        Ok(())
    }

    /// Where each joint is before it is posed. It can have been moved.
    pub(super) fn joints(&self, character: &Character) -> Result<Vec<Vec3>, EditError> {
        let bones = character.model.bones.iter().zip(&character.bones);
        let joint = |(bone, id): (&crate::model::Bone, &ObjectId)| {
            Some(bone.middle + bone.size * self.object(*id)?.joint)
        };
        let joints: Option<_> = bones.map(joint).collect();
        joints.ok_or(EditError::NoObject)
    }

    /// The animations of `blocks`.
    fn reels<'a>(
        &self,
        character: &Character,
        blocks: impl IntoIterator<Item = &'a Block>,
    ) -> Result<Reels, EditError> {
        let clips: HashSet<usize> = blocks.into_iter().map(|b| b.clip).collect();
        let reels = clips.into_iter();
        reels
            .map(|clip| Ok((clip, self.reel(character, clip)?)))
            .collect()
    }

    pub(super) fn reel(&self, character: &Character, clip: usize) -> Result<Reel, EditError> {
        let model = &*character.model;
        let (_, clip, from) = character.clips().nth(clip).ok_or(EditError::NoClip)?;
        let fit = |from: &'_ Motions| from.fit(model).ok_or(EditError::OtherBones);
        let borrowed = match from {
            Some(from) => Some((from, fit(from)?)),
            None => None,
        };
        let performance = Performance {
            model,
            clip,
            borrowed,
        };
        let count = self.frames_in(clip.seconds());
        if count > LONGEST {
            return Err(EditError::Length);
        }
        let joints = self.joints(character)?;
        let mut poses: Vec<Vec<(Place, Vec3)>> = Vec::new();
        for sample in 0..=count {
            let seconds = clip.seconds() * sample as f32 / count as f32;
            let moved = performance.motion(seconds);
            let pose = moved.iter().enumerate().map(|(bone, moved)| {
                let (scale, turn, _) = moved.to_scale_rotation_translation();
                let last = poses.last().map_or(Quat::IDENTITY, |p| p[bone].0.turn);
                // Things are hidden by giving them no size, which has no turn.
                let turn = turn.is_finite().then(|| turn.normalize());
                let place = Place {
                    at: moved.transform_point3(joints[bone]),
                    turn: turn.filter(|t| t.is_finite()).unwrap_or(last),
                };
                let size = model.bones[bone].size * scale.abs();
                (place, size.max(Vec3::splat(SMALLEST)))
            });
            let pose = pose.collect();
            poses.push(pose);
        }

        // Legs of another build don't quite get to the floor, or go into it. Most
        // of the time something is on it, so go by a moment that is lower than
        // most, but not by one where a toe digs in.
        if performance.borrowed.is_some() {
            let low = |pose: &Vec<(Place, Vec3)>| {
                let bones = pose.iter().map(|(place, _)| place.at.y);
                bones.fold(f32::INFINITY, f32::min)
            };
            let mut lows: Vec<f32> = poses.iter().map(low).collect();
            lows.sort_by(f32::total_cmp);
            let rest = joints.iter().map(|at| at.y).fold(f32::INFINITY, f32::min);
            let off = lows[lows.len() / 4] - rest;
            if off.abs() < model.size().y * 0.08 {
                for (place, _) in poses.iter_mut().flatten() {
                    place.at.y -= off;
                }
            }
        }

        // Some skeletons stand on a bone that stays behind when the hips walk off.
        // Take it along, or the next one would start back there.
        let hips = performance
            .borrowed
            .as_ref()
            .and_then(|(_, fit)| fit.hips());
        let hips = hips.or_else(|| model.hips());
        if let Some(hips) = hips.filter(|_| model.bones[0].reach.is_none()) {
            let far = |bone: usize| {
                let [first, last] = [0, count as usize].map(|i| poses[i][bone].0.at);
                (last - first).with_y(0.0).length() / model.size().max_element()
            };
            if far(0) < 0.001 && far(hips) > 0.05 {
                let start = poses[0][hips].0.at;
                for pose in &mut poses {
                    let by = (pose[hips].0.at - start).with_y(0.0);
                    pose[0].0.at += by;
                }
            }
        }

        let [first, last] = [0, count as usize].map(|i| poses[i][0].0);
        let turn = heading(last.turn) * heading(first.turn).inverse();
        let at = (last.at - turn * first.at).with_y(0.0);
        // As the numbers of each bone, which count from what it is attached to.
        let local = |pose: Vec<(Place, Vec3)>| {
            let limb = |(bone, (place, size)): (usize, &(Place, Vec3))| {
                let on = model.bones[bone].parent;
                let on = on.map_or(Place::SCENE, |on| pose[on].0);
                let back = on.turn.inverse();
                Limb {
                    at: back * (place.at - on.at),
                    turn: (back * place.turn).normalize(),
                    size: *size,
                }
            };
            pose.iter().enumerate().map(limb).collect()
        };
        let poses: Vec<Pose> = poses.into_iter().map(local).collect();
        Ok(Reel {
            seamless: character.is_near(&poses[count as usize], &poses[0], false),
            poses,
            step: Place { at, turn },
        })
    }

    /// How far a character has been lifted from where it stood, going by the
    /// lowest of its joints. A foot is off the floor a little in many poses.
    pub(super) fn floor(&self, character: &Character, frame: u32) -> f32 {
        let places = self.places(frame as f32);
        let root = self.object(character.bones[0]);
        let on = root.and_then(|root| root.parent);
        let on = on.map_or(Place::SCENE, |on| places[&on]);
        let up = |id: &ObjectId| (on.turn.inverse() * (places[id].at - on.at)).y;
        let low = character.bones.iter().map(up).fold(f32::INFINITY, f32::min);
        let rest = character.model.bones.iter().map(|bone| bone.joint.y);
        let lifted = low - rest.fold(f32::INFINITY, f32::min);
        if lifted.abs() < character.model.size().y * 0.05 {
            0.0
        } else {
            lifted
        }
    }
}

/// For each character, what was done by hand to its blocks.
pub(super) struct Touches(Vec<(HashMap<BlockId, Touch>, face::Touches)>);

impl Reel {
    /// The pose on a frame, which can be after it has started over. With `last`,
    /// it hasn't started over quite yet.
    fn at(&self, frame: u32, last: bool) -> Pose {
        let long = self.poses.len() as u32 - 1;
        let (mut times, mut rest) = (frame / long, frame % long);
        if last && rest == 0 && times > 0 {
            (times, rest) = (times - 1, long);
        }
        let mut on = Place::SCENE;
        for _ in 0..times {
            on = on.on(self.step.at, self.step.turn);
        }
        let mut pose = self.poses[rest as usize].clone();
        let root = on.on(pose[0].at, pose[0].turn);
        (pose[0].at, pose[0].turn) = (root.at, root.turn);
        pose
    }
}

impl Touch {
    /// Change the pose on a frame of the animation the way it was changed there.
    fn apply(&self, frame: u32, fps: u32, pose: &mut Pose) {
        let at = retime(frame, fps, self.fps).saturating_sub(self.skip) as usize;
        let Some(change) = self.changes.get(at).or(self.changes.last()) else {
            return;
        };
        for (bone, (limb, change)) in pose.iter_mut().zip(change).enumerate() {
            limb.at += match bone {
                0 => heading(limb.turn) * change.at,
                _ => change.at,
            };
            limb.turn = (limb.turn * change.turn).normalize();
            limb.size *= change.size;
        }
    }
}

/// How many frames an animation that takes `seconds` has.
pub(super) fn frames_in(seconds: f32, fps: u32) -> u32 {
    (seconds * fps as f32).round().max(1.0) as u32
}

/// Slow at both ends.
pub(super) fn smooth(along: f32) -> f32 {
    along * along * (3.0 - 2.0 * along)
}
