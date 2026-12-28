//! What a player can't walk through.

use super::*;
use crate::form::Hull;

/// A shape in the scene, to bump into.
#[derive(Clone, Debug)]
pub struct Solid {
    pub id: ObjectId,
    pub shape: Shape,
    /// Its middle.
    pub at: Vec3,
    pub turn: Quat,
    /// Half its size along its own axes.
    pub half: Vec3,
}

impl Solid {
    pub fn new(id: ObjectId, cube: &Cube) -> Self {
        let thick = if cube.shape == Shape::Plane { 0.0 } else { 0.5 };
        Self {
            id,
            shape: cube.shape.clone(),
            at: cube.position,
            turn: cube.rotation,
            half: cube.scale * Vec3::new(0.5, thick, 0.5),
        }
    }

    /// Whether a ball or a cylinder is as wide every way.
    pub fn is_even(&self) -> bool {
        let same = |a: f32, b: f32| (a - b).abs() <= a.max(b) * 0.01;
        let Vec3 { x, y, z } = self.half;
        same(x, z) && (self.shape != Shape::Sphere || same(x, y))
    }

    pub fn place(&self) -> Place {
        Place {
            at: self.at,
            turn: self.turn,
        }
    }

    /// The same shape somewhere else.
    pub fn put(self, place: Place) -> Self {
        Self {
            at: place.at,
            turn: place.turn,
            ..self
        }
    }

    /// How far a ray goes until it meets the outside, when that is before `far`.
    /// `way` is one unit long.
    pub fn meets(&self, from: Vec3, way: Vec3, far: f32) -> Option<f32> {
        let off = self.at - from;
        let along = off.dot(way).clamp(0.0, far);
        let round = self.half.length();
        // Most things are nowhere near.
        if off.distance_squared(way * along) > round * round {
            return None;
        }
        let flat = self.shape == Shape::Plane;
        let cube = Cube {
            shape: self.shape.clone(),
            position: self.at,
            rotation: self.turn,
            scale: self.half * 2.0 + if flat { Vec3::Y } else { Vec3::ZERO },
            ..Cube::default()
        };
        let (_, _, met) = cube.hit(from, way)?;
        (met < far).then_some(met)
    }

    /// Where something at `at` is once this, which it stands on, is as `now`. Also
    /// how far that has turned about the Y axis.
    pub fn carries(&self, now: &Self, at: Vec3) -> (Vec3, f32) {
        let turn = now.turn * self.turn.inverse();
        let ahead = turn * Vec3::Z;
        (now.at + turn * (at - self.at), ahead.x.atan2(ahead.z))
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
        let Shape::Made(form) = &self.shape else {
            return self.way_out([low, high], feet, wide, |at| Some(self.nearest(at)));
        };
        // Out of the piece that is nearest.
        let ways = form.hulls().iter().filter_map(|hull| {
            self.way_out([low, high], feet, wide, |at| {
                self.nearest_on(hull, at, f32::MAX)
            })
        });
        ways.min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
    }

    /// The same for a part of it, by the place in that which is nearest to another.
    fn way_out(
        &self,
        [low, high]: [f32; 2],
        feet: Vec3,
        wide: f32,
        nearest: impl Fn(Vec3) -> Option<Vec3>,
    ) -> Option<Vec3> {
        // Going back and forth between two shapes without dents gets to where they
        // are nearest.
        let mut rod = feet.with_y(self.at.y.clamp(low, high));
        let mut away = Vec3::ZERO;
        for _ in 0..24 {
            let near = nearest(rod)?;
            away = rod - near;
            let next = near.y.clamp(low, high);
            if (next - rod.y).abs() < 1e-5 {
                break;
            }
            rod.y = next;
        }
        (away.length_squared() < wide * wide * 0.99999).then_some(away)
    }

    /// The place in a piece of it that is nearest to `at`, if that isn't further away
    /// than `than`.
    fn nearest_on(&self, hull: &Hull, at: Vec3, than: f32) -> Option<Vec3> {
        let own = self.turn.inverse() * (at - self.at);
        let near = hull.nearest(own, self.half * 2.0, than)?;
        Some(self.at + self.turn * near)
    }

    /// The place in it that is nearest to `at`.
    pub fn nearest(&self, at: Vec3) -> Vec3 {
        if let Shape::Made(form) = &self.shape {
            let mut best = (f32::MAX, self.at);
            for hull in form.hulls() {
                if let Some(near) = self.nearest_on(hull, at, best.0) {
                    let far = near.distance(at);
                    if far < best.0 {
                        best = (far, near);
                    }
                }
            }
            return best.1;
        }
        let own = self.turn.inverse() * (at - self.at);
        let half = self.half;
        let near = match &self.shape {
            Shape::Sphere => round(own, half),
            Shape::Cylinder => {
                let flat = Vec3::new(1.0, 0.0, 1.0);
                round(own * flat, half).with_y(own.y.clamp(-half.y, half.y))
            }
            Shape::Cube | Shape::Plane | Shape::Bone | Shape::Made(_) => own.clamp(-half, half),
        };
        self.at + self.turn * near
    }
}

/// The shape of everything in `stage` that isn't a part of someone who walks.
pub fn everything<'a>(
    stage: &'a Document,
    own: &'a HashSet<ObjectId>,
    frame: f32,
    places: &'a Places,
) -> impl Iterator<Item = Solid> + 'a {
    let others = stage.objects.iter();
    let others = others.filter(|o| !own.contains(&o.id) && o.shape != Shape::Bone);
    let others = others.map(move |o| Solid::new(o.id, &stage.place(o, frame, places).cube));
    // Other characters are as wide as this one would be.
    let characters = stage.characters.iter();
    let characters = characters.filter(|c| !own.contains(&c.bones[0]));
    others.chain(characters.map(move |character| {
        // A tree or a rock is as wide as it is.
        if let [only] = character.bones[..] {
            let all = stage.objects.iter();
            if let Some(still) = all.into_iter().find(|o| o.id == only) {
                return Solid::new(only, &stage.place(still, frame, places).cube);
            }
        }
        let ups = character.bones.iter().map(|id| places[id].at.y);
        let low = ups.clone().fold(f32::INFINITY, f32::min);
        let high = ups.fold(f32::NEG_INFINITY, f32::max);
        let hips = character.bones[character.model.hips().unwrap_or(0)];
        let width = character.model.size().y * 0.32;
        let body = Cube {
            shape: Shape::Cylinder,
            position: places[&hips].at.with_y((low + high) * 0.5),
            scale: Vec3::new(width, (high - low).max(0.1), width),
            ..Cube::default()
        };
        Solid::new(character.bones[0], &body)
    }))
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
