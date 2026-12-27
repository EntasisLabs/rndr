//! A small person as a `.glb` file, made the way exporters do: its skeleton is in
//! centimetres, and the axes of each bone point their own way. It has an
//! animation, `Wave`, and one where nothing moves.

use super::glam::{Mat4, Quat, Vec3};

/// Name, what it is attached to, and where its joint is in metres. It stands
/// with its arms out, facing +Z.
const BONES: [(&str, usize, [f32; 3]); 23] = [
    ("rig:Hips", 0, [0.0, 1.0, 0.0]),
    ("rig:Spine", 0, [0.0, 1.2, 0.0]),
    ("rig:Head", 1, [0.0, 1.55, 0.0]),
    ("rig:LeftShoulder", 1, [0.05, 1.45, 0.0]),
    ("rig:LeftArm", 3, [0.2, 1.45, 0.0]),
    ("rig:LeftForeArm", 4, [0.45, 1.45, 0.0]),
    ("rig:LeftHand", 5, [0.7, 1.45, 0.0]),
    ("rig:RightShoulder", 1, [-0.05, 1.45, 0.0]),
    ("rig:RightArm", 7, [-0.2, 1.45, 0.0]),
    ("rig:RightForeArm", 8, [-0.45, 1.45, 0.0]),
    ("rig:RightHand", 9, [-0.7, 1.45, 0.0]),
    ("rig:LeftUpLeg", 0, [0.1, 0.95, 0.0]),
    ("rig:LeftLeg", 11, [0.1, 0.5, 0.0]),
    ("rig:LeftFoot", 12, [0.1, 0.08, 0.0]),
    ("rig:RightUpLeg", 0, [-0.1, 0.95, 0.0]),
    ("rig:RightLeg", 14, [-0.1, 0.5, 0.0]),
    ("rig:RightFoot", 15, [-0.1, 0.08, 0.0]),
    ("rig:LeftIndex", 6, [0.76, 1.45, 0.02]),
    ("rig:LeftIndexTip", 17, [0.8, 1.45, 0.02]),
    ("rig:LeftRing", 6, [0.76, 1.45, -0.02]),
    ("rig:LeftRingTip", 19, [0.8, 1.45, -0.02]),
    ("rig:LeftToes", 13, [0.1, 0.03, 0.12]),
    ("rig:LeftToesTip", 21, [0.1, 0.03, 0.17]),
];

#[derive(Default)]
struct Mesh {
    places: Vec<Vec3>,
    joints: Vec<[u8; 4]>,
    shares: Vec<[f32; 4]>,
    corners: Vec<u16>,
}

impl Mesh {
    /// A square tube from `from` to `to`, with rings along it. `on` says which
    /// bones move a ring, from how far along it is.
    fn tube(&mut self, from: Vec3, to: Vec3, half: f32, on: impl Fn(f32) -> (u8, u8, f32)) {
        const RINGS: u16 = 12;
        let along = (to - from).normalize();
        let side = if along.y.abs() > 0.5 {
            Vec3::X
        } else {
            Vec3::Y
        };
        let other = along.cross(side);
        let first = self.places.len() as u16;
        for ring in 0..=RINGS {
            let share = f32::from(ring) / f32::from(RINGS);
            let (a, b, more) = on(share);
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let out = (side * x + other * y) * half;
                self.places.push(from.lerp(to, share) + out);
                self.joints.push([a, b, 0, 0]);
                self.shares.push([1.0 - more, more, 0.0, 0.0]);
            }
        }
        let mut square = |a: u16, b: u16, c: u16, d: u16| {
            let corners = [a, b, c, a, c, d].map(|corner| first + corner);
            self.corners.extend(corners);
        };
        for ring in 0..RINGS {
            for i in 0..4 {
                let (at, next) = (ring * 4 + i, ring * 4 + (i + 1) % 4);
                square(at, next, next + 4, at + 4);
            }
        }
        square(3, 2, 1, 0);
        let end = RINGS * 4;
        square(end, end + 1, end + 2, end + 3);
    }
}

/// How to write the file.
struct Kind {
    /// Where the joint of a bone is.
    joint: fn(usize) -> Vec3,
    /// From the scene of [`BONES`] to that of the file.
    scene: Mat4,
    /// What the names start with.
    prefix: &'static str,
    /// Whether there is a person in it, or only bones.
    mesh: bool,
    /// Whether the hips are on another bone, which stays behind.
    root: bool,
    /// Whether it rests with the hips in the middle of the scene, where recorded
    /// movements often do.
    hangs: bool,
}

/// What `Wave` does in its second: a bone, when, how it gets there, and how it has
/// moved in the scene by then. The person walks a metre forward, swings the left
/// arm down, bends the right elbow along a curve, and looks aside half way.
fn wave(kind: &Kind) -> Vec<(usize, [f32; 2], &'static str, Mat4)> {
    let about = |bone: usize, turn: Quat| {
        let joint = (kind.joint)(bone);
        Mat4::from_translation(joint) * Mat4::from_quat(turn) * Mat4::from_translation(-joint)
    };
    let elbow = Quat::from_rotation_y(-1.2);
    let mut all = vec![
        (0, [0.0, 1.0], "LINEAR", Mat4::from_translation(Vec3::Z)),
        (
            4,
            [0.0, 1.0],
            "LINEAR",
            about(4, Quat::from_rotation_z(-1.4)),
        ),
        (9, [0.0, 1.0], "CUBICSPLINE", about(9, elbow)),
        (2, [0.0, 0.5], "STEP", about(2, Quat::from_rotation_y(0.5))),
    ];
    for (_, _, _, moved) in &mut all {
        *moved = kind.scene * *moved * kind.scene.inverse();
    }
    all
}

fn arms_out(bone: usize) -> Vec3 {
    BONES[bone].2.into()
}

/// The arms rest 0.8 radians lower.
fn arms_down(bone: usize) -> Vec3 {
    let (shoulder, turn) = match bone {
        4..=6 | 17..=20 => (arms_out(4), -0.8),
        8..=10 => (arms_out(8), 0.8),
        _ => return arms_out(bone),
    };
    shoulder + Quat::from_rotation_z(turn) * (arms_out(bone) - shoulder)
}

/// The file.
pub fn glb() -> Vec<u8> {
    file(&Kind {
        joint: arms_out,
        scene: Mat4::IDENTITY,
        prefix: "rig:",
        mesh: true,
        root: false,
        hangs: false,
    })
}

/// The same person, whose hips are on another bone.
#[allow(dead_code, reason = "not every test needs each file")]
pub fn on_a_root() -> Vec<u8> {
    file(&Kind {
        joint: arms_out,
        scene: Mat4::IDENTITY,
        prefix: "rig:",
        mesh: true,
        root: true,
        hangs: false,
    })
}

/// Only `Wave`, for someone twice as big who faces -Z and rests with the arms
/// down.
#[allow(dead_code, reason = "not every test needs each file")]
pub fn moves(hangs: bool) -> Vec<u8> {
    let turn = Quat::from_rotation_y(std::f32::consts::PI);
    file(&Kind {
        joint: arms_down,
        scene: Mat4::from_scale_rotation_translation(Vec3::splat(2.0), turn, Vec3::ZERO),
        prefix: "mixamorig1:",
        mesh: false,
        root: false,
        hangs,
    })
}

fn file(kind: &Kind) -> Vec<u8> {
    let joint = |bone: usize| kind.scene.transform_point3((kind.joint)(bone));
    let mut mesh = Mesh::default();
    let whole = |bone: u8| move |_| (bone, bone, 0.0);
    // Where a limb bends, both of its parts have a say.
    let bends =
        |first: u8| move |share: f32| (first, first + 1, ((share - 0.4) / 0.2).clamp(0.0, 1.0));
    mesh.tube(joint(0) - Vec3::Y * 0.05, joint(1), 0.13, whole(0));
    mesh.tube(joint(1), joint(2) - Vec3::Y * 0.05, 0.12, whole(1));
    mesh.tube(joint(2), joint(2) + Vec3::Y * 0.2, 0.08, whole(2));
    for (arm, side) in [(4, 1.0), (8, -1.0)] {
        mesh.tube(joint(arm), joint(arm + 2), 0.04, bends(arm as u8));
        let hand = joint(arm + 2);
        mesh.tube(
            hand,
            hand + Vec3::X * side * 0.12,
            0.03,
            whole(arm as u8 + 2),
        );
    }
    for leg in [11, 14] {
        mesh.tube(joint(leg), joint(leg + 2), 0.06, bends(leg as u8));
        let heel = joint(leg + 2) + Vec3::new(0.0, -0.04, -0.05);
        mesh.tube(heel, heel + Vec3::Z * 0.22, 0.04, whole(leg as u8 + 2));
    }

    // Bones point anywhere, and count in centimetres.
    let global = |bone: usize| {
        let turn = Quat::from_euler(super::glam::EulerRot::XYZ, bone as f32, 0.7, 2.0);
        Mat4::from_scale_rotation_translation(Vec3::splat(0.01), turn, joint(bone))
    };
    let armature = Mat4::from_scale_rotation_translation(
        Vec3::splat(0.01),
        Quat::from_rotation_x(-1.5),
        Vec3::ZERO,
    );
    let list = |values: &[f32]| {
        let values: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
        format!("[{}]", values.join(","))
    };
    let mut nodes = Vec::new();
    for (bone, (name, on, _)) in BONES.iter().enumerate() {
        let on = if bone == 0 { armature } else { global(*on) };
        let mut rest = global(bone);
        if bone == 0 && kind.hangs {
            rest = Mat4::from_translation(-joint(0)) * rest;
        }
        let local = (on.inverse() * rest).to_cols_array();
        let children: Vec<String> = (1..BONES.len())
            .filter(|part| BONES[*part].1 == bone)
            .map(|part| part.to_string())
            .collect();
        let children = match children.is_empty() {
            true => String::new(),
            false => format!(r#","children":[{}]"#, children.join(",")),
        };
        let matrix = list(&local);
        let name = name.replace("rig:", kind.prefix);
        nodes.push(format!(
            r#"{{"name":"{name}","matrix":{matrix}{children}}}"#
        ));
    }
    let matrix = list(&armature.to_cols_array());
    nodes.push(format!(
        r#"{{"name":"Armature","matrix":{matrix},"children":[0]}}"#
    ));
    // Where a mesh with a skin is makes no difference.
    let person = r#"{"mesh":0,"skin":0,"translation":[9,9,9]}"#;
    nodes.push(if kind.mesh { person } else { "{}" }.into());

    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut put = |bytes: Vec<u8>| {
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            bin.len(),
            bytes.len()
        ));
        bin.extend(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
    };
    let floats = |all: Vec<f32>| all.into_iter().flat_map(f32::to_le_bytes).collect();
    put(floats(
        mesh.places.iter().flat_map(|p| p.to_array()).collect(),
    ));
    put(mesh.joints.concat());
    put(floats(mesh.shares.concat()));
    put(mesh.corners.iter().flat_map(|i| i.to_le_bytes()).collect());
    let inverse = |bone| global(bone).inverse().to_cols_array();
    put(floats((0..BONES.len()).flat_map(inverse).collect()));

    // Animations, whose numbers count from what a bone is in.
    let mut samplers = Vec::new();
    let mut channels = Vec::new();
    let mut accessors = String::new();
    for (bone, times, way, moved) in wave(kind) {
        let on = if bone == 0 {
            armature
        } else {
            global(BONES[bone].1)
        };
        let ends = [Mat4::IDENTITY, moved].map(|moved| on.inverse() * moved * global(bone));
        let ends = ends.map(|local| local.to_scale_rotation_translation());
        let (path, kind, values) = if bone == 0 {
            let places = ends.map(|(_, _, place)| place.to_array().to_vec());
            ("translation", "VEC3", places)
        } else {
            let turns = ends.map(|(_, turn, _)| turn.to_array().to_vec());
            ("rotation", "VEC4", turns)
        };
        let values: Vec<f32> = match way {
            // It leaves and arrives slowly.
            "CUBICSPLINE" => {
                let still = vec![0.0; 4];
                let key = |value: &Vec<f32>| [still.clone(), value.clone(), still.clone()].concat();
                values.iter().flat_map(key).collect()
            }
            _ => values.concat(),
        };
        let count = if way == "CUBICSPLINE" { 6 } else { 2 };
        let first = 5 + samplers.len() * 2;
        let next = first + 1;
        put(floats(times.to_vec()));
        put(floats(values));
        let [from, to] = times;
        accessors += &format!(
            r#",{{"bufferView":{first},"componentType":5126,"count":2,"type":"SCALAR",
                "min":[{from:?}],"max":[{to:?}]}},
            {{"bufferView":{next},"componentType":5126,"count":{count},"type":"{kind}"}}"#
        );
        channels.push(format!(
            r#"{{"sampler":{},"target":{{"node":{bone},"path":"{path}"}}}}"#,
            samplers.len()
        ));
        samplers.push(format!(
            r#"{{"input":{first},"output":{next},"interpolation":"{way}"}}"#
        ));
    }
    let times = 5 + samplers.len() * 2;
    put(floats(vec![0.0]));
    accessors += &format!(
        r#",{{"bufferView":{times},"componentType":5126,"count":1,"type":"SCALAR","min":[0.0],"max":[0.0]}}"#
    );
    let animations = format!(
        r#"[{{"name":"Rig|Still","samplers":[{{"input":{times},"output":{times}}}],"channels":[]}},
        {{"name":"Rig|Wave","samplers":[{}],"channels":[{}]}}]"#,
        samplers.join(","),
        channels.join(",")
    );

    let low = mesh.places.iter().copied().reduce(Vec3::min).unwrap();
    let high = mesh.places.iter().copied().reduce(Vec3::max).unwrap();
    let (low, high) = (list(&low.to_array()), list(&high.to_array()));
    let (count, corners, bones) = (mesh.places.len(), mesh.corners.len(), BONES.len());
    let mut joints: Vec<String> = (0..bones).map(|i| i.to_string()).collect();
    let mut inverses = String::from(r#","inverseBindMatrices":4"#);
    if kind.root {
        // Without them they are all in the same place, so there is one more.
        joints.push(bones.to_string());
        inverses = format!(r#","inverseBindMatrices":{}"#, times + 1);
        let mut all: Vec<f32> = (0..bones).flat_map(inverse).collect();
        all.extend(armature.inverse().to_cols_array());
        put(floats(all));
        accessors += &format!(
            r#",{{"bufferView":{},"componentType":5126,"count":{},"type":"MAT4"}}"#,
            times + 1,
            bones + 1
        );
    }
    let person = match kind.mesh {
        true => format!(
            r#""skins":[{{"joints":[{}]{inverses}}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}},
                "indices":3,"material":0}}]}}],"#,
            joints.join(",")
        ),
        false => String::new(),
    };
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{bones},{}]}}],
        "animations":{animations},"nodes":[{}],{person}
        "accessors":[
            {{"bufferView":0,"componentType":5126,"count":{count},"type":"VEC3","min":{low},"max":{high}}},
            {{"bufferView":1,"componentType":5121,"count":{count},"type":"VEC4"}},
            {{"bufferView":2,"componentType":5126,"count":{count},"type":"VEC4"}},
            {{"bufferView":3,"componentType":5123,"count":{corners},"type":"SCALAR"}},
            {{"bufferView":4,"componentType":5126,"count":{bones},"type":"MAT4"}}{accessors}],
        "bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        bones + 1,
        nodes.join(","),
        views.join(","),
        bin.len(),
    );
    let mut json = json.into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut file = b"glTF".to_vec();
    let length = |bytes: &[u8]| (bytes.len() as u32).to_le_bytes();
    file.extend(2u32.to_le_bytes());
    file.extend((12 + 8 + json.len() as u32 + 8 + bin.len() as u32).to_le_bytes());
    file.extend(length(&json));
    file.extend(b"JSON");
    file.extend(&json);
    file.extend(length(&bin));
    file.extend(b"BIN\0");
    file.extend(&bin);
    file
}
