//! What makes someone look real from near: skin with blood under it, hair made of strands,
//! lashes, and eyes one can look into.
//!
//! All of it is worked out on the body of the data, where a mouth is always at the same place,
//! and goes from there to where that is on a person.

pub(crate) mod canvas;
pub(crate) mod cloth;
pub(crate) mod comb;
pub(crate) mod eye;
pub(crate) mod skin;
pub(crate) mod strands;

use std::sync::{Arc, Mutex, PoisonError};

use glam::Vec3;

/// Numbers that look random, and are the same every time.
pub(crate) struct Chance(u32);

impl Chance {
    pub fn new(start: u32) -> Self {
        Self(start.wrapping_mul(0x9E37_79B9) | 1)
    }

    /// From 0 to 1.
    pub fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }

    /// From `low` to `high`.
    pub fn within(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}

fn dot_at([x, y, z]: [i32; 3]) -> f32 {
    let mix =
        x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ z.wrapping_mul(1_274_126_177);
    let mix = (mix ^ (mix >> 13)).wrapping_mul(1_103_515_245);
    ((mix ^ (mix >> 16)) & 0xFFFF) as f32 / 65535.0
}

/// Smooth noise, from 0 to 1. Its bumps are as large as 1.
pub(crate) fn noise(at: Vec3) -> f32 {
    let cell = at.floor();
    let f = at - cell;
    let f = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let [x, y, z] = cell.to_array().map(|n| n as i32);
    let corner = |a: i32, b: i32, c: i32| dot_at([x + a, y + b, z + c]);
    let along = |b, c| corner(0, b, c) + (corner(1, b, c) - corner(0, b, c)) * f.x;
    let up = |c| along(0, c) + (along(1, c) - along(0, c)) * f.y;
    up(0) + (up(1) - up(0)) * f.z
}

/// The same with smaller bumps on it.
pub(crate) fn rough_noise(at: Vec3) -> f32 {
    noise(at) * 0.55 + noise(at * 2.1 + 5.0) * 0.3 + noise(at * 4.3 + 11.0) * 0.15
}

/// From 0 at `from` to 1 at `to`, smoothly.
pub(crate) fn ramp(from: f32, to: f32, n: f32) -> f32 {
    let t = ((n - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How high a line through these places is at `x`. They go from the lowest to the highest `x`.
pub(crate) fn on_line(line: &[(f32, f32)], x: f32) -> f32 {
    let after = line.partition_point(|(at, _)| *at <= x);
    match (after.checked_sub(1).map(|n| line[n]), line.get(after)) {
        (Some((from, a)), Some((to, b))) => a + (b - a) * (x - from) / (to - from),
        (Some((_, a)), None) => a,
        (None, _) => line[0].1,
    }
}

/// What was made last, as someone who is changed bit by bit needs most of it again.
pub(crate) struct Kept<T> {
    all: Mutex<Vec<(String, Arc<T>)>>,
}

impl<T> Kept<T> {
    /// How many of them.
    const MOST: usize = 12;

    pub const fn new() -> Self {
        Self {
            all: Mutex::new(Vec::new()),
        }
    }

    /// What `make` makes, or what it made before for the same `from`.
    pub fn get(&self, from: &impl std::fmt::Debug, make: impl FnOnce() -> T) -> Arc<T> {
        let from = format!("{from:?}");
        // What is in there is whole, even when another thread broke off.
        let lock = || self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = lock();
        if let Some(at) = all.iter().position(|(known, _)| *known == from) {
            // The one that is used last goes last.
            let one = all.remove(at);
            let made = one.1.clone();
            all.push(one);
            return made;
        }
        drop(all);
        let made = Arc::new(make());
        let mut all = lock();
        if all.len() >= Self::MOST {
            all.remove(0);
        }
        all.push((from, made.clone()));
        made
    }
}
