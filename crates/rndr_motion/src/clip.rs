//! The animations in a model's file.

use glam::{Quat, Vec3, Vec4};
use gltf::animation::{util::ReadOutputs, Interpolation};

use crate::morph::{self, Morph};

/// An animation that came with a [`Model`](crate::Model).
/// [`Edit::Perform`](crate::Edit::Perform) makes keys of it.
pub struct Clip {
    pub(crate) name: String,
    /// When its first key is. Not every file starts at 0.
    start: f32,
    seconds: f32,
    pub(crate) moves: Vec<Move>,
    /// None when the face stays as it is.
    weights: Vec<Weight>,
}

/// What one part of one node does.
pub(crate) struct Move {
    pub node: usize,
    part: Part,
    /// Whether it says no more than how the node rests.
    is_still: bool,
    curve: Curve,
}

/// What a shape of a face does.
pub(crate) struct Weight {
    /// The name of the shape, as [`morph::plain`] has it.
    name: String,
    /// Whether it says more than what is so without the animation.
    pub moves: bool,
    curve: Curve,
}

struct Curve {
    way: Interpolation,
    times: Vec<f32>,
    /// One for each time. With [`Interpolation::CubicSpline`] there are three: how it
    /// arrives, the value, and how it leaves.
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
        let mut moves: Vec<Move> = clip
            .channels()
            .filter_map(|channel| Move::read(&channel, buffers))
            .collect();
        let weights = clip.channels().flat_map(|c| Weight::read(&c, buffers));
        let mut weights: Vec<Weight> = weights.collect();
        if !weights.iter().any(|weight| weight.moves) {
            weights.clear();
        } else if moves.iter().all(|part| part.is_still) {
            // Exporters write down every bone, whether or not it does anything. One
            // who talks can go on walking.
            moves.clear();
        }
        let curves = moves.iter().map(|m| &m.curve);
        let curves = curves.chain(weights.iter().map(|w| &w.curve));
        let ends =
            |of: fn(&[f32]) -> Option<&f32>| curves.clone().filter_map(move |c| of(&c.times));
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
            weights,
        })
    }

    /// Change `parts`, one for each node, to what they are after `seconds`.
    pub(crate) fn pose(&self, seconds: f32, parts: &mut [Option<Parts>]) {
        for part in &self.moves {
            if let Some((size, turn, place)) = &mut parts[part.node] {
                let value = part.curve.at(self.start + seconds, part.part == Part::Turn);
                match part.part {
                    Part::Place => *place = value.truncate(),
                    Part::Turn => *turn = turned(value),
                    Part::Size => *size = value.truncate(),
                }
            }
        }
    }

    /// Whether it moves any of the shapes of a model.
    pub(crate) fn has_face(&self, morphs: &[Morph]) -> bool {
        let found = morphs.iter().filter_map(|morph| self.weight(morph));
        { found }.any(|weight| weight.moves)
    }

    /// What it does with a shape.
    pub(crate) fn weight(&self, morph: &Morph) -> Option<&Weight> {
        let same = || self.weights.iter().filter(|w| w.name == morph.plain);
        same().find(|weight| weight.moves).or(same().next())
    }

    /// How strong a shape is after `seconds`.
    pub(crate) fn strength(&self, weight: &Weight, seconds: f32) -> f32 {
        morph::strength(weight.curve.at(self.start + seconds, false).x)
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
            // See `Weight::read`.
            ReadOutputs::MorphTargetWeights(_) => return None,
        };
        let node = channel.target().node();
        let (place, turn, size) = node.transform().decomposed();
        let near = |a: Vec4, b: Vec4| (a - b).abs().max_element() < 1e-4;
        let rests = |value: &Vec4| match part {
            Part::Place => near(*value, Vec3::from(place).extend(0.0)),
            // The same turn can be written in two ways.
            Part::Turn => near(*value, turn.into()) || near(-*value, turn.into()),
            Part::Size => near(*value, Vec3::from(size).extend(0.0)),
        };
        let curve = Curve::new(channel.sampler().interpolation(), times, values)?;
        let is_still = curve.keys().all(rests);
        Some(Self {
            node: node.index(),
            part,
            is_still,
            curve,
        })
    }
}

impl Weight {
    /// One for each shape of the mesh that a channel is for.
    fn read(channel: &gltf::animation::Channel<'_>, buffers: &[Vec<u8>]) -> Vec<Self> {
        let node = channel.target().node();
        let Some(mesh) = node.mesh() else {
            return Vec::new();
        };
        let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
        let outputs = reader.read_inputs().zip(reader.read_outputs());
        let Some((times, ReadOutputs::MorphTargetWeights(all))) = outputs else {
            return Vec::new();
        };
        let (times, all): (Vec<f32>, Vec<f32>) = (times.collect(), all.into_f32().collect());
        let way = channel.sampler().interpolation();
        let each = Curve::each(way);
        // All of them at the first time, then all of them at the next.
        let count = all.len() / (times.len() * each).max(1);
        if count == 0 || all.len() != times.len() * each * count {
            return Vec::new();
        }
        let rests = morph::rests(&node);
        let names = morph::names(&mesh).into_iter().take(count).enumerate();
        let weight = |(at, name): (usize, String)| {
            let values = all.iter().skip(at).step_by(count);
            let values = values.map(|weight| Vec4::X * *weight).collect();
            let curve = Curve::new(way, times.clone(), values)?;
            let rest = rests.get(at).copied().unwrap_or(0.0);
            let moves = curve.keys().any(|value| (value.x - rest).abs() > 1e-3);
            Some(Self {
                name: morph::plain(&name),
                moves,
                curve,
            })
        };
        names.filter_map(weight).collect()
    }
}

impl Curve {
    /// How many values there are for each time.
    fn each(way: Interpolation) -> usize {
        if way == Interpolation::CubicSpline {
            3
        } else {
            1
        }
    }

    /// `None` when its numbers make no sense.
    fn new(way: Interpolation, times: Vec<f32>, values: Vec<Vec4>) -> Option<Self> {
        let ordered = times.windows(2).all(|t| t[0] < t[1]);
        let finite = times.iter().all(|t| t.is_finite()) && values.iter().all(|v| v.is_finite());
        let whole = !times.is_empty() && values.len() == times.len() * Self::each(way);
        (ordered && finite && whole).then_some(Self { way, times, values })
    }

    /// The values without how they arrive and leave.
    fn keys(&self) -> impl Iterator<Item = &Vec4> + '_ {
        let each = Self::each(self.way);
        self.values.iter().skip(each / 2).step_by(each)
    }

    /// `turns` is whether it is a turn, which has a way round of its own.
    fn at(&self, time: f32, turns: bool) -> Vec4 {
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
            Interpolation::Linear if turns => Vec4::from(turned(from).slerp(turned(to), along)),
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
