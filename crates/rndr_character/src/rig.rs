//! Bones, and which points each of them moves.

use glam::{Mat4, Quat, Vec3};

use crate::mesh::{Mesh, PointId, Weights};
use crate::near::Surface;

/// A bone of a [`Rig`]. It stays the same whatever else is added or taken out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BoneId(pub(crate) u32);

/// A bone, as it rests.
#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    /// Animations find it by this.
    pub name: String,
    /// What it hangs from.
    parent: Option<BoneId>,
    /// Where it turns about, in metres.
    pub at: Vec3,
    /// How its own axes are turned. That is only for animations: what it moves stays where
    /// it is when this changes.
    pub turn: Quat,
}

impl Bone {
    /// What it hangs from.
    pub fn parent(&self) -> Option<BoneId> {
        self.parent
    }

    /// From its own space to that of the character, at rest. The inverse of this is the
    /// inverse bind matrix of glTF.
    pub fn bind(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.turn, self.at)
    }
}

/// The bones of a character.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rig {
    bones: Vec<Option<Bone>>,
}

/// What a [`Brush`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    /// Have the bone move it more.
    More,
    /// Have it move it less.
    Less,
    /// Have it be like what is beside it.
    Smooth,
}

/// Changes which points a bone moves, as a brush does. See [`Rig::paint`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    /// What it does.
    pub paint: Paint,
    /// Where the middle of it is.
    pub at: Vec3,
    /// How far it goes. It is weaker toward its rim.
    pub radius: f32,
    /// How strong it is in the middle, up to 1.
    pub strength: f32,
}

impl Rig {
    /// One without bones.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a bone that turns about `at` and hangs from `parent`, or from nothing.
    /// `None` when that isn't there.
    pub fn add_bone(
        &mut self,
        name: impl Into<String>,
        parent: Option<BoneId>,
        at: Vec3,
    ) -> Option<BoneId> {
        if parent.is_some_and(|parent| self.bone(parent).is_none()) || !at.is_finite() {
            return None;
        }
        self.bones.push(Some(Bone {
            name: name.into(),
            parent,
            at,
            turn: Quat::IDENTITY,
        }));
        Some(BoneId(self.bones.len() as u32 - 1))
    }

    /// A bone, unless it was taken out.
    pub fn bone(&self, id: BoneId) -> Option<&Bone> {
        self.bones.get(id.0 as usize)?.as_ref()
    }

    /// The same, to change its name or how it rests. What hangs from it stays.
    pub fn bone_mut(&mut self, id: BoneId) -> Option<&mut Bone> {
        self.bones.get_mut(id.0 as usize)?.as_mut()
    }

    /// The first bone of that name.
    pub fn find(&self, name: &str) -> Option<BoneId> {
        self.bones()
            .find(|(_, bone)| bone.name == name)
            .map(|(id, _)| id)
    }

    /// All bones, in the order they were added.
    pub fn bones(&self) -> impl Iterator<Item = (BoneId, &Bone)> {
        let all = (0..).zip(&self.bones);
        all.filter_map(|(id, bone)| Some((BoneId(id), bone.as_ref()?)))
    }

    /// The bones that hang from one.
    pub fn children(&self, id: BoneId) -> impl Iterator<Item = BoneId> + '_ {
        let bones = self.bones();
        bones.filter_map(move |(child, bone)| (bone.parent == Some(id)).then_some(child))
    }

    /// `id`, what it hangs from, and so on up.
    pub fn up(&self, id: BoneId) -> impl Iterator<Item = BoneId> + '_ {
        std::iter::successors(Some(id), |id| self.bone(*id)?.parent)
    }

    /// Have a bone hang from another one, or from nothing. It stays where it is. Refused,
    /// with `false`, when that hangs from it.
    pub fn set_parent(&mut self, id: BoneId, parent: Option<BoneId>) -> bool {
        let is_fine = parent.is_none_or(|parent| {
            self.bone(parent).is_some() && self.up(parent).all(|above| above != id)
        });
        match self.bone_mut(id) {
            Some(bone) if is_fine => {
                bone.parent = parent;
                true
            }
            _ => false,
        }
    }

    /// Take a bone out. What hung from it hangs from what it hung from, and so do the
    /// points of `mesh` that it moved. Refused, with `false`, for the last bone and for one
    /// that hangs from nothing while several hang from it.
    pub fn remove_bone(&mut self, mesh: &mut Mesh, id: BoneId) -> bool {
        let Some(bone) = self.bone(id) else {
            return false;
        };
        let children: Vec<BoneId> = self.children(id).collect();
        let parent = bone.parent;
        let heir = match (parent, &children[..]) {
            (Some(parent), _) => parent,
            (None, [only]) => *only,
            _ => return false,
        };
        for child in children {
            if let Some(bone) = self.bone_mut(child) {
                bone.parent = parent;
            }
        }
        self.bones[id.0 as usize] = None;
        change_weights(mesh, |_, point| {
            let shares = point.weights.shares();
            let has = shares.iter().any(|(bone, _)| *bone == id);
            let passed = shares
                .iter()
                .map(|(bone, share)| (if *bone == id { heir } else { *bone }, *share));
            has.then(|| Weights::new(passed))
        });
        true
    }

    /// Have the bones near each point of `mesh` move it. That is a start for something new.
    /// [`Self::paint`] does the rest.
    pub fn bind(&self, mesh: &mut Mesh) {
        // A bone goes from where it turns to where those that hang from it do.
        let mut lines: Vec<(BoneId, Vec3, Vec3)> = Vec::new();
        for (id, bone) in self.bones() {
            let ends: Vec<Vec3> = self
                .children(id)
                .filter_map(|child| Some(self.bone(child)?.at))
                .collect();
            if ends.is_empty() {
                // The last one goes on as the one before it did.
                let before = bone.parent.and_then(|parent| self.bone(parent));
                let on = before.map_or(Vec3::ZERO, |before| (bone.at - before.at) * 0.5);
                lines.push((id, bone.at, bone.at + on));
            }
            lines.extend(ends.into_iter().map(|end| (id, bone.at, end)));
        }
        change_weights(mesh, |_, point| {
            let mut near: Vec<(BoneId, f32)> = Vec::new();
            for (id, from, to) in &lines {
                let long = (*to - *from).length_squared().max(1e-12);
                let along = ((point.at - *from).dot(*to - *from) / long).clamp(0.0, 1.0);
                let far = point.at.distance(from.lerp(*to, along)).max(1e-4);
                match near.iter_mut().find(|(known, _)| known == id) {
                    Some((_, known)) => *known = known.min(far),
                    None => near.push((*id, far)),
                }
            }
            let least = near.iter().map(|n| n.1).fold(f32::INFINITY, f32::min);
            Some(Weights::new(
                near.into_iter()
                    .map(|(id, far)| (id, (least / far).powi(6))),
            ))
        });
        for _ in 0..2 {
            smooth(mesh, |_| 0.5);
        }
    }

    /// Have the bones that move `from` move `mesh` the same way, wherever it is nearest to
    /// that. So clothes go along with who wears them.
    pub fn take_weights(mesh: &mut Mesh, from: &Mesh) {
        let surface = Surface::new(from, |_| true);
        change_weights(mesh, |_, point| {
            let spot = surface.nearest(point.at)?;
            Some(surface.weights(from, &spot))
        });
    }

    /// Change by hand which points of `mesh` a bone moves. Returns how many it reached.
    pub fn paint(&self, mesh: &mut Mesh, bone: BoneId, brush: Brush) -> usize {
        if self.bone(bone).is_none() || brush.radius.is_nan() || brush.radius <= 0.0 {
            return 0;
        }
        let much = |at: Vec3| {
            let off = 1.0 - at.distance(brush.at) / brush.radius;
            // Even in the middle, and soft at the rim.
            let off = off.clamp(0.0, 1.0);
            off * off * (3.0 - 2.0 * off) * brush.strength.clamp(0.0, 1.0)
        };
        let reached = mesh.points().filter(|(_, p)| much(p.at) > 0.0).count();
        match brush.paint {
            Paint::Smooth => smooth(mesh, much),
            Paint::More | Paint::Less => change_weights(mesh, |_, point| {
                let much = much(point.at);
                let had = point.weights.share(bone);
                let to = match brush.paint {
                    Paint::Less => had * (1.0 - much),
                    _ => had + (1.0 - had) * much,
                };
                (much > 0.0).then(|| point.weights.with(bone, to))
            }),
        }
        reached
    }
}

fn change_weights(
    mesh: &mut Mesh,
    change: impl Fn(PointId, &crate::mesh::Point) -> Option<Weights>,
) {
    let all = mesh.points();
    let all: Vec<_> = all
        .filter_map(|(id, p)| Some((id, change(id, p)?)))
        .collect();
    for (id, weights) in all {
        mesh.set_weights(id, weights);
    }
}

/// Have each point be more like those beside it, as much as `much` says for its place.
pub(crate) fn smooth(mesh: &mut Mesh, much: impl Fn(Vec3) -> f32) {
    let mut beside: std::collections::HashMap<PointId, Vec<PointId>> = Default::default();
    for (_, face) in mesh.faces() {
        for (at, from) in face.corners.iter().enumerate() {
            let to = face.corners[(at + 1) % face.corners.len()].point;
            for (one, other) in [(from.point, to), (to, from.point)] {
                let beside = beside.entry(one).or_default();
                if !beside.contains(&other) {
                    beside.push(other);
                }
            }
        }
    }
    let before = mesh.clone();
    change_weights(mesh, |id, point| {
        let much = much(point.at);
        let beside = beside.get(&id).filter(|_| much > 0.0)?;
        let share = much / beside.len() as f32;
        let others = beside
            .iter()
            .filter_map(|id| Some((&before.point(*id)?.weights, share)));
        Some(Weights::mix(others.chain([(&point.weights, 1.0 - much)])))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Corner;
    use glam::Vec2;

    /// A tall strip with a hip, a knee and a foot.
    fn leg() -> (Rig, Mesh, [BoneId; 3]) {
        let mut rig = Rig::new();
        let hip = rig.add_bone("Hip", None, Vec3::Y * 2.0).expect("a bone");
        let knee = rig.add_bone("Knee", Some(hip), Vec3::Y).expect("a bone");
        let foot = rig
            .add_bone("Foot", Some(knee), Vec3::ZERO)
            .expect("a bone");
        let mut mesh = Mesh::new();
        let mut before: Option<[PointId; 2]> = None;
        for y in 0..=20 {
            let y = y as f32 * 0.1;
            let row = [-0.1, 0.1].map(|x| mesh.add_point(Vec3::new(x, y, 0.0), Weights::default()));
            if let Some([a, b]) = before {
                let corners = [a, b, row[1], row[0]].map(|p| Corner::new(p, Vec2::ZERO));
                mesh.add_face(corners.into(), 0);
            }
            before = Some(row);
        }
        (rig, mesh, [hip, knee, foot])
    }

    fn share(mesh: &Mesh, y: f32, bone: BoneId) -> f32 {
        let near = |p: &crate::mesh::Point| (p.at.y - y).abs() < 0.01;
        let (_, point) = mesh.points().find(|(_, p)| near(p)).expect("a point there");
        point.weights.share(bone)
    }

    #[test]
    fn bones_move_what_is_near_them() {
        let (rig, mut mesh, [hip, knee, _]) = leg();
        rig.bind(&mut mesh);
        assert!(share(&mesh, 1.7, hip) > 0.9);
        assert!(share(&mesh, 0.5, knee) > 0.9);
        let at_knee = share(&mesh, 1.0, hip);
        assert!(
            (0.3..0.7).contains(&at_knee),
            "both move the knee: {at_knee}"
        );
    }

    #[test]
    fn a_brush_changes_only_what_it_reaches() {
        let (rig, mut mesh, [hip, knee, _]) = leg();
        rig.bind(&mut mesh);
        let before = mesh.clone();
        let brush = Brush {
            paint: Paint::More,
            at: Vec3::Y * 0.5,
            radius: 0.25,
            strength: 1.0,
        };
        assert_eq!(rig.paint(&mut mesh, hip, brush), 10);
        assert!(share(&mesh, 0.5, hip) > 0.6);
        assert_eq!(share(&mesh, 1.5, knee), share(&before, 1.5, knee));
        let less = Brush {
            paint: Paint::Less,
            ..brush
        };
        rig.paint(&mut mesh, hip, less);
        assert!(share(&mesh, 0.5, hip) < 0.4);
        let gone = Brush {
            radius: 0.0,
            ..brush
        };
        assert_eq!(rig.paint(&mut mesh, hip, gone), 0);
    }

    #[test]
    fn who_loses_a_bone_goes_with_the_one_before() {
        let (mut rig, mut mesh, [hip, knee, foot]) = leg();
        rig.bind(&mut mesh);
        assert!(!rig.set_parent(hip, Some(foot)), "that hangs from it");
        assert!(rig.remove_bone(&mut mesh, knee));
        assert_eq!(rig.bone(foot).and_then(Bone::parent), Some(hip));
        assert!(share(&mesh, 0.5, hip) > 0.9);
        assert!(rig.remove_bone(&mut mesh, hip), "the foot is left for it");
        assert!(!rig.remove_bone(&mut mesh, foot), "someone has to move it");
        assert_eq!(share(&mesh, 1.7, foot), 1.0);
    }

    #[test]
    fn clothes_go_along_with_who_wears_them() {
        let (rig, mut body, [hip, knee, _]) = leg();
        rig.bind(&mut body);
        let (_, mut clothes, _) = leg();
        clothes.shift(|_, _| Vec3::Z * 0.02);
        Rig::take_weights(&mut clothes, &body);
        for y in [0.5, 1.0, 1.7] {
            for bone in [hip, knee] {
                assert!((share(&clothes, y, bone) - share(&body, y, bone)).abs() < 1e-4);
            }
        }
    }
}
