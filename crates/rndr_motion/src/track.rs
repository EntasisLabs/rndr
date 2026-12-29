//! A value over time.

use glam::Vec3;
use rndr_core::motion::Easing;
use serde::{Deserialize, Serialize};

/// How a value gets from one key to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Speeds up, then slows down.
    #[default]
    Smooth,
    /// Constant speed.
    Linear,
    /// Stays put, then jumps at the next key.
    Hold,
}

impl Ease {
    /// The next kind, round and round.
    pub fn next(self) -> Self {
        match self {
            Self::Smooth => Self::Linear,
            Self::Linear => Self::Hold,
            Self::Hold => Self::Smooth,
        }
    }

    fn apply(self, along: f32) -> f32 {
        match self {
            Self::Smooth => Easing::EaseInOut.eval(along),
            Self::Linear => along,
            Self::Hold => 0.0,
        }
    }
}

/// A value pinned to a frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// The frame.
    pub frame: u32,
    /// The value there.
    pub value: Vec3,
    /// How it leaves for the next key.
    #[serde(default)]
    pub ease: Ease,
}

/// Three numbers that hold still, or follow keys once there are any.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// The value while there are no keys.
    value: Vec3,
    /// In frame order, one to a frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keys: Vec<Key>,
}

/// A change to a [`Track`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TrackEdit {
    /// Change the value. With keys, this changes or makes the one on `frame`.
    Set {
        /// The frame it is being changed on.
        frame: u32,
        /// The new value.
        value: Vec3,
    },
    /// Put a key on a frame with the value there.
    AddKey(u32),
    /// Take the key on a frame out.
    RemoveKey(u32),
    /// Move a key to another frame, over any key already there.
    MoveKey {
        /// The frame it is on.
        from: u32,
        /// The frame it goes to.
        to: u32,
    },
    /// Change how a key leaves for the next.
    SetEase(u32, Ease),
}

impl TrackEdit {
    /// The frame that has to be before the end.
    pub(crate) fn frame(self) -> u32 {
        match self {
            Self::Set { frame, .. }
            | Self::AddKey(frame)
            | Self::RemoveKey(frame)
            | Self::MoveKey { to: frame, .. }
            | Self::SetEase(frame, _) => frame,
        }
    }
}

impl Track {
    /// Holds still at `value`.
    pub fn new(value: Vec3) -> Self {
        Self {
            value,
            keys: Vec::new(),
        }
    }

    /// Follows `keys`, in any order. Of two on one frame the last counts.
    pub fn with_keys(keys: impl IntoIterator<Item = Key>) -> Self {
        let mut track = Self::new(Vec3::ZERO);
        for key in keys {
            track.set_key(key.frame, key.value);
            track.set_ease(key.frame, key.ease);
        }
        track
    }

    /// The keys, in frame order.
    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    /// The key on `frame`.
    pub fn key(&self, frame: u32) -> Option<&Key> {
        let at = self.find(frame).ok()?;
        self.keys.get(at)
    }

    /// The value at `frame`, which can be between two.
    pub fn at(&self, frame: f32) -> Vec3 {
        let next = self.keys.partition_point(|key| key.frame as f32 <= frame);
        match (
            next.checked_sub(1).map(|i| self.keys[i]),
            self.keys.get(next),
        ) {
            (None, None) => self.value,
            (None, Some(only)) => only.value,
            (Some(only), None) => only.value,
            (Some(from), Some(to)) => {
                let along = (frame - from.frame as f32) / (to.frame - from.frame) as f32;
                from.value.lerp(to.value, from.ease.apply(along))
            }
        }
    }

    /// Change every value it has.
    pub(crate) fn map(&mut self, to: impl Fn(Vec3) -> Vec3) {
        self.value = to(self.value);
        for key in &mut self.keys {
            key.value = to(key.value);
        }
    }

    /// `None` when it needs a key that isn't there.
    pub(crate) fn edit(&mut self, edit: TrackEdit) -> Option<()> {
        match edit {
            TrackEdit::Set { frame, value } => self.set(frame, value),
            TrackEdit::AddKey(frame) => self.set_key(frame, self.at(frame as f32)),
            TrackEdit::RemoveKey(frame) => {
                self.remove_key(frame)?;
            }
            TrackEdit::MoveKey { from, to } => self.move_key(from, to)?,
            TrackEdit::SetEase(frame, ease) => self.set_ease(frame, ease)?,
        }
        Some(())
    }

    /// Change the value. With keys, that is the key on `frame`, made if needed.
    pub(crate) fn set(&mut self, frame: u32, value: Vec3) {
        if self.keys.is_empty() {
            self.value = value;
        } else {
            self.set_key(frame, value);
        }
    }

    pub(crate) fn set_key(&mut self, frame: u32, value: Vec3) {
        match self.find(frame) {
            Ok(at) => self.keys[at].value = value,
            Err(at) => {
                // A key put in between carries on the way the last one left.
                let ease = at
                    .checked_sub(1)
                    .map_or(Ease::default(), |i| self.keys[i].ease);
                self.keys.insert(at, Key { frame, value, ease });
            }
        }
    }

    /// Without its last key the track holds still where that key was.
    pub(crate) fn remove_key(&mut self, frame: u32) -> Option<Key> {
        let key = self.keys.remove(self.find(frame).ok()?);
        if self.keys.is_empty() {
            self.value = key.value;
        }
        Some(key)
    }

    /// Replaces a key that is already on `to`.
    pub(crate) fn move_key(&mut self, from: u32, to: u32) -> Option<()> {
        let key = self.keys.remove(self.find(from).ok()?);
        let key = Key { frame: to, ..key };
        match self.find(to) {
            Ok(at) => self.keys[at] = key,
            Err(at) => self.keys.insert(at, key),
        }
        Some(())
    }

    pub(crate) fn set_ease(&mut self, frame: u32, ease: Ease) -> Option<()> {
        let at = self.find(frame).ok()?;
        self.keys[at].ease = ease;
        Some(())
    }

    /// Put `keys` in place of every key on the frames `from` to `to`.
    pub(crate) fn replace(&mut self, from: u32, to: u32, keys: impl IntoIterator<Item = Key>) {
        let start = self.keys.partition_point(|key| key.frame < from);
        let end = self.keys.partition_point(|key| key.frame <= to);
        self.keys.splice(start..end, keys);
    }

    /// Have it start as it does now when its keys are gone.
    pub(crate) fn settle(&mut self) {
        self.value = self.keys.first().map_or(self.value, |key| key.value);
    }

    /// Keep one of the straight keys that share a frame.
    pub(crate) fn merge(&mut self) {
        let straight = |key: &Key| key.ease == Ease::Linear;
        self.keys
            .dedup_by(|b, a| a.frame == b.frame && straight(a) && straight(b));
    }

    /// Move every key to the frame `to` gives for its own.
    pub(crate) fn retime(&mut self, to: impl Fn(u32) -> u32) {
        for key in &mut self.keys {
            key.frame = to(key.frame);
        }
    }

    /// Whether every value passes `ok` and the keys are in order.
    pub(crate) fn check(&self, last: u32, ok: impl Fn(Vec3) -> bool) -> bool {
        ok(self.value)
            && self.keys.iter().all(|k| ok(k.value) && k.frame <= last)
            && self.keys.windows(2).all(|k| k[0].frame < k[1].frame)
    }

    fn find(&self, frame: u32) -> Result<usize, usize> {
        self.keys.binary_search_by_key(&frame, |key| key.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        let mut track = Track::new(Vec3::ZERO);
        track.set_key(10, Vec3::X);
        track.set_key(30, Vec3::X * 3.0);
        track
    }

    #[test]
    fn values_follow_the_keys_and_hold_outside_them() {
        let mut track = track();
        assert_eq!(track.at(0.0), Vec3::X);
        assert_eq!(track.at(10.0), Vec3::X);
        assert_eq!(track.at(30.0), Vec3::X * 3.0);
        assert_eq!(track.at(99.0), Vec3::X * 3.0);
        assert!((track.at(20.0).x - 2.0).abs() < 1e-3);
        assert!(track.at(13.0).x < 1.3, "smooth starts slowly");
        track.set_ease(10, Ease::Linear).unwrap();
        assert!((track.at(13.0).x - 1.3).abs() < 1e-5);
        track.set_ease(10, Ease::Hold).unwrap();
        assert_eq!(track.at(29.9), Vec3::X);
    }

    #[test]
    fn setting_a_value_only_makes_a_key_on_an_animated_track() {
        let mut still = Track::new(Vec3::ZERO);
        still.set(5, Vec3::Y);
        assert!(still.keys().is_empty());
        assert_eq!(still.at(80.0), Vec3::Y);
        let mut moving = track();
        moving.set(20, Vec3::Y);
        assert_eq!(moving.keys().len(), 3);
        moving.set(20, Vec3::Z);
        assert_eq!(moving.key(20).unwrap().value, Vec3::Z);
        assert_eq!(moving.keys().len(), 3);
    }

    #[test]
    fn moving_and_removing_keys_keeps_them_in_order() {
        let mut track = track();
        track.move_key(10, 40).unwrap();
        assert_eq!(track.at(30.0), Vec3::X * 3.0);
        assert_eq!(track.at(40.0), Vec3::X);
        track.move_key(40, 30).unwrap();
        assert_eq!(track.keys().len(), 1, "it replaced the one there");
        track.remove_key(30).unwrap();
        assert_eq!(track.at(0.0), Vec3::X, "it stays where it was");
        assert_eq!(track.remove_key(30), None);
    }
}
