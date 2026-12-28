//! People whose skeletons are named and built the way different programs do, who
//! borrow from each other.

use std::sync::Arc;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};

use super::*;
use crate::{Document, Edit, EditError, ObjectId, Project};

/// How a program names and builds a skeleton. `@` in a name is the side.
#[derive(Clone)]
struct Style {
    sides: [&'static str; 2],
    /// A bone on the floor that carries the rest.
    root: Option<&'static str>,
    hips: &'static str,
    spine: &'static [&'static str],
    neck: &'static [&'static str],
    head: &'static str,
    collar: Option<&'static str>,
    arm: [&'static str; 3],
    /// The index, middle and little finger and the thumb, with `#` for the part.
    fingers: &'static [&'static str],
    leg: [&'static str; 3],
    toes: Option<&'static str>,
    /// Others, and what each is on.
    helpers: &'static [(&'static str, &'static str)],
    /// Whether every bone lies on the first.
    flat: bool,
    /// How far the arms hang, and how far the legs are apart, in radians.
    hang: f32,
    apart: f32,
    /// How tall it is in the file, and which way it faces there.
    tall: f32,
    faces: f32,
    /// The share of a leg above the knee.
    thigh: f32,
}

const MIXAMO: Style = Style {
    sides: ["Left", "Right"],
    root: None,
    hips: "mixamorig:Hips",
    spine: &["mixamorig:Spine", "mixamorig:Spine1", "mixamorig:Spine2"],
    neck: &["mixamorig:Neck"],
    head: "mixamorig:Head",
    collar: Some("mixamorig:@Shoulder"),
    arm: ["mixamorig:@Arm", "mixamorig:@ForeArm", "mixamorig:@Hand"],
    fingers: &[
        "mixamorig:@HandIndex#",
        "mixamorig:@HandMiddle#",
        "mixamorig:@HandPinky#",
        "mixamorig:@HandThumb#",
    ],
    leg: ["mixamorig:@UpLeg", "mixamorig:@Leg", "mixamorig:@Foot"],
    toes: Some("mixamorig:@ToeBase"),
    helpers: &[
        ("mixamorig:HeadTop_End", "mixamorig:Head"),
        ("mixamorig:@Toe_End", "mixamorig:@ToeBase"),
    ],
    flat: false,
    hang: 0.0,
    apart: 0.0,
    tall: 1.8,
    faces: 0.0,
    thigh: 0.5,
};

const BLENDER: Style = Style {
    sides: ["L", "R"],
    hips: "Hips",
    spine: &["Spine", "Chest"],
    neck: &["Neck"],
    head: "Head",
    collar: None,
    arm: ["UpperArm.@", "LowerArm.@", "Hand.@"],
    fingers: &[],
    leg: ["UpperLeg.@", "LowerLeg.@", "Foot.@"],
    toes: None,
    helpers: &[],
    hang: 0.5,
    apart: 0.1,
    tall: 1.2,
    ..MIXAMO
};

/// Only the bones that bend the skin, which don't carry each other then.
const RIGIFY: Style = Style {
    sides: ["L", "R"],
    root: Some("root"),
    hips: "DEF-spine",
    spine: &["DEF-spine.001", "DEF-spine.002", "DEF-spine.003"],
    neck: &["DEF-spine.004", "DEF-spine.005"],
    head: "DEF-spine.006",
    collar: Some("DEF-shoulder.@"),
    arm: ["DEF-upper_arm.@", "DEF-forearm.@", "DEF-hand.@"],
    fingers: &[
        "DEF-f_index.0#.@",
        "DEF-f_middle.0#.@",
        "DEF-f_pinky.0#.@",
        "DEF-thumb.0#.@",
    ],
    leg: ["DEF-thigh.@", "DEF-shin.@", "DEF-foot.@"],
    toes: Some("DEF-toe.@"),
    helpers: &[
        ("DEF-upper_arm.@.001", "DEF-upper_arm.@"),
        ("DEF-forearm.@.001", "DEF-forearm.@"),
        ("DEF-thigh.@.001", "DEF-thigh.@"),
        ("DEF-shin.@.001", "DEF-shin.@"),
        ("DEF-pelvis.@", "DEF-spine"),
        ("ORG-thigh.@", "DEF-spine"),
        ("MCH-thigh_ik.@", "DEF-spine"),
        ("upper_arm_fk.@", "DEF-spine.003"),
        ("hips", "DEF-spine.001"),
    ],
    flat: true,
    hang: 0.7,
    apart: 0.05,
    ..MIXAMO
};

const UNREAL: Style = Style {
    sides: ["l", "r"],
    root: Some("root"),
    hips: "pelvis",
    spine: &["spine_01", "spine_02", "spine_03", "spine_04", "spine_05"],
    neck: &["neck_01", "neck_02"],
    head: "head",
    collar: Some("clavicle_@"),
    arm: ["upperarm_@", "lowerarm_@", "hand_@"],
    fingers: &["index_0#_@", "middle_0#_@", "pinky_0#_@", "thumb_0#_@"],
    leg: ["thigh_@", "calf_@", "foot_@"],
    toes: Some("ball_@"),
    helpers: &[
        ("upperarm_twist_01_@", "upperarm_@"),
        ("lowerarm_twist_01_@", "lowerarm_@"),
        ("thigh_twist_01_@", "thigh_@"),
        ("calf_twist_01_@", "calf_@"),
        ("ik_foot_root", "root"),
        ("ik_foot_@", "ik_foot_root"),
        ("ik_hand_root", "root"),
        ("ik_hand_gun", "ik_hand_root"),
        ("ik_hand_@", "ik_hand_gun"),
    ],
    hang: 0.85,
    apart: 0.08,
    tall: 180.0,
    faces: 1.0,
    thigh: 0.52,
    ..MIXAMO
};

const VRM: Style = Style {
    sides: ["L", "R"],
    root: Some("Root"),
    hips: "J_Bip_C_Hips",
    spine: &["J_Bip_C_Spine", "J_Bip_C_Chest", "J_Bip_C_UpperChest"],
    neck: &["J_Bip_C_Neck"],
    head: "J_Bip_C_Head",
    collar: Some("J_Bip_@_Shoulder"),
    arm: ["J_Bip_@_UpperArm", "J_Bip_@_LowerArm", "J_Bip_@_Hand"],
    fingers: &[
        "J_Bip_@_Index#",
        "J_Bip_@_Middle#",
        "J_Bip_@_Little#",
        "J_Bip_@_Thumb#",
    ],
    leg: ["J_Bip_@_UpperLeg", "J_Bip_@_LowerLeg", "J_Bip_@_Foot"],
    toes: Some("J_Bip_@_ToeBase"),
    helpers: &[
        ("J_Roll_@_UpperArm", "J_Bip_@_UpperArm"),
        ("J_Aim_@_UpperLeg", "J_Bip_C_Hips"),
        ("J_Sec_@_UpperLeg", "J_Bip_@_UpperLeg"),
        ("J_Adj_@_FaceEye", "J_Bip_C_Head"),
    ],
    tall: 1.5,
    faces: 2.0,
    ..MIXAMO
};

/// As recordings are, with other words for the same places.
const RECORDED: Style = Style {
    hips: "Hips",
    spine: &["Chest"],
    neck: &["Neck"],
    head: "Head",
    collar: Some("@Collar"),
    arm: ["@Shoulder", "@Elbow", "@Wrist"],
    fingers: &[],
    leg: ["@Hip", "@Knee", "@Ankle"],
    toes: Some("@Toe"),
    helpers: &[("EndSite_Head", "Head")],
    apart: 0.3,
    tall: 30.0,
    thigh: 0.47,
    ..MIXAMO
};

const BIPED: Style = Style {
    sides: ["L", "R"],
    root: Some("Bip01"),
    hips: "Bip01 Pelvis",
    spine: &["Bip01 Spine", "Bip01 Spine1"],
    neck: &["Bip01 Neck"],
    head: "Bip01 Head",
    collar: Some("Bip01 @ Clavicle"),
    arm: ["Bip01 @ UpperArm", "Bip01 @ Forearm", "Bip01 @ Hand"],
    fingers: &[
        "Bip01 @ Finger1#",
        "Bip01 @ Finger2#",
        "Bip01 @ Finger4#",
        "Bip01 @ Finger0#",
    ],
    leg: ["Bip01 @ Thigh", "Bip01 @ Calf", "Bip01 @ Foot"],
    toes: Some("Bip01 @ Toe0"),
    helpers: &[("Bip01 @ ForeTwist", "Bip01 @ Forearm")],
    hang: 1.2,
    ..MIXAMO
};

const STYLES: [(&str, &Style); 7] = [
    ("mixamo", &MIXAMO),
    ("blender", &BLENDER),
    ("rigify", &RIGIFY),
    ("unreal", &UNREAL),
    ("vrm", &VRM),
    ("recorded", &RECORDED),
    ("biped", &BIPED),
];

/// What a bone is, whatever its name. Both are 0 for the left one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Root,
    Hips,
    Spine(usize),
    Neck(usize),
    Head,
    Collar(usize),
    Arm(usize, usize),
    Finger(usize, usize, usize),
    Leg(usize, usize),
    Toes(usize),
    Helper,
}

struct Rig {
    names: Vec<String>,
    parts: Vec<Part>,
    /// What each really goes with.
    on: Vec<Option<usize>>,
    /// What it is attached to in the file.
    parents: Vec<Option<usize>>,
    /// In metres, facing +Z.
    joints: Vec<Vec3>,
    /// From there to the file.
    scene: Mat4,
}

impl Rig {
    fn new(style: &Style) -> Self {
        let mut rig = Self {
            names: Vec::new(),
            parts: Vec::new(),
            on: Vec::new(),
            parents: Vec::new(),
            joints: Vec::new(),
            scene: Mat4::from_scale_rotation_translation(
                Vec3::splat(style.tall / 1.8),
                Quat::from_rotation_y(style.faces * std::f32::consts::FRAC_PI_2),
                Vec3::ZERO,
            ),
        };
        let root = style
            .root
            .map(|name| rig.add(name, Part::Root, None, Vec3::ZERO));
        let hips = rig.add(style.hips, Part::Hips, root, Vec3::new(0.0, 1.0, 0.0));
        let mut on = hips;
        for (i, name) in style.spine.iter().enumerate() {
            let up = 0.08 + 0.32 * i as f32 / style.spine.len() as f32;
            on = rig.add(
                name,
                Part::Spine(i),
                Some(on),
                Vec3::new(0.0, 1.0 + up, 0.0),
            );
        }
        let chest = on;
        for (i, name) in style.neck.iter().enumerate() {
            let up = 1.5 + 0.1 * i as f32 / style.neck.len() as f32;
            on = rig.add(name, Part::Neck(i), Some(on), Vec3::new(0.0, up, 0.0));
        }
        rig.add(style.head, Part::Head, Some(on), Vec3::new(0.0, 1.6, 0.0));
        for (side, word) in style.sides.iter().enumerate() {
            let out = if side == 0 { 1.0 } else { -1.0 };
            let place = |x: f32, y: f32, z: f32| Vec3::new(x * out, y, z);
            let name = |name: &str| name.replace('@', word);
            let shoulder = place(0.18, 1.45, 0.0);
            // The arms hang and the legs go out by turning in the middle.
            let arm = |x: f32, y: f32, z: f32| {
                shoulder + Quat::from_rotation_z(-style.hang * out) * place(x, y, z)
            };
            let hip = place(0.09, 0.95, 0.0);
            let leg = |down: f32| {
                hip + Quat::from_rotation_z(style.apart * out) * Vec3::new(0.0, -0.87 * down, 0.0)
            };
            let mut on = chest;
            if let Some(collar) = style.collar {
                let at = place(0.04, 1.44, 0.0);
                on = rig.add(&name(collar), Part::Collar(side), Some(on), at);
            }
            for (i, bone) in style.arm.iter().enumerate() {
                let at = arm([0.0, 0.28, 0.54][i], 0.0, 0.0);
                on = rig.add(&name(bone), Part::Arm(side, i), Some(on), at);
            }
            let hand = on;
            for (finger, bone) in style.fingers.iter().enumerate() {
                let across = [0.03, 0.01, -0.03, 0.04][finger];
                let start = if finger == 3 { 0.03 } else { 0.09 };
                let mut on = hand;
                for i in 0..3 {
                    let bone = name(bone).replace('#', &(i + 1).to_string());
                    let at = arm(0.54 + start + 0.03 * i as f32, 0.0, across);
                    on = rig.add(&bone, Part::Finger(side, finger, i), Some(on), at);
                }
            }
            let mut on = hips;
            for (i, bone) in style.leg.iter().enumerate() {
                let at = leg([0.0, style.thigh, 1.0][i]);
                on = rig.add(&name(bone), Part::Leg(side, i), Some(on), at);
            }
            if let Some(toes) = style.toes {
                let at = (leg(1.0) + Vec3::Z * 0.14).with_y(0.02);
                rig.add(&name(toes), Part::Toes(side), Some(on), at);
            }
        }
        for (name, on) in style.helpers {
            let sides = if name.contains('@') { 2 } else { 1 };
            for word in style.sides.iter().take(sides) {
                let on = on.replace('@', word);
                let on = rig.names.iter().position(|name| *name == on).unwrap();
                // Half way along the bone.
                let next = rig.on.iter().position(|next| *next == Some(on));
                let end = next.map_or(rig.joints[on] + Vec3::Y * 0.1, |next| rig.joints[next]);
                let at = rig.joints[on].lerp(end, 0.5);
                rig.add(&name.replace('@', word), Part::Helper, Some(on), at);
            }
        }
        if style.flat {
            for on in rig.parents.iter_mut().skip(1) {
                *on = Some(0);
            }
        }
        rig
    }

    fn add(&mut self, name: &str, part: Part, on: Option<usize>, at: Vec3) -> usize {
        self.names.push(name.into());
        self.parts.push(part);
        self.on.push(on);
        self.parents.push(on);
        self.joints.push(at);
        self.names.len() - 1
    }

    /// Others are there for whoever poses it.
    fn bends_skin(&self, bone: usize) -> bool {
        let name = &self.names[bone];
        let control = ["ik", "ORG", "MCH", "fk"]
            .iter()
            .any(|word| name.contains(word));
        self.parts[bone] != Part::Root && !control && name != "hips"
    }

    fn find(&self, part: Part) -> Option<usize> {
        self.parts.iter().position(|p| *p == part)
    }

    /// A bone in the file. Its axes point anywhere.
    fn rest(&self, bone: usize) -> Mat4 {
        let turn = Quat::from_euler(glam::EulerRot::XYZ, bone as f32, 0.7, 2.0);
        self.scene * Mat4::from_rotation_translation(turn, self.joints[bone])
    }

    /// How each bone has moved in metres, `along` the way through a walk that
    /// does something else on either side.
    fn moved(&self, along: f32) -> Vec<Mat4> {
        let round = (along * std::f32::consts::TAU).sin();
        let turn = |x: f32, y: f32, z: f32| Quat::from_euler(glam::EulerRot::XYZ, x, y, z);
        let spines = self
            .parts
            .iter()
            .filter(|p| matches!(p, Part::Spine(_)))
            .count() as f32;
        let mut moved: Vec<Mat4> = Vec::new();
        for (bone, part) in self.parts.iter().enumerate() {
            let turn = match *part {
                Part::Hips => turn(0.1, 0.3 * round, 0.05 * round),
                Part::Spine(_) => turn(0.5 / spines, 0.3 * round / spines, 0.0),
                Part::Neck(0) => turn(-0.2, 0.0, 0.0),
                Part::Head => turn(0.0, 0.5 * round, 0.1),
                Part::Collar(0) => turn(0.0, 0.0, 0.2 * along),
                Part::Arm(0, 0) => turn(0.0, -0.8 * along, 0.9 * along),
                Part::Arm(0, 1) => turn(0.0, -1.2 * along, 0.0),
                Part::Arm(0, 2) => turn(0.6 * along, 0.0, 0.3),
                Part::Arm(1, 0) => turn(0.4 * round, 0.0, 0.3 * along),
                Part::Arm(1, 1) => turn(0.0, 0.7, 0.0),
                Part::Finger(0, 0, _) => turn(0.0, 0.0, -0.5 * along),
                Part::Leg(0, 0) => turn(-0.6 * round.max(0.0) - 0.1, 0.0, 0.0),
                Part::Leg(0, 1) => turn(0.9 * round.max(0.0) + 0.1, 0.0, 0.0),
                Part::Leg(1, 0) => turn(0.6 * round.min(0.0) - 0.1, 0.0, 0.0),
                Part::Leg(1, 1) => turn(-0.9 * round.min(0.0) + 0.1, 0.0, 0.0),
                Part::Leg(_, 2) => turn(-0.1, 0.0, 0.0),
                _ => Quat::IDENTITY,
            };
            let on = self.on[bone].map_or(Mat4::IDENTITY, |on| moved[on]);
            let joint = Mat4::from_translation(self.joints[bone]);
            moved.push(on * joint * Mat4::from_quat(turn) * joint.inverse());
        }
        // It walks a metre, with one foot on the floor.
        let foot = |side| self.find(Part::Leg(side, 2)).unwrap();
        let up = |bone: usize| moved[bone].transform_point3(self.joints[bone]).y;
        let off = self.joints[foot(0)].y - up(foot(0)).min(up(foot(1)));
        let walk = Mat4::from_translation(Vec3::new(0.0, off, along));
        for (moved, part) in moved.iter_mut().zip(&self.parts) {
            if !matches!(part, Part::Root) {
                *moved = walk * *moved;
            }
        }
        moved
    }

    /// The file. It has the walk in it, or a body.
    fn file(&self, walks: bool, body: bool) -> Vec<u8> {
        const FRAMES: usize = 30;
        let count = self.names.len();
        let mut bin: Vec<u8> = Vec::new();
        let (mut views, mut accessors) = (Vec::new(), Vec::new());
        let mut put = |numbers: &[f32], kind: &str, wide: usize| {
            let bytes = numbers.iter().flat_map(|n| n.to_le_bytes());
            let start = bin.len();
            bin.extend(bytes);
            views.push(json!({"buffer": 0, "byteOffset": start, "byteLength": numbers.len() * 4}));
            let list: Vec<&[f32]> = numbers.chunks(wide).collect();
            let edge = |pick: fn(f32, f32) -> f32| -> Vec<f32> {
                let of = |i: usize| list.iter().map(|v| v[i]).reduce(pick).unwrap();
                (0..wide).map(of).collect()
            };
            accessors.push(json!({
                "bufferView": views.len() - 1, "componentType": 5126, "count": list.len(),
                "type": kind, "min": edge(f32::min), "max": edge(f32::max),
            }));
            accessors.len() - 1
        };
        let local = |bone: usize, global: &dyn Fn(usize) -> Mat4| {
            let on = self.parents[bone].map_or(Mat4::IDENTITY, global);
            (on.inverse() * global(bone)).to_scale_rotation_translation()
        };
        let mut nodes: Vec<Value> = Vec::new();
        for bone in 0..count {
            let (size, turn, place) = local(bone, &|bone| self.rest(bone));
            let mut node = json!({
                "name": self.names[bone], "scale": size.to_array(),
                "rotation": turn.to_array(), "translation": place.to_array(),
            });
            let on: Vec<usize> = (0..count)
                .filter(|on| self.parents[*on] == Some(bone))
                .collect();
            if !on.is_empty() {
                node["children"] = json!(on);
            }
            nodes.push(node);
        }
        let mut file = json!({"asset": {"version": "2.0"}, "scene": 0});
        if walks {
            let times: Vec<f32> = (0..=FRAMES).map(|f| f as f32 / FRAMES as f32).collect();
            let input = put(&times, "SCALAR", 1);
            let poses: Vec<Vec<Mat4>> = times.iter().map(|t| self.moved(*t)).collect();
            let (mut samplers, mut channels) = (Vec::new(), Vec::new());
            for bone in 0..count {
                let keys = poses.iter().map(|moved| {
                    let back = self.scene.inverse();
                    local(bone, &|bone| {
                        self.scene * moved[bone] * back * self.rest(bone)
                    })
                });
                let (mut turns, mut places) = (Vec::new(), Vec::new());
                for (_, turn, place) in keys {
                    turns.extend(turn.to_array());
                    places.extend(place.to_array());
                }
                for (path, output) in [
                    ("rotation", put(&turns, "VEC4", 4)),
                    ("translation", put(&places, "VEC3", 3)),
                ] {
                    channels.push(json!({
                        "sampler": samplers.len(), "target": {"node": bone, "path": path},
                    }));
                    samplers.push(json!({"input": input, "output": output}));
                }
            }
            let walk = json!({"name": "Walk", "samplers": samplers, "channels": channels});
            file["animations"] = json!([walk]);
        }
        let mut scene = vec![0];
        if body {
            let (mut places, mut joints, mut shares) = (Vec::new(), Vec::new(), Vec::new());
            for bone in 0..count {
                let start = self.joints[bone];
                let (thick, end) = match self.parts[bone] {
                    Part::Root => continue,
                    Part::Helper if !self.bends_skin(bone) => continue,
                    Part::Head => (0.09, start + Vec3::Y * 0.2),
                    Part::Helper => (0.02, start + Vec3::Y * 0.02),
                    part => {
                        let next = (0..count).rfind(|next| {
                            self.on[*next] == Some(bone) && self.parts[*next] != Part::Helper
                        });
                        let end = next.map(|next| self.joints[next]);
                        let ahead = start + Vec3::Z * 0.06;
                        let thick = match part {
                            Part::Hips | Part::Spine(_) => 0.1,
                            Part::Finger(..) => 0.008,
                            Part::Leg(..) => 0.05,
                            _ => 0.035,
                        };
                        match part {
                            Part::Hips => (thick, start + Vec3::Y * 0.08),
                            Part::Spine(_) => (thick, start + Vec3::Y * 0.12),
                            Part::Finger(..) => (
                                thick,
                                end.unwrap_or(
                                    start + (start - self.joints[self.on[bone].unwrap()]),
                                ),
                            ),
                            _ => (thick, end.unwrap_or(ahead)),
                        }
                    }
                };
                let along = (end - start).normalize();
                let side = along.any_orthonormal_vector();
                let other = along.cross(side);
                let corner = |i: usize| {
                    let (x, y) = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)][i % 4];
                    let end = if i < 4 { start } else { end };
                    self.scene
                        .transform_point3(end + (side * x + other * y) * thick)
                };
                let sides = [
                    [0, 1, 5, 4],
                    [1, 2, 6, 5],
                    [2, 3, 7, 6],
                    [3, 0, 4, 7],
                    [3, 2, 1, 0],
                    [4, 5, 6, 7],
                ];
                for [a, b, c, d] in sides {
                    for i in [a, b, c, a, c, d] {
                        places.extend(corner(i).to_array());
                        joints.extend([bone as f32, 0.0, 0.0, 0.0]);
                        shares.extend([1.0, 0.0, 0.0, 0.0]);
                    }
                }
            }
            let inverses: Vec<f32> = (0..count)
                .flat_map(|bone| self.rest(bone).inverse().to_cols_array())
                .collect();
            let at = [
                put(&places, "VEC3", 3),
                put(&joints, "VEC4", 4),
                put(&shares, "VEC4", 4),
                put(&inverses, "MAT4", 16),
            ];
            // Which bone it is has to be a whole number.
            let start = views[at[1]]["byteOffset"].as_u64().unwrap() as usize;
            for (i, joint) in joints.iter().enumerate() {
                let bytes = (*joint as u16).to_le_bytes();
                bin[start + i * 2..start + i * 2 + 2].copy_from_slice(&bytes);
            }
            accessors[at[1]]["componentType"] = json!(5123);
            let all: Vec<usize> = (0..count).collect();
            file["skins"] = json!([{"joints": all, "inverseBindMatrices": at[3]}]);
            let attributes = json!({"POSITION": at[0], "JOINTS_0": at[1], "WEIGHTS_0": at[2]});
            file["meshes"] = json!([{"primitives": [{"attributes": attributes}]}]);
            scene.push(nodes.len());
            nodes.push(json!({"mesh": 0, "skin": 0}));
        }
        file["scenes"] = json!([{"nodes": scene}]);
        file["nodes"] = json!(nodes);
        file["accessors"] = json!(accessors);
        file["bufferViews"] = json!(views);
        let uri = format!(
            "data:application/octet-stream;base64,{}",
            BASE64_STANDARD.encode(&bin)
        );
        file["buffers"] = json!([{"byteLength": bin.len(), "uri": uri}]);
        file.to_string().into_bytes()
    }
}

/// Where the joints of a model are in the walk of another, and how they turned.
struct Copy {
    model: Model,
    /// The bone of the model for each of the rig.
    bones: Vec<Option<usize>>,
    frames: Vec<Vec<Mat4>>,
}

impl Copy {
    fn new(rig: &Rig, motions: &Motions) -> Option<Self> {
        let model = Model::read(rig.file(false, true)).unwrap();
        let fit = motions.fit(&model)?;
        let bones = rig.names.iter().map(|name| {
            let name = crate::model::name(name);
            model.bones.iter().position(|bone| bone.name == name)
        });
        let clip = &motions.clips[0];
        let frames = (0..=30).map(|f| motions.motion(&fit, &model, clip, f as f32 / 30.0));
        Some(Self {
            bones: bones.collect(),
            frames: frames.collect(),
            model,
        })
    }

    fn joint(&self, frame: usize, bone: usize) -> Vec3 {
        let bone = self.bones[bone].unwrap();
        self.frames[frame][bone].transform_point3(self.model.bones[bone].joint)
    }

    fn turn(&self, frame: usize, bone: usize) -> Quat {
        let moved = self.frames[frame][self.bones[bone].unwrap()];
        moved.to_scale_rotation_translation().1
    }
}

/// Check a walk made for `from` on `to`, in the scene and on every frame.
fn check(what: &str, from: &Style, to: &Style) {
    let (theirs, ours) = (Rig::new(from), Rig::new(to));
    let motions = Motions::read(theirs.file(true, false)).unwrap();
    let copy = Copy::new(&ours, &motions).unwrap_or_else(|| panic!("{what}: no match"));
    // Each faces its own way.
    let ahead = Quat::from_rotation_y(to.faces * std::f32::consts::FRAC_PI_2);
    let tall = copy.model.size().y;
    for frame in 0..=30 {
        let moved = theirs.moved(frame as f32 / 30.0);
        let was = |bone: usize| moved[bone].transform_point3(theirs.joints[bone]);
        let limbs = [0, 1].into_iter().flat_map(|side| {
            let arms = [0, 1].map(|i| (Part::Arm(side, i), Part::Arm(side, i + 1)));
            let legs = [0, 1].map(|i| (Part::Leg(side, i), Part::Leg(side, i + 1)));
            let hand = (Part::Arm(side, 2), Part::Finger(side, 1, 0));
            let finger = |i| (Part::Finger(side, 0, i), Part::Finger(side, 0, i + 1));
            [
                arms[0],
                arms[1],
                legs[0],
                legs[1],
                hand,
                finger(0),
                finger(1),
            ]
        });
        for (a, b) in limbs {
            let ends = |rig: &Rig| Some([rig.find(a)?, rig.find(b)?]);
            let Some((theirs, ours)) = ends(&theirs).zip(ends(&ours)) else {
                continue;
            };
            let to = ahead * (was(theirs[1]) - was(theirs[0]));
            let now = copy.joint(frame, ours[1]) - copy.joint(frame, ours[0]);
            let off = now.angle_between(to);
            assert!(
                off < 0.03,
                "{what} {frame}: {a:?} is {off} off, {now} for {to}"
            );
        }

        // What isn't a limb turns the same way, whatever is between.
        let last = |rig: &Rig| (0..9).rev().find_map(|i| rig.find(Part::Spine(i)));
        let turned = |a: usize, b: usize| {
            let (_, was, _) = moved[a].to_scale_rotation_translation();
            let to = ahead * was * ahead.inverse();
            copy.turn(frame, b).angle_between(to)
        };
        let head = [&theirs, &ours].map(|rig| rig.find(Part::Head).unwrap());
        let hips = [&theirs, &ours].map(|rig| rig.find(Part::Hips).unwrap());
        let chest = [&theirs, &ours].map(|rig| last(rig).unwrap());
        for [a, b] in [head, hips, chest] {
            assert!(turned(a, b) < 0.01, "{what} {frame}: {:?}", ours.parts[b]);
        }

        // The spine bends evenly, as theirs does, whatever its bones are.
        let mut spine = vec![hips[1]];
        spine.extend((0..9).map_while(|i| ours.find(Part::Spine(i))));
        let apart = |a: usize, b: usize| copy.turn(frame, a).angle_between(copy.turn(frame, b));
        let all = apart(hips[1], chest[1]) / (spine.len() - 1) as f32;
        for pair in spine.windows(2) {
            let bend = apart(pair[0], pair[1]);
            assert!(
                (bend - all).abs() < 0.02,
                "{what} {frame}: a bend of {bend}, not {all}"
            );
        }

        // One foot is on the floor, and it gets as far as its legs are long.
        let feet = [0, 1].map(|side| ours.find(Part::Leg(side, 2)).unwrap());
        let up = |bone: usize| {
            let rest = copy.model.bones[copy.bones[bone].unwrap()].joint.y;
            copy.joint(frame, bone).y - rest
        };
        let low = up(feet[0]).min(up(feet[1])) / tall;
        assert!(low.abs() < 0.015, "{what} {frame}: the feet are {low} up");
    }

    // Everything that is seen hangs together: nothing is further from what it is on.
    for (bone, on) in ours.on.iter().enumerate() {
        let (Some(on), Some(_)) = (*on, copy.bones[bone]) else {
            continue;
        };
        if ours.parts[on] == Part::Root || !ours.bends_skin(bone) {
            continue;
        }
        let far = |frame| copy.joint(frame, bone).distance(copy.joint(frame, on));
        let at = |bone: usize| copy.model.bones[copy.bones[bone].unwrap()].joint;
        let rest = at(bone).distance(at(on));
        for frame in 0..=30 {
            let off = (far(frame) - rest).abs() / tall;
            assert!(
                off < 0.02,
                "{what} {frame}: {} is {off} off",
                ours.names[bone]
            );
        }
    }
}

#[test]
fn people_can_borrow_from_each_other_whatever_their_bones_are_called() {
    for (a, from) in STYLES {
        for (b, to) in STYLES {
            // With the same names, bones that lie side by side aren't put together.
            if !(a == b && from.flat) {
                check(&format!("{a} to {b}"), from, to);
            }
        }
    }
}

#[test]
fn an_arm_without_a_hand_points_at_what_the_hand_is_made_of() {
    let palms = Style {
        arm: ["UpperArm.@", "LowerArm.@", "Palm1.@"],
        helpers: &[("Palm2.@", "LowerArm.@")],
        ..BLENDER
    };
    check("palms to mixamo", &palms, &MIXAMO);
    check("mixamo to palms", &MIXAMO, &palms);
}

#[test]
fn what_is_seen_goes_along_wherever_it_hangs() {
    let mut rig = Rig::new(&VRM);
    let find = |rig: &Rig, part| rig.find(part).unwrap();
    // A sleeve on the shoulder, and a coat on what the hips are on.
    let (collar, arm) = (find(&rig, Part::Collar(0)), find(&rig, Part::Arm(0, 0)));
    let at = rig.joints[arm];
    let sleeve = rig.add("J_Aim_L_TopsUpperArm", Part::Helper, Some(collar), at);
    rig.parts[0] = Part::Helper;
    let motions = Motions::read(Rig::new(&MIXAMO).file(true, false)).unwrap();
    let copy = Copy::new(&rig, &motions).unwrap();
    for frame in 0..=30 {
        let apart = |a, b| copy.turn(frame, a).angle_between(copy.turn(frame, b));
        assert!(apart(sleeve, arm) < 5e-3, "{frame}");
        let hips = find(&rig, Part::Hips);
        assert!(apart(0, hips) < 5e-3, "{frame}");
        let far = copy.joint(frame, 0).distance(copy.joint(frame, hips));
        let rest = [0, hips].map(|bone| copy.model.bones[copy.bones[bone].unwrap()].joint);
        assert!(
            (far - rest[0].distance(rest[1])).abs() < 1e-3,
            "{frame}: {far}"
        );
    }
}

/// The parts of a skeleton that hangs together as in `bones`: a name, what it is
/// on, and where it is.
fn parts(bones: &[(&str, usize, [f32; 3])]) -> Option<Vec<String>> {
    let parents = bones.iter().enumerate();
    let body = Body::find(&Skeleton {
        names: bones.iter().map(|b| b.0).collect(),
        parents: parents.map(|(i, b)| (i > 0).then_some(b.1)).collect(),
        joints: bones.iter().map(|b| b.2.into()).collect(),
        moved: vec![true; bones.len()],
    })?;
    let parts = body.parts().into_iter();
    Some(parts.map(|(part, _)| bones[part].0.to_string()).collect())
}

type Place = (&'static str, usize, [f32; 3]);

/// A person with only the bones that are needed, and hands, neck and head.
const FEW: [Place; 18] = [
    ("Pelvis", 0, [0.0, 1.0, 0.0]),
    ("Spine", 0, [0.0, 1.2, 0.0]),
    ("Neck", 1, [0.0, 1.5, 0.0]),
    ("Head", 2, [0.0, 1.6, 0.0]),
    ("L_UpperArm", 1, [0.2, 1.45, 0.0]),
    ("L_LowerArm", 4, [0.45, 1.45, 0.0]),
    ("L_Hand", 5, [0.7, 1.45, 0.0]),
    ("R_UpperArm", 1, [-0.2, 1.45, 0.0]),
    ("R_LowerArm", 7, [-0.45, 1.45, 0.0]),
    ("R_Hand", 8, [-0.7, 1.45, 0.0]),
    ("L_Thigh", 0, [0.1, 0.95, 0.0]),
    ("L_Calf", 10, [0.1, 0.5, 0.0]),
    ("L_Foot", 11, [0.1, 0.08, 0.0]),
    ("L_Toe", 12, [0.1, 0.02, 0.15]),
    ("R_Thigh", 0, [-0.1, 0.95, 0.0]),
    ("R_Calf", 14, [-0.1, 0.5, 0.0]),
    ("R_Foot", 15, [-0.1, 0.08, 0.0]),
    ("R_Toe", 16, [-0.1, 0.02, 0.15]),
];

#[test]
fn parts_are_known_by_many_names() {
    // A leg comes after the arm of its side.
    let order = (0..7).chain(10..14).chain(7..10).chain(14..18);
    let in_order = |names: &[&str]| -> Vec<String> {
        order.clone().map(|bone| names[bone].to_string()).collect()
    };
    assert_eq!(parts(&FEW), Some(in_order(&FEW.map(|bone| bone.0))));
    // The same people, named in other ways. The order is that of `FEW`.
    let names = [
        "root lowerback upperneck head lhumerus lradius lwrist rhumerus rradius rwrist \
         lfemur ltibia lfoot ltoes rfemur rtibia rfoot rtoes",
        "hip abdomen neck head lShldr lForeArm lHand rShldr rForeArm rHand \
         lThigh lShin lFoot lToe rThigh rShin rFoot rToe",
        "Root_M Chest_M Neck_M Head_M Shoulder_L Elbow_L Wrist_L Shoulder_R Elbow_R Wrist_R \
         Hip_L Knee_L Ankle_L Toes_L Hip_R Knee_R Ankle_R Toes_R",
        "CC_Base_Hip CC_Base_Spine01 CC_Base_NeckTwist01 CC_Base_Head \
         CC_Base_L_Upperarm CC_Base_L_Forearm CC_Base_L_Hand \
         CC_Base_R_Upperarm CC_Base_R_Forearm CC_Base_R_Hand \
         CC_Base_L_Thigh CC_Base_L_Calf CC_Base_L_Foot CC_Base_L_ToeBase \
         CC_Base_R_Thigh CC_Base_R_Calf CC_Base_R_Foot CC_Base_R_ToeBase",
        "Pelvis Spine1 Neck Head L_Shoulder L_Elbow L_Wrist R_Shoulder R_Elbow R_Wrist \
         L_Hip L_Knee L_Ankle L_Foot R_Hip R_Knee R_Ankle R_Foot",
        // The rig that people start from in Blender.
        "spine spine.001 spine.005 spine.006 upper_arm.L forearm.L hand.L \
         upper_arm.R forearm.R hand.R thigh.L shin.L foot.L toe.L thigh.R shin.R foot.R toe.R",
        // Only which limb it is, or nothing for the bones in the middle.
        "torso_1 torso_2 neck_1 neck_2 arm_L_4 arm_L_3 arm_L_2 arm_R_1 arm_R_2 arm_R_3 \
         leg_L_1 leg_L_2 leg_L_3 leg_L_5 leg_R_1 leg_R_2 leg_R_3 leg_R_5",
        "Hips Bone.1 Bone.2 Head LeftArm Bone.3 LeftHand RightArm Bone.4 RightHand \
         LeftUpLeg Bone.5 LeftFoot LeftToes RightUpLeg Bone.6 RightFoot RightToes",
    ];
    for names in names {
        let names: Vec<&str> = names.split_whitespace().collect();
        let mut bones = FEW;
        for (bone, name) in bones.iter_mut().zip(&names) {
            bone.0 = name;
        }
        assert_eq!(parts(&bones), Some(in_order(&names)));
    }
}

#[test]
fn what_is_not_surely_a_person_is_left_alone() {
    let with = |change: &dyn Fn(&mut Place)| {
        let mut bones = FEW;
        bones.iter_mut().for_each(change);
        parts(&bones)
    };
    // Every part that is needed is.
    for gone in ["L_UpperArm", "R_LowerArm", "L_Thigh", "R_Calf", "L_Foot"] {
        let none = with(&|bone| {
            if bone.0 == gone {
                bone.0 = "Thing";
            }
        });
        // One between two others can only be that one.
        let between = ["R_LowerArm", "R_Calf", "L_Foot"].contains(&gone);
        assert_eq!(none.is_some(), between, "{gone}");
    }
    // The hand and the toes aren't, but the names on both sides are.
    assert!(with(&|bone| if bone.0.ends_with("Toe") {
        bone.0 = "Thing"
    })
    .is_some());
    let one_side = with(&|bone| bone.0 = bone.0.trim_start_matches("R_").trim_start_matches("L_"));
    assert_eq!(one_side, None);
    // Left and right the wrong way around, for all of it or only the legs.
    assert_eq!(with(&|bone| bone.2[0] *= -1.0), None);
    assert_eq!(
        with(&|bone| if bone.2[1] < 1.0 {
            bone.2[0] *= -1.0
        }),
        None
    );
    // An animal with the names of a person, whose arms are legs too.
    let animal = with(&|bone| {
        let [x, y, _] = bone.2;
        if y > 1.0 {
            let down = (x.abs() - 0.2).max(0.0) * 1.8;
            bone.2 = [x.signum() * x.abs().min(0.2), 1.0 - down, 0.9];
        }
    });
    assert_eq!(animal, None);
    // Bones that go around in a circle, or are all in one place, break nothing.
    assert_eq!(with(&|bone| bone.2 = [0.0; 3]), None);
    assert_eq!(with(&|bone| bone.2 = [f32::NAN; 3]), None);
}

#[test]
fn a_mesh_with_the_name_of_a_hand_is_not_one() {
    let mut bones = FEW.to_vec();
    for bone in &mut bones {
        if bone.0.ends_with("Hand") {
            bone.0 = "Palm";
        }
    }
    bones.push(("L_Hand", 0, [0.0, 0.0, 0.0]));
    let moved = (0..bones.len()).map(|i| i < FEW.len()).collect();
    let body = Body::find(&Skeleton {
        names: bones.iter().map(|b| b.0).collect(),
        parents: (0..bones.len())
            .map(|i| (i > 0 && i < FEW.len()).then_some(bones[i].1))
            .collect(),
        joints: bones.iter().map(|b| b.2.into()).collect(),
        moved,
    });
    let hands = body
        .unwrap()
        .sides
        .map(|side| side.hand.map(|hand| bones[hand].0));
    assert_eq!(hands, [Some("Palm"); 2]);
}

/// Borrow the walk of `from` and do it twice.
fn walk(from: &Rig, to: &Rig) -> Result<(Project, ObjectId), EditError> {
    let mut project = Project::default();
    let model = Arc::new(Model::read(to.file(false, true)).unwrap());
    let id = project.add_model(model, "Ann", Vec3::ZERO).unwrap();
    let motions = Arc::new(Motions::read(from.file(true, false)).unwrap());
    project.edit(Edit::Borrow {
        id,
        name: "Walk".into(),
        motions,
    })?;
    project.edit(Edit::Perform {
        id,
        clip: 0,
        frame: 0,
        repeat: true,
    })?;
    Ok((project, id))
}

#[test]
fn a_document_has_the_walk_of_another_skeleton() {
    let from = Rig::new(&MIXAMO);
    for (name, style) in [("unreal", UNREAL), ("rigify", RIGIFY), ("vrm", VRM)] {
        let rig = Rig::new(&style);
        let (project, id) = walk(&from, &rig).unwrap();
        let document = project.document();
        let joint = |part: Part, frame: u32| {
            let name = crate::model::name(&rig.names[rig.find(part).unwrap()]);
            let object = document.objects().iter().find(|o| o.name == name).unwrap();
            document.placed(object.id(), frame as f32).unwrap().joint
        };
        let ahead = Quat::from_rotation_y(style.faces * std::f32::consts::FRAC_PI_2) * Vec3::Z;
        let far = |frame: u32| (joint(Part::Hips, frame) - joint(Part::Hips, 0)).dot(ahead);
        let once = far(30);
        assert!(once > 0.5, "{name}: {once}");
        for (frame, times) in [(60, 2.0), (120, 4.0)] {
            let off = (far(frame) - once * times).abs();
            assert!(
                off < 0.03 * once,
                "{name} {frame}: it starts over from {off} away"
            );
        }
        let foot = |side, frame| joint(Part::Leg(side, 2), frame).y;
        let model = Model::read(rig.file(false, true)).unwrap();
        let ankle = &rig.names[rig.find(Part::Leg(0, 2)).unwrap()];
        let rest = model
            .bones
            .iter()
            .find(|bone| bone.name == *ankle)
            .unwrap()
            .joint
            .y;
        for frame in 0..=120 {
            let low = foot(0, frame).min(foot(1, frame)) - rest;
            assert!(low.abs() < 0.03, "{name} {frame}: {low}");
        }
        let saved = Document::from_json(&document.to_json()).unwrap();
        assert_eq!(&saved, document);
        assert_eq!(saved.clips(id).len(), 1);
    }
}

#[test]
fn an_arm_is_not_enough_to_borrow() {
    let (from, mut to) = (Rig::new(&MIXAMO), Rig::new(&UNREAL));
    for name in &mut to.names {
        if name.starts_with("lowerarm") || name.starts_with("hand") {
            *name = format!("thing{}", name.len());
        }
    }
    assert_eq!(walk(&from, &to).err(), Some(EditError::OtherBones));
}
