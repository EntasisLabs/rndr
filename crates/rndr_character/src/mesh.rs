//! A surface that can be changed: points, the faces between them, and what shapes and
//! bones do to them.

use std::collections::{BTreeMap, HashMap};

use glam::{Vec2, Vec3};

use crate::rig::BoneId;

/// A point of a [`Mesh`]. It stays the same whatever else is added or taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PointId(pub(crate) u32);

/// A face of a [`Mesh`]. It stays the same whatever else is added or taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceId(pub(crate) u32);

/// Which bones move a point, and by which shares. There are four at most, the strongest
/// first, and their shares add up to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Weights {
    all: [(BoneId, f32); 4],
    count: u8,
}

impl Weights {
    /// The strongest four of these, with their shares made to add up to 1.
    pub fn new(shares: impl IntoIterator<Item = (BoneId, f32)>) -> Self {
        let mut sum: Vec<(BoneId, f32)> = Vec::new();
        for (bone, share) in shares {
            if share > 0.0 && share.is_finite() {
                match sum.iter_mut().find(|(known, _)| *known == bone) {
                    Some((_, known)) => *known += share,
                    None => sum.push((bone, share)),
                }
            }
        }
        sum.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        sum.truncate(4);
        let total: f32 = sum.iter().map(|(_, share)| share).sum();
        let mut weights = Self::default();
        for (to, (bone, share)) in weights.all.iter_mut().zip(&sum) {
            *to = (*bone, share / total);
        }
        weights.count = sum.len() as u8;
        weights
    }

    /// Moved by one bone alone.
    pub fn of(bone: BoneId) -> Self {
        Self::new([(bone, 1.0)])
    }

    /// Each bone and its share.
    pub fn shares(&self) -> &[(BoneId, f32)] {
        &self.all[..usize::from(self.count)]
    }

    /// How much one bone has of it.
    pub fn share(&self, bone: BoneId) -> f32 {
        let found = self.shares().iter().find(|(known, _)| *known == bone);
        found.map_or(0.0, |(_, share)| *share)
    }

    /// Give `bone` this share of it. The others keep their proportions in what is left.
    pub fn with(&self, bone: BoneId, share: f32) -> Self {
        let share = share.clamp(0.0, 1.0);
        let others = self.shares().iter().filter(|(known, _)| *known != bone);
        // Three of them at most, so that it is kept even when four others have more.
        let others = others.take(if share > 0.0 { 3 } else { 4 });
        let rest: f32 = others.clone().map(|(_, share)| share).sum();
        if rest <= 0.0 {
            // Someone has to move it.
            return if share > 0.0 { Self::of(bone) } else { *self };
        }
        let others = others.map(|(known, had)| (*known, had / rest * (1.0 - share)));
        Self::new(others.chain([(bone, share)]))
    }

    /// Some of each of these.
    pub fn mix<'a>(parts: impl IntoIterator<Item = (&'a Self, f32)>) -> Self {
        let parts = parts.into_iter();
        Self::new(parts.flat_map(|(weights, much)| {
            let shares = weights.shares().iter();
            shares.map(move |(bone, share)| (*bone, share * much))
        }))
    }
}

/// Where a point is, and what moves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// In metres, with Y up.
    pub at: Vec3,
    /// The bones that move it.
    pub weights: Weights,
    /// Whether it was moved, so that normals from a file don't fit any more.
    moved: bool,
}

/// A corner of a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// Which point it is at.
    pub point: PointId,
    /// Where it is on a picture. `[0, 0]` is the top left of it.
    pub uv: Vec2,
    /// The way it faces, when that isn't just the way of the faces around the point.
    pub normal: Option<Vec3>,
}

impl Corner {
    /// One that is round with the faces beside it.
    pub fn new(point: PointId, uv: Vec2) -> Self {
        Self {
            point,
            uv,
            normal: None,
        }
    }
}

/// A flat piece between three points or more, seen from where they go round to the left.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// Its corners in order.
    pub corners: Vec<Corner>,
    /// Which of the materials it has.
    pub material: usize,
}

/// Something the points can do together, such as a smile. It can be strong or weak.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapeKey {
    /// What it is called.
    pub name: String,
    /// How far it moves each point.
    pub moves: BTreeMap<PointId, Vec3>,
}

/// Points and faces that can be changed one at a time.
///
/// Every point and face has an id that is never given to another one. So what is known
/// about one stays true while others come and go.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    points: Vec<Option<Point>>,
    faces: Vec<Option<Face>>,
    /// Shapes such as those of a face.
    pub shapes: Vec<ShapeKey>,
}

impl Mesh {
    /// One with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a point.
    pub fn add_point(&mut self, at: Vec3, weights: Weights) -> PointId {
        self.points.push(Some(Point {
            at,
            weights,
            moved: false,
        }));
        PointId(self.points.len() as u32 - 1)
    }

    /// Add a face. `None` when it has fewer than three corners, two at the same point or
    /// one at a point that isn't there.
    pub fn add_face(&mut self, corners: Vec<Corner>, material: usize) -> Option<FaceId> {
        let twice = |at: usize| corners[..at].iter().any(|c| c.point == corners[at].point);
        let is_good = corners.len() > 2
            && corners.iter().all(|c| self.point(c.point).is_some())
            && !(0..corners.len()).any(twice);
        is_good.then(|| {
            self.faces.push(Some(Face { corners, material }));
            FaceId(self.faces.len() as u32 - 1)
        })
    }

    /// A point, unless it was taken out.
    pub fn point(&self, id: PointId) -> Option<&Point> {
        self.points.get(id.0 as usize)?.as_ref()
    }

    /// A face, unless it was taken out.
    pub fn face(&self, id: FaceId) -> Option<&Face> {
        self.faces.get(id.0 as usize)?.as_ref()
    }

    /// Change where the corners of a face are on pictures, their normals, or its material.
    /// Which points it is between stays. Returns whether it is there.
    pub fn change_face(
        &mut self,
        id: FaceId,
        change: impl FnOnce(&mut [Corner], &mut usize),
    ) -> bool {
        let Some(Some(face)) = self.faces.get_mut(id.0 as usize) else {
            return false;
        };
        let points: Vec<PointId> = face.corners.iter().map(|c| c.point).collect();
        change(&mut face.corners, &mut face.material);
        for (corner, point) in face.corners.iter_mut().zip(points) {
            corner.point = point;
        }
        true
    }

    /// All points, in the order they were added.
    pub fn points(&self) -> impl Iterator<Item = (PointId, &Point)> {
        let all = (0..).zip(&self.points);
        all.filter_map(|(id, point)| Some((PointId(id), point.as_ref()?)))
    }

    /// All faces, in the order they were added.
    pub fn faces(&self) -> impl Iterator<Item = (FaceId, &Face)> {
        let all = (0..).zip(&self.faces);
        all.filter_map(|(id, face)| Some((FaceId(id), face.as_ref()?)))
    }

    /// Move a point. Returns whether it is there.
    pub fn move_point(&mut self, id: PointId, to: Vec3) -> bool {
        let point = self.points.get_mut(id.0 as usize);
        let Some(Some(point)) = point.filter(|_| to.is_finite()) else {
            return false;
        };
        point.at = to;
        point.moved = true;
        true
    }

    /// Have other bones move a point. Returns whether it is there.
    pub fn set_weights(&mut self, id: PointId, weights: Weights) -> bool {
        let Some(Some(point)) = self.points.get_mut(id.0 as usize) else {
            return false;
        };
        point.weights = weights;
        true
    }

    /// Take a face out. Its points stay.
    pub fn remove_face(&mut self, id: FaceId) -> bool {
        let face = self.faces.get_mut(id.0 as usize);
        face.is_some_and(|face| face.take().is_some())
    }

    /// Take a point out, with the faces that need it.
    pub fn remove_point(&mut self, id: PointId) -> bool {
        let point = self.points.get_mut(id.0 as usize);
        if !point.is_some_and(|point| point.take().is_some()) {
            return false;
        }
        for face in &mut self.faces {
            let uses = |face: &Face| face.corners.iter().any(|c| c.point == id);
            if face.as_ref().is_some_and(uses) {
                *face = None;
            }
        }
        for shape in &mut self.shapes {
            shape.moves.remove(&id);
        }
        true
    }

    /// Take all points out that no face needs.
    pub fn tidy(&mut self) {
        let mut used = vec![false; self.points.len()];
        for (_, face) in self.faces() {
            for corner in &face.corners {
                used[corner.point.0 as usize] = true;
            }
        }
        for (point, used) in self.points.iter_mut().zip(&used) {
            if !used {
                *point = None;
            }
        }
        for shape in &mut self.shapes {
            shape.moves.retain(|point, _| used[point.0 as usize]);
        }
    }

    /// Add all of another one. `material` says which one a material of that is here.
    /// Shapes with the same name become one. Returns what its points are now.
    pub fn append(
        &mut self,
        other: &Self,
        material: impl Fn(usize) -> usize,
    ) -> HashMap<PointId, PointId> {
        let mut now = HashMap::new();
        for (id, point) in other.points() {
            self.points.push(Some(point.clone()));
            now.insert(id, PointId(self.points.len() as u32 - 1));
        }
        for (_, face) in other.faces() {
            let corners = face.corners.iter().map(|corner| Corner {
                point: now[&corner.point],
                ..*corner
            });
            self.faces.push(Some(Face {
                corners: corners.collect(),
                material: material(face.material),
            }));
        }
        for shape in &other.shapes {
            let moves = shape.moves.iter();
            let moves = moves.filter_map(|(id, by)| Some((*now.get(id)?, *by)));
            match self.shapes.iter_mut().find(|s| s.name == shape.name) {
                Some(same) => same.moves.extend(moves),
                None => self.shapes.push(ShapeKey {
                    name: shape.name.clone(),
                    moves: moves.collect(),
                }),
            }
        }
        now
    }

    /// The triangles of a face: which of its corners each is between.
    pub fn triangles(&self, face: &Face) -> Vec<[usize; 3]> {
        let at = |corner: usize| {
            let point = self.point(face.corners[corner].point);
            point.map_or(Vec3::ZERO, |point| point.at)
        };
        if face.corners.len() == 4 && at(1).distance_squared(at(3)) < at(0).distance_squared(at(2))
        {
            return vec![[0, 1, 3], [1, 2, 3]];
        }
        (2..face.corners.len()).map(|c| [0, c - 1, c]).collect()
    }

    /// The way the surface faces at each point when they are at `places`. It has one for
    /// every id up to the last, also for those that were taken out.
    pub(crate) fn normals(&self, places: &[Vec3]) -> Vec<Vec3> {
        let mut normals = vec![Vec3::ZERO; places.len()];
        for (_, face) in self.faces() {
            let at: Vec<usize> = face.corners.iter().map(|c| c.point.0 as usize).collect();
            let count = at.len();
            // As long as it is large, so that large faces count for more.
            let normal: Vec3 = (1..count - 1)
                .map(|c| {
                    let from = places[at[0]];
                    (places[at[c]] - from).cross(places[at[c + 1]] - from)
                })
                .sum();
            for corner in at {
                normals[corner] += normal;
            }
        }
        for normal in &mut normals {
            *normal = normal.normalize_or(Vec3::Y);
        }
        normals
    }

    /// Where each point is, for every id up to the last.
    pub(crate) fn places(&self) -> Vec<Vec3> {
        let at = |point: &Option<Point>| point.as_ref().map_or(Vec3::ZERO, |point| point.at);
        self.points.iter().map(at).collect()
    }

    /// The normal a file gave a corner, if it still fits.
    pub(crate) fn own_normal(&self, corner: &Corner) -> Option<Vec3> {
        let point = self.point(corner.point)?;
        corner.normal.filter(|_| !point.moved)
    }

    /// Keep what is where `field` isn't negative, and cut faces in two where it goes
    /// through 0. New points are in between in every way.
    pub(crate) fn cut(&mut self, field: impl Fn(PointId, &Point) -> f32) {
        let mut values = vec![0.0_f32; self.points.len()];
        for (id, point) in self.points() {
            values[id.0 as usize] = field(id, point);
        }
        // An edge that ends right at the line would leave slivers.
        for value in &mut values {
            if value.abs() < 1e-5 {
                *value = 0.0;
            }
        }
        let mut between: HashMap<(PointId, PointId), PointId> = HashMap::new();
        let faces = std::mem::take(&mut self.faces);
        for face in faces {
            let Some(face) = face else {
                self.faces.push(None);
                continue;
            };
            let value = |corner: &Corner| values[corner.point.0 as usize];
            if face.corners.iter().all(|c| value(c) >= 0.0) {
                self.faces.push(Some(face));
                continue;
            }
            let count = face.corners.len();
            let mut corners: Vec<Corner> = Vec::with_capacity(count + 1);
            for at in 0..count {
                let (from, to) = (&face.corners[at], &face.corners[(at + 1) % count]);
                let (a, b) = (value(from), value(to));
                if a >= 0.0 {
                    corners.push(*from);
                }
                if (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0) {
                    let along = a / (a - b);
                    let point = self.between(&mut between, (from.point, to.point), along);
                    corners.push(Corner::new(point, from.uv.lerp(to.uv, along)));
                }
            }
            self.faces.push((corners.len() > 2).then_some(Face {
                corners,
                material: face.material,
            }));
        }
        self.tidy();
    }

    fn between(
        &mut self,
        known: &mut HashMap<(PointId, PointId), PointId>,
        (from, to): (PointId, PointId),
        along: f32,
    ) -> PointId {
        let key = (from.min(to), from.max(to));
        if let Some(id) = known.get(&key) {
            return *id;
        }
        let ends = [from, to].map(|id| self.points[id.0 as usize].clone());
        let [Some(a), Some(b)] = ends else {
            return from;
        };
        let weights = Weights::mix([(&a.weights, 1.0 - along), (&b.weights, along)]);
        let id = self.add_point(a.at.lerp(b.at, along), weights);
        for shape in &mut self.shapes {
            let by = [from, to].map(|id| shape.moves.get(&id).copied().unwrap_or_default());
            let by = by[0].lerp(by[1], along);
            if by != Vec3::ZERO {
                shape.moves.insert(id, by);
            }
        }
        known.insert(key, id);
        id
    }

    /// The edges that only one face has, in the way that goes round with that face.
    pub(crate) fn rims(&self) -> Vec<(FaceId, [Corner; 2])> {
        let mut edges: HashMap<(PointId, PointId), (FaceId, [Corner; 2])> = HashMap::new();
        for (id, face) in self.faces() {
            for (at, from) in face.corners.iter().enumerate() {
                let to = &face.corners[(at + 1) % face.corners.len()];
                if edges.remove(&(to.point, from.point)).is_none() {
                    edges.insert((from.point, to.point), (id, [*from, *to]));
                }
            }
        }
        let mut rims: Vec<_> = edges.into_values().collect();
        rims.sort_by_key(|(face, [from, _])| (*face, from.point));
        rims
    }

    /// Move every point toward the middle of those beside it, `times` over. The rims
    /// only move along themselves.
    pub(crate) fn relax(&mut self, times: usize, much: f32) {
        let mut beside: Vec<Vec<u32>> = vec![Vec::new(); self.points.len()];
        let rims = self.rims();
        let mut is_rim = vec![false; self.points.len()];
        for (_, [from, to]) in &rims {
            for id in [from.point, to.point] {
                is_rim[id.0 as usize] = true;
            }
            beside[from.point.0 as usize].push(to.point.0);
            beside[to.point.0 as usize].push(from.point.0);
        }
        for (_, face) in self.faces() {
            for (at, from) in face.corners.iter().enumerate() {
                let to = face.corners[(at + 1) % face.corners.len()].point.0;
                let from = from.point.0;
                for (one, other) in [(from, to), (to, from)] {
                    if !is_rim[one as usize] && !beside[one as usize].contains(&other) {
                        beside[one as usize].push(other);
                    }
                }
            }
        }
        let mut places = self.places();
        for _ in 0..times {
            let before = places.clone();
            for (at, beside) in beside.iter().enumerate() {
                if !beside.is_empty() {
                    let sum: Vec3 = beside.iter().map(|b| before[*b as usize]).sum();
                    places[at] = before[at].lerp(sum / beside.len() as f32, much);
                }
            }
        }
        for (point, at) in self.points.iter_mut().zip(places) {
            if let Some(point) = point {
                point.at = at;
            }
        }
    }

    /// Move every point by what `by` says, without calling that a change by hand.
    pub(crate) fn shift(&mut self, by: impl Fn(PointId, &Point) -> Vec3) {
        for (id, point) in (0..).zip(&mut self.points) {
            if let Some(point) = point {
                point.at += by(PointId(id), point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(mesh: &mut Mesh) -> ([PointId; 4], FaceId) {
        let bone = Weights::of(BoneId(0));
        let points = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
            .map(|[x, y]| mesh.add_point(Vec3::new(x, y, 0.0), bone));
        let corners = points.map(|p| Corner::new(p, Vec2::ZERO));
        let face = mesh.add_face(corners.into(), 0).expect("a square");
        (points, face)
    }

    #[test]
    fn ids_stay_when_others_go() {
        let mut mesh = Mesh::new();
        let (first, face) = square(&mut mesh);
        let (second, other) = square(&mut mesh);
        assert!(mesh.remove_point(first[0]));
        assert!(!mesh.remove_point(first[0]));
        assert!(mesh.face(face).is_none(), "it needed that point");
        assert!(mesh.face(other).is_some());
        assert_eq!(
            mesh.point(second[2]).map(|p| p.at),
            Some(Vec3::new(1.0, 1.0, 0.0))
        );
        let new = mesh.add_point(Vec3::ZERO, Weights::default());
        assert!(!first.contains(&new) && !second.contains(&new));
    }

    #[test]
    fn a_face_that_is_none_is_refused() {
        let mut mesh = Mesh::new();
        let (points, _) = square(&mut mesh);
        let face =
            |points: &[PointId]| points.iter().map(|p| Corner::new(*p, Vec2::ZERO)).collect();
        assert!(mesh.add_face(face(&points[..2]), 0).is_none());
        assert!(mesh
            .add_face(face(&[points[0], points[1], points[0]]), 0)
            .is_none());
        mesh.remove_point(points[3]);
        assert!(mesh.add_face(face(&points[1..]), 0).is_none());
        assert!(mesh.add_face(face(&points[..3]), 0).is_some());
    }

    #[test]
    fn a_cut_makes_points_that_are_in_between() {
        let mut mesh = Mesh::new();
        let (points, _) = square(&mut mesh);
        mesh.set_weights(points[1], Weights::of(BoneId(1)));
        mesh.set_weights(points[2], Weights::of(BoneId(1)));
        let moves = BTreeMap::from([(points[1], Vec3::Z)]);
        mesh.shapes.push(ShapeKey {
            name: "Bend".into(),
            moves,
        });
        mesh.cut(|_, point| 0.25 - point.at.x);
        let right = mesh.points().filter(|(_, p)| (p.at.x - 0.25).abs() < 1e-6);
        let right: Vec<_> = right.collect();
        assert_eq!((right.len(), mesh.points().count()), (2, 4));
        for (_, point) in &right {
            assert!((point.weights.share(BoneId(1)) - 0.25).abs() < 1e-6);
        }
        let low = right
            .iter()
            .find(|(_, p)| p.at.y == 0.0)
            .expect("one of them");
        assert_eq!(mesh.shapes[0].moves.get(&low.0), Some(&(Vec3::Z * 0.25)));
        assert_eq!(mesh.rims().len(), 4);
    }

    #[test]
    fn weights_are_four_that_add_up_to_one() {
        let weights = Weights::new((0..6).map(|n| (BoneId(n), n as f32)));
        assert_eq!(weights.shares().len(), 4);
        let sum = |weights: &Weights| weights.shares().iter().map(|s| s.1).sum::<f32>();
        assert!((sum(&weights) - 1.0).abs() < 1e-6);
        assert_eq!(weights.share(BoneId(1)), 0.0);
        let more = weights.with(BoneId(1), 0.5);
        assert!((more.share(BoneId(1)) - 0.5).abs() < 1e-6);
        assert!((sum(&more) - 1.0).abs() < 1e-6);
        let none = Weights::of(BoneId(2)).with(BoneId(2), 0.0);
        assert_eq!(none.share(BoneId(2)), 1.0, "someone has to move it");
    }
}
