//! Laying things out: moving, copying and putting down several objects at once.

use super::*;

/// Something that is this much as high as it is wide lies flat, like a floor.
const FLAT: f32 = 0.02;
/// Room to leave around something that is put in a free place.
const ROOM: f32 = 0.2;
/// Two heights that are as good as the same.
const SAME: f32 = 0.02;
/// On how many frames to look where things go.
const WATCHED: u32 = 8;
/// How far from where it is wanted a free place can be, in steps.
const FARTHEST_STEP: i32 = 40;

/// Several objects moved, turned and grown as if they were one. See
/// [`Edit::Shift`].
#[derive(Clone, Debug, PartialEq)]
pub struct Shift {
    /// The objects. One that is attached to another of them follows that.
    pub ids: Vec<ObjectId>,
    /// How far they go, in the scene.
    pub by: Vec3,
    /// How they turn about `about`, as [`Object::rotation`] has it.
    pub turn: Vec3,
    /// How many times as large they get, away from `about`.
    pub grow: f32,
    /// The point that stays where it is when they turn or grow.
    pub about: Vec3,
    /// What they are attached to counts as being where it is on this frame.
    pub frame: u32,
}

impl Shift {
    /// Move `ids` by `by`.
    pub fn by(ids: Vec<ObjectId>, by: Vec3, frame: u32) -> Self {
        Self {
            ids,
            by,
            turn: Vec3::ZERO,
            grow: 1.0,
            about: Vec3::ZERO,
            frame,
        }
    }
}

/// Objects to put into a document again, with all that is attached to them. See
/// [`Document::copy`] and [`Edit::Paste`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copied {
    /// Only these objects, attached to nothing else.
    document: Document,
    /// What was attached to something that isn't copied, as it was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    on: Vec<Object>,
    /// How high what they were above is.
    ground: f32,
    frame: u32,
}

impl Copied {
    /// The same, attached to nothing when it is put into a document.
    pub fn alone(self) -> Self {
        Self {
            on: Vec::new(),
            ..self
        }
    }

    /// The lowest and the highest corner of a box around all of it. That goes down to
    /// what it was above.
    pub fn bounds(&self) -> [Vec3; 2] {
        let all: Vec<ObjectId> = self.document.objects.iter().map(|o| o.id).collect();
        let bounds = self.document.bounds(&all, self.frame as f32);
        let [low, high] = bounds.unwrap_or_default();
        [low.with_y(low.y.min(self.ground)), high]
    }

    /// The objects, with nothing else.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Attach what is attached to nothing to the largest, if they are all the same in a
    /// game.
    pub(super) fn join(&mut self) {
        let document = &mut self.document;
        let tops = document.objects.iter().filter(|o| o.parent.is_none());
        let tops: Vec<ObjectId> = tops.map(|o| o.id).collect();
        let largest = tops.iter().max_by(|a, b| {
            let size = |id: &ObjectId| {
                let bounds = document.bounds(&[*id], self.frame as f32);
                bounds.map_or(0.0, |[low, high]| (high - low).length())
            };
            size(a).total_cmp(&size(b))
        });
        let Some(largest) = largest.copied() else {
            return;
        };
        let role = document.role(largest);
        let is_same = |id: &ObjectId| {
            document.role(*id) == role
                && document.object(*id).is_some_and(|o| o.shape != Shape::Bone)
        };
        if !tops.iter().all(is_same) {
            return;
        }
        for id in tops.into_iter().filter(|id| *id != largest) {
            // One that can't be is there by itself.
            let _ = document.attach(id, Some(largest), self.frame);
        }
    }

    /// Call it `name`, if it is one thing.
    pub(super) fn call(&mut self, name: &str) {
        let mut tops = self
            .document
            .objects
            .iter_mut()
            .filter(|o| o.parent.is_none());
        if let (Some(only), None) = (tops.next(), tops.next()) {
            only.name = name.to_owned();
        }
    }

    pub(super) fn checked(self) -> Result<Self, String> {
        let document = self.document.checked()?;
        let is_whole = self.frame <= LONGEST && self.ground.is_finite() && self.on.is_empty();
        if !is_whole || document.objects.is_empty() || !document.kept.is_empty() {
            return Err("something that was put away in it can't be used".into());
        }
        Ok(Self { document, ..self })
    }

    pub(super) fn reshape(&mut self, from: &Arc<Form>, to: &Arc<Form>) -> Result<(), EditError> {
        self.document.reshape(from, to)
    }

    pub(super) fn forms(&mut self) -> impl Iterator<Item = &mut Arc<Form>> {
        self.document.objects.iter_mut().filter_map(kept::made)
    }
}

/// An object in the way, with the box around it.
struct Obstacle {
    /// Whether it can be stood on. A coin can't, and neither can a character.
    is_ground: bool,
    cube: Cube,
    low: Vec3,
    high: Vec3,
}

impl Obstacle {
    fn is_over(&self, low: Vec3, high: Vec3) -> bool {
        self.low.x < high.x && self.high.x > low.x && self.low.z < high.z && self.high.z > low.z
    }

    /// Where a line straight up at `at` goes in and out.
    fn along(&self, at: Vec3) -> Option<[f32; 2]> {
        let above = at.with_y(self.high.y + 1.0);
        let below = at.with_y(self.low.y - 1.0);
        let (_, _, down) = self.cube.hit(above, Vec3::NEG_Y)?;
        let (_, _, up) = self.cube.hit(below, Vec3::Y)?;
        Some([below.y + up, above.y - down])
    }
}

/// The highest ground at `at` that isn't above that. In the middle of something it
/// is the top of that.
fn ground(blocks: &[&Obstacle], at: Vec3) -> f32 {
    let lines = blocks.iter().filter_map(|block| block.along(at));
    let lines: Vec<[f32; 2]> = lines.collect();
    let mut y = at.y.max(0.0);
    while let Some([_, top]) = lines.iter().find(|[low, top]| *low < y && y < *top - 1e-4) {
        y = *top;
    }
    let tops = lines.iter().map(|[_, top]| *top);
    let under = tops.filter(|top| *top <= y + 1e-3);
    under.fold(0.0, f32::max)
}

/// Places all over a rectangle.
fn over(low: Vec3, high: Vec3) -> impl Iterator<Item = Vec3> {
    const SIDE: u32 = 6;
    (0..=SIDE).flat_map(move |x| {
        (0..=SIDE).map(move |z| {
            let along = Vec3::new(x as f32, 0.0, z as f32) / SIDE as f32;
            low + (high - low) * along
        })
    })
}

impl Document {
    /// What `id` is a part of: itself, or the last thing it is attached to through
    /// others.
    pub fn whole(&self, id: ObjectId) -> ObjectId {
        self.chain(Some(id)).last().map_or(id, |object| object.id)
    }

    /// `ids` without those that are attached to another of them, and each once.
    pub fn tops(&self, ids: &[ObjectId]) -> Vec<ObjectId> {
        let mut tops = Vec::new();
        for id in ids {
            let above = self.chain(self.object(*id).and_then(Object::parent));
            let follows = above.map(|o| o.id).any(|on| ids.contains(&on));
            if !follows && !tops.contains(id) {
                tops.push(*id);
            }
        }
        tops
    }

    /// The lowest and the highest corner of a box around `ids` and everything
    /// attached to them. A character ends where it stands, and holes only count when
    /// there is nothing else.
    pub fn bounds(&self, ids: &[ObjectId], frame: f32) -> Option<[Vec3; 2]> {
        let places = self.places(frame);
        let mut group = HashSet::new();
        ids.iter().for_each(|id| group.extend(self.group(*id)));
        let mut bounds: Option<[Vec3; 2]> = None;
        let own = self.objects.iter().filter(|o| group.contains(&o.id));
        let is_solid = own.clone().any(|o| !o.hole);
        for object in own.filter(|o| !(o.hole && is_solid)) {
            let [mut low, high] = around(&self.place(object, frame, &places).cube);
            // The boxes of its bones can go into the ground.
            if let Some(stands) = self.stands(object.id, &places) {
                low.y = stands.min(high.y);
            }
            let [was_low, was_high] = bounds.unwrap_or([low, high]);
            bounds = Some([low.min(was_low), high.max(was_high)]);
        }
        bounds
    }

    /// How high the character that `id` is a bone of stands, going by the lowest of
    /// its joints.
    fn stands(&self, id: ObjectId, places: &Places) -> Option<f32> {
        let character = self.characters.iter().find(|c| c.bones.contains(&id))?;
        let now = character.bones.iter().map(|id| places[id].at.y);
        let rest = character.model.bones.iter().map(|bone| bone.joint.y);
        let [now, rest] = [now.reduce(f32::min)?, rest.reduce(f32::min)?];
        Some(now - rest)
    }

    /// Everything but `but`.
    fn blocks_in(&self, but: &HashSet<ObjectId>, frame: f32) -> Vec<Obstacle> {
        let places = self.places(frame);
        // Something can go into a hole.
        let there = self
            .objects
            .iter()
            .filter(|o| !but.contains(&o.id) && !o.hole);
        there
            .map(|object| {
                let cube = self.place(object, frame, &places).cube;
                let [low, high] = around(&cube);
                let role = self.role(object.id);
                let is_ground = role.is_solid() || role == Role::Scenery;
                Obstacle {
                    is_ground: is_ground && object.shape != Shape::Bone,
                    cube,
                    low,
                    high,
                }
            })
            .collect()
    }

    /// How high something goes from `low` to `high` that rests on what is under it.
    fn level_under(&self, [low, high]: [Vec3; 2], but: &HashSet<ObjectId>, frame: f32) -> f32 {
        let mut blocks = self.blocks_in(but, frame);
        blocks.retain(|block| block.is_ground && block.is_over(low, high));
        let middle = (low + high) * 0.5;
        // It can be in the middle of something, and gets out at the top.
        let level = ground(&blocks.iter().collect::<Vec<_>>(), middle);
        let from = middle.y.max(level);
        // What it only touches isn't under it.
        let inset = ((high - low) * 0.02).with_y(0.0);
        let [low, high] = [low + inset, high - inset];
        let tops = blocks.iter().map(|b| (b.low + b.high) * 0.5);
        let tops = tops.filter(|at| (at.clamp(low, high) - *at).with_y(0.0) == Vec3::ZERO);
        let places = over(low, high).chain(tops);
        let levels = places.filter_map(|at| {
            let own = blocks.iter().filter_map(|block| block.along(at));
            own.map(|[_, top]| top)
                .filter(|top| *top <= from + 1e-3)
                .reduce(f32::max)
        });
        levels.fold(level, f32::max)
    }

    /// Where to put something `size` large, as near to `near` as there is room for
    /// it. That is the middle of its underside, on level ground, a whole number of
    /// `step`s away. Something flat, like a floor, may have things standing on it, except
    /// in what is printed: there everything goes beside each other on the bed, and only
    /// off it when that is full.
    pub fn free_place(&self, size: Vec3, near: Vec3, step: f32, frame: f32) -> Vec3 {
        let mut blocks = self.blocks_in(&HashSet::new(), frame);
        // Where something goes there is no room either.
        for at in 0..WATCHED {
            let at = (self.last_frame * at) as f32 / WATCHED as f32;
            for (block, was) in blocks.iter_mut().zip(self.blocks_in(&HashSet::new(), at)) {
                (block.low, block.high) = (block.low.min(was.low), block.high.max(was.high));
            }
        }
        let half = (size * 0.5).with_y(0.0);
        let is_flat = |size: Vec3| size.y <= FLAT * size.x.min(size.z);
        let prints = self.printer.is_some();
        let flat = !prints && is_flat(size);
        let place = |at: Vec3| {
            let room = if flat { 0.0 } else { ROOM };
            let half = half + Vec3::new(room, 0.0, room);
            let [low, high] = [at - half, at + half];
            let own = blocks.iter().filter(|block| block.is_over(low, high));
            let own: Vec<&Obstacle> = own.collect();
            let grounds = own.iter().copied().filter(|b| b.is_ground && !prints);
            let grounds: Vec<&Obstacle> = grounds.collect();
            // Just above where it was wanted is where to look down from.
            let from = |at: Vec3| at.with_y(near.y.max(0.0) + SAME);
            let mut levels = over(low, high).map(|at| ground(&grounds, from(at)));
            let level = if flat {
                levels.fold(f32::INFINITY, f32::min)
            } else {
                let first = levels.next()?;
                levels
                    .all(|level| (level - first).abs() < SAME)
                    .then_some(first)?
            };
            let top = level + size.y;
            let clear = own.iter().all(|block| {
                if flat {
                    // Two surfaces at one height flicker, and a floor doesn't go on
                    // another one unless that is larger.
                    let own = block.high - block.low;
                    let covers = own.x <= size.x + SAME && own.z <= size.z + SAME;
                    (block.high.y - top).abs() > SAME && !(is_flat(own) && covers)
                } else {
                    block.high.y <= level + SAME || block.low.y >= top
                }
            });
            clear.then(|| at.with_y(level))
        };
        let mut steps: Vec<[i32; 2]> = (-FARTHEST_STEP..=FARTHEST_STEP)
            .flat_map(|x| (-FARTHEST_STEP..=FARTHEST_STEP).map(move |z| [x, z]))
            .collect();
        // To the right first.
        steps.sort_by_key(|[x, z]| (x * x + z * z, z.abs(), -x));
        let places = steps
            .iter()
            .filter_map(|[x, z]| place(near + Vec3::new(*x as f32, 0.0, *z as f32) * step));
        let on_bed = |at: &Vec3| {
            self.printer.is_none_or(|printer| {
                let room = printer.room() * 0.5 - half;
                at.x.abs() <= room.x + 1e-3 && at.z.abs() <= room.z + 1e-3
            })
        };
        let first = places.clone().find(on_bed);
        first.or_else(|| places.clone().next()).unwrap_or(near)
    }

    pub(super) fn shift(&mut self, shift: &Shift) -> Result<(), EditError> {
        self.check_frame(shift.frame)?;
        [shift.by, shift.about]
            .into_iter()
            .try_for_each(check_place)?;
        if !shift.turn.is_finite() {
            return Err(EditError::Value(Property::Rotation));
        }
        if !shift.grow.is_finite() || shift.grow <= 0.0 {
            return Err(EditError::Value(Property::Scale));
        }
        for id in &shift.ids {
            self.find(*id)?;
        }
        let places = self.places(shift.frame as f32);
        let (turn, grow) = (quat(shift.turn), shift.grow);
        let turns = shift.turn != Vec3::ZERO;
        let models: Vec<_> = self
            .characters
            .iter()
            .map(|c| Arc::clone(&c.model))
            .collect();
        for id in self.tops(&shift.ids) {
            let object = self.find(id)?;
            let on = base(object, &places);
            let group = self.group(id);
            let theirs = |c: &&mut Character| group.contains(&c.bones[0]);
            for character in self.characters.iter_mut().filter(theirs) {
                character.resize(character.grown * grow, &models)?;
            }
            let moved = |on: Place, at: Vec3| {
                let back = on.turn.inverse();
                if !turns && grow == 1.0 {
                    // Without a way there and back it stays exact.
                    return at + back * shift.by;
                }
                let far = on.at + on.turn * at - shift.about;
                let to = shift.about + turn * (far * grow) + shift.by;
                back * (to - on.at)
            };
            let turned = |on: Place, degrees: Vec3| {
                let whole = on.turn.inverse() * turn * on.turn;
                degrees_near(whole * quat(degrees), degrees)
            };
            for part in self.objects.iter_mut().filter(|o| group.contains(&o.id)) {
                let on = match part.is_planted() {
                    true => Place::SCENE,
                    false => on,
                };
                if part.id == id || part.is_planted() {
                    part.position.map(|at| moved(on, at));
                    if turns {
                        part.rotation.map(|degrees| turned(on, degrees));
                    }
                } else if grow != 1.0 {
                    part.position.map(|at| at * grow);
                }
                if grow != 1.0 {
                    if part.id != id {
                        part.planted = part.planted.map(|at| at * grow);
                    }
                    part.scale.map(|size| size * grow);
                }
                part.check()?;
            }
        }
        Ok(())
    }

    /// Put each of `ids` down on what is under it.
    pub(super) fn put_down(&mut self, ids: &[ObjectId], frame: u32) -> Result<(), EditError> {
        self.check_frame(frame)?;
        for id in ids {
            self.find(*id)?;
        }
        let low = |id: ObjectId| self.bounds(&[id], frame as f32).unwrap_or_default()[0].y;
        let tops = self.tops(ids).into_iter().map(|id| (low(id), id));
        let mut tops: Vec<(f32, ObjectId)> = tops.collect();
        // What another one ends up on goes first.
        tops.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, id) in tops {
            let Some(bounds) = self.bounds(&[id], frame as f32) else {
                continue;
            };
            let level = self.level_under(bounds, &self.group(id), frame as f32);
            let by = Vec3::Y * (level - bounds[0].y);
            // Rounding isn't a change.
            if by.y.abs() > 1e-5 {
                self.shift(&Shift::by(vec![id], by, frame))?;
            }
        }
        Ok(())
    }

    /// `ids` with everything attached to them, to be put into a document again. A
    /// bone takes all of its character along. `None` when there is nothing.
    pub fn copy(&self, ids: &[ObjectId], frame: u32) -> Option<Copied> {
        let mut own = HashSet::new();
        ids.iter().for_each(|id| own.extend(self.group(*id)));
        loop {
            let count = own.len();
            for character in &self.characters {
                if character.bones.iter().any(|id| own.contains(id)) {
                    let bones = character.bones.iter();
                    own.extend(bones.flat_map(|id| self.group(*id)));
                }
            }
            if own.len() == count {
                break;
            }
        }
        if own.is_empty() {
            return None;
        }
        let all: Vec<ObjectId> = own.iter().copied().collect();
        let bounds = self.bounds(&all, frame as f32)?;
        let ground = self.level_under(bounds, &own, frame as f32);
        let mut document = self.clone();
        // A foot can't stay planted without all of its leg.
        let whole = |end: &&Object| {
            let limb = self.limb_of(end);
            let mut on = limb.map(|[_, upper]| upper.parent).into_iter();
            limb.is_some_and(|limb| limb.iter().all(|part| own.contains(&part.id)))
                && on.all(|on| on.is_none_or(|on| own.contains(&on)))
        };
        let ends = self.objects.iter().filter(|o| o.is_planted());
        let ends = ends.filter(|end| own.contains(&end.id) && !whole(end));
        for end in ends {
            document.let_go(end.id, frame).ok()?;
        }
        let is_on =
            |o: &&Object| own.contains(&o.id) && o.parent.is_some_and(|p| !own.contains(&p));
        let on: Vec<Object> = document.objects.iter().filter(is_on).cloned().collect();
        for object in &on {
            document.attach(object.id, None, frame).ok()?;
        }
        document.objects.retain(|o| own.contains(&o.id));
        document.characters.retain(|c| own.contains(&c.bones[0]));
        (document.camera, document.sound, document.sky) = (None, None, None);
        document.sounds.clear();
        document.called.clear();
        document.kept.clear();
        Some(Copied {
            document,
            on,
            ground,
            frame,
        })
    }

    pub(super) fn paste(&mut self, copied: &Copied, by: Vec3, frame: u32) -> Result<(), EditError> {
        self.check_frame(frame)?;
        check_place(by)?;
        let mut from = copied.document.clone();
        if from.fps == self.fps {
            // It stays on what it was on, when that is still there.
            let on = copied.on.iter().filter_map(|was| {
                let parent = self.object(was.parent?)?;
                Some((was, parent.id))
            });
            for (was, _) in on {
                *from.find(was.id)? = was.clone();
            }
        } else {
            from.set_fps(self.fps)?;
        }
        let places = self.places(frame as f32);
        let mut ids = HashMap::new();
        for object in &from.objects {
            ids.insert(object.id, self.next_id());
            self.next_id += 1;
        }
        for mut object in from.objects {
            object.id = ids[&object.id];
            let outside = object.parent.filter(|on| !ids.contains_key(on));
            object.parent = match outside {
                Some(on) => Some(on),
                None => object.parent.map(|on| ids[&on]),
            };
            let on = outside.and_then(|on| places.get(&on)).copied();
            let top = outside.is_some() || object.parent.is_none();
            if top || object.is_planted() {
                let by = on.unwrap_or(Place::SCENE).turn.inverse() * by;
                object.position.map(|at| at + by);
            }
            if top {
                object.name = self.name_after(&object.name);
            }
            object.check()?;
            self.objects.push(object);
        }
        for mut character in from.characters {
            character.bones.iter_mut().for_each(|id| *id = ids[id]);
            for block in &mut character.blocks {
                block.id = BlockId(self.next_id);
                self.next_id += 1;
            }
            self.characters.push(character);
        }
        Ok(())
    }

    /// A name for a copy: the same, with the next number that is free if it is taken.
    fn name_after(&self, name: &str) -> String {
        let is_free = |name: &str| self.objects.iter().all(|o| o.name != name);
        if is_free(name) {
            return name.to_owned();
        }
        kept::numbered(name, is_free)
    }
}

/// The corners of the box around a shape, along the axes of the scene.
fn around(cube: &Cube) -> [Vec3; 2] {
    let half = play::reach(cube);
    [cube.position - half, cube.position + half]
}

#[cfg(test)]
mod tests;
