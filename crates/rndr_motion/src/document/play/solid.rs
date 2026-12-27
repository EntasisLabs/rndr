//! What a player can't walk through.

use super::*;

/// A shape in the scene, to bump into.
#[derive(Clone, Copy, Debug)]
pub struct Solid {
    pub id: ObjectId,
    shape: Shape,
    /// Its middle.
    pub at: Vec3,
    pub turn: Quat,
    half: Vec3,
}

impl Solid {
    pub fn new(id: ObjectId, cube: &Cube) -> Self {
        let thick = if cube.shape == Shape::Plane { 0.0 } else { 0.5 };
        Self {
            id,
            shape: cube.shape,
            at: cube.position,
            turn: cube.rotation,
            half: cube.scale * Vec3::new(0.5, thick, 0.5),
        }
    }

    /// How far its box goes from its middle along each axis of the scene.
    pub fn reach(&self) -> Vec3 {
        let sides = [Vec3::X, Vec3::Y, Vec3::Z];
        sides
            .map(|side| (self.turn * (side * self.half)).abs())
            .iter()
            .sum()
    }

    /// The way out of it for an upright rod at `feet`, whose `ends` are at these
    /// heights, when it is less than `wide` away. That goes from the nearest place
    /// on this to the rod, and is zero when the rod is inside.
    pub fn away_from(&self, feet: Vec3, ends: [f32; 2], wide: f32) -> Option<Vec3> {
        let [low, high] = [ends[0].min(ends[1]), ends[0].max(ends[1])];
        // Most things are nowhere near.
        let off = feet.with_y((low + high) * 0.5) - self.at;
        let reach = self.half.length() + (high - low) * 0.5 + wide;
        if off.length_squared() > reach * reach {
            return None;
        }
        // Going back and forth between two shapes without dents gets to where they
        // are nearest.
        let mut rod = feet.with_y(self.at.y.clamp(low, high));
        let mut away = Vec3::ZERO;
        for _ in 0..24 {
            let near = self.nearest(rod);
            away = rod - near;
            let next = near.y.clamp(low, high);
            if (next - rod.y).abs() < 1e-5 {
                break;
            }
            rod.y = next;
        }
        (away.length_squared() < wide * wide * 0.99999).then_some(away)
    }

    /// The place in it that is nearest to `at`.
    pub fn nearest(&self, at: Vec3) -> Vec3 {
        let own = self.turn.inverse() * (at - self.at);
        let half = self.half;
        let near = match self.shape {
            Shape::Sphere => round(own, half),
            Shape::Cylinder => {
                let flat = Vec3::new(1.0, 0.0, 1.0);
                round(own * flat, half).with_y(own.y.clamp(-half.y, half.y))
            }
            Shape::Cube | Shape::Plane | Shape::Bone => own.clamp(-half, half),
        };
        self.at + self.turn * near
    }
}

/// The place nearest to `at` in a ball that is `half` as wide along each axis.
fn round(at: Vec3, half: Vec3) -> Vec3 {
    let half = half.max(Vec3::splat(1e-4));
    if (at / half).length_squared() <= 1.0 {
        return at;
    }
    // From there it is straight out to `at`, by a share that only one `t` gives.
    let square = half * half;
    let on = |t: f32| square * at / (square + t);
    let (mut low, mut high) = (0.0, at.length() * half.max_element());
    for _ in 0..32 {
        let t = (low + high) * 0.5;
        if (on(t) / half).length_squared() > 1.0 {
            low = t;
        } else {
            high = t;
        }
    }
    on(high)
}
