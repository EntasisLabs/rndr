//! Making things move: what is done at a moment of the animation, motions that come
//! ready-made, and what each thing does over time.

use rndr_kit::{view, Icon, View};
use rndr_motion::glam::Vec3;
use rndr_motion::{
    CameraPart, Document, Ease, Edit, Object, ObjectId, Project, Property, Shape, Shift, Track,
    TrackEdit,
};

use crate::editor::{Act, Channel, Editor, Pick, Work};
use crate::style;
use crate::timeline::{Lane, Strip};

/// Something that goes on and on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Round and round.
    Spin,
    /// Up and down.
    Bounce,
    /// To the side and back.
    Slide,
    /// Larger and smaller.
    Pulse,
}

impl Motion {
    /// Every one.
    pub const ALL: [Self; 4] = [Self::Spin, Self::Bounce, Self::Slide, Self::Pulse];

    /// What people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Spin => "Spin",
            Self::Bounce => "Bounce",
            Self::Slide => "Slide",
            Self::Pulse => "Pulse",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Spin => Icon::RefreshCw,
            Self::Bounce => Icon::ChevronsUp,
            Self::Slide => Icon::ChevronsRight,
            Self::Pulse => Icon::Maximize2,
        }
    }

    /// About how many seconds it takes before it starts over.
    fn seconds(self) -> f32 {
        match self {
            Self::Spin | Self::Slide => 4.0,
            Self::Bounce | Self::Pulse => 1.0,
        }
    }

    fn property(self) -> Property {
        match self {
            Self::Spin => Property::Rotation,
            Self::Bounce | Self::Slide => Property::Position,
            Self::Pulse => Property::Scale,
        }
    }

    /// The moments of it from `from` on, for something with this `size`. It ends as it
    /// began, so that it can go on.
    fn moments(self, from: Vec3, size: Vec3, last: u32, fps: u32) -> Vec<(u32, Vec3, Ease)> {
        let long = last as f32 / fps as f32;
        let times = (long / self.seconds()).round().max(1.0) as u32;
        if self == Self::Spin {
            // No number can be larger than 10000.
            let most = ((10_000.0 - from.y) / 360.0).floor().max(1.0);
            let round = from + Vec3::Y * 360.0 * (times as f32).min(most);
            return vec![(0, from, Ease::Linear), (last, round, Ease::Linear)];
        }
        let to = match self {
            Self::Bounce => from + Vec3::Y * size.y.clamp(0.3, 1.5),
            Self::Slide => from + Vec3::X * 2.0,
            _ => from * 1.25,
        };
        let halves = 0..=times * 2;
        let mut all: Vec<(u32, Vec3, Ease)> = halves
            .map(|half| {
                let frame = (last * half) as f32 / (times * 2) as f32;
                let at = if half % 2 == 0 { from } else { to };
                (frame.round() as u32, at, Ease::Smooth)
            })
            .collect();
        // In a very short one they can be on one frame.
        all.dedup_by_key(|(frame, ..)| *frame);
        all
    }
}

/// Every track of an object, with the edit that a change to it is.
fn tracks(object: &Object) -> impl Iterator<Item = (Property, &Track)> {
    Property::ALL.map(|p| (p, object.track(p))).into_iter()
}

/// `id` and all that is attached to it, through others too.
pub(crate) fn parts(document: &Document, id: ObjectId) -> Vec<&Object> {
    let tree = document.tree();
    let from = tree.iter().position(|(object, _)| object.id() == id);
    let Some(from) = from else {
        return Vec::new();
    };
    let depth = tree[from].1;
    let rest = tree[from + 1..].iter().take_while(|(_, d)| *d > depth);
    std::iter::once(&tree[from])
        .chain(rest)
        .map(|(object, _)| *object)
        .collect()
}

/// The frames that something about `parts` is set on. Those inside an animation are
/// its own.
fn moments(document: &Document, parts: &[&Object]) -> Vec<u32> {
    let Some(first) = parts.first() else {
        return Vec::new();
    };
    let last = document.last_frame() as usize;
    let mut set = vec![false; last + 1];
    let mut mark = |track: &Track| {
        for key in track.keys() {
            if let Some(at) = set.get_mut(key.frame as usize) {
                *at = true;
            }
        }
    };
    parts
        .iter()
        .flat_map(|o| tracks(o))
        .for_each(|(_, track)| mark(track));
    for shape in 0..document.morphs(first.id()).len() {
        document
            .morph(first.id(), shape)
            .into_iter()
            .for_each(&mut mark);
    }
    for block in document.blocks(first.id()) {
        let end = (block.end() as usize).min(last);
        let from = (block.frame as usize).min(end);
        set[from..=end].fill(false);
    }
    let frames = set.iter().enumerate().filter(|(_, is_set)| **is_set);
    frames.map(|(frame, _)| frame as u32).collect()
}

/// `edit` of all of a thing at once.
pub(crate) fn whole_edit(document: &Document, id: ObjectId, edit: TrackEdit) -> Option<Edit> {
    let frame = match edit {
        TrackEdit::AddKey(frame) => return Some(Edit::AddKeys(id, frame)),
        TrackEdit::Set { .. } => return None,
        TrackEdit::RemoveKey(frame) | TrackEdit::SetEase(frame, _) => frame,
        TrackEdit::MoveKey { from, .. } => from,
    };
    let mut edits = Vec::new();
    for object in parts(document, id) {
        let id = object.id();
        let keyed = tracks(object).filter(|(_, track)| track.key(frame).is_some());
        edits.extend(keyed.map(|(property, _)| match edit {
            TrackEdit::MoveKey { from, to } => Edit::MoveKey {
                id,
                property,
                from,
                to,
            },
            TrackEdit::SetEase(frame, ease) => Edit::SetEase(id, property, frame, ease),
            _ => Edit::RemoveKey(id, property, frame),
        }));
    }
    for shape in 0..document.morphs(id).len() {
        let track = document.morph(id, shape);
        if track.is_some_and(|track| track.key(frame).is_some()) {
            edits.push(Edit::Morph { id, shape, edit });
        }
    }
    (!edits.is_empty()).then_some(Edit::All(edits))
}

/// The same for the camera.
pub(crate) fn film_edit(document: &Document, edit: TrackEdit) -> Option<Edit> {
    let camera = document.camera()?;
    let frame = match edit {
        TrackEdit::AddKey(frame) => return Some(Edit::AddCameraKeys(frame)),
        TrackEdit::Set { .. } => return None,
        TrackEdit::RemoveKey(frame) | TrackEdit::SetEase(frame, _) => frame,
        TrackEdit::MoveKey { from, .. } => from,
    };
    let keyed = CameraPart::ALL
        .into_iter()
        .filter(|part| camera.track(*part).key(frame).is_some());
    let edits: Vec<Edit> = keyed.map(|part| Edit::Camera(part, edit)).collect();
    (!edits.is_empty()).then_some(Edit::All(edits))
}

impl Editor {
    /// The rows of the timeline: everything that moves, and what is selected.
    pub(crate) fn lanes(&self) -> Vec<Lane> {
        let document = self.document();
        let own = self.object().map(|o| document.whole(o.id()));
        let mut lanes = Vec::new();
        let tree = document.tree();
        let mut from = 0;
        while from < tree.len() {
            let rest = tree[from + 1..].iter().take_while(|(_, depth)| *depth > 0);
            let to = from + 1 + rest.count();
            let whole: Vec<&Object> = tree[from..to].iter().map(|(object, _)| *object).collect();
            from = to;
            let id = whole[0].id();
            let keys = moments(document, &whole);
            let strips = self.strips_of(id);
            let selected = own == Some(id);
            if keys.is_empty() && strips.is_empty() && !selected {
                continue;
            }
            lanes.push(Lane {
                channel: Some(Channel::Whole(id)),
                name: whole[0].name.clone(),
                keys,
                strips,
                selected,
                is_detail: false,
            });
            if selected {
                lanes.extend(self.details());
            }
        }
        if let Some(camera) = document.camera() {
            let tracks = CameraPart::ALL.map(|part| camera.track(part));
            let mut keys: Vec<u32> = tracks
                .iter()
                .flat_map(|track| track.keys().iter().map(|key| key.frame))
                .filter(|frame| *frame <= document.last_frame())
                .collect();
            keys.sort_unstable();
            keys.dedup();
            let selected = self.selected == Some(Pick::Camera);
            lanes.push(Lane {
                channel: Some(Channel::Film),
                name: "Camera".into(),
                keys,
                strips: Vec::new(),
                selected,
                is_detail: false,
            });
            if selected {
                lanes.extend(self.details());
            }
        }
        if let Some(sound) = document.sound() {
            lanes.push(Lane {
                channel: None,
                name: sound.name().to_owned(),
                keys: Vec::new(),
                strips: Vec::new(),
                selected: self.on_sound,
                is_detail: false,
            });
        }
        lanes
    }

    /// What is selected, one property at a time.
    fn details(&self) -> Vec<Lane> {
        let all = self.channels().into_iter().filter(|_| self.shows_details);
        let face = self.face.shape.map(Channel::Morph);
        let last = self.document().last_frame();
        all.chain(face)
            .map(|channel| {
                let keys = self.track(channel).map_or(&[][..], Track::keys);
                let frames = keys.iter().map(|key| key.frame);
                Lane {
                    channel: Some(channel),
                    name: match channel {
                        Channel::Morph(shape) => {
                            self.morphs().get(shape).copied().unwrap_or("Face").into()
                        }
                        _ => crate::timeline::name(channel).into(),
                    },
                    keys: frames.filter(|frame| *frame <= last).collect(),
                    strips: Vec::new(),
                    selected: false,
                    is_detail: true,
                }
            })
            .collect()
    }

    fn strips_of(&self, id: ObjectId) -> Vec<Strip> {
        let blocks = self.document().blocks(id);
        if blocks.is_empty() {
            return Vec::new();
        }
        let clips = self.document().clips(id);
        let strip = |block: &rndr_motion::Block| {
            let (name, seconds) = clips.get(block.clip)?;
            Some(Strip {
                block: *block,
                name: (*name).to_owned(),
                long: self.document().frames_in(*seconds),
            })
        };
        blocks.iter().filter_map(strip).collect()
    }

    /// How a key leaves for the next, or the first of those that are there.
    pub(crate) fn ease_of(&self, channel: Channel, frame: u32) -> Option<Ease> {
        let ease = |track: &Track| track.key(frame).map(|key| key.ease);
        let document = self.document();
        match channel {
            Channel::Whole(id) => {
                let parts = parts(document, id);
                let mut own = parts.iter().flat_map(|o| tracks(o));
                let shapes = 0..document.morphs(id).len();
                let mut face = shapes.filter_map(|shape| document.morph(id, shape));
                own.find_map(|(_, track)| ease(track))
                    .or_else(|| face.find_map(ease))
            }
            Channel::Film => {
                let camera = document.camera()?;
                let mut parts = CameraPart::ALL.into_iter();
                parts.find_map(|part| ease(camera.track(part)))
            }
            _ => ease(self.track(channel)?),
        }
    }

    /// `edit`, which changes `ids` on this frame, as the workspace has it. While
    /// building, things are where they are put. While animating they are there at this
    /// moment, and where they were at the start.
    pub(crate) fn moment(&self, ids: &[ObjectId], edit: Edit) -> Edit {
        if self.work == Work::Build {
            return edit;
        }
        let frame = self.on_frame();
        let start = self.project.start();
        let mut before = Vec::new();
        let mut after = Vec::new();
        for id in start.tops(&ids.iter().map(|id| start.whole(*id)).collect::<Vec<_>>()) {
            // An animation has a pose of its own on every frame.
            if !start.blocks(id).is_empty() {
                continue;
            }
            let parts = parts(start, id);
            let is_still = moments(start, &parts).is_empty();
            if is_still && frame == 0 {
                continue;
            }
            if parts.len() > 1 {
                // A pose is all of it, or a limb would drift until its next moment.
                before.extend(is_still.then_some(Edit::AddKeys(id, 0)));
                after.push(Edit::AddKeys(id, frame));
            } else if frame > 0 {
                let changed = self.changed(start, id, &edit).into_iter();
                let still = changed.filter(|p| parts[0].track(*p).keys().is_empty());
                before.extend(still.map(|property| Edit::AddKey(id, property, 0)));
            }
        }
        before.push(edit);
        before.append(&mut after);
        if before.len() == 1 {
            return before.remove(0);
        }
        Edit::All(before)
    }

    /// What about `id` is another on this frame after `edit`.
    fn changed(&self, start: &Document, id: ObjectId, edit: &Edit) -> Vec<Property> {
        let mut after = Project::new(start.clone());
        if after.edit(edit.clone()).is_err() {
            return Vec::new();
        }
        let of = |document: &Document, property| {
            let object = document.object(id)?;
            Some(object.track(property).at(self.frame))
        };
        let mut all = Property::ALL.to_vec();
        all.retain(|p| of(start, *p) != of(after.document(), *p));
        all
    }

    /// Several moved, turned or grown together. While animating only this moment
    /// changes, and not all of what they do.
    pub(crate) fn shifted(&self, shift: Shift) -> Edit {
        let ids = shift.ids.clone();
        let edit = Edit::Shift(shift);
        if self.work == Work::Build {
            return edit;
        }
        let start = self.project.start();
        let mut after = Project::new(start.clone());
        // Refused, it is for the caller to report.
        if after.edit(edit.clone()).is_err() {
            return edit;
        }
        let frame = self.on_frame();
        let mut sets = Vec::new();
        for id in &ids {
            let both = start.object(*id).zip(after.document().object(*id));
            let Some((was, is)) = both else { continue };
            for property in Property::ALL {
                let value = is.track(property).at(frame as f32);
                if value != was.track(property).at(frame as f32) {
                    sets.push(Edit::Set {
                        id: *id,
                        property,
                        frame,
                        value,
                    });
                }
            }
        }
        self.moment(&ids, Edit::All(sets))
    }

    /// Give a property of `id` this value. While building all of what it does comes
    /// along, and while animating this is for now.
    pub(crate) fn put(&self, id: ObjectId, property: Property, value: Vec3) -> Option<Edit> {
        let frame = self.on_frame();
        let start = self.project.start();
        let track = start.object(id)?.track(property);
        let set = |frame, value| Edit::Set {
            id,
            property,
            frame,
            value,
        };
        if self.work == Work::Animate || track.keys().is_empty() {
            return Some(self.moment(&[id], set(frame, value)));
        }
        let was = track.at(frame as f32);
        if property == Property::Position {
            let base = start.placed(id, frame as f32)?.base;
            return Some(Edit::Shift(Shift::by(
                vec![id],
                base * (value - was),
                frame,
            )));
        }
        let last = start.last_frame();
        let keys = track.keys().iter().filter(|key| key.frame <= last);
        let moved = keys.map(|key| {
            let value = match property {
                Property::Scale => key.value * value / was,
                _ => key.value + value - was,
            };
            set(key.frame, value)
        });
        Some(Edit::All(moved.collect()))
    }

    /// Have `ids` do `motion` from the start to the end, in place of what they did with
    /// the same property.
    pub(crate) fn set_motion(&mut self, ids: &[ObjectId], motion: Motion) {
        let document = self.document();
        let (last, fps) = (document.last_frame(), document.fps());
        let property = motion.property();
        let mut edits = Vec::new();
        for id in ids {
            let Some(object) = document.object(*id) else {
                continue;
            };
            let from = object.track(property).at(0.0);
            let size = object.scale.at(0.0);
            edits.extend(still(object, property));
            let moments = motion.moments(from, size, last, fps);
            for (frame, value, ease) in moments {
                edits.push(Edit::AddKey(*id, property, frame));
                edits.push(Edit::Set {
                    id: *id,
                    property,
                    frame,
                    value,
                });
                edits.push(Edit::SetEase(*id, property, frame, ease));
            }
        }
        self.edit(Edit::All(edits));
    }

    pub(crate) fn start_motion(&mut self, motion: Motion) {
        let ids = self.document().tops(&self.selection());
        self.set_motion(&ids, motion);
        self.key = None;
    }

    /// Take all of what the selected things do away.
    pub(crate) fn stand_still(&mut self) {
        let document = self.document();
        let mut edits = Vec::new();
        for id in document.tops(&self.selection()) {
            edits.extend(document.blocks(id).iter().map(|b| Edit::RemoveBlock(b.id)));
            // Without those, the keys that are left are its own.
            let mut without = Project::new(document.clone());
            if without.edit(Edit::All(edits.clone())).is_err() {
                continue;
            }
            for part in parts(without.document(), id) {
                let all = Property::ALL.into_iter();
                edits.extend(all.flat_map(|property| still(part, property)));
            }
        }
        if !edits.is_empty() {
            self.edit(Edit::All(edits));
        }
    }

    /// Whether something that is selected does anything over time.
    fn is_moving(&self) -> bool {
        let document = self.document();
        document.tops(&self.selection()).into_iter().any(|id| {
            !document.blocks(id).is_empty() || !moments(document, &parts(document, id)).is_empty()
        })
    }

    /// Motions to give what is selected.
    #[view]
    pub(crate) fn motions(&self) -> View<Act> {
        Column {
            gap: style::SMALL,
            title: Text("Motion", role = Label),
            rows: for (at, motions) in Motion::ALL.chunks(2).enumerate() {
                Row {
                    key: at,
                    gap: style::SMALL,
                    motion: for motion in motions.iter().copied() {
                        Button(
                            motion.name(),
                            key = motion.name(),
                            icon = motion.icon(),
                            variant = Quiet,
                            on_press = Act::Motion(motion),
                        )
                    },
                }
            },
            still: if self.is_moving() {
                Button(
                    "Stand still",
                    icon = CircleX,
                    variant = Quiet,
                    on_press = StandStill,
                )
            },
        }
    }

    /// Whether ready-made motions fit what is selected. A bone has animations.
    pub(crate) fn can_move(&self) -> bool {
        let ids = self.selection();
        let mut objects = ids.iter().filter_map(|id| self.document().object(*id));
        !ids.is_empty() && objects.all(|object| object.shape != Shape::Bone)
    }
}

/// Edits that leave a property as it is at its first key.
fn still(object: &Object, property: Property) -> Vec<Edit> {
    let keys = object.track(property).keys().iter().rev();
    let remove = |key: &rndr_motion::Key| Edit::RemoveKey(object.id(), property, key.frame);
    keys.map(remove).collect()
}
