//! Animations for a character that come from another file.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Quat, Vec3};

use crate::body::{Body, Skeleton};
use crate::clip::Clip;
use crate::fbx;
use crate::model::{self, Bone, Model, Nodes};
use crate::quantized;
use crate::reach;
use crate::sides;

/// Resting limbs that point this much apart, in radians, are in another pose, as
/// arms that hang are from arms held out. Less is only another build.
const APART: f32 = 0.35;

/// The animations in a `.glb` or `.fbx` file, for a character that isn't in it.
/// [`Edit::Borrow`](crate::Edit::Borrow) gives them to one.
///
/// Bones are the same when they have the same name. When too few do, and both are
/// people, they are the same when they are the same part of one: `upperarm_l`,
/// `LeftArm` and `Bip01 L UpperArm`. There can be more of them or fewer, and they
/// can be longer or shorter, rest in another pose, and face another way.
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
        let file = model::guarded(|| Ok(quantized::to_plain(&file)?.into_owned()))?;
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

    /// Read the file at `path`, and the `.bin` files it names.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        Self::read(sides::open(path.as_ref(), false)?)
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

    /// `None` when too few of the bones are the same.
    pub(crate) fn fit(&self, model: &Model) -> Option<Fit> {
        let named = self.fit_names(model);
        let Some([ours, theirs]) = self.bodies(model) else {
            return named;
        };
        // Names will do when none of a limb is left out or goes with another part.
        let pairs = limbs(&ours, &theirs);
        let named = named.filter(|fit| {
            pairs.iter().all(|(bone, node)| {
                let same = fit.bones[*bone].from.map(|from| from.node);
                let other = |same| pairs.iter().any(|(_, node)| *node == same);
                same.is_some_and(|same| same == *node || !other(same))
            })
        });
        named.or_else(|| self.fit_parts(model, &ours, &theirs))
    }

    /// The nodes that an animation moves.
    fn moved(&self) -> HashSet<usize> {
        let moves = self.clips.iter().flat_map(|c| &c.moves);
        moves.map(|m| m.node).collect()
    }

    /// The parts of a model and of who the animations are for, if both are people.
    fn bodies(&self, model: &Model) -> Option<[Body; 2]> {
        let ours = model.body()?;
        let nodes = &self.nodes;
        let names = nodes.names.iter().map(|n| n.as_deref().unwrap_or_default());
        let moved = self.moved();
        let theirs = Body::find(&Skeleton {
            names: names.collect(),
            parents: nodes.parents.clone(),
            joints: nodes.global.iter().map(|at| at.w_axis.truncate()).collect(),
            moved: (0..nodes.names.len()).map(|n| moved.contains(&n)).collect(),
        })?;
        Some([ours, theirs])
    }

    /// By the names of the bones.
    fn fit_names(&self, model: &Model) -> Option<Fit> {
        let bones = &model.bones;
        let nodes = &self.nodes;
        let moved = self.moved();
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
        let lead_node = same[lead]?;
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
        let fitted = same.into_iter().zip(turns).enumerate();
        let fitted = fitted.map(|(bone, (node, rest))| Fitted {
            from: node.map(Source::one),
            rest,
            on: bones[bone].parent,
        });
        Some(Fit {
            bones: fitted.collect(),
            order: (0..bones.len()).collect(),
            lead,
            pivot: bones[lead].joint,
            nodes: vec![lead_node],
            rest,
            facing,
            grow,
        })
    }

    /// By what part of a person each bone is.
    fn fit_parts(&self, model: &Model, ours: &Body, theirs: &Body) -> Option<Fit> {
        let bones = &model.bones;
        let nodes = &self.nodes;
        let at = |bone: usize| bones[bone].joint;
        let from = |node: usize| nodes.global[node].w_axis.truncate();
        let middle = |[a, b]: [Vec3; 2]| (a + b) * 0.5;
        let sides = || ours.sides.iter().zip(&theirs.sides);

        // Which way each of them faces, to a quarter turn.
        let across = |body: &Body, at: &dyn Fn(usize) -> Vec3| {
            let [left, right] = &body.sides;
            at(left.leg[0]) + at(left.arm[0]) - at(right.leg[0]) - at(right.arm[0])
        };
        let (to, was) = (across(ours, &at), across(theirs, &from));
        let turn = f32::atan2(was.z * to.x - was.x * to.z, was.x * to.x + was.z * to.z);
        let quarter = std::f32::consts::FRAC_PI_2;
        let facing = Quat::from_rotation_y((turn / quarter).round() * quarter);

        let mut fitted: Vec<Fitted> = bones
            .iter()
            .map(|bone| Fitted {
                from: None,
                rest: Quat::IDENTITY,
                on: bone.parent,
            })
            .collect();
        let mut pairs = limbs(ours, theirs);
        pairs.extend(ours.head.zip(theirs.head));
        for (ours, theirs) in sides() {
            pairs.extend(ours.collar.zip(theirs.collar));
            pairs.extend(ours.toes.zip(theirs.toes));
            for (ours, theirs) in ours.fingers.iter().zip(&theirs.fingers) {
                pairs.extend(ours.iter().copied().zip(theirs.iter().copied()));
            }
        }
        for (bone, node) in pairs {
            fitted[bone].from = Some(Source::one(node));
        }
        // Another number of bones shares out the same bend.
        let mut stops = vec![theirs.hips];
        stops.extend(&theirs.spine);
        spread(&mut fitted, &ours.spine, &stops, 0);
        stops = vec![theirs.chest()];
        stops.extend(&theirs.neck);
        // Without a neck it is between the chest and the head.
        let open = usize::from(theirs.neck.is_empty());
        stops.extend(theirs.head.filter(|_| open == 1));
        spread(&mut fitted, &ours.neck, &stops, open);

        // Limbs point where theirs do, however each of them rests.
        let ways = |ours: [usize; 2], theirs: [usize; 2]| {
            let way = (at(ours[1]) - at(ours[0])).try_normalize()?;
            let to = (from(theirs[1]) - from(theirs[0])).try_normalize()?;
            Some((way, facing * to))
        };
        let point = |on: Quat, ways: Option<(Vec3, Vec3)>| {
            ways.map_or(on, |(way, to)| (reach::arc(on * way, to) * on).normalize())
        };
        let parents: Vec<Option<usize>> = bones.iter().map(|bone| bone.parent).collect();
        for (ours, theirs) in sides() {
            let upper = point(Quat::IDENTITY, ways(ours.arm, theirs.arm));
            // Some have no hand, but what it is made of.
            let ends = |on: usize,
                        hand: Option<usize>,
                        parents: &[Option<usize>],
                        at: &dyn Fn(usize) -> Vec3| {
                let parts = (0..parents.len()).filter(|part| parents[*part] == Some(on));
                let sum: Vec3 = parts
                    .map(|part| (at(part) - at(on)).normalize_or_zero())
                    .sum();
                let hand = hand.map(|hand| at(hand) - at(on));
                hand.unwrap_or(sum).try_normalize()
            };
            let ends = ends(ours.arm[1], ours.hand, &parents, &at).zip(ends(
                theirs.arm[1],
                theirs.hand,
                &nodes.parents,
                &from,
            ));
            let lower = point(upper, ends.map(|(way, to)| (way, facing * to)));
            fitted[ours.arm[0]].rest = upper;
            fitted[ours.arm[1]].rest = lower;
            if let Some((hand, node)) = ours.hand.zip(theirs.hand) {
                let mut turn = lower;
                // Where the fingers start says how a hand is held, but thumbs differ.
                let fingers = ours.fingers.iter().zip(&theirs.fingers).skip(1);
                let starts = fingers.filter_map(|(o, t)| {
                    Some((
                        at(*o.first()?) - at(hand),
                        facing * (from(*t.first()?) - from(node)),
                    ))
                });
                let starts: Vec<(Vec3, Vec3)> = starts.collect();
                let sum = starts.iter().fold((Vec3::ZERO, Vec3::ZERO), |sum, start| {
                    (sum.0 + start.0, sum.1 + start.1)
                });
                let both = |(a, b): (Vec3, Vec3)| Some((a.try_normalize()?, b.try_normalize()?));
                if let Some(ahead) = both(sum) {
                    turn = point(turn, Some(ahead));
                    let ends = starts.first().zip(starts.last());
                    let wide = ends.map(|(a, b)| (turn * (a.0 - b.0), a.1 - b.1));
                    let flat = |v: Vec3| v.reject_from_normalized(ahead.1);
                    if let Some((was, to)) = wide.and_then(|(a, b)| both((flat(a), flat(b)))) {
                        turn = (reach::arc(was, to) * turn).normalize();
                    }
                }
                fitted[hand].rest = turn;
                for (ours, theirs) in ours.fingers.iter().zip(&theirs.fingers) {
                    let mut on = turn;
                    for (i, (bone, node)) in ours.iter().zip(theirs).enumerate() {
                        let next = ours.get(i + 1).zip(theirs.get(i + 1));
                        on = point(on, next.and_then(|(o, t)| ways([*bone, *o], [*node, *t])));
                        fitted[*bone].rest = on;
                    }
                }
            }
            let part = |a: usize, b: usize| {
                ways([ours.leg[a], ours.leg[b]], [theirs.leg[a], theirs.leg[b]])
            };
            let upper = point(Quat::IDENTITY, part(0, 1));
            fitted[ours.leg[0]].rest = upper;
            fitted[ours.leg[1]].rest = point(upper, part(1, 2));
            // All feet rest on the floor, whatever the legs do and however high the
            // ankles are. They can point another way there.
            if let Some((toes, node)) = ours.toes.zip(theirs.toes) {
                let ways = ways([ours.leg[2], toes], [theirs.leg[2], node]);
                let flat = ways.and_then(|(way, to)| {
                    let flat = |v: Vec3| v.with_y(0.0).try_normalize();
                    Some((flat(way)?, flat(to)?))
                });
                let turn = point(Quat::IDENTITY, flat);
                fitted[ours.leg[2]].rest = turn;
                fitted[toes].rest = turn;
            }
        }

        // How high the legs are above the feet, when theirs are held as ours are.
        let (mut our_high, mut their_high) = (0.0, 0.0);
        for (ours, theirs) in sides() {
            for part in [0, 1] {
                let way = at(ours.leg[part]) - at(ours.leg[part + 1]);
                let long = from(theirs.leg[part]).distance(from(theirs.leg[part + 1]));
                our_high += way.y * 0.5;
                their_high += way.normalize_or_zero().y * long * 0.5;
            }
        }
        let grow = our_high / their_high;
        if !grow.is_finite() || grow <= 0.0 {
            return None;
        }
        // Recorded skeletons can rest hanging from the middle of the scene, and
        // then stand on its floor. The first pose tells.
        let feet = theirs.sides.each_ref().map(|side| side.leg[2]);
        let ankle = middle(ours.sides.each_ref().map(|side| at(side.leg[2]))).y / grow;
        let mut foot = middle(feet.map(from)).y;
        if let Some(clip) = self.clips.first() {
            let globals = nodes.globals(clip, 0.0);
            let [a, b] = feet.map(|node| globals[node].w_axis.y);
            let start = a.min(b);
            if (start - ankle).abs() < (start - foot).abs() * 0.5 {
                foot = ankle;
            }
        }
        let legs = theirs.sides.each_ref().map(|side| side.leg[0]);
        let rest = middle(legs.map(from)).with_y(foot + their_high);

        let order = attach(model, ours, &mut fitted)?;
        Some(Fit {
            bones: fitted,
            order,
            lead: ours.hips,
            pivot: middle(ours.sides.each_ref().map(|side| at(side.leg[0]))),
            nodes: legs.to_vec(),
            rest,
            facing,
            grow,
        })
    }

    /// How each bone of `model` has moved, from where it is before it is posed,
    /// `seconds` into a clip. They keep their lengths.
    pub(crate) fn motion(&self, fit: &Fit, model: &Model, clip: &Clip, seconds: f32) -> Vec<Mat4> {
        let globals = self.nodes.globals(clip, seconds);
        let mut places = vec![(Vec3::ZERO, Quat::IDENTITY); model.bones.len()];
        for bone in fit.order.iter().copied() {
            let Fitted { from, rest, on } = fit.bones[bone];
            let Bone { joint, .. } = model.bones[bone];
            let (mut at, on) = on.map_or((joint, Quat::IDENTITY), |on| {
                let (at, turn) = places[on];
                (at + turn * (joint - model.bones[on].joint), turn)
            });
            let turned = |node: usize| {
                let (_, now, _) = globals[node].to_scale_rotation_translation();
                let (_, was, _) = self.nodes.global[node].to_scale_rotation_translation();
                fit.facing * now * was.inverse()
            };
            let turn = from.and_then(|from| {
                let mut turn = turned(from.node);
                if let Some((next, share)) = from.next {
                    turn = turn.slerp(turned(next), share);
                }
                let turned = turn * fit.facing.inverse() * rest;
                turned.is_finite().then(|| turned.normalize())
            });
            let turn = turn.unwrap_or(on);
            if bone == fit.lead {
                let all = fit
                    .nodes
                    .iter()
                    .map(|node| globals[*node].w_axis.truncate());
                let to = all.sum::<Vec3>() / fit.nodes.len() as f32;
                let out = fit.pivot - joint;
                at += fit.facing * (to - fit.rest) * fit.grow + (out - turn * out);
            }
            places[bone] = (at, turn);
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
    /// One for each of the model.
    bones: Vec<Fitted>,
    /// Each comes after the one it is on.
    order: Vec<usize>,
    /// The bone that takes the others along.
    lead: usize,
    /// What of the model goes where the middle of `nodes` does.
    pivot: Vec3,
    nodes: Vec<usize>,
    /// Where that is in the file when it stands.
    rest: Vec3,
    facing: Quat,
    grow: f32,
}

impl Fit {
    /// The hips of a person, unless they are the first bone. Only known when they
    /// weren't told by their name.
    pub(crate) fn hips(&self) -> Option<usize> {
        (self.nodes.len() == 2 && self.lead > 0).then_some(self.lead)
    }
}

#[derive(Clone, Copy)]
struct Fitted {
    /// What it turns as. Without one it stays as it is on the next.
    from: Option<Source>,
    /// The turn from how it rests to how that one does.
    rest: Quat,
    /// The bone that carries it.
    on: Option<usize>,
}

/// A bone in the file, or some way from it to another.
#[derive(Clone, Copy)]
struct Source {
    node: usize,
    next: Option<(usize, f32)>,
}

impl Source {
    fn one(node: usize) -> Self {
        Self { node, next: None }
    }
}

/// The bones that two people need to have in common, and the hands.
fn limbs(ours: &Body, theirs: &Body) -> Vec<(usize, usize)> {
    let mut all = vec![(ours.hips, theirs.hips)];
    for (ours, theirs) in ours.sides.iter().zip(&theirs.sides) {
        all.extend(ours.arm.into_iter().zip(theirs.arm));
        all.extend(ours.hand.zip(theirs.hand));
        all.extend(ours.leg.into_iter().zip(theirs.leg));
    }
    all
}

/// Share out the turns of `stops`, the first of which is before `chain`, evenly.
/// The last ones are the same, unless `open` are left after it.
fn spread(fitted: &mut [Fitted], chain: &[usize], stops: &[usize], open: usize) {
    for (i, bone) in chain.iter().enumerate() {
        let (parts, whole) = ((i + 1) * (stops.len() - 1), chain.len() + open);
        let share = (parts % whole) as f32 / whole as f32;
        fitted[*bone].from = Some(Source {
            node: stops[parts / whole],
            next: (share > 0.0).then(|| (stops[parts / whole + 1], share)),
        });
    }
}

/// Have every part carried by the one it belongs on, and bones that aren't parts by
/// those they are nearest to. In some files they lie side by side, and what poses
/// them is left out. Gives the order to go in.
fn attach(model: &Model, body: &Body, fitted: &mut [Fitted]) -> Option<Vec<usize>> {
    let bones = &model.bones;
    let up = |bone: usize| std::iter::successors(bones[bone].parent, |on| bones[*on].parent);
    let parts = body.parts();
    for (bone, on) in &parts {
        if on.is_some_and(|on| !up(*bone).any(|up| up == on)) {
            fitted[*bone].on = *on;
        }
    }
    // What the hips are on stays behind, but not what is seen of it.
    fitted[body.hips].on = None;
    let above: Vec<usize> = up(body.hips).collect();
    for bone in &above {
        if bones[*bone].reach.is_some() {
            fitted[*bone].on = Some(body.hips);
        }
    }
    let is_part = |bone: usize| parts.iter().any(|(part, _)| *part == bone);
    // How far a point is from a part, up to the next.
    let far = |at: Vec3, (part, on): &(usize, Option<usize>)| {
        let end = bones[*part].joint;
        let start = on.map_or(end, |on| bones[on].joint);
        let long = (end - start).length_squared();
        let along = (at - start).dot(end - start) / long.max(f32::MIN_POSITIVE);
        // Nearer to the end than anything is the next part.
        (
            at.distance(start + (end - start) * along.clamp(0.0, 1.0)),
            if along > 0.95 {
                *part
            } else {
                on.unwrap_or(*part)
            },
        )
    };
    let mut carried = vec![false; bones.len()];
    for (bone, part) in &body.helpers {
        if bones[*bone].reach.is_some() && !up(*part).any(|up| up == *bone) {
            fitted[*bone].on = Some(*part);
            carried[*bone] = true;
        }
    }
    for bone in 0..bones.len() {
        let on_one = bones[bone].parent.is_some_and(|on| carried[on]);
        carried[bone] |= on_one || is_part(bone);
        // One that moves nothing isn't seen.
        if carried[bone] || above.contains(&bone) || bones[bone].reach.is_none() {
            continue;
        }
        let near = parts.iter().map(|part| far(bones[bone].joint, part));
        let near = near.min_by(|a, b| a.0.total_cmp(&b.0));
        fitted[bone].on = near.map(|(_, part)| part);
        carried[bone] = true;
    }

    let mut order: Vec<usize> = Vec::new();
    let mut done = vec![false; bones.len()];
    while order.len() < bones.len() {
        let before = order.len();
        for bone in 0..bones.len() {
            if !done[bone] && fitted[bone].on.is_none_or(|on| done[on]) {
                done[bone] = true;
                order.push(bone);
            }
        }
        // They go around in a circle.
        if order.len() == before {
            return None;
        }
    }
    Some(order)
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

#[cfg(test)]
mod tests;
