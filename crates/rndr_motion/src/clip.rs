//! The animations in a model's file.

use glam::{Quat, Vec3, Vec4};
use gltf::animation::{util::ReadOutputs, Interpolation};

/// An animation that came with a [`Model`](crate::Model).
/// [`Edit::Perform`](crate::Edit::Perform) makes keys of it.
pub struct Clip {
    name: String,
    /// When its first key is. Not every file starts at 0.
    start: f32,
    seconds: f32,
    pub(crate) moves: Vec<Move>,
}

/// What one part of one node does.
pub(crate) struct Move {
    pub node: usize,
    part: Part,
    way: Interpolation,
    times: Vec<f32>,
    /// One for each time. A curve has three: how it arrives, the value, and how
    /// it leaves.
    values: Vec<Vec4>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Place,
    Turn,
    Size,
}

/// How a node is placed on the one it is in: scale, turn and place.
pub(crate) type Parts = (Vec3, Quat, Vec3);

impl Clip {
    /// What it is called.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How long it is.
    pub fn seconds(&self) -> f32 {
        self.seconds
    }

    /// `None` when nothing in it moves, or its numbers make no sense.
    pub(crate) fn read(clip: &gltf::Animation<'_>, buffers: &[Vec<u8>]) -> Option<Self> {
        let moves: Vec<Move> = clip
            .channels()
            .filter_map(|channel| Move::read(&channel, buffers))
            .collect();
        let ends = |of: fn(&[f32]) -> Option<&f32>| moves.iter().filter_map(move |m| of(&m.times));
        let start = ends(<[f32]>::first).copied().reduce(f32::min)?;
        let end = ends(<[f32]>::last).copied().reduce(f32::max)?;
        // Exporters put the name of the skeleton first: `Armature|Walk`.
        let name = clip.name().unwrap_or_default();
        let name = crate::model::name(name.split_once('|').map_or(name, |(_, name)| name));
        let name = if name.is_empty() {
            format!("Animation {}", clip.index() + 1)
        } else {
            name
        };
        (end > start).then_some(Self {
            name,
            start,
            seconds: end - start,
            moves,
        })
    }

    /// Change `parts`, one for each node, to what they are after `seconds`.
    pub(crate) fn pose(&self, seconds: f32, parts: &mut [Option<Parts>]) {
        for part in &self.moves {
            if let Some((size, turn, place)) = &mut parts[part.node] {
                let value = part.at(self.start + seconds);
                match part.part {
                    Part::Place => *place = value.truncate(),
                    Part::Turn => *turn = turned(value),
                    Part::Size => *size = value.truncate(),
                }
            }
        }
    }
}

fn turned(value: Vec4) -> Quat {
    let turn = value.try_normalize().unwrap_or(Vec4::W);
    Quat::from_vec4(turn)
}

impl Move {
    fn read(channel: &gltf::animation::Channel<'_>, buffers: &[Vec<u8>]) -> Option<Self> {
        let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let times: Vec<f32> = reader.read_inputs()?.collect();
        let place = |v: [f32; 3]| Vec3::from(v).extend(0.0);
        let (part, values): (_, Vec<Vec4>) = match reader.read_outputs()? {
            ReadOutputs::Translations(all) => (Part::Place, all.map(place).collect()),
            ReadOutputs::Rotations(all) => (Part::Turn, all.into_f32().map(Vec4::from).collect()),
            ReadOutputs::Scales(all) => (Part::Size, all.map(place).collect()),
            // Shapes a face can take aren't read.
            ReadOutputs::MorphTargetWeights(_) => return None,
        };
        let way = channel.sampler().interpolation();
        let each = if way == Interpolation::CubicSpline {
            3
        } else {
            1
        };
        let ordered = times.windows(2).all(|t| t[0] < t[1]);
        let finite = times.iter().all(|t| t.is_finite()) && values.iter().all(|v| v.is_finite());
        let whole = !times.is_empty() && values.len() == times.len() * each;
        (ordered && finite && whole).then_some(Self {
            node: channel.target().node().index(),
            part,
            way,
            times,
            values,
        })
    }

    fn at(&self, time: f32) -> Vec4 {
        let curve = self.way == Interpolation::CubicSpline;
        let value = |key: usize| self.values[if curve { key * 3 + 1 } else { key }];
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 || next == self.times.len() {
            return value(next.saturating_sub(1));
        }
        let last = next - 1;
        let span = self.times[next] - self.times[last];
        let along = (time - self.times[last]) / span;
        let (from, to) = (value(last), value(next));
        match self.way {
            Interpolation::Step => from,
            Interpolation::Linear if self.part == Part::Turn => {
                Vec4::from(turned(from).slerp(turned(to), along))
            }
            Interpolation::Linear => from.lerp(to, along),
            Interpolation::CubicSpline => {
                let leaves = self.values[last * 3 + 2] * span;
                let arrives = self.values[next * 3] * span;
                let (two, three) = (along * along, along * along * along);
                from * (2.0 * three - 3.0 * two + 1.0)
                    + leaves * (three - 2.0 * two + along)
                    + to * (3.0 * two - 2.0 * three)
                    + arrives * (three - two)
            }
        }
    }
}

/// Which of the samples 0 to `last` to keep, so that straight lines between them
/// are near the rest. `off` is how far the third is from a line between the first
/// two, where 1 is too far.
pub(crate) fn thin(last: usize, off: impl Fn(usize, usize, usize) -> f32) -> Vec<usize> {
    let mut keep = vec![0, last];
    let mut spans = vec![(0, last)];
    while let Some((from, to)) = spans.pop() {
        let far = (from + 1..to).map(|at| (at, off(from, to, at)));
        let Some((at, far)) = far.max_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        if far > 1.0 {
            keep.push(at);
            spans.extend([(from, at), (at, to)]);
        }
    }
    keep.sort_unstable();
    keep.dedup();
    keep
}
