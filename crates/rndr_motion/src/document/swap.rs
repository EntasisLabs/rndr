//! Puts another model in the place of a character, such as the same one in other
//! clothes. It goes on with all that the last one did.

use super::blocks::Limb;
use super::*;

/// What changes from one model to another.
struct Change {
    /// For each bone of the new one, which of the old ones it is.
    bones: Vec<Option<usize>>,
    /// The same for the shapes of a face.
    morphs: Vec<Option<usize>>,
}

impl Change {
    fn new(from: &Model, to: &Model) -> Option<Self> {
        let same = |to: Vec<&str>, from: Vec<&str>| -> Vec<Option<usize>> {
            let mut left: Vec<Option<&str>> = from.into_iter().map(Some).collect();
            let find = |name: &&str| {
                let at = left.iter().position(|known| known.as_ref() == Some(name))?;
                left[at] = None;
                Some(at)
            };
            to.iter().map(find).collect()
        };
        let bones = |model| -> Vec<&str> {
            let model: &Model = model;
            model.bones.iter().map(|b| b.name.as_str()).collect()
        };
        let morphs = |model| -> Vec<&str> {
            let model: &Model = model;
            model.morphs.iter().map(|m| m.name.as_str()).collect()
        };
        let mut change = Self {
            bones: same(bones(to), bones(from)),
            morphs: same(morphs(to), morphs(from)),
        };
        // The first ones carry all the others, whatever they are called.
        if change.bones.first() != Some(&Some(0)) {
            for bone in &mut change.bones {
                *bone = bone.filter(|at| *at != 0);
            }
            *change.bones.first_mut()? = Some(0);
        }
        let kept = change.bones.iter().flatten().count();
        let is_alike = kept * 2 > from.bones.len().min(to.bones.len());
        is_alike.then_some(change)
    }

    fn pick<T: Clone>(which: &[Option<usize>], from: &[T], other: &T) -> Vec<T> {
        let pick = |at: &Option<usize>| at.and_then(|at| from.get(at)).unwrap_or(other).clone();
        which.iter().map(pick).collect()
    }
}

impl Document {
    /// Have the character that `id` is a bone of be `model` from now on.
    pub(super) fn swap_model(&mut self, id: ObjectId, model: &Arc<Model>) -> Result<(), EditError> {
        let at = self.characters.iter().position(|c| c.bones.contains(&id));
        let at = at.ok_or(EditError::NoObject)?;
        let last = self.characters[at].clone();
        let change = Change::new(&last.model, model).ok_or(EditError::OtherBones)?;

        // What was done by hand to its animations is kept apart from what they do.
        let pace = self.pace();
        let mut touches = self.body_touches(at)?;
        let reels = last.face_reels(&last.faces(), pace.fps)?;
        let mut face_touches = last.face_touches(&reels, pace);
        for object in self
            .objects
            .iter_mut()
            .filter(|o| last.bones.contains(&o.id))
        {
            for property in Property::ALL {
                object.track_mut(property).settle();
            }
        }
        let morphs = &mut self.characters[at].morphs;
        morphs.iter_mut().for_each(Track::settle);
        self.strip(at);
        self.characters[at].strip_face();
        let still = Limb {
            at: Vec3::ZERO,
            turn: Quat::IDENTITY,
            size: Vec3::ONE,
        };
        for touch in touches.values_mut() {
            touch.each(|pose| *pose = Change::pick(&change.bones, pose, &still));
        }
        for touch in face_touches.values_mut() {
            touch.pick(
                |all| Change::pick(&change.morphs, all, &0.0),
                |all| Change::pick(&change.morphs, all, &false),
            );
        }

        let mut next = self.characters[at].clone();
        next.model = Arc::clone(model);
        next.resize(last.grown, &[])?;
        next.find_clips(&last);
        next.bones = self.swap_bones(&last, &next.model, &change)?;
        let morphs = next.model.morphs.iter().zip(&change.morphs);
        let morphs = morphs.map(|(shape, was)| match was {
            Some(was) => self.characters[at].morphs[*was].clone(),
            None => face::still(shape.rest),
        });
        next.morphs = morphs.collect();
        next.check_blocks()?;
        next.arrange();
        let reels = next.face_reels(&next.faces(), pace.fps)?;
        next.bake_face(&reels, &face_touches, pace);
        self.characters[at] = next;
        self.bake_body(at, &touches)
    }

    /// Fit the objects of its bones to another model, and return those of that.
    fn swap_bones(
        &mut self,
        last: &Character,
        model: &Model,
        change: &Change,
    ) -> Result<Vec<ObjectId>, EditError> {
        let old = &last.model.bones;
        // What hangs from a bone that is gone goes on the one before that.
        let is_kept = |bone: usize| change.bones.contains(&Some(bone));
        for bone in (0..old.len()).rev().filter(|bone| !is_kept(*bone)) {
            let id = last.bones[bone];
            let on = self.find(id)?.parent;
            let hangs = self.objects.iter().filter(|o| o.parent == Some(id));
            for part in hangs.map(|o| o.id).collect::<Vec<_>>() {
                self.attach(part, on, 0)?;
            }
            if self.find(id)?.is_planted() {
                self.let_go(id, 0)?;
            }
            self.objects.retain(|o| o.id != id);
        }

        let was: Vec<Vec3> = {
            let joint = |(bone, id): (&crate::model::Bone, &ObjectId)| {
                let object = self.object(*id);
                object.map_or(bone.joint, |o| bone.middle + bone.size * o.joint)
            };
            old.iter().zip(&last.bones).map(joint).collect()
        };
        let mut ids: Vec<ObjectId> = Vec::new();
        let mut now: Vec<Vec3> = Vec::new();
        for (bone, from) in model.bones.iter().zip(&change.bones) {
            let on = bone.parent.map(|on| now[on]);
            let parent = bone.parent.map(|on| ids[on]);
            let Some(from) = *from else {
                now.push(bone.joint);
                let mut object = Object::new(Shape::Bone, bone.name.clone(), Color::WHITE)
                    .at(bone.joint - on.unwrap_or_default());
                object.joint = (bone.joint - bone.middle) / bone.size;
                object.scale = Track::new(bone.size);
                object.check()?;
                ids.push(self.push(object, parent));
                continue;
            };
            let (id, last_bone) = (last.bones[from], &old[from]);
            // A joint that was moved by hand stays as far from where it was made.
            let joint = bone.joint + was[from] - last_bone.joint;
            now.push(joint);
            ids.push(id);
            let last_on = last_bone.parent.map(|on| last.bones[on]);
            let rest = |on: Option<Vec3>, joint: Vec3| match on {
                Some(on) => joint - on,
                // It stays where it is on the floor.
                None => Vec3::Y * joint.y,
            };
            let last_rest = rest(last_bone.parent.map(|on| was[on]), was[from]);
            let shift = rest(on, joint) - last_rest;
            let grown = bone.size / last_bone.size;
            let object = self.find(id)?;
            let hangs = object.parent == last_on;
            if hangs && parent.is_some() {
                object.parent = parent;
            }
            if object.is_planted() {
                // The floor is where it was.
                object
                    .position
                    .map(|at| at + Vec3::Y * (joint.y - was[from].y));
                object.planted = object.planted.map(|at| at + shift);
            } else if hangs || last_on.is_none() {
                object.position.map(|at| at + shift);
            }
            object.scale.map(|size| size * grown);
            object.joint = (joint - bone.middle) / bone.size;
            object.check()?;
        }
        Ok(ids)
    }
}

impl Character {
    /// Have the blocks be about the same animations as in `last`, whose model it had. When
    /// the new one can't do one of them, it borrows those of the last one.
    fn find_clips(&mut self, last: &Self) {
        let (old, new) = (last.model.clips(), self.model.clips());
        let count = old.len();
        let find = |clip: usize| {
            let is_same = |at: &usize| new.get(*at).map(Clip::name) == Some(old[clip].name());
            Some(clip)
                .filter(is_same)
                .or_else(|| (0..new.len()).find(is_same))
        };
        let lost = self
            .blocks
            .iter()
            .any(|b| b.clip < count && find(b.clip).is_none());
        let own = lost
            .then(|| Motions::read(last.model.file().to_vec()).ok())
            .flatten();
        let own = own.filter(|own| own.fit(&self.model).is_some());
        let clips: usize = self.borrowed.iter().map(|b| b.motions.clips().len()).sum();
        let blocks = std::mem::take(&mut self.blocks).into_iter();
        let blocks = blocks.filter_map(|block| {
            let clip = if let Some(borrowed) = block.clip.checked_sub(count) {
                new.len() + borrowed
            } else if let Some(clip) = find(block.clip) {
                clip
            } else {
                // They are left out there when nothing moves.
                let mut all = own.as_ref()?.clips().iter();
                let at = all.position(|clip| clip.name() == old[block.clip].name())?;
                new.len() + clips + at
            };
            Some(Block { clip, ..block })
        });
        let blocks = blocks.collect();
        self.blocks = blocks;
        if let Some(motions) = own {
            let name = match last.name.is_empty() {
                true => "Before".to_owned(),
                false => last.name.clone(),
            };
            self.borrowed.push(Borrowed {
                name,
                motions: Arc::new(motions),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{person, Project};

    fn someone() -> (Project, Arc<Model>, ObjectId) {
        let model = Arc::new(Model::read(person::glb()).unwrap());
        let mut project = Project::default();
        let id = project.add_model(Arc::clone(&model), "Person", Vec3::X);
        (project, model, id.unwrap())
    }

    fn named(project: &Project, name: &str) -> ObjectId {
        let mut all = project.document().objects().iter();
        all.find(|o| o.name == name).unwrap().id()
    }

    #[test]
    fn the_same_model_changes_nothing() {
        let (mut project, model, id) = someone();
        let hand = named(&project, "LeftHand");
        let perform = Edit::Perform {
            id,
            clip: 0,
            frame: 5,
            repeat: true,
        };
        project.edit(perform).unwrap();
        // Something by hand, on a block and beside it.
        let turn = Vec3::new(10.0, 0.0, 20.0);
        project
            .edit(Edit::AddKey(hand, Property::Rotation, 12))
            .unwrap();
        let turned = Edit::Set {
            id: hand,
            property: Property::Rotation,
            frame: 12,
            value: turn,
        };
        project.edit(turned).unwrap();
        let before = project.document().clone();
        project.edit(Edit::SwapModel { id, model }).unwrap();
        let after = project.document();
        assert_eq!(before.blocks(id), after.blocks(id));
        for frame in 0..40 {
            for object in before.objects() {
                let places = [&before, after].map(|d| d.placed(object.id(), frame as f32).unwrap());
                let [was, now] = places;
                assert!(
                    was.joint.distance(now.joint) < 2e-3,
                    "{} {frame}",
                    object.name
                );
                let turned = was.cube.rotation.angle_between(now.cube.rotation);
                assert!(turned < 0.02, "{} {frame}: {turned}", object.name);
            }
        }
    }

    #[test]
    fn something_else_altogether_is_refused() {
        let (mut project, model, id) = someone();
        let mut file = person::glb();
        for bone in &model.bones[1..] {
            let name = format!("{}\"", bone.name);
            let at = file.windows(name.len()).position(|w| w == name.as_bytes());
            file[at.unwrap() + name.len() - 2] = b'?';
        }
        let other = Arc::new(Model::read(file).unwrap());
        let before = project.document().clone();
        let swap = Edit::SwapModel { id, model: other };
        assert_eq!(project.edit(swap), Err(EditError::OtherBones));
        assert_eq!(*project.document(), before);
    }
}
