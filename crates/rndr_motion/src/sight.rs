//! Whether something from a file is in the way of a look, for what is all one piece.

use glam::Vec3;

use crate::model::{meet, Model};

/// Triangles that are looked through together. Those of a file are mostly in an order
/// where what is next to each other is near too.
const TOGETHER: usize = 32;

/// The triangles of a model with a single bone, in the box of that bone. It spans −0.5
/// to 0.5 there, so this holds wherever the model is and however large.
pub(crate) struct Sight {
    /// Around all of it. Most of what there is isn't near where someone looks.
    around: Around,
    groups: Vec<(Around, Vec<[Vec3; 3]>)>,
}

/// The lowest and the highest corner of a box.
#[derive(Clone, Copy)]
struct Around([Vec3; 2]);

impl Sight {
    /// What the shapes of a face do to it is left out.
    pub fn new(model: &Model) -> Self {
        let pose = model.pose(&vec![glam::Mat4::IDENTITY; model.bones.len()]);
        let triangles = model.pieces.iter().flat_map(|piece| {
            let places = piece.vertices.iter();
            let places = places.map(|v| v.blend(&pose).transform_point3(v.at));
            let places: Vec<Vec3> = places.collect();
            let (corners, _) = piece.indices.as_chunks::<3>();
            let corners = corners.iter();
            corners.map(move |corners| corners.map(|i| places[i as usize]))
        });
        Self::of(&triangles.collect::<Vec<_>>())
    }

    fn of(triangles: &[[Vec3; 3]]) -> Self {
        let groups = triangles.chunks(TOGETHER);
        Self {
            around: Around::new(triangles),
            groups: groups.map(|g| (Around::new(g), g.to_vec())).collect(),
        }
    }

    /// Whether a ray meets it before it has gone `far` times `step`.
    pub fn meets(&self, start: Vec3, step: Vec3, far: f32) -> bool {
        self.met(start, step, far).next().is_some()
    }

    /// How many times `step` a ray goes before it meets it, when that is less than `far`.
    pub fn nearest(&self, start: Vec3, step: Vec3, far: f32) -> Option<f32> {
        self.met(start, step, far).reduce(f32::min)
    }

    /// Where a ray goes through a triangle before `far`, in no order.
    fn met(&self, start: Vec3, step: Vec3, far: f32) -> impl Iterator<Item = f32> + '_ {
        let is_near = move |around: &Around| around.is_near(start, step, far);
        let groups: &[_] = if is_near(&self.around) {
            &self.groups
        } else {
            &[]
        };
        let near = groups.iter().filter(move |(around, _)| is_near(around));
        let all = near.flat_map(|(_, triangles)| triangles);
        let met = all.filter_map(move |corners| Some(meet(*corners, start, step)?.0));
        met.filter(move |at| *at < far)
    }
}

impl Around {
    fn new(triangles: &[[Vec3; 3]]) -> Self {
        let corners = triangles.iter().flatten().copied();
        let none = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        Self(corners.fold(none, |[low, high], at| [low.min(at), high.max(at)]))
    }

    /// Whether the ray gets into it.
    fn is_near(&self, start: Vec3, step: Vec3, far: f32) -> bool {
        let (mut enters, mut leaves) = (0.0_f32, far);
        for axis in 0..3 {
            let [low, high] = self.0.map(|side| side[axis] - start[axis]);
            if step[axis] == 0.0 {
                if low > 0.0 || high < 0.0 {
                    return false;
                }
                continue;
            }
            let [a, b] = [low, high].map(|side| side / step[axis]);
            enters = enters.max(a.min(b));
            leaves = leaves.min(a.max(b));
        }
        // What is flat is left right where it is entered, give or take a rounding.
        enters <= leaves + far * 1e-5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bumpy sheet of `side` by `side` squares that faces along Z.
    fn sheet(side: usize) -> Vec<[Vec3; 3]> {
        let at = |x: usize, y: usize| {
            let [u, v] = [x, y].map(|n| n as f32 / side as f32 - 0.5);
            Vec3::new(u, v, (u * 9.0).sin() * (v * 7.0).cos() * 0.3)
        };
        let squares = (0..side * side).map(|n| (n % side, n / side));
        let halves = squares.flat_map(|(x, y)| {
            let [a, b, c, d] = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| at(x + i, y + j));
            [[a, b, c], [a, c, d]]
        });
        halves.collect()
    }

    #[test]
    fn it_sees_just_what_looking_at_every_triangle_does() {
        let all = sheet(24);
        let sight = Sight::of(&all);
        let mut met = 0;
        for n in 0..600 {
            let turn = n as f32 * 2.4;
            let start = Vec3::new(
                turn.sin() * 2.0,
                (turn * 0.37).sin() * 2.0,
                turn.cos() * 2.0,
            );
            let to = Vec3::new((turn * 1.7).sin(), (turn * 2.3).cos(), 0.0) * 0.7;
            for far in [0.5, 0.9, 1.4] {
                let step = to - start;
                let hits = all.iter().filter_map(|c| Some(meet(*c, start, step)?.0));
                let nearest = hits.filter(|at| *at < far).reduce(f32::min);
                assert_eq!(sight.nearest(start, step, far), nearest, "{n} {far}");
                assert_eq!(sight.meets(start, step, far), nearest.is_some());
                met += usize::from(nearest.is_some());
            }
        }
        assert!((200..1600).contains(&met), "{met}");
    }

    #[test]
    fn a_flat_side_is_met_straight_on() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let sight = Sight::of(&[corners]);
        let start = Vec3::new(0.2, 0.2, 3.0);
        assert!(sight.meets(start, Vec3::NEG_Z, 3.5));
        assert!(!sight.meets(start, Vec3::NEG_Z, 2.5));
        assert!(!sight.meets(start + Vec3::X, Vec3::NEG_Z, 3.5));
    }
}
