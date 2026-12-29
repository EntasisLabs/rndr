//! What a character does over time.

use glam::{Quat, Vec3};

use crate::rig::BoneId;

/// What one bone does in a [`Motion`]. Between two keys it goes evenly from one to the other.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneTrack {
    /// Which one.
    pub bone: BoneId,
    /// Seconds, and how it is turned from the bone that it hangs from.
    pub turns: Vec<(f32, Quat)>,
    /// Seconds, and how far it is from where it rests, along the axes of the bone that it
    /// hangs from.
    pub shifts: Vec<(f32, Vec3)>,
}

/// An animation, such as a walk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    /// What it is called. A game finds it by the words in this.
    pub name: String,
    /// What the bones do. One without a track stays as it rests.
    pub bones: Vec<BoneTrack>,
    /// The name of a shape, such as a smile, with seconds and how strong it is.
    pub shapes: Vec<(String, Vec<(f32, f32)>)>,
}

impl Motion {
    /// How long it is.
    pub fn seconds(&self) -> f32 {
        let turns = self.bones.iter().filter_map(|b| Some(b.turns.last()?.0));
        let shifts = self.bones.iter().filter_map(|b| Some(b.shifts.last()?.0));
        let shapes = self
            .shapes
            .iter()
            .filter_map(|(_, keys)| Some(keys.last()?.0));
        turns.chain(shifts).chain(shapes).fold(0.0, f32::max)
    }
}
