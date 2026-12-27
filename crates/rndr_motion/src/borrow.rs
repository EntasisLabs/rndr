//! Animations for a character that come from another file.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Quat, Vec3};

use crate::clip::Clip;
use crate::fbx;
use crate::model::{self, Bone, Model, Nodes};
use crate::reach;

/// Resting limbs that point this much apart, in radians, are in another pose, as
/// arms that hang are from arms held out. Less is only another build.
const APART: f32 = 0.35;

/// The animations in a `.glb` or `.fbx` file, for a character that isn't in it.
/// [`Edit::Borrow`](crate::Edit::Borrow) gives them to one.
///
/// Bones are the same when they have the same name. They can be longer or
/// shorter, rest in another pose, and face another way.
pub struct Motions {
    file: Vec<u8>,
    clips: Vec<Clip>,
    nodes: Nodes,
}

impl std::fmt::Debug for Motions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Motions({} clips)", self.clips.len())
    }
}

impl PartialEq for Motions {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.file == other.file
    }
}

impl Motions {
    /// Read the contents of a file, whatever else is in it.
    pub fn read(file: Vec<u8>) -> Result<Self, String> {
        let file = model::guarded(|| Ok(fbx::to_glb(&file, false)?.into_owned()))?;
        let (clips, nodes) = model::guarded(|| {
            let (gltf, buffers) = model::open(&file)?;
            let clips = gltf.animations();
            let clips: Vec<Clip> = clips.filter_map(|c| Clip::read(&c, &buffers)).collect();
            Ok((clips, Nodes::new(&gltf)?))
        })?;
        if clips.is_empty() {
            return Err("there is no animation in it".into());
        }
        Ok(Self { file, clips, nodes })
    }

    /// What [`Self::read`] read. It is a `.glb` file when that was an `.fbx` file.
    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// The animations, in the order of the file. One where nothing moves is left
    /// out.
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    /// `None` when too few of the bones have the same names.
    pub(crate) fn fit(&self, model: &Model) -> Option<Fit> {
        let bones = &model.bones;
        let nodes = &self.nodes;
        let moved: HashSet<usize> = self
            .clips
            .iter()
            .flat_map(|c| &c.moves)
            .map(|m| m.node)
            .collect();
        let mut named: HashMap<String, usize> = HashMap::new();
        for (node, name) in nodes.names.iter().enumerate() {
            let name = name.as_deref().map(plain).filter(|name| !name.is_empty());
            // A mesh can have the name of a bone.
            if let Some(name) = name {
                let first = named.entry(name).or_insert(node);
                if moved.contains(&node) && !moved.contains(first) {
                    *first = node;
                }
            }
        }
        let same: Vec<Option<usize>> = bones
            .iter()
            .map(|bone| named.get(&plain(&bone.name)).copied())
            .collect();
        let count = same.iter().flatten().count();
        if count < 2 || count * 3 < bones.len().min(moved.len()) {
            return None;
        }
        let lead = same.iter().position(Option::is_some)?;
        let from = |bone: usize| same[bone].map(|node| nodes.global[node].w_axis.truncate());
        let pairs: Vec<(Vec3, Vec3)> = (0..bones.len())
            .filter_map(|bone| Some((from(bone)?, bones[bone].joint)))
            .collect();
        let (theirs, ours) = pairs[0];

        // Which way each of them faces, to a quarter turn.
        let (mut along, mut across) = (0.0, 0.0);
        for (from, to) in &pairs {
            let (from, to) = (*from - theirs, *to - ours);
            along += from.x * to.x + from.z * to.z;
            across += from.z * to.x - from.x * to.z;
        }
        let quarter = std::f32::consts::FRAC_PI_2;
        let facing = (f32::atan2(across, along) / quarter).round() * quarter;
        let facing = Quat::from_rotation_y(facing);

        // Longer legs go further. What has no legs goes by its size.
        let measure = |points: &dyn Fn(&(Vec3, Vec3)) -> Vec3| {
            let lead = points(&pairs[0]);
            let all = || pairs.iter().map(points);
            let long = all().map(|p| p.distance(lead)).fold(0.0, f32::max);
            let high = lead.y - all().map(|p| p.y).fold(f32::INFINITY, f32::min);
            (long, high)
        };
        let (their_long, their_high) = measure(&|p| p.0);
        let (our_long, our_high) = measure(&|p| p.1);
        let stand = their_high > their_long * 0.2 && our_high > our_long * 0.2;
        let grow = if stand {
            our_high / their_high
        } else {
            our_long / their_long
        };
        if !grow.is_finite() || grow <= 0.0 {
            return None;
        }

        // Recorded skeletons can rest hanging from the middle of the scene, and
        // then stand on its floor. The first pose tells.
        let mut rest = theirs;
        if let Some((node, clip)) = same[lead].zip(self.clips.first()) {
            let start = nodes.globals(clip, 0.0)[node].w_axis.y;
            let low = ours.y - our_high;
            let standing = their_high + low / grow;
            if stand && (start - standing).abs() < (start - rest.y).abs() * 0.5 {
                rest.y = standing;
            }
        }

        // Turn the limbs that rest in another pose to where theirs do.
        let above = |bone: usize| {
            let mut up = std::iter::successors(bones[bone].parent, |on| bones[*on].parent);
            up.find(|on| same[*on].is_some())
        };
        let mut next: Vec<Vec<usize>> = vec![Vec::new(); bones.len()];
        for bone in (0..bones.len()).filter(|bone| same[*bone].is_some()) {
            if let Some(on) = above(bone) {
                next[on].push(bone);
            }
        }
        let mut turns: Vec<Quat> = Vec::new();
        for bone in 0..bones.len() {
            let on = bones[bone].parent.map_or(Quat::IDENTITY, |on| turns[on]);
            // With several parts there is no one way it points.
            let points = || {
                let [end] = next[bone][..] else { return None };
                let theirs = (facing * (from(end)? - from(bone)?)).try_normalize()?;
                let ours = on * (bones[end].joint - bones[bone].joint).try_normalize()?;
                let apart = ours.angle_between(theirs) > APART;
                apart.then(|| (reach::arc(ours, theirs) * on).normalize())
            };
            turns.push(points().unwrap_or(on));
        }
        Some(Fit {
            bones: same.into_iter().zip(turns).collect(),
            lead,
            rest,
            facing,
            grow,
        })
    }

    /// How each bone of `model` has moved, from where it is before it is posed,
    /// `seconds` into a clip. They keep their lengths.
    pub(crate) fn motion(&self, fit: &Fit, model: &Model, clip: &Clip, seconds: f32) -> Vec<Mat4> {
        let globals = self.nodes.globals(clip, seconds);
        let mut places: Vec<(Vec3, Quat)> = Vec::new();
        for (bone, (node, rest)) in fit.bones.iter().enumerate() {
            let Bone { joint, parent, .. } = model.bones[bone];
            let (mut at, on) = parent.map_or((joint, Quat::IDENTITY), |on| {
                let (at, turn) = places[on];
                (at + turn * (joint - model.bones[on].joint), turn)
            });
            let turn = node.and_then(|node| {
                let (_, now, to) = globals[node].to_scale_rotation_translation();
                let (_, was, _) = self.nodes.global[node].to_scale_rotation_translation();
                if bone == fit.lead {
                    at += fit.facing * (to - fit.rest) * fit.grow;
                }
                let turned = fit.facing * now * was.inverse() * fit.facing.inverse() * *rest;
                turned.is_finite().then(|| turned.normalize())
            });
            places.push((at, turn.unwrap_or(on)));
        }
        let bones = places.iter().zip(&model.bones);
        let moved = bones.map(|((at, turn), bone)| {
            Mat4::from_rotation_translation(*turn, *at) * Mat4::from_translation(-bone.joint)
        });
        moved.collect()
    }
}

/// How [`Motions`] go on a model.
pub(crate) struct Fit {
    /// For each bone, the same one in the file, and the turn from how it rests
    /// to how that one does.
    bones: Vec<(Option<usize>, Quat)>,
    /// The bone that takes the others along.
    lead: usize,
    /// Where that is in the file when it stands.
    rest: Vec3,
    facing: Quat,
    grow: f32,
}

/// What is left of a name that programs write in their own ways: `mixamorig:LeftArm`,
/// `mixamorig1_LeftArm` and `Left Arm`.
fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    let name: String = letters.flat_map(char::to_lowercase).collect();
    match name.strip_prefix("mixamorig") {
        Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()).into(),
        None => name,
    }
}
